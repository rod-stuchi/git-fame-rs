//! The last commit to change each file, from one pass over the history. `git blame`
//! started there gives the same result as from the branch tip, without walking every
//! commit in between; and a file created by that commit needs no `git blame` at all.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::io::{self, BufRead};
use std::thread;

use anyhow::{Context, Result, bail};

use crate::blame::{Commit, FileBlame};
use crate::churn::unquote;
use crate::git::Git;

/// Give up on the remaining files after walking this many commits per file: when only
/// a few files are blamed, a long history costs the pass more than it saves the blames
const COMMITS_PER_FILE: usize = 64;

/// Most parents a commit may have for the pass to follow it (one bit each)
const MAX_PARENTS: usize = 64;

/// Last commit to change a file
#[derive(Clone, Debug, PartialEq)]
pub struct LastChange {
    pub sha: String,
    /// the file's blob, when this commit created it and deleted nothing (so can't have
    /// renamed it): `git blame` then credits every line to this commit
    pub created: Option<String>,
}

/// The last change of each of `files` in the history of `branch`, following the parent
/// a file is unchanged from as `git blame` does. Files not found (e.g. only in the index,
/// or beyond the walk's budget) are left out.
pub fn last_changes(git: &Git, branch: &str, files: &[String]) -> Result<HashMap<String, LastChange>> {
    let args = [
        "log",
        "--pretty=raw",
        "--raw",
        "--diff-merges=separate",
        "--no-renames",
        "--no-abbrev",
        "--root",
        "--topo-order",
        "--no-color",
        "--no-decorate",
        "--no-show-signature",
        branch,
        "--",
    ];
    let budget = files.len().saturating_mul(COMMITS_PER_FILE);
    let res = git.stream(args, &[], |out| Walk::new(files).run(out, budget))?;
    log::debug!(
        "last-changes:{}/{} created:{}",
        res.len(),
        files.len(),
        res.values().filter(|c| c.created.is_some()).count()
    );
    Ok(res)
}

/// One commit of `git log --pretty=raw --raw --diff-merges=separate`: merges repeat the
/// header as `commit <sha> (from <parent>)` before the diff against each parent, except
/// for parents with an empty diff
#[derive(Default)]
struct CommitDiff {
    sha: String,
    parents: Vec<String>,
    /// the parent each diff ("section") is against; `None` for the only one
    sections: Vec<Option<String>>,
    /// `(file, section, created, blob)` for the files being tracked
    entries: Vec<(u32, usize, bool, String)>,
    deletes: bool,
    /// some files are waiting on this commit
    wanted: bool,
    in_header: bool,
}

struct Walk<'a> {
    files: &'a [String],
    index: HashMap<&'a str, u32>,
    /// files waiting on a commit: unchanged since it, as far as the walk knows
    pending: HashMap<String, Vec<u32>>,
    waiting: usize,
    res: HashMap<String, LastChange>,
    /// per file, bits of the parents the current commit's file differs from / is created against
    changed: Vec<u64>,
    created: Vec<u64>,
    blobs: Vec<String>,
}

impl<'a> Walk<'a> {
    fn new(files: &'a [String]) -> Self {
        Walk {
            files,
            index: files.iter().enumerate().map(|(i, f)| (f.as_str(), i as u32)).collect(),
            pending: HashMap::new(),
            waiting: 0,
            res: HashMap::new(),
            changed: vec![0; files.len()],
            created: vec![0; files.len()],
            blobs: vec![String::new(); files.len()],
        }
    }

