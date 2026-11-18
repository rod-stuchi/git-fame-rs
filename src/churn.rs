//! Insertions/deletions per commit, via `git log --numstat`.

use std::io::{self, BufRead};

/// `git log` format: a NUL-led header line per commit (paths never contain NUL)
pub const LOG_FORMAT: &str = "--format=%x00%aN%x00%aE%x00%at%x00%H";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LogCommit {
    pub name: String,
    pub email: String,
    pub time: i64,
    pub sha: String,
    /// `(insertions, deletions, path)`; renames resolved to the new path
    pub files: Vec<(u64, u64, String)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Log {
    pub commits: Vec<LogCommit>,
    /// binary files, in order of first appearance
    pub binary: Vec<String>,
}

impl Log {
    /// Append the log of the commits following ours
    pub fn append(&mut self, later: Log) {
        self.commits.extend(later.commits);
        for path in later.binary {
            if !self.binary.contains(&path) {
                self.binary.push(path);
            }
        }
    }
}

/// Undo git's C-style quoting of unusual paths (`"a\tb"`)
pub fn unquote(path: &str) -> String {
    let Some(inner) = path.strip_prefix('"').and_then(|p| p.strip_suffix('"')) else {
        return path.to_owned();
    };
    let mut bytes = Vec::with_capacity(inner.len());
    let mut it = inner.bytes().peekable();
    while let Some(b) = it.next() {
        if b != b'\\' {
            bytes.push(b);
            continue;
        }
        match it.next() {
            Some(b'a') => bytes.push(7),
            Some(b'b') => bytes.push(8),
            Some(b't') => bytes.push(b'\t'),
            Some(b'n') => bytes.push(b'\n'),
            Some(b'v') => bytes.push(11),
            Some(b'f') => bytes.push(12),
            Some(b'r') => bytes.push(b'\r'),
            Some(d @ b'0'..=b'7') => {
                let mut n = u32::from(d - b'0');
                for _ in 0..2 {
                    if let Some(&d @ b'0'..=b'7') = it.peek() {
                        n = n * 8 + u32::from(d - b'0');
                        it.next();
                    }
                }
                bytes.push(n as u8);
            }
            Some(other) => bytes.push(other),
            None => bytes.push(b'\\'),
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Resolve `dir/{old => new}/file` or `old => new` to the new path
pub fn rename_target(path: &str) -> String {
    if let Some(open) = path.find('{')
        && let Some(arrow) = path[open..].find(" => ").map(|i| open + i)
        && let Some(close) = path[arrow..].find('}').map(|i| arrow + i)
    {
        let (prefix, new, mut suffix) = (&path[..open], &path[arrow + 4..close], &path[close + 1..]);
        if new.is_empty() {
            suffix = suffix.strip_prefix('/').unwrap_or(suffix);
        }
        return format!("{prefix}{new}{suffix}");
    }
    match path.split_once(" => ") {
        Some((_, new)) => new.to_owned(),
        None => path.to_owned(),
    }
}

/// Parse `git log <LOG_FORMAT> --numstat` output
pub fn parse_numstat(mut reader: impl BufRead) -> io::Result<Log> {
    let mut log = Log::default();
    let mut buf = Vec::with_capacity(256);
    loop {
        buf.clear();
        if reader.read_until(b'\n', &mut buf)? == 0 {
            break;
        }
        let line = String::from_utf8_lossy(buf.strip_suffix(b"\n").unwrap_or(&buf)).into_owned();
        if let Some(header) = line.strip_prefix('\0') {
            let mut f = header.split('\0');
            log.commits.push(LogCommit {
                name: f.next().unwrap_or_default().to_owned(),
                email: f.next().unwrap_or_default().to_owned(),
                time: f.next().and_then(|t| t.parse().ok()).unwrap_or(0),
                sha: f.next().unwrap_or_default().to_owned(),
                files: Vec::new(),
            });
            continue;
        }
        let mut f = line.splitn(3, '\t');
        let (Some(ins), Some(del), Some(path)) = (f.next(), f.next(), f.next()) else {
            if !line.is_empty() {
                log::warn!("{line}");
            }
            continue;
        };
        let path = rename_target(&unquote(path));
        if ins == "-" && del == "-" {
            if !log.binary.contains(&path) {
                log.binary.push(path);
            }
            continue;
        }
        if let Some(commit) = log.commits.last_mut() {
            commit.files.push((ins.parse().unwrap_or(0), del.parse().unwrap_or(0), path));
        }
    }
    Ok(log)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renames() {
        assert_eq!(rename_target("f.txt"), "f.txt");
        assert_eq!(rename_target("f.txt => d/g.txt"), "d/g.txt");
        assert_eq!(rename_target("src/{a => b}/c.rs"), "src/b/c.rs");
        assert_eq!(rename_target("src/{a => }/c.rs"), "src/c.rs");
        assert_eq!(rename_target("{ => src}/c.rs"), "src/c.rs");
        assert_eq!(rename_target("src/{a.rs => b.rs}"), "src/b.rs");
    }

    #[test]
    fn quoted_paths() {
        assert_eq!(unquote("plain"), "plain");
        assert_eq!(unquote(r#""a\tb\"c\\""#), "a\tb\"c\\");
        assert_eq!(unquote(r#""\303\251""#), "é");
    }

    #[test]
    fn numstat() {
        let out = "\x00B\x00b@x\x00200\x00sha2\n\x00B\x00b@x\x00150\x00sha1\n\n1\t0\tf.txt => d/g.txt\n\
                   \x00A\x00a@x\x00100\x00sha0\n\n-\t-\tbin.dat\n2\t0\tf.txt\n";
        let log = parse_numstat(out.as_bytes()).unwrap();
        assert_eq!(log.binary, ["bin.dat"]);
        assert_eq!(log.commits.len(), 3);
        assert!(log.commits[0].files.is_empty());
        assert_eq!(log.commits[1].files, [(1, 0, "d/g.txt".to_owned())]);
        assert_eq!(log.commits[2].files, [(2, 0, "f.txt".to_owned())]);
        assert_eq!((log.commits[2].name.as_str(), log.commits[2].time), ("A", 100));
    }
}
