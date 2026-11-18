//! Orchestration: from CLI arguments to per-author stats across repositories.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::Path;
use std::sync::OnceLock;
use std::thread;

use anyhow::{Context, Result};
use indicatif::{ProgressBar, ProgressStyle};
use regex::Regex;

use crate::blame::{BlameBackend, FileBlame, GitBlame};
use crate::churn::{LOG_FORMAT, Log, parse_numstat};
use crate::cli::{self, Args, Auth, split_unescaped_commas};
use crate::git::{AuthStrat, CoAuthors, Git};
use crate::graph::TempGraph;
use crate::num::Num;
use crate::output::Cost;
use crate::stats::{AuthStats, COMMITS, LOC, fext};
use crate::{history, logger, pool};

#[derive(Clone, Copy, Debug, Default)]
pub struct Churn {
    pub surviving: bool,
    pub ins: bool,
    pub del: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Show {
    pub name: bool,
    pub email: bool,
}

pub enum FileFilter {
    Regex { incl: Regex, excl: Option<Regex> },
    Exact { incl: HashSet<String>, excl: HashSet<String> },
}

impl FileFilter {
    fn keep(&self, fname: &str) -> bool {
        match self {
            FileFilter::Regex { incl, excl } => {
                incl.is_match(fname) && !excl.as_ref().is_some_and(|e| e.is_match(fname))
            }
            FileFilter::Exact { incl, excl } => (incl.is_empty() || incl.contains(fname)) && !excl.contains(fname),
        }
    }
}

/// Normalised options (port of the argument handling in Python's `run()`)
pub struct Config {
    pub gitdirs: Vec<String>,
    pub branch: String,
    /// `--since`/`--until` arguments for `git`
    pub range: Vec<String>,
    pub filter: FileFilter,
    pub churn: Churn,
    pub cost: Cost,
    pub show: Show,
    pub auth: AuthStrat,
    pub bytype: bool,
    pub warn_binary: bool,
    pub silent: bool,
    pub jobs: usize,
    pub ignore_whitespace: bool,
    pub moves: bool,
    pub copies: bool,
    pub ignore_revs: Vec<String>,
    pub ignore_revs_file: Option<String>,
    /// `git log` author filters (`[-F] --author=...`)
    pub ignore_authors: Vec<String>,
    /// build a temporary commit-graph to speed up blames
    pub commit_graph: bool,
}

fn has_any(set: &HashSet<String>, choices: &[&str]) -> bool {
    choices.iter().any(|c| set.contains(*c))
}

fn csv_set(s: &str) -> HashSet<String> {
    s.to_lowercase().split(',').map(str::to_owned).collect()
}

/// Strip trailing `/` & `.git`, dedupe, and optionally recurse into nested repositories
fn gitdirs(args: &Args) -> Vec<String> {
    let mut dirs: Vec<String> = Vec::new();
    for dir in &args.gitdir {
        let dir = dir.trim_end_matches('/');
        let dir = if dir.is_empty() { "/" } else { dir };
        let dir = match Path::new(dir).file_name() {
            Some(name) if name == ".git" => dir.rsplit_once('/').map_or("", |(parent, _)| parent),
            _ => dir,
        };
        if !dirs.iter().any(|d| d == dir) {
            dirs.push(dir.to_owned());
        }
    }
    if args.recurse {
        for top in dirs.clone().iter().filter(|d| Path::new(d).is_dir()) {
            let walk = walkdir::WalkDir::new(top).sort_by_file_name().into_iter();
            for entry in walk.filter_entry(|e| e.file_type().is_dir() && e.file_name() != ".git").flatten() {
                let root = entry.path().to_string_lossy().into_owned();
                if entry.path().join(".git").exists() && !dirs.contains(&root) {
                    dirs.push(root);
                }
            }
        }
    }
    dirs
}

impl Config {
    pub fn from_args(args: &Args) -> Result<Config> {
        let mut show = csv_set(&args.show);
        if args.show_email {
            show = HashSet::from(["email".to_owned()]);
        }
        let show = Show { name: has_any(&show, cli::SHOW_NAME), email: has_any(&show, cli::SHOW_EMAIL) };
        let excl = args.excl.clone().unwrap_or_default();

        let filter = if args.no_regex {
            let set = |s: &str| split_unescaped_commas(s).into_iter().map(|i| i.replace("\\,", ",")).collect();
            FileFilter::Exact {
                incl: if args.incl == ".*" { HashSet::new() } else { set(&args.incl) },
                excl: set(&excl),
            }
        } else {
            FileFilter::Regex {
                incl: Regex::new(&args.incl).context("invalid --incl regex")?,
                excl: (!excl.is_empty()).then(|| Regex::new(&excl)).transpose().context("invalid --excl regex")?,
            }
        };

        let ignore_revs: Vec<String> = args
            .ignore_rev
            .as_deref()
            .map(|r| r.split(',').filter(|r| !r.is_empty()).map(str::to_owned).collect())
            .unwrap_or_default();
        // `git log` filters, OR-ed by `git`, so ',' is equivalent to '|' even in regex mode
        let mut ignore_authors: Vec<String> = args
            .ignore_author
            .as_deref()
            .map(|a| split_unescaped_commas(a).iter().map(|i| format!("--author={}", i.replace("\\,", ","))).collect())
            .unwrap_or_default();
        if !ignore_authors.is_empty() && args.no_regex {
            ignore_authors.insert(0, "-F".into());
        }

        let cost_set = args.cost.as_deref().map(csv_set).unwrap_or_default();
        let cost = Cost { hours: has_any(&cost_set, cli::COST_HOURS), months: has_any(&cost_set, cli::COST_MONTHS) };
        let churn_set = args.loc.as_deref().map(csv_set).unwrap_or_default();
        let churn = if churn_set.is_empty() {
            Churn { surviving: !cost.any(), ins: cost.any(), del: cost.hours }
        } else {
            Churn {
                surviving: has_any(&churn_set, cli::CHURN_SLOC),
                ins: has_any(&churn_set, cli::CHURN_INS),
                del: has_any(&churn_set, cli::CHURN_DEL),
            }
        };
        if (churn.ins || churn.del) && !excl.is_empty() {
            log::warn!("--loc=ins,del includes historical files which may need to be added to --excl");
        }
        if !churn.surviving
            && (!ignore_revs.is_empty() || args.ignore_revs_file.is_some() || !ignore_authors.is_empty())
        {
            log::warn!("--ignore-* requires --loc=surviving");
        }

        let mut range = Vec::new();
        if let Some(since) = &args.since {
            range.extend(["--since".to_owned(), since.clone()]);
        }
        if let Some(until) = &args.until {
            range.extend(["--until".to_owned(), until.clone()]);
        }

        Ok(Config {
            gitdirs: gitdirs(args),
            branch: args.branch.clone(),
            range,
            filter,
            churn,
            cost,
            show,
            auth: match args.auth {
                Auth::Git => AuthStrat::Git,
                Auth::First => AuthStrat::First,
                Auth::Share => AuthStrat::Share,
            },
            bytype: args.bytype,
            warn_binary: args.warn_binary,
            silent: args.silent_progress,
            jobs: if args.jobs == 0 { pool::default_jobs() } else { args.jobs },
            ignore_whitespace: args.ignore_whitespace,
            moves: args.moves,
            copies: args.copies,
            ignore_revs,
            ignore_revs_file: args.ignore_revs_file.clone(),
            ignore_authors,
            commit_graph: !args.no_commit_graph,
        })
    }