    fn run(mut self, out: &mut dyn BufRead, budget: usize) -> io::Result<HashMap<String, LastChange>> {
        let mut cur: Option<CommitDiff> = None;
        let mut walked = 0;
        let mut buf = Vec::with_capacity(256);
        loop {
            buf.clear();
            if out.read_until(b'\n', &mut buf)? == 0 {
                break;
            }
            let line = buf.strip_suffix(b"\n").unwrap_or(&buf);
            if let Some(header) = line.strip_prefix(b"commit ") {
                let header = String::from_utf8_lossy(header);
                let (sha, from) = match header.split_once(" (from ") {
                    Some((sha, from)) => (sha, Some(from.trim_end_matches(')'))),
                    None => (&*header, None),
                };
                if cur.as_ref().is_none_or(|c| c.sha != sha) {
                    if let Some(done) = cur.take() {
                        self.finish(done);
                        if self.waiting == 0 || walked >= budget {
                            return Ok(self.res);
                        }
                    }
                    if walked == 0 {
                        // the branch tip
                        self.pending.insert(sha.to_owned(), (0..self.files.len() as u32).collect());
                        self.waiting = self.files.len();
                    }
                    walked += 1;
                    cur = Some(CommitDiff {
                        sha: sha.to_owned(),
                        wanted: self.pending.contains_key(sha),
                        ..CommitDiff::default()
                    });
                }
                let c = cur.as_mut().expect("current commit");
                c.sections.push(from.map(str::to_owned));
                c.in_header = true;
            } else if let Some(c) = cur.as_mut() {
                if c.in_header {
                    if line.is_empty() {
                        c.in_header = false;
                    } else if let Some(parent) = line.strip_prefix(b"parent ")
                        && c.sections.len() == 1
                    {
                        c.parents.push(String::from_utf8_lossy(parent).into_owned());
                    }
                } else if c.wanted
                    && let Some(raw) = line.strip_prefix(b":")
                {
                    self.raw_line(c, raw);
                }
            }
        }
        if let Some(done) = cur.take() {
            self.finish(done);
        }
        Ok(self.res)
    }

    /// `<src mode> <dst mode> <src blob> <dst blob> <status>\t<path>`
    fn raw_line(&self, c: &mut CommitDiff, raw: &[u8]) {
        let Some(tab) = raw.iter().position(|&b| b == b'\t') else { return };
        let mut meta = raw[..tab].split(|&b| b == b' ');
        let (Some(_), Some(mode), Some(_), Some(blob), Some(status)) =
            (meta.next(), meta.next(), meta.next(), meta.next(), meta.next())
        else {
            return;
        };
        if status == b"D" {
            c.deletes = true;
        }
        let path = unquote(&String::from_utf8_lossy(&raw[tab + 1..]));
        if let Some(&f) = self.index.get(path.as_str()) {
            // a submodule's "blob" is a commit
            let created = status == b"A" && mode != b"160000";
            c.entries.push((f, c.sections.len() - 1, created, String::from_utf8_lossy(blob).into_owned()));
        }
    }

    /// Move the files waiting on `c` to the parent they are unchanged from, or settle them here
    fn finish(&mut self, mut c: CommitDiff) {
        let Some(files) = self.pending.remove(&c.sha) else { return };
        if c.entries.is_empty()
            && let Some(first) = c.parents.first()
        {
            // nothing tracked changed: all move to the first parent at once
            self.wait(first, files);
            return;
        }
        // the root commit is compared to the empty tree
        let nparents = c.parents.len().max(1);
        if nparents > MAX_PARENTS {
            self.waiting -= files.len();
            return;
        }
        let all = u64::MAX >> (64 - nparents);
        // entries may also be of files waiting elsewhere (on another side of a merge)
        for (f, section, created, blob) in &mut c.entries {
            let parent =
                c.sections[*section].as_ref().and_then(|from| c.parents.iter().position(|p| p == from)).unwrap_or(0);
            self.changed[*f as usize] |= 1 << parent;
            if *created {
                self.created[*f as usize] |= 1 << parent;
            }
            self.blobs[*f as usize] = std::mem::take(blob);
        }
        let mut moved: Vec<Vec<u32>> = vec![Vec::new(); c.parents.len()];
        for &f in &files {
            let (changed, created) = (self.changed[f as usize], self.created[f as usize]);
            if changed != all {
                // unchanged from a parent: `git blame` passes it on to the first such one
                match moved.get_mut((!changed).trailing_zeros() as usize) {
                    Some(to) => to.push(f),
                    // not in the root commit
                    None => self.waiting -= 1,
                }
            } else {
                let created = (created == all && !c.deletes).then(|| std::mem::take(&mut self.blobs[f as usize]));
                self.res.insert(self.files[f as usize].clone(), LastChange { sha: c.sha.clone(), created });
                self.waiting -= 1;
            }
        }
        for &(f, ..) in &c.entries {
            self.changed[f as usize] = 0;
            self.created[f as usize] = 0;
        }
        for (parent, files) in c.parents.iter().zip(moved) {
            if !files.is_empty() {
                self.wait(parent, files);
            }
        }
    }

    fn wait(&mut self, commit: &str, files: Vec<u32>) {
        match self.pending.entry(commit.to_owned()) {
            Entry::Vacant(e) => {
                e.insert(files);
            }
            Entry::Occupied(mut e) => e.get_mut().extend(files),
        }
    }
}

