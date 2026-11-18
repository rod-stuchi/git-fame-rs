//! End-to-end tests on throwaway repositories (ported from git-fame's `tests/test_gitfame.py`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::TempDir;

/// `git` isolated from the user's & system config
fn git(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1");
    cmd
}

fn check(cmd: &mut Command) -> String {
    let out = cmd.output().expect("run");
    assert!(out.status.success(), "{cmd:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

/// Write `files` into `path` (initialising a repo if needed) and commit them
fn commit(path: &Path, files: &[(&str, &[u8])], message: &str, author: &str) {
    if !path.join(".git").exists() {
        std::fs::create_dir_all(path).unwrap();
        check(git(path).args(["init", "-q", "-b", "main"]));
    }
    for (name, content) in files {
        let dest = path.join(name);
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(dest, content).unwrap();
    }
    check(git(path).args(["add", "-A"]));
    check(git(path).args(["-c", "user.name=pytest", "-c", "user.email=pytest@local.host"]).args([
        "commit",
        "--no-gpg-sign",
        "--allow-empty",
        "--author",
        author,
        "-qm",
        message,
    ]));
}

const PYTEST: &str = "pytest <pytest@local.host>";

fn repo(files: &[(&str, &[u8])]) -> (TempDir, PathBuf) {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("repo");
    commit(&path, files, "initial", PYTEST);
    (tmp, path)
}

fn fame(args: &[&str], cwd: Option<&Path>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_git-fame"));
    cmd.args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1");
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    let out = cmd.output().expect("run git-fame");
    assert!(out.status.success(), "git-fame {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    out
}

fn stdout(args: &[&str]) -> String {
    String::from_utf8(fame(args, None).stdout).unwrap()
}

/// `{author: [columns 1..=n]}` from `--format=json` (numbers as f64)
fn credit(args: &[&str], ncols: usize) -> BTreeMap<String, Vec<f64>> {
    let out: Value = serde_json::from_str(&stdout(&[&["-s", "--format=json"], args].concat())).unwrap();
    out["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let row = row.as_array().unwrap();
            (row[0].as_str().unwrap().to_owned(), row[1..=ncols].iter().map(|v| v.as_f64().unwrap()).collect())
        })
        .collect()
}

fn map(entries: &[(&str, &[f64])]) -> BTreeMap<String, Vec<f64>> {
    entries.iter().map(|(k, v)| (k.to_string(), v.to_vec())).collect()
}

/// A repo with a few authors & files, for option smoke tests
fn sample_repo() -> (TempDir, PathBuf) {
    let (tmp, path) = repo(&[("a.py", b"one\ntwo\nthree\n"), ("README", b"hello\n"), ("bin.dat", b"\x00\x01")]);
    commit(&path, &[("a.py", b"one\nTWO\nthree\nfour\n"), ("b.rs", b"fn main() {}\n")], "edit", "bob <bob@x>");
    commit(&path, &[("c/d.txt", b"x\ny\n")], "more\n\nCo-authored-by: carol <carol@x>", "ann <ann@x>");
    (tmp, path)
}

#[test]
fn options() {
    let (_tmp, path) = sample_repo();
    let p = path.to_str().unwrap();
    #[rustfmt::skip]
    let params: &[&[&str]] = &[
        &["--sort", "commits"], &["--no-regex"], &["--no-regex", "--incl", "a.py,README"], &["--excl", r".*\.py"],
        &["--loc", "ins,del"], &["--cost", "hour"], &["--cost", "month"], &["--cost", "month", "--excl", r".*\.py"],
        &["-e"], &["-w"], &["-M"], &["-C"], &["-t"], &["--show=name,email"], &["--format=csv"], &["--format=svg"],
        &["-j", "1"], &["-j", "4"], &["--auth=first"], &["--auth=share", "--loc", "ins,del"], &["--since", "1.year"],
        &["--format=yaml", "--enum"], &["-R"],
    ];
    for args in params {
        let out = stdout(&[&["-s"], *args, &[p]].concat());
        assert!(!out.is_empty(), "{args:?}");
    }
}

#[test]
fn table_totals() {
    let (_tmp, path) = sample_repo();
    let out = stdout(&["-s", path.to_str().unwrap()]);
    assert!(out.starts_with("Total atimes: "), "{out}");
    assert!(out.contains("Total commits: 3\nTotal files: "), "{out}");
    assert!(out.contains("| Author "), "{out}");
}

#[test]
fn multiple_gitdirs_loc() {
    let tmp = TempDir::new().unwrap();
    for name in ["repo_a", "repo_b"] {
        commit(&tmp.path().join(name), &[(&format!("{name}.txt"), b"one\ntwo\nthree\n")], "initial", PYTEST);
    }
    // relative gitdirs, as reported
    let out = String::from_utf8(fame(&["-s", "repo_a", "repo_b"], Some(tmp.path())).stdout).unwrap();
    assert!(out.contains("Total loc: 6"), "{out}");
    assert!(out.contains("Total files: 2"), "{out}");
}

#[test]
fn jobs_determinism() {
    let (_tmp, path) = sample_repo();
    let p = path.to_str().unwrap();
    let serial = stdout(&["-s", "--format=json", "-j", "1", p]);
    for jobs in ["2", "16"] {
        assert_eq!(serial, stdout(&["-s", "--format=json", "-j", jobs, p]));
    }
    let out: Value = serde_json::from_str(&serial).unwrap();
    assert!(out["total"]["loc"].as_i64().unwrap() > 0);
}

#[test]
fn blame_failure_determinism() {
    let (_tmp, path) = sample_repo();
    let p = path.to_str().unwrap();
    let mut runs = Vec::new();
    for jobs in ["1", "4"] {
        // a missing `--ignore-revs-file` makes every blame fail
        let out = fame(&["-s", "--format=json", "--log=DEBUG", "--ignore-revs-file=missing", "-j", jobs, p], None);
        let failures: Vec<String> = String::from_utf8(out.stderr)
            .unwrap()
            .lines()
            .filter(|l| l.starts_with("DEBUG:gitfame:") && l.contains(":fatal:"))
            .map(|l| l.split(':').nth(2).unwrap().to_owned())
            .collect();
        runs.push((String::from_utf8(out.stdout).unwrap(), failures));
    }
    assert_eq!(runs[0], runs[1]);
    // in `ls-files` order
    assert_eq!(runs[0].1, ["README", "a.py", "b.rs", "c/d.txt"]);
}

#[test]
fn coauthors() {
    for loc in ["surviving", "ins"] {
        for trailer in ["Co-authored-by", "Assisted-by", "Generated-by"] {
            let (_tmp, path) = repo(&[("solo.txt", b"one\ntwo\n")]);
            let msg = format!("shared\n\n{trailer}: assist <assist@local.host>");
            commit(&path, &[("shared.txt", b"one\ntwo\nthree\nfour\n")], &msg, PYTEST);
            let p = path.to_str().unwrap();
            let check = |strat: &str, want: BTreeMap<String, Vec<f64>>| {
                assert_eq!(credit(&["--loc", loc, "--auth", strat, p], 3), want, "{loc} {trailer} {strat}");
            };
            check("git", map(&[("pytest", &[6.0, 2.0, 2.0])]));
            check("first", map(&[("pytest", &[2.0, 1.0, 1.0]), ("assist", &[4.0, 1.0, 1.0])]));
            check("share", map(&[("pytest", &[4.0, 1.5, 2.0]), ("assist", &[2.0, 0.5, 1.0])]));
        }
    }
}

#[test]
fn coauthors_mailmap() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("repo");
    commit(
        &path,
        &[("shared.txt", b"one\ntwo\n"), (".mailmap", b"pytest <pytest@local.host> <assist@local.host>\n")],
        "shared\n\nCo-authored-by: assist <assist@local.host>",
        PYTEST,
    );
    let res = credit(&["--auth=share", path.to_str().unwrap()], 1);
    assert_eq!(res.keys().collect::<Vec<_>>(), ["pytest"]);
}

#[test]
fn ignore_revs() {
    let (_tmp, path) = repo(&[("f.txt", b"one\ntwo\nthree\n")]);
    for content in [&b"ONE\ntwo\nthree\n"[..], b"ONE\ntwo\nTHREE\n"] {
        commit(&path, &[("f.txt", content)], "format", "bot <bot@local.host>");
    }
    let revs = check(git(&path).args(["log", "--format=%H"]));
    let revs: Vec<&str> = revs.split_whitespace().take(2).collect();
    let p = path.to_str().unwrap();
    let loc = |args: &[&str]| credit(&[args, &[p]].concat(), 1);
    assert_eq!(loc(&[]), map(&[("bot", &[2.0]), ("pytest", &[1.0])]));
    assert_eq!(loc(&[&format!("--ignore-rev={}", revs[0])]), map(&[("bot", &[1.0]), ("pytest", &[2.0])]));
    assert_eq!(loc(&[&format!("--ignore-rev={},", revs.join(","))]), map(&[("bot", &[0.0]), ("pytest", &[3.0])]));
}

/// repo where `bot[x]` reformatted both of `pytest`'s lines
fn bot_repo() -> (TempDir, PathBuf) {
    let (tmp, path) = repo(&[("f.txt", b"one\ntwo\n")]);
    commit(&path, &[("f.txt", b"ONE\nTWO\n")], "format", "bot[x] <bot@local.host>");
    (tmp, path)
}

#[test]
fn ignore_author() {
    let (_tmp, path) = bot_repo();
    let p = path.to_str().unwrap();
    let ignored = map(&[("pytest", &[2.0, 1.0]), ("bot[x]", &[0.0, 1.0])]);
    let not_ignored = map(&[("bot[x]", &[2.0, 1.0]), ("pytest", &[0.0, 1.0])]);
    for (args, want) in [
        (&[][..], &not_ignored),
        (&["-n", "--ignore-author=bot[x]"], &ignored),
        (&[r"--ignore-author=bot\[x\]"], &ignored),
        (&["-n", "--ignore-author=nobody,bot[x]"], &ignored),
        (&["--ignore-author=bot[x]"], &not_ignored),
    ] {
        assert_eq!(&credit(&[args, &[p]].concat(), 2), want, "{args:?}");
    }
}

#[test]
fn ignore_author_churn() {
    let (_tmp, path) = bot_repo();
    let p = path.to_str().unwrap();
    let out = fame(&["-s", "--format=json", "--loc=ins", "-n", "--ignore-author=bot[x]", p], None);
    assert!(String::from_utf8(out.stderr).unwrap().contains("--loc=surviving"));
    assert_eq!(
        credit(&["--loc=ins", "-n", "--ignore-author=bot[x]", p], 1),
        map(&[("bot[x]", &[2.0]), ("pytest", &[2.0])])
    );
}

#[test]
fn warn_binary_order() {
    let names: Vec<String> = "abcdefgh".chars().map(|c| format!("bin_{c}.dat")).collect();
    let contents: Vec<Vec<u8>> = names.iter().map(|n| [b"\x00\x01", n.as_bytes()].concat()).collect();
    let mut files: Vec<(&str, &[u8])> =
        names.iter().map(String::as_str).zip(contents.iter().map(Vec::as_slice)).collect();
    files.push(("text.txt", b"one\n"));
    let (_tmp, path) = repo(&files);
    let out = fame(&["-s", "--warn-binary", path.to_str().unwrap()], None);
    let warned: Vec<String> = String::from_utf8(out.stderr)
        .unwrap()
        .lines()
        .filter_map(|l| l.strip_prefix("WARNING:gitfame:binary:").map(str::to_owned))
        .collect();
    assert_eq!(warned, names);
}

#[test]
fn renames_credit_new_path() {
    let (_tmp, path) = repo(&[("old.txt", b"one\ntwo\n")]);
    check(git(&path).args(["mv", "old.txt", "new.txt"]));
    commit(&path, &[("new.txt", b"one\ntwo\nthree\n")], "rename", "bob <bob@x>");
    // history under the old name isn't followed, but the rename commit itself counts
    // (Python git-fame drops it)
    let res = credit(&["--loc=ins", path.to_str().unwrap()], 1);
    assert_eq!(res, map(&[("bob", &[1.0]), ("pytest", &[0.0])]));
}

#[test]
fn renamed_files_keep_their_history() {
    // `new.txt` is created by a commit deleting `old.txt`: blame follows the rename,
    // while `other.txt`, created by the same commit, is all bob's
    let (_tmp, path) = repo(&[("old.txt", b"one\ntwo\n")]);
    check(git(&path).args(["mv", "old.txt", "new.txt"]));
    commit(&path, &[("other.txt", b"x\n")], "rename", "bob <bob@x>");
    assert_eq!(credit(&[path.to_str().unwrap()], 1), map(&[("pytest", &[2.0]), ("bob", &[1.0])]));
}

#[test]
fn textconv_line_counts() {
    // blame counts the lines of the converted text
    let (_tmp, path) = repo(&[(".gitattributes", b"*.dbl diff=dbl\n"), ("f.dbl", b"x\ny\n")]);
    check(git(&path).args(["config", "diff.dbl.textconv", "sed p"]));
    assert_eq!(credit(&[path.to_str().unwrap()], 1), map(&[("pytest", &[5.0])]));
}

#[test]
fn merged_branches() {
    let (_tmp, path) = repo(&[("a.txt", b"1\n2\n"), ("b.txt", b"1\n")]);
    check(git(&path).args(["checkout", "-qb", "side"]));
    commit(&path, &[("a.txt", b"1\nTWO\n"), ("side.txt", b"s\n")], "side", "bob <bob@x>");
    check(git(&path).args(["checkout", "-q", "main"]));
    commit(&path, &[("b.txt", b"1\n2\n")], "main", "ann <ann@x>");
    check(git(&path).args([
        "-c",
        "user.name=m",
        "-c",
        "user.email=m@x",
        "merge",
        "-q",
        "--no-ff",
        "--no-edit",
        "side",
    ]));
    let res = credit(&[path.to_str().unwrap()], 1);
    assert_eq!(res, map(&[("pytest", &[2.0]), ("bob", &[2.0]), ("ann", &[1.0]), ("m", &[0.0])]));
}

#[test]
fn unicode_paths() {
    let (_tmp, path) = repo(&[("café.txt", b"one\ntwo\n"), ("a b.txt", b"x\n")]);
    assert_eq!(credit(&[path.to_str().unwrap()], 1), map(&[("pytest", &[3.0])]));
}

#[test]
fn bytype_totals() {
    let (_tmp, path) = sample_repo();
    let out = stdout(&["-s", "-t", path.to_str().unwrap()]);
    assert!(out.contains("Total .py: 4\n"), "{out}");
    assert!(out.contains("Total ._None_ext: 1\n"), "{out}");
}

#[test]
fn recurse_finds_nested_repos() {
    let tmp = TempDir::new().unwrap();
    commit(&tmp.path().join("top/a"), &[("a.txt", b"1\n")], "a", PYTEST);
    commit(&tmp.path().join("top/b/c"), &[("c.txt", b"1\n2\n")], "c", PYTEST);
    let out = String::from_utf8(fame(&["-s", "-R", "top"], Some(tmp.path())).stdout).unwrap();
    assert!(out.contains("Total loc: 3"), "{out}");
}

#[test]
fn bad_args() {
    let out = Command::new(env!("CARGO_BIN_EXE_git-fame")).args(["-s", "--sort", "badSortArg"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("badSortArg"));
}

#[test]
fn temporary_commit_graph() {
    // enough files to trigger the temporary commit-graph
    let names: Vec<String> = (0..40).map(|i| format!("f{i:02}.txt")).collect();
    let (_tmp, path) = repo(&names.iter().map(|n| (n.as_str(), &b"one\ntwo\n"[..])).collect::<Vec<_>>());
    let edits: Vec<(&str, &[u8])> = names.iter().step_by(3).map(|n| (n.as_str(), &b"one\nTWO\n"[..])).collect();
    commit(&path, &edits, "edit", "bob <bob@x>");
    let p = path.to_str().unwrap();
    let info = path.join(".git/objects/info");
    let before: Vec<_> = std::fs::read_dir(&info).unwrap().flatten().map(|e| e.file_name()).collect();
    let objects = || check(git(&path).args(["count-objects", "-v"]));
    let objects_before = objects();

    let with_graph = fame(&["-s", "--format=json", "--log=DEBUG", p], None);
    assert!(String::from_utf8_lossy(&with_graph.stderr).contains("commit-graph write"), "graph not built");
    assert_eq!(with_graph.stdout, fame(&["-s", "--format=json", "--no-commit-graph", p], None).stdout);
    assert_eq!(credit(&[p], 2), map(&[("pytest", &[66.0, 1.0]), ("bob", &[14.0, 1.0])]));

    // the repository is left untouched
    let after: Vec<_> = std::fs::read_dir(&info).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(before, after);
    // (including the objects linked into the temporary directory)
    assert_eq!(objects_before, objects());
}

#[test]
fn table_alignment_with_unusual_names() {
    // mis-encoded “jane-doe” (UTF-8 read as Latin-1: C1 control characters),
    // a decomposed accent and wide characters
    let mojibake = "\u{e2}\u{80}\u{9c}jane-doe\u{e2}\u{80}\u{9d}";
    let (_tmp, path) = repo(&[("a.txt", b"1\n")]);
    commit(&path, &[("b.txt", b"1\n2\n")], "b", &format!("{mojibake} <c@x>"));
    commit(&path, &[("c.txt", b"1\n2\n3\n")], "c", "Jose\u{301} <j@x>");
    commit(&path, &[("d.txt", b"1\n2\n3\n4\n")], "d", "李小龙 <l@x>");
    let p = path.to_str().unwrap();

    for format in ["md", "fame", "grid", "simple"] {
        let out = stdout(&["-s", &format!("--format={format}"), p]);
        assert!(!out.chars().any(|c| c.is_control() && c != '\n'), "{format}: control characters in {out:?}");
        assert!(out.contains("jane-doe"), "{out}");
        let widths: Vec<usize> =
            out.lines().filter(|l| !l.starts_with("Total ")).map(unicode_width::UnicodeWidthStr::width).collect();
        // rows of the right-stripped formats may be shorter, never longer
        let max = *widths.iter().max().unwrap();
        if ["md", "grid"].contains(&format) {
            assert!(widths.iter().all(|&w| w == max), "{format}: misaligned\n{out}");
        }
        let cols = |l: &str| -> Vec<usize> {
            let mut w = 0;
            l.chars()
                .filter_map(|c| {
                    w += unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
                    "|│┼┴+".contains(c).then_some(w)
                })
                .collect()
        };
        let seps: Vec<Vec<usize>> = out.lines().filter(|l| !l.starts_with("Total ")).map(cols).collect();
        assert!(seps.windows(2).all(|w| w[0] == w[1]), "{format}: column separators misaligned\n{out}");
    }

    // svg stays well-formed (no control characters)
    let svg = stdout(&["-s", "--format=svg", p]);
    assert!(!svg.trim_end().chars().any(char::is_control), "{svg:?}");

    // data formats keep the exact name
    let json: Value = serde_json::from_str(&stdout(&["-s", "--format=json", p])).unwrap();
    assert!(json["data"].as_array().unwrap().iter().any(|r| r[0] == mojibake));
}