    fn log_binary(&self, msg: &str) {
        if self.warn_binary {
            log::warn!("{msg}");
        } else {
            log::debug!("{msg}");
        }
    }

    /// Options shared by `blame` & `log` (Python appends them to both)
    fn diff_args(&self) -> Vec<OsString> {
        let mut args: Vec<OsString> = Vec::new();
        if self.ignore_whitespace {
            args.push("-w".into());
        }
        if self.moves {
            args.push("-M".into());
        }
        if self.copies {
            // twice to include file creation
            args.extend(["-C".into(), "-C".into()]);
        }
        args
    }

    /// Whether `git blame` credits every line of a file never changed since its creation
    /// to the creating commit, whatever the repository (copies from other files and
    /// ignored revisions are credited elsewhere)
    fn creations_are_whole(&self) -> bool {
        !self.copies && self.ignore_revs.is_empty() && self.ignore_revs_file.is_none() && self.ignore_authors.is_empty()
    }
}

/// How to find who wrote each line of a file
enum Source {
    /// `git blame` from this revision
    Blame(String),
    /// known without blaming
    Known(FileBlame),
}

/// Everything known about one repository before (or instead of) blaming
struct Repo {
    gitdir: String,
    /// runs the blames (reading `_graph` if any)
    git: Git,
    _graph: Option<TempGraph>,
    /// text files to process, in `ls-files` order
    files: Vec<String>,
    /// for each file
    sources: Vec<Source>,
    sizes: HashMap<String, u64>,
    sha2auths: CoAuthors,
    shortlog: Vec<(i64, String, String)>,
    blame: GitBlame,
    /// `--loc=ins/del` mode only
    log: Option<Log>,
    /// skipped binary files, reported once all repositories are ready (keeps logs ordered)
    binary: Vec<String>,
}

/// Fewest files to blame for which building a commit-graph pays off
const GRAPH_MIN_FILES: usize = 32;

fn join<T>(handle: thread::ScopedJoinHandle<'_, T>) -> T {
    handle.join().expect("git query thread panicked")
}

/// Run all independent metadata queries of one repository concurrently
fn prepare(cfg: &Config, gitdir: &str) -> Result<Repo> {
    let git = &Git::new(gitdir);
    let branch = cfg.branch.as_str();
    // fast, and tells whether there is enough to blame to make a commit-graph worthwhile
    let kept: Vec<String> = git.ls_files(branch)?.into_iter().filter(|f| cfg.filter.keep(f)).collect();
    let want_graph = cfg.commit_graph && cfg.churn.surviving && kept.len() >= GRAPH_MIN_FILES;
    // blames with `--since`/`--until` depend on where they start (the boundary commits)
    let want_history = cfg.churn.surviving && cfg.range.is_empty();
    let (text_files, sizes, sha2auths, shortlog, author_revs, log, graph, history, whole) = thread::scope(|s| {
        let graph = s.spawn(|| if want_graph { TempGraph::build(git, branch) } else { Ok(None) });
        let history =
            s.spawn(|| if want_history { history::last_changes(git, branch, &kept) } else { Ok(HashMap::new()) });
        let whole =
            s.spawn(|| -> Result<bool> { Ok(want_history && cfg.creations_are_whole() && !git.blame_reconfigured()?) });
        let text_files = s.spawn(|| git.text_files(branch));
        let sizes = s.spawn(|| if cfg.churn.surviving { git.blob_sizes(branch) } else { Ok(HashMap::new()) });
        let sha2auths = s.spawn(|| {
            if cfg.auth == AuthStrat::Git { Ok(CoAuthors::new()) } else { git.coauthors(branch, cfg.auth, &cfg.range) }
        });
        let shortlog = s.spawn(|| git.shortlog(branch, &cfg.range));
        let author_revs =
            s.spawn(|| if cfg.churn.surviving { git.author_revs(branch, &cfg.ignore_authors) } else { Ok(Vec::new()) });
        let log = s.spawn(|| if cfg.churn.surviving { Ok(None) } else { churn_log(cfg, git, branch).map(Some) });
        (
            join(text_files),
            join(sizes),
            join(sha2auths),
            join(shortlog),
            join(author_revs),
            join(log),
            join(graph),
            join(history),
            join(whole),
        )
    });
    let text_files: HashSet<String> = text_files?;
    // only optimisations: never fatal
    let graph = graph.unwrap_or_else(|e| {
        log::debug!("commit-graph:{e:#}");
        None
    });
    let history = history.unwrap_or_else(|e| {
        log::debug!("last-changes:{e:#}");
        HashMap::new()
    });

    let (files, mut binary): (Vec<String>, Vec<String>) = kept.into_iter().partition(|f| text_files.contains(f));
    log::trace!("files:{files:?}");
    log::trace!("last-changes:{history:?}");
    let mut sources: Vec<Source> = files
        .iter()
        .map(|f| Source::Blame(history.get(f).map_or_else(|| branch.to_owned(), |c| c.sha.clone())))
        .collect();
    if whole.unwrap_or(false) {
        let created: Vec<(usize, &str, &str)> = files
            .iter()
            .enumerate()
            .filter_map(|(i, f)| history.get(f).and_then(|c| Some((i, c.sha.as_str(), c.created.as_deref()?))))
            .collect();
        let todo: Vec<(&str, &str)> = created.iter().map(|&(_, sha, blob)| (sha, blob)).collect();
        if !todo.is_empty() {
            match history::creation_blames(git, &todo) {
                Ok(blames) => {
                    for (&(i, ..), blame) in created.iter().zip(blames) {
                        sources[i] = Source::Known(blame);
                    }
                }
                Err(e) => log::debug!("creations:{e:#}"),
            }
        }
    }

    let mut blame_args: Vec<OsString> = cfg.range.iter().map(OsString::from).collect();
    for rev in cfg.ignore_revs.iter().chain(&author_revs?) {
        blame_args.extend(["--ignore-rev".into(), rev.into()]);
    }
    if let Some(f) = &cfg.ignore_revs_file {
        blame_args.extend(["--ignore-revs-file".into(), f.into()]);
    }
    blame_args.extend(cfg.diff_args());

    let log = log?;
    if let Some(log) = &log {
        binary.extend(log.binary.iter().cloned());
    }
    Ok(Repo {
        gitdir: gitdir.to_owned(),
        git: graph.as_ref().map_or_else(|| git.clone(), |g| git.with_env(g.env())),
        _graph: graph,
        files,
        sources,
        sizes: sizes?,
        sha2auths: sha2auths?,
        shortlog: shortlog?,
        blame: GitBlame { args: blame_args },
        log,
        binary,
    })
}

/// Fewest commits per `git log --numstat` chunk worth its own process
const LOG_CHUNK_MIN: usize = 256;

/// `git log --numstat` of `branch`, as one chunk of contiguous commits per job run in
/// parallel (`git` diffs on a single thread). More, smaller chunks measured slower.
fn churn_log(cfg: &Config, git: &Git, branch: &str) -> Result<Log> {
    let mut args: Vec<OsString> = vec!["rev-list".into()];
    args.extend(cfg.range.iter().map(OsString::from));
    args.push(branch.into());
    let out = git.output(args)?;
    let revs: Vec<&[u8]> = out.split_inclusive(|&b| b == b'\n').collect();
    if revs.is_empty() {
        return Ok(Log::default());
    }
    let size = revs.len().div_ceil(revs.len().div_ceil(LOG_CHUNK_MIN).min(cfg.jobs));
    let chunks: Vec<&[&[u8]]> = revs.chunks(size).collect();
    let order: Vec<usize> = (0..chunks.len()).collect();
    let mut log = Log::default();
    for part in pool::map_jobs(&order, cfg.jobs, |i| -> Result<Log> {
        let mut args: Vec<OsString> =
            vec!["log".into(), LOG_FORMAT.into(), "--numstat".into(), "--no-walk=unsorted".into(), "--stdin".into()];
        args.extend(cfg.diff_args());
        let out = git.output_with_input(args, &chunks[i].concat())?;
        Ok(parse_numstat(out.as_slice())?)
    }) {
        log.append(part?);
    }
    Ok(log)
}

/// Python's `os.path.join(a, b)` for a relative `b`
fn path_join(a: &str, b: &str) -> String {
    if a.is_empty() || a.ends_with('/') { format!("{a}{b}") } else { format!("{a}/{b}") }
}

struct Accumulator {
    stats: AuthStats,
    bytype: bool,
}

impl Accumulator {
    fn append(&mut self, fname: &str, auths: &[String], loc: u64, tstamp: i64) {
        let loc = if auths.len() > 1 { Num::Float(loc as f64 / auths.len() as f64) } else { Num::Int(loc as i64) };
        for auth in auths {
            let stats = match self.stats.get_mut(auth) {
                Some(s) => s,
                None => self.stats.entry(auth.clone()).or_default(),
            };
            stats.add(LOC, loc);
            if !stats.files.contains(fname) {
                stats.files.insert(fname.to_owned());
            }
            stats.atimes.push(tstamp);
            if self.bytype {
                let ext = fext(fname);
                stats.add(&format!(".{}", if ext.is_empty() { "_None_ext" } else { ext }), loc);
            }
        }
    }
}

fn author_key(name: &str, email: &str) -> String {
    format!("{name} <{email}>")
}

/// Per-author stats of one repository (port of the tail of `_get_auth_stats`)
fn repo_stats(cfg: &Config, repo: &Repo, blames: Vec<Result<FileBlame, String>>, prefix: bool) -> AuthStats {
    let mut acc = Accumulator { stats: AuthStats::new(), bytype: cfg.bytype };
    let credited = |sha: &str, name: &str, email: &str| -> Vec<String> {
        match repo.sha2auths.get(sha) {
            Some((_, auths)) => auths.clone(),
            None => vec![author_key(name, email)],
        }
    };

    if let Some(log) = &repo.log {
        let files: HashSet<&str> = repo.files.iter().map(String::as_str).collect();
        for commit in &log.commits {
            let auths = credited(&commit.sha, &commit.name, &commit.email);
            for (ins, del, fname) in &commit.files {
                if files.contains(fname.as_str()) {
                    let loc = if cfg.churn.ins { *ins } else { 0 } + if cfg.churn.del { *del } else { 0 };
                    acc.append(fname, &auths, loc, commit.time);
                }
            }
        }
    } else {
        let bounded = !cfg.range.is_empty();
        for (fname, blame) in repo.files.iter().zip(blames) {
            // `fname` is relative to `gitdir`, so only prefix the reported name
            let display = if prefix { path_join(&repo.gitdir, fname) } else { fname.clone() };
            let blame = match blame {
                Ok(b) => b,
                Err(err) => {
                    cfg.log_binary(&format!("{display}:{err}"));
                    continue;
                }
            };
            let credits: Vec<Vec<String>> = blame.commits.iter().map(|c| credited(&c.sha, &c.name, &c.email)).collect();
            for &(idx, loc) in &blame.chunks {
                let commit = &blame.commits[idx];
                // strip boundary commits, preventing the user with the nearest commit to the
                // boundary owning the LOC
                if bounded && commit.boundary {
                    continue;
                }
                acc.append(&display, &credits[idx], loc, commit.time);
            }
        }
    }
    let mut auth_stats = acc.stats;

    // count commits (even if no surviving loc)
    log::trace!("authors:{:?}", auth_stats.keys().collect::<Vec<_>>());
    let mut auth2new: HashMap<String, String> = HashMap::new();
    for (ncom, name, email) in &repo.shortlog {
        let auth = author_key(name, email);
        auth2new.insert(auth.clone(), if cfg.show.email { email.clone() } else { name.clone() });
        auth_stats.entry(auth).or_default().add(COMMITS, Num::Int(*ncom));
    }
    // transform shortlog according to --auth
    for (auth, auths) in repo.sha2auths.values() {
        auth_stats.entry(auth.clone()).or_default().add(COMMITS, Num::Int(-1));
        for who in auths {
            auth_stats.entry(who.clone()).or_default().add(COMMITS, Num::Float(1.0 / auths.len() as f64));
        }
    }

    if cfg.show.name && cfg.show.email {
        return auth_stats;
    }
    // replace author with either email or name
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^(.*) <(.*)>$").expect("valid regex"));
    let mut res = AuthStats::new();
    for (auth, stats) in auth_stats {
        let new = auth2new.get(&auth).cloned().unwrap_or_else(|| {
            // --since/--until (#122)
            re.captures(&auth)
                .map(|c| c[if cfg.show.email { 2 } else { 1 }].to_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| auth.clone())
        });
        res.entry(new).or_default().merge(stats);
    }
    res
}

fn progress_bar(cfg: &Config, len: usize) -> ProgressBar {
    if cfg.silent {
        return ProgressBar::hidden();
    }
    let msg =
        if cfg.gitdirs.len() > 1 { format!("Processing {} repos", cfg.gitdirs.len()) } else { "Processing".into() };
    let bar = ProgressBar::new(len as u64).with_message(msg);
    bar.set_style(
        ProgressStyle::with_template("{msg}: {percent:>3}%|{wide_bar}| {pos}/{len} [{elapsed}<{eta}, {per_sec}]")
            .expect("valid template")
            .progress_chars("█▉▊▋▌▍▎▏ "),
    );
    bar
}

/// Collect per-author stats over every repository
pub fn auth_stats(cfg: &Config) -> Result<AuthStats> {
    let repos: Vec<Repo> = thread::scope(|s| {
        let handles: Vec<_> = cfg.gitdirs.iter().map(|d| s.spawn(move || prepare(cfg, d))).collect();
        handles.into_iter().map(|h| h.join().expect("repo thread panicked")).collect::<Result<_>>()
    })?;
    for fname in repos.iter().flat_map(|r| &r.binary) {
        cfg.log_binary(&format!("binary:{fname}"));
    }

    // one global queue of (repo, file, revision) blames, biggest files first
    let jobs: Vec<(usize, usize, &str)> = if cfg.churn.surviving {
        repos
            .iter()
            .enumerate()
            .flat_map(|(r, repo)| {
                repo.sources.iter().enumerate().filter_map(move |(f, src)| match src {
                    Source::Blame(rev) => Some((r, f, rev.as_str())),
                    Source::Known(_) => None,
                })
            })
            .collect()
    } else {
        Vec::new()
    };
    let size = |&(r, f, _): &(usize, usize, &str)| repos[r].sizes.get(&repos[r].files[f]).copied().unwrap_or(0);
    let mut order: Vec<usize> = (0..jobs.len()).collect();
    order.sort_by_key(|&j| std::cmp::Reverse(size(&jobs[j])));

    let bar = progress_bar(cfg, jobs.len());
    logger::set_progress(Some(bar.clone()));
    let mut blames = pool::map_jobs(&order, cfg.jobs, |j| {
        let (r, f, rev) = jobs[j];
        let repo = &repos[r];
        let res = repo.blame.blame(&repo.git, rev, &repo.files[f]);
        bar.inc(1);
        res
    })
    .into_iter();
    bar.finish_and_clear();
    logger::set_progress(None);

    let prefix = repos.len() > 1;
    let mut res = AuthStats::new();
    for repo in &repos {
        let file_blames = if repo.log.is_some() {
            Vec::new()
        } else {
            repo.sources
                .iter()
                .map(|src| match src {
                    Source::Blame(_) => blames.next().expect("one blame per job"),
                    Source::Known(blame) => Ok(blame.clone()),
                })
                .collect()
        };
        let stats = repo_stats(cfg, repo, file_blames, prefix);
        for (auth, s) in stats {
            match res.get_mut(&auth) {
                Some(existing) => existing.merge(s),
                None => {
                    res.insert(auth, s);
                }
            }
        }
    }
    Ok(res)
}