/// Blames of files never changed since their creation, from `(commit, blob)` of each
pub fn creation_blames(git: &Git, files: &[(&str, &str)]) -> Result<Vec<FileBlame>> {
    let (lines, commits) = thread::scope(|s| {
        let lines = s.spawn(|| line_counts(git, files.iter().map(|(_, blob)| *blob)));
        let commits = commits(git, files.iter().map(|(sha, _)| *sha));
        (lines.join().expect("cat-file thread panicked"), commits)
    });
    let (lines, commits) = (lines?, commits?);
    if lines.len() != files.len() {
        bail!("cat-file: {} of {} blobs", lines.len(), files.len());
    }
    files
        .iter()
        .zip(lines)
        .map(|(&(sha, _), lines)| {
            let commit = commits.get(sha).with_context(|| format!("commit {sha} not found"))?;
            // like `git blame`, nothing for an empty file
            Ok(if lines == 0 {
                FileBlame::default()
            } else {
                FileBlame { commits: vec![commit.clone()], chunks: vec![(0, lines)] }
            })
        })
        .collect()
}

/// Number of lines (as `git blame` counts them) of each blob
fn line_counts<'a>(git: &Git, blobs: impl Iterator<Item = &'a str>) -> Result<Vec<u64>> {
    let input: Vec<u8> = blobs.flat_map(|b| [b.as_bytes(), b"\n"]).flatten().copied().collect();
    git.stream(["cat-file", "--batch"], &input, |out| {
        let mut res = Vec::new();
        let mut header = Vec::new();
        loop {
            header.clear();
            if out.read_until(b'\n', &mut header)? == 0 {
                return Ok(res);
            }
            // <oid> blob <size>
            let size = std::str::from_utf8(header.trim_ascii_end())
                .ok()
                .and_then(|h| match h.split(' ').collect::<Vec<_>>()[..] {
                    [_, "blob", size] => size.parse().ok(),
                    _ => None,
                })
                .ok_or_else(|| io::Error::other(format!("cat-file: {}", String::from_utf8_lossy(&header))))?;
            res.push(count_lines(out, size)?);
            out.read_exact(&mut [0])?;
        }
    })
}

/// Lines in the next `size` bytes, counting an unterminated last line
fn count_lines(out: &mut dyn BufRead, mut size: u64) -> io::Result<u64> {
    let (mut lines, mut last) = (0, b'\n');
    while size > 0 {
        let buf = out.fill_buf()?;
        if buf.is_empty() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let n = buf.len().min(usize::try_from(size).unwrap_or(usize::MAX));
        lines += buf[..n].iter().filter(|&&b| b == b'\n').count() as u64;
        last = buf[n - 1];
        out.consume(n);
        size -= n as u64;
    }
    Ok(lines + u64::from(last != b'\n'))
}

