//! Thin wrappers around `git` subprocesses.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::thread;

use anyhow::{Context, Result, bail};
use indexmap::IndexMap;
use regex::Regex;

/// `--auth` strategy for commit trailers
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthStrat {
    Git,
    First,
    Share,
}

/// `{"<sha>": ("<author>", ["<credited>", ...])}` of trailered commits, in `git log` order
pub type CoAuthors = IndexMap<String, (String, Vec<String>)>;

/// glibc malloc settings for `git` children: grow the heap in large steps and never give
/// it back, instead of mapping & unmapping memory for every big tree or blob inflated
/// (`git blame` spends ~35% less time in the kernel). Ignored by other allocators.
const MALLOC_ENV: [(&str, &str); 2] = [("MALLOC_TOP_PAD_", "16777216"), ("MALLOC_TRIM_THRESHOLD_", "1073741824")];

#[derive(Clone, Debug)]
pub struct Git {
    dir: PathBuf,
    env: Vec<(OsString, OsString)>,
}

impl Git {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Git { dir: dir.into(), env: Vec::new() }
    }

    /// The same repository, with extra environment variables for every command
    pub fn with_env(&self, env: impl IntoIterator<Item = (OsString, OsString)>) -> Self {
        let mut git = self.clone();
        git.env.extend(env);
        git
    }

    /// `git -C <dir> -c core.quotepath=off` with no stdin
    pub fn command(&self) -> Command {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(&self.dir).args(["-c", "core.quotepath=off"]).stdin(Stdio::null());
        // the user's own settings win
        cmd.envs(MALLOC_ENV.into_iter().filter(|(k, _)| std::env::var_os(k).is_none()));
        cmd.envs(self.env.iter().map(|(k, v)| (k, v)));
        cmd
    }

    /// Run `git <args>` and return stdout. Like the original, a non-zero exit is
    /// not fatal (e.g. `grep` without matches); stderr is logged instead.
    pub fn output<S: AsRef<OsStr>>(&self, args: impl IntoIterator<Item = S>) -> Result<Vec<u8>> {
        self.run(args, None)
    }

    /// [`Git::output`], with `input` on stdin
    pub fn output_with_input<S: AsRef<OsStr>>(
        &self,
        args: impl IntoIterator<Item = S>,
        input: &[u8],
    ) -> Result<Vec<u8>> {
        self.run(args, Some(input))
    }

    fn run<S: AsRef<OsStr>>(&self, args: impl IntoIterator<Item = S>, input: Option<&[u8]>) -> Result<Vec<u8>> {
        let mut cmd = self.command();
        cmd.args(args);
        log::debug!("{}", display_args(&cmd));
        let out = match input {
            None => cmd.output(),
            Some(input) => {
                cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().and_then(|mut child| {
                    let mut stdin = child.stdin.take().expect("piped stdin");
                    // fed from another thread: `git` may write output before reading all its input
                    thread::scope(|s| {
                        s.spawn(move || stdin.write_all(input));
                        child.wait_with_output()
                    })
                })
            }
        }
        .with_context(|| format!("failed to run `{}`", display_args(&cmd)))?;
        if !out.status.success() && !out.stderr.is_empty() {
            log::warn!("{}", String::from_utf8_lossy(&out.stderr).trim_end());
        }
        Ok(out.stdout)
    }

    /// Run `git <args>` with `input` on stdin, handing its stdout to `read` as it streams in.
    /// `read` may stop early, which ends `git` with `SIGPIPE`. Errors (anything on stderr
    /// with a non-zero exit) are returned rather than logged.
    pub fn stream<S: AsRef<OsStr>, R>(
        &self,
        args: impl IntoIterator<Item = S>,
        input: &[u8],
        read: impl FnOnce(&mut dyn BufRead) -> io::Result<R>,
    ) -> Result<R> {
        let mut cmd = self.command();
        cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        log::debug!("{}", display_args(&cmd));
        let mut child = cmd.spawn().with_context(|| format!("failed to run `{}`", display_args(&cmd)))?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let mut stderr = child.stderr.take().expect("piped stderr");
        let (res, err) = thread::scope(|s| {
            s.spawn(move || stdin.write_all(input));
            let err = s.spawn(move || {
                let mut err = Vec::new();
                let _ = stderr.read_to_end(&mut err);
                err
            });
            // stdout is closed once read
            let res = read(&mut BufReader::with_capacity(1 << 16, stdout));
            (res, err.join().expect("stderr reader panicked"))
        });
        let status = child.wait()?;
        if !status.success() && !err.is_empty() {
            bail!("`{}`: {}", display_args(&cmd), String::from_utf8_lossy(&err).trim_end());
        }
        Ok(res?)
    }

    fn output_string<S: AsRef<OsStr>>(&self, args: impl IntoIterator<Item = S>) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.output(args)?).into_owned())
    }

    /// Files in `branch` (and the index), in `ls-files` order
    pub fn ls_files(&self, branch: &str) -> Result<Vec<String>> {
        Ok(split_nul(&self.output(["ls-files", "-z", "--with-tree", branch])?).collect())
    }

    /// Non-empty text (i.e. non-binary) files in `branch`
    pub fn text_files(&self, branch: &str) -> Result<HashSet<String>> {
        let out = self.output(["grep", "-I", "-z", "--name-only", ".", branch])?;
        let prefix = format!("{branch}:");
        Ok(split_nul(&out).map(|f| f.strip_prefix(&prefix).map(str::to_owned).unwrap_or(f)).collect())
    }

    /// Blob sizes in `branch` (used to schedule the slowest blames first)
    pub fn blob_sizes(&self, branch: &str) -> Result<HashMap<String, u64>> {
        let out = self.output(["ls-tree", "-r", "-l", "-z", branch])?;
        Ok(split_nul(&out)
            .filter_map(|entry| {
                let (meta, path) = entry.split_once('\t')?;
                let size = meta.rsplit(' ').next()?.parse().unwrap_or(0);
                Some((path.to_owned(), size))
            })
            .collect())
    }

    /// `(commits, name, email)` from `git shortlog -s -e`
    pub fn shortlog(&self, branch: &str, range: &[String]) -> Result<Vec<(i64, String, String)>> {
        static RE: OnceLock<Regex> = OnceLock::new();
        let re = RE.get_or_init(|| Regex::new(r"(?m)^\s*(\d+)\s+(.*?)\s+<(.*)>\s*$").expect("valid regex"));
        let out = self.output_string(
            ["shortlog", "-s", "-e", branch].into_iter().map(str::to_owned).chain(range.iter().cloned()),
        )?;
        Ok(re
            .captures_iter(out.trim())
            .map(|c| (c[1].parse().unwrap_or(0), c[2].to_owned(), c[3].to_owned()))
            .collect())
    }

    /// Commits with `Co-authored-by`/`Assisted-by`/`Generated-by` trailers (mailmapped)
    pub fn coauthors(&self, branch: &str, strat: AuthStrat, range: &[String]) -> Result<CoAuthors> {
        let fmt = "--format=%x02%H%x00%aN <%aE>%x00\
                   %(trailers:key=Co-authored-by,key=Assisted-by,key=Generated-by,valueonly,separator=%x00)";
        let out =
            self.output_string(["log", fmt, branch].into_iter().map(str::to_owned).chain(range.iter().cloned()))?;
        let mut res = CoAuthors::new();
        for commit in out.split('\x02').skip(1) {
            let mut parts = commit.trim().split('\0');
            let (Some(sha), Some(auth)) = (parts.next(), parts.next()) else { continue };
            let mut coauths: Vec<String> = Vec::new();
            for co in parts.map(str::trim).filter(|c| !c.is_empty()) {
                if !coauths.iter().any(|c| c == co) {
                    coauths.push(co.to_owned());
                }
            }
            if !coauths.is_empty() {
                res.insert(sha.to_owned(), (auth.to_owned(), coauths));
            }
        }
        if !res.is_empty() {
            let mailmap = self.check_mailmap(res.values().flat_map(|(_, cos)| cos))?;
            for (_, cos) in res.values_mut() {
                for co in cos.iter_mut() {
                    if let Some(mapped) = mailmap.get(co) {
                        co.clone_from(mapped);
                    }
                }
            }
        }
        log::debug!("co-authored:{}", res.len());
        Ok(res
            .into_iter()
            .map(|(sha, (auth, cos))| {
                let credited = match strat {
                    AuthStrat::First => cos[..1].to_vec(),
                    _ => std::iter::once(auth.clone()).chain(cos).collect(),
                };
                (sha, (auth, credited))
            })
            .collect())
    }

    /// `git check-mailmap` for every well-formed `Name <email>` contact
    fn check_mailmap<'a>(&self, contacts: impl Iterator<Item = &'a String>) -> Result<HashMap<String, String>> {
        let mut contacts: Vec<&String> = contacts.filter(|c| c.contains('<') && c.ends_with('>')).collect();
        contacts.sort_unstable();
        contacts.dedup();
        let mut res = HashMap::new();
        for chunk in contacts.chunks(512) {
            let out =
                self.output_string(["check-mailmap", "--"].into_iter().chain(chunk.iter().map(|c| c.as_str())))?;
            res.extend(chunk.iter().zip(out.trim().split('\n')).map(|(k, v)| ((*k).clone(), v.to_owned())));
        }
        Ok(res)
    }

    /// Whether configuration makes `git blame` report more than the commits' contents:
    /// textconv filters (which may change line counts) or revisions to ignore
    pub fn blame_reconfigured(&self) -> Result<bool> {
        Ok(!self.output(["config", "--get-regexp", r"^(diff\..*\.textconv|blame\.ignorerevsfile)$"])?.is_empty())
    }

    /// SHAs from `git log --format=%H <branch> <filters...>`
    pub fn author_revs(&self, branch: &str, filters: &[String]) -> Result<Vec<String>> {
        if filters.is_empty() {
            return Ok(Vec::new());
        }
        let out = self.output_string(
            ["log", "--format=%H", branch].into_iter().map(str::to_owned).chain(filters.iter().cloned()),
        )?;
        let revs: Vec<String> = out.split_whitespace().map(str::to_owned).collect();
        if revs.is_empty() {
            log::warn!("ignore-author:{} revs", revs.len());
        } else {
            log::debug!("ignore-author:{} revs", revs.len());
        }
        Ok(revs)
    }
}

fn split_nul(out: &[u8]) -> impl Iterator<Item = String> + '_ {
    out.split(|&b| b == 0).filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned())
}

pub fn display_args(cmd: &Command) -> String {
    std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(|a| a.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}
