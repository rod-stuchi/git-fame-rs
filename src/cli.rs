//! Command-line interface (flag-compatible with Python `git-fame`).

use clap::{ArgAction, Parser, ValueEnum};
use clap_complete::Shell;

pub const COST_MONTHS: &[&str] = &["cocomo", "month", "months"];
pub const COST_HOURS: &[&str] = &["author", "authors", "commit", "commits", "hour", "hours"];
pub const CHURN_SLOC: &[&str] = &["surv", "survive", "surviving"];
pub const CHURN_INS: &[&str] = &["ins", "insert", "insertion", "insertions", "add", "addition", "additions", "+"];
pub const CHURN_DEL: &[&str] = &["del", "deletion", "deletions", "delete", "-"];
pub const SHOW_NAME: &[&str] = &["name", "n"];
pub const SHOW_EMAIL: &[&str] = &["email", "e"];

const COPYRIGHT: &str = "Rust rewrite of git-fame (https://github.com/casperdcl/git-fame), \
                         Copyright (c) 2016-2026 Casper da Costa-Luis. Licence: MPL-2.0";

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Auth {
    Git,
    First,
    Share,
}

#[derive(Parser, Debug)]
#[allow(clippy::manual_non_exhaustive)] // `version` is clap's `-v` flag, not a marker field
#[command(
    name = "git-fame",
    version,
    about = "Pretty-print `git` repository collaborators sorted by contributions.",
    after_help = COPYRIGHT,
    disable_version_flag = true,
    max_term_width = 100
)]
pub struct Args {
    /// Git directory. May be specified multiple times to aggregate across multiple repositories.
    #[arg(default_value = "./")]
    pub gitdir: Vec<String>,

    /// Print version and exit.
    #[arg(short = 'v', long, action = ArgAction::Version)]
    version: (),

    /// Branch or tag up to which to check.
    #[arg(long, default_value = "HEAD")]
    pub branch: String,

    /// Sort key.
    #[arg(long, default_value = "loc", value_parser = ["loc", "commits", "files", "hours", "months"])]
    pub sort: String,

    /// Minimum value (of `--sort` key) to show.
    #[arg(long, default_value_t = 0.0, value_name = "VAL")]
    pub min: f64,

    /// surv(iving)|ins(ertions)|del(etions). What `loc` represents. Use 'ins,del' to count both.
    /// Defaults to 'surviving' unless `--cost` is specified.
    #[arg(long, value_name = "TYPE", value_parser = csv_of(&[CHURN_SLOC, CHURN_INS, CHURN_DEL]))]
    pub loc: Option<String>,

    /// Excluded files. In no-regex mode, may be a comma-separated list.
    /// Escape (\,) for a literal comma (may require \\, in shell).
    #[arg(long, value_name = "F")]
    pub excl: Option<String>,

    /// Included files. See `--excl` for format.
    #[arg(long, value_name = "F", default_value = ".*")]
    pub incl: String,

    /// Date from which to check. Can be absolute (eg: 1970-01-31) or relative to now (eg: 3.weeks).
    #[arg(long, value_name = "DATE")]
    pub since: Option<String>,

    /// Date to which to check. See `--since` for format.
    #[arg(long, value_name = "DATE")]
    pub until: Option<String>,

    /// Include time cost in person-months (COCOMO) or person-hours (based on author times).
    /// Methods: month(s)|cocomo|hour(s). May be multiple comma-separated values.
    /// Alters `--loc` default to imply 'ins' (COCOMO) or 'ins,del' (hours).
    #[arg(long, value_name = "METHOD", value_parser = csv_of(&[COST_MONTHS, COST_HOURS]))]
    pub cost: Option<String>,

    /// Recursively find repositories & submodules within <GITDIR>.
    #[arg(short = 'R', long)]
    pub recurse: bool,

    /// Treat `--incl`, `--excl` & `--ignore-author` as comma-separated exact matches
    /// rather than regular expressions. NB: if regex is enabled ',' is equivalent to '|'.
    #[arg(short = 'n', long)]
    pub no_regex: bool,

    /// Suppress the progress bar.
    #[arg(short = 's', long)]
    pub silent_progress: bool,

    /// Number of concurrent `git blame` processes [0: automatic].
    #[arg(short = 'j', long, default_value_t = 0, value_name = "N")]
    pub jobs: usize,

    /// Don't silently skip files which appear to be binary data.
    #[arg(long)]
    pub warn_binary: bool,

    /// Credit commit trailers (`Co-authored-by`, `Assisted-by`): only use 'git' author,
    /// only use 'first' trailer, or 'share' equally with git & all trailers.
    #[arg(long, value_enum, default_value = "git", value_name = "STRAT")]
    pub auth: Auth,

    /// Author information to show: name|email. Use 'name,email' to show both.
    #[arg(long, default_value = "name", value_name = "INFO", value_parser = csv_of(&[SHOW_NAME, SHOW_EMAIL]))]
    pub show: String,