/// Author details of commits (mailmapped, as `git blame` reports them)
fn commits<'a>(git: &Git, shas: impl Iterator<Item = &'a str>) -> Result<HashMap<String, Commit>> {
    let mut shas: Vec<&str> = shas.collect();
    shas.sort_unstable();
    shas.dedup();
    let input: Vec<u8> = shas.iter().flat_map(|s| [s.as_bytes(), b"\n"]).flatten().copied().collect();
    let out = git.output_with_input(
        ["log", "--no-walk=unsorted", "--stdin", "--no-show-signature", "--format=%H%x00%aN%x00%aE%x00%at"],
        &input,
    )?;
    Ok(String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|line| {
            let mut f = line.split('\0');
            let (sha, name, email, time) = (f.next()?, f.next()?, f.next()?, f.next()?);
            let commit = Commit {
                sha: sha.to_owned(),
                name: name.to_owned(),
                email: email.to_owned(),
                time: time.parse().unwrap_or(0),
                boundary: false,
            };
            Some((sha.to_owned(), commit))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "1111111111111111111111111111111111111111";
    const B: &str = "2222222222222222222222222222222222222222";
    const C: &str = "3333333333333333333333333333333333333333";
    const D: &str = "4444444444444444444444444444444444444444";
    const E: &str = "5555555555555555555555555555555555555555";
    const Z: &str = "0000000000000000000000000000000000000000";

    fn commit(sha: &str, from: Option<&str>, parents: &[&str], raw: &[(&str, &str)]) -> String {
        let mut s = format!("commit {sha}");
        if let Some(from) = from {
            s += &format!(" (from {from})");
        }
        s += "\ntree t\n";
        for p in parents {
            s += &format!("parent {p}\n");
        }
        s += "author A <a@x> 1 +0000\n\n    message\n    parent X\n\n";
        for (status, path) in raw {
            s += &format!(":100644 100644 {Z} b-{path} {status}\t{path}\n");
        }
        s
    }

    fn walk(files: &[&str], log: &str) -> HashMap<String, LastChange> {
        let files: Vec<String> = files.iter().map(|f| f.to_string()).collect();
        Walk::new(&files).run(&mut log.as_bytes(), usize::MAX).unwrap()
    }

    fn last(sha: &str, created: Option<&str>) -> LastChange {
        LastChange { sha: sha.into(), created: created.map(Into::into) }
    }

    #[test]
    fn linear() {
        // D (edits a) <- C (creates c, deletes x) <- B (creates b & q<TAB>uoted) <- A (root: a, x)
        let log = [
            commit(D, None, &[C], &[("M", "a")]),
            commit(C, None, &[B], &[("A", "c"), ("D", "x")]),
            commit(B, None, &[A], &[("A", "b"), ("A", "\"q\\tuoted\"")]),
            commit(A, None, &[], &[("A", "a"), ("A", "x")]),
        ]
        .concat();
        let res = walk(&["a", "b", "c", "q\tuoted", "index-only"], &log);
        assert_eq!(res["a"], last(D, None));
        assert_eq!(res["b"], last(B, Some("b-b")));
        assert_eq!(res["q\tuoted"], last(B, Some("b-\"q\\tuoted\"")));
        // C deletes a file, which may be a rename
        assert_eq!(res["c"], last(C, None));
        assert_eq!(res.len(), 4);
    }

    #[test]
    fn merges() {
        // D merges C into B: `a` is from C, `b` differs from both, `c` is created in D,
        // `d` is the same in both; E merges C into D again, with D's tree (no diff from D)
        let log = [
            commit(E, Some(C), &[D, C], &[("M", "b"), ("A", "c")]),
            commit(D, Some(B), &[B, C], &[("M", "a"), ("M", "b"), ("A", "c")]),
            commit(D, Some(C), &[B, C], &[("M", "b"), ("A", "c")]),
            commit(C, None, &[A], &[("M", "a")]),
            commit(B, None, &[A], &[]),
            commit(A, None, &[], &[("A", "a"), ("A", "b"), ("A", "d")]),
        ]
        .concat();
        let res = walk(&["a", "b", "c", "d"], &log);
        assert_eq!(res["a"], last(C, None));
        assert_eq!(res["b"], last(D, None));
        assert_eq!(res["c"], last(D, Some("b-c")));
        assert_eq!(res["d"], last(A, Some("b-d")));
    }

    #[test]
    fn changes_to_files_waiting_elsewhere() {
        // `a` follows B (unchanged from it) while C changes it, which must not count in B
        let log = [
            commit(E, Some(B), &[B, C], &[("M", "c")]),
            commit(E, Some(C), &[B, C], &[("M", "a")]),
            commit(C, None, &[A], &[("M", "a"), ("M", "c")]),
            commit(B, None, &[A], &[("M", "x")]),
            commit(A, None, &[], &[("A", "a"), ("A", "c"), ("A", "x")]),
        ]
        .concat();
        let res = walk(&["a", "c", "x"], &log);
        assert_eq!(res["a"], last(A, Some("b-a")));
        assert_eq!(res["c"], last(C, None));
        assert_eq!(res["x"], last(B, None));
    }

    #[test]
    fn budget() {
        let log = [commit(B, None, &[A], &[("M", "a")]), commit(A, None, &[], &[("A", "a"), ("A", "b")])].concat();
        let files = ["a".to_owned(), "b".to_owned()];
        let res = Walk::new(&files).run(&mut log.as_bytes(), 1).unwrap();
        assert_eq!(res.keys().collect::<Vec<_>>(), ["a"]);
    }

    #[test]
    fn lines() {
        let count = |s: &str| count_lines(&mut s.as_bytes(), s.len() as u64).unwrap();
        assert_eq!([count(""), count("a"), count("a\n"), count("a\nb"), count("\n\n")], [0, 1, 1, 2, 2]);
    }
}
