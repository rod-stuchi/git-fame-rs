//! Surviving lines of code per commit, via `git blame --porcelain`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read};
use std::process::Stdio;

use crate::git::Git;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Commit {
    pub sha: String,
    pub name: String,
    pub email: String,
    pub time: i64,
    pub boundary: bool,
}

/// Blame of one file: the commits involved & the line groups ("chunks") they own
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileBlame {
    pub commits: Vec<Commit>,
    /// `(index into commits, number of lines)`, in file order
    pub chunks: Vec<(usize, u64)>,
}

/// Something able to blame one file at a revision. `Err` holds a human-readable reason.
pub trait BlameBackend: Sync {
    fn blame(&self, git: &Git, branch: &str, fname: &str) -> Result<FileBlame, String>;
}

/// Shells out to `git blame --porcelain`, parsing its output as it streams in
#[derive(Clone, Debug, Default)]
pub struct GitBlame {
    /// everything between `blame --porcelain` and `<branch> -- <file>`
    pub args: Vec<OsString>,
}

impl BlameBackend for GitBlame {
    fn blame(&self, git: &Git, branch: &str, fname: &str) -> Result<FileBlame, String> {
        let mut cmd = git.command();
        cmd.args(["blame", "--porcelain"])
            .args(&self.args)
            .args([branch, "--", fname])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| e.to_string())?;
        let stdout = child.stdout.take().expect("piped stdout");
        let parsed = parse_porcelain(BufReader::with_capacity(1 << 16, stdout));
        let mut stderr = String::new();
        if let Some(mut err) = child.stderr.take() {
            let _ = err.read_to_string(&mut stderr);
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(stderr.trim_end().to_owned());
        }
        parsed.map_err(|e| e.to_string())
    }
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Parse `git blame --porcelain`: commit details appear only the first time a
/// commit is seen, each line group starts with a 4-field header.
pub fn parse_porcelain(mut reader: impl BufRead) -> io::Result<FileBlame> {
    let mut res = FileBlame::default();
    let mut index: HashMap<Vec<u8>, usize> = HashMap::new();
    let mut buf = Vec::with_capacity(256);
    let mut cur = 0;
    let mut expect_header = true;
    loop {
        buf.clear();
        if reader.read_until(b'\n', &mut buf)? == 0 {
            break;
        }
        let line = buf.strip_suffix(b"\n").unwrap_or(&buf);
        if expect_header {
            // <sha> <orig line> <final line> [<lines in group>]
            let mut fields = line.split(|&b| b == b' ');
            let sha = fields.next().unwrap_or_default();
            cur = match index.get(sha) {
                Some(&i) => i,
                None => {
                    res.commits.push(Commit { sha: lossy(sha), ..Commit::default() });
                    index.insert(sha.to_vec(), res.commits.len() - 1);
                    res.commits.len() - 1
                }
            };
            if let (Some(_), Some(_), Some(n)) = (fields.next(), fields.next(), fields.next()) {
                let n = std::str::from_utf8(n).ok().and_then(|n| n.parse().ok()).unwrap_or(0);
                res.chunks.push((cur, n));
            }
            expect_header = false;
        } else if line.first() == Some(&b'\t') {
            expect_header = true;
        } else if let Some(v) = line.strip_prefix(b"author ") {
            res.commits[cur].name = lossy(v);
        } else if let Some(v) = line.strip_prefix(b"author-mail ") {
            let v = v.strip_prefix(b"<").unwrap_or(v);
            res.commits[cur].email = lossy(v.strip_suffix(b">").unwrap_or(v));
        } else if let Some(v) = line.strip_prefix(b"author-time ") {
            res.commits[cur].time = std::str::from_utf8(v).ok().and_then(|t| t.parse().ok()).unwrap_or(0);
        } else if line == b"boundary" {
            res.commits[cur].boundary = true;
        }
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "1111111111111111111111111111111111111111";
    const B: &str = "2222222222222222222222222222222222222222";

    #[test]
    fn porcelain() {
        let out = format!(
            "{A} 1 1 2\nauthor Ann\nauthor-mail <ann@x>\nauthor-time 100\nauthor-tz +0000\n\
             committer Ann\nsummary one\nboundary\nfilename f\n\tline 1\n\
             {A} 2 2\n\tline 2\n\
             {B} 1 3 1\nauthor Bob B\nauthor-mail <bob@x>\nauthor-time 200\nsummary two\n\
             previous {A} f\nfilename f\n\tauthor fake\n\
             {A} 3 4 1\nfilename f\n\tline 4\n"
        );
        let res = parse_porcelain(out.as_bytes()).unwrap();
        assert_eq!(
            res.commits,
            [
                Commit { sha: A.into(), name: "Ann".into(), email: "ann@x".into(), time: 100, boundary: true },
                Commit { sha: B.into(), name: "Bob B".into(), email: "bob@x".into(), time: 200, boundary: false },
            ]
        );
        assert_eq!(res.chunks, [(0, 2), (1, 1), (0, 1)]);
    }
}