    /// Shortcut for `--show=email`.
    #[arg(short = 'e', long)]
    pub show_email: bool,

    /// Show row numbers.
    #[arg(long = "enum")]
    pub enumerate: bool,

    /// Show stats per file extension.
    #[arg(short = 't', long)]
    pub bytype: bool,

    /// Ignore whitespace when comparing the parent's version and the child's
    /// to find where the lines came from.
    #[arg(short = 'w', long)]
    pub ignore_whitespace: bool,

    /// Detect intra-file line moves and copies.
    #[arg(short = 'M')]
    pub moves: bool,

    /// Detect inter-file line moves and copies.
    #[arg(short = 'C')]
    pub copies: bool,

    /// Ignore changes made by the given revision (requires `--loc=surviving`).
    /// May be a comma-separated list.
    #[arg(long, value_name = "REV")]
    pub ignore_rev: Option<String>,

    /// Ignore revisions listed in the given file (requires `--loc=surviving`).
    #[arg(long, value_name = "F")]
    pub ignore_revs_file: Option<String>,

    /// Ignore revisions from this author regex (requires `--loc=surviving`).
    /// In no-regex mode, may be a comma-separated list.
    /// Escape (\,) for a literal comma (may require \\, in shell).
    #[arg(long, value_name = "AUTH")]
    pub ignore_author: Option<String>,

    /// Table format: fame|svg|md|yaml|json|csv|tsv, or a `tabulate` style
    /// (e.g. simple, grid, rounded_outline). Table styles may be prefixed by `svg-`.
    #[arg(long, default_value = "md", value_parser = format_parser)]
    pub format: String,

    /// FATAL|CRITICAL|ERROR|WARN(ING)|INFO|DEBUG|NOTSET.
    #[arg(long, default_value = "INFO", value_name = "LVL", ignore_case = true,
          value_parser = ["FATAL", "CRITICAL", "ERROR", "WARN", "WARNING", "INFO", "DEBUG", "NOTSET"])]
    pub log: String,

    /// Don't build a temporary commit-graph (with changed-path Bloom filters) to speed up
    /// `git blame`. It is never written into the repository, and skipped if one exists.
    #[arg(long)]
    pub no_commit_graph: bool,

    /// Print shell completion script.
    #[arg(long, value_name = "SHELL")]
    pub print_completion: Option<Shell>,

    /// Print every supported `--format` and exit.
    #[arg(long, hide = true)]
    pub list_formats: bool,
}

/// Validate a comma-separated list whose items each belong to one (distinct) choice group
fn csv_of(groups: &'static [&'static [&'static str]]) -> impl Fn(&str) -> Result<String, String> + Clone {
    move |s: &str| {
        let mut seen = vec![false; groups.len()];
        for item in s.to_lowercase().split(',') {
            let Some(g) = groups.iter().position(|g| g.contains(&item)) else {
                let all: Vec<&str> = groups.iter().flat_map(|g| g.iter().copied()).collect();
                return Err(format!("invalid choice '{item}' (choose from {})", all.join(", ")));
            };
            if std::mem::replace(&mut seen[g], true) {
                return Err(format!("'{item}' duplicates an earlier choice"));
            }
        }
        Ok(s.to_owned())
    }
}

fn format_parser(s: &str) -> Result<String, String> {
    let formats = crate::output::formats();
    if formats.iter().any(|f| f.eq_ignore_ascii_case(s)) {
        Ok(s.to_owned())
    } else {
        Err(format!("invalid choice (choose from {})", formats.join(", ")))
    }
}

/// Split on commas not preceded by a backslash (`(?<!\\),`)
pub fn split_unescaped_commas(s: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut prev = None;
    for c in s.chars() {
        if c == ',' && prev != Some('\\') {
            parts.push(String::new());
        } else {
            parts.last_mut().expect("non-empty").push(c);
        }
        prev = Some(c);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_python_style_flags() {
        let a =
            Args::try_parse_from(["git-fame", "-snMCwte", "-j", "4", "--enum", "--cost=hour,month", "a", "b"]).unwrap();
        assert!(a.silent_progress && a.no_regex && a.moves && a.copies && a.ignore_whitespace);
        assert!(a.bytype && a.show_email && a.enumerate);
        assert_eq!((a.jobs, a.cost.as_deref()), (4, Some("hour,month")));
        assert_eq!(a.gitdir, ["a", "b"]);
        assert!(Args::try_parse_from(["git-fame", "--sort", "badSortArg"]).is_err());
        assert!(Args::try_parse_from(["git-fame", "--loc", "ins,del"]).is_ok());
        assert!(Args::try_parse_from(["git-fame", "--loc", "ins,add"]).is_err());
        assert!(Args::try_parse_from(["git-fame", "--format", "svg-rounded_outline"]).is_ok());
        assert!(Args::try_parse_from(["git-fame", "--format", "1337"]).is_err());
    }

    #[test]
    fn comma_split() {
        assert_eq!(split_unescaped_commas(r"a,b\,c,"), ["a", r"b\,c", ""]);
    }
}
