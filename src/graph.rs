//! A throwaway commit-graph with changed-path Bloom filters, which lets `git blame`
//! skip commits not touching the blamed file (roughly halving blame time on
//! repositories without such a graph). The user's repository is never written to:
//! the graph lives in a temporary object directory which `git` uses as its primary
//! object store, with the repository's own objects attached as an alternate.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result, bail};

use crate::git::{Git, display_args};

/// Removed (with its graph) when dropped
#[derive(Debug)]
pub struct TempGraph {
    dir: PathBuf,
    objects: PathBuf,
}

impl Drop for TempGraph {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Whether a commit-graph file declares Bloom filter data (`BDAT` in its chunk table)
fn has_bloom(path: &Path) -> bool {
    let mut head = [0u8; 512];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    head[..n].windows(4).any(|w| w == b"BDAT")
}

/// Whether the object directory already has a commit-graph with Bloom filters
fn repo_has_bloom_graph(objects: &Path) -> bool {
    let info = objects.join("info");
    if has_bloom(&info.join("commit-graph")) {
        return true;
    }
    std::fs::read_dir(info.join("commit-graphs"))
        .map(|dir| dir.flatten().any(|e| e.path().extension().is_some_and(|x| x == "graph") && has_bloom(&e.path())))
        .unwrap_or(false)
}

fn alternates(first: &Path) -> OsString {
    let mut alts = first.as_os_str().to_owned();
    if let Some(existing) = std::env::var_os("GIT_ALTERNATE_OBJECT_DIRECTORIES").filter(|e| !e.is_empty()) {
        alts.push(":");
        alts.push(existing);
    }
    alts
}

impl TempGraph {
    /// Build a graph of the history of `branch`, unless the repository doesn't need
    /// (already has Bloom filters) or can't use (shallow) one.
    pub fn build(git: &Git, branch: &str) -> Result<Option<TempGraph>> {
        let out =
            git.output(["rev-parse", "--is-shallow-repository", "--path-format=absolute", "--git-path", "objects"])?;
        let out = String::from_utf8_lossy(&out);
        let mut lines = out.lines();
        let (Some(shallow), Some(objects)) = (lines.next(), lines.next()) else {
            bail!("not a git repository");
        };
        let objects = PathBuf::from(objects);
        if shallow == "true" || repo_has_bloom_graph(&objects) {
            return Ok(None);
        }
        let oid = git.output(["rev-parse", "--verify", "--end-of-options", &format!("{branch}^{{commit}}")])?;

        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("git-fame-{}-{n}", std::process::id()));
        std::fs::create_dir_all(dir.join("info")).context("creating temporary commit-graph directory")?;
        std::fs::create_dir_all(dir.join("pack"))?;
        let graph = TempGraph { dir, objects };

        // `--object-dir` must be a known object directory, hence the alternate
        let mut cmd = git.command();
        cmd.env("GIT_ALTERNATE_OBJECT_DIRECTORIES", alternates(&graph.dir))
            .args(["commit-graph", "write", "--stdin-commits", "--changed-paths", "--no-progress", "--object-dir"])
            .arg(&graph.dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        log::debug!("{}", display_args(&cmd));
        let mut child = cmd.spawn().context("failed to run git commit-graph")?;
        child.stdin.take().expect("piped stdin").write_all(&oid)?;
        let out = child.wait_with_output()?;
        if !out.status.success() {
            bail!("{}", String::from_utf8_lossy(&out.stderr).trim_end());
        }
        Ok(Some(graph))
    }

    /// Environment making `git` read this graph (and the repository's objects)
    pub fn env(&self) -> Vec<(OsString, OsString)> {
        vec![
            ("GIT_OBJECT_DIRECTORY".into(), self.dir.clone().into_os_string()),
            ("GIT_ALTERNATE_OBJECT_DIRECTORIES".into(), alternates(&self.objects)),
        ]
    }
}
