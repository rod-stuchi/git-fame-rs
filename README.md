# git-fame (Rust)

Pretty-print `git` repository collaborators sorted by contributions.

A fast, drop-in Rust rewrite of [git-fame](https://github.com/casperdcl/git-fame):
same flags, same numbers, byte-identical `json`/`yaml`/`csv`/table output — in a single
static binary, and typically **2–5× faster**.

```
$ git fame --cost hour,month
Total atimes: 448
Total commits: 391
Total files: 48
Total hours: 98.7
Total loc: 8418
Total months: 29.4
| Author                   |   hrs |   mths |   loc |   coms |   fils |  distribution   |
|:-------------------------|------:|-------:|------:|-------:|-------:|:----------------|
| Casper da Costa-Luis     |    60 |     28 |  7783 |    365 |     22 | 92.5/93.4/45.8  |
| Nitjsefnie               |     2 |      1 |   237 |      1 |      5 | 2.8/ 0.3/10.4   |
| Thomas Waldmann          |     2 |      0 |   134 |      3 |      2 | 1.6/ 0.8/ 4.2   |
...
```

## Install

Download a binary for Linux (static musl, x86_64/aarch64; or x86_64 glibc ≥ 2.17) or macOS
(x86_64/arm64) from the releases page and put `git-fame` on your `PATH`, or build from source:

```sh
just deploy               # build & copy to ~/.local/bin
just deploy /usr/local/bin  # ...or any other directory
just install              # or: cargo install --locked --path . (~/.cargo/bin)
```

Being named `git-fame`, it is also available as `git fame`. Requires `git` at runtime.

## Usage

```
git-fame [OPTIONS] [GITDIR]...
```

All options of the Python version are supported (`git-fame --help`), e.g.:

| Option | Meaning |
|---|---|
| `--branch=<b>` | branch or tag up to which to check (default `HEAD`) |
| `--sort=<key>` | `loc` (default), `commits`, `files`, `hours`, `months` |
| `--loc=<type>` | `surv`(iving, default), `ins`(ertions), `del`(etions), or `ins,del` |
| `--cost=<method>` | `month(s)`/`cocomo` and/or `hour(s)` |
| `--incl`/`--excl=<regex>` | file filters (`-n` for comma-separated exact names) |
| `--since`/`--until=<date>` | date range |
| `--auth=git\|first\|share` | credit `Co-authored-by`/`Assisted-by`/`Generated-by` trailers |
| `-e`, `--show=name,email` | what identifies an author |
| `-w`, `-M`, `-C` | `git blame` whitespace / move / copy detection |
| `--ignore-rev`, `--ignore-revs-file`, `--ignore-author` | skip revisions when blaming |
| `-R` | recurse into nested repositories & submodules |
| `-j N` | concurrent `git blame` processes (default: number of cores) |
| `--format=<fmt>` | `md` (default), `fame`, `json`, `yaml`, `csv`, `tsv`, `svg`, or a table style |
| `--print-completion <shell>` | shell completion (bash, zsh, fish, elvish, powershell) |

Table styles: `pipe`/`md`, `github`, `simple`, `plain`, `grid`, `outline`, `orgtbl`, `presto`,
`psql`, `rst`, `fame` and the unicode `{simple,rounded,heavy,mixed,double,fancy}_{grid,outline}`.
Each may be prefixed with `svg-` to render an SVG image (`svg` alone is `svg-fame`).

## Why it's faster

Nearly all of git-fame's time is spent inside `git blame`, so the speedup comes from making
git do less work, and from never letting a core go idle:

- **Fewer, shorter blames.** One pass over the history (`git log --raw`) finds the last
  commit to change each file. Blaming from there gives the same result as from the branch
  tip, without walking every commit in between; and a file created by that commit (which
  deleted nothing, so can't have renamed it) is credited to it whole, with no `git blame`
  at all. The pass stops after 64 commits per file, so it never costs more than it saves.
  Not used with `--since`/`--until`; files are blamed in full with `-C`, `--ignore-*`, or
  when `diff.*.textconv` or `blame.ignoreRevsFile` is configured.
- **Temporary commit-graph.** Before blaming, a commit-graph with *changed-path Bloom filters*
  is built for the branch (a fraction of a second for most repositories), which lets
  `git blame` skip every commit that doesn't touch the file it is blaming. It lives in a
  temporary object directory which git uses as its primary object store, linking to the
  repository's objects, so **the repository is never written to**. Skipped when the
  repository already has Bloom filters, is shallow, or there are fewer than 32 files to
  blame; disable with `--no-commit-graph`.
- **Lean worker pool.** One plain thread per core (256 KiB stacks, no async runtime), each
  claiming the next file through an atomic counter and driving one `git blame` child.
  Files are scheduled biggest-first so a large file doesn't start last. Multiple
  repositories share one global queue.
- **Allocator tuning.** git children run with glibc's `MALLOC_TOP_PAD_` &
  `MALLOC_TRIM_THRESHOLD_` raised (unless already set), so that they don't map & unmap
  memory for every large object: a third less time spent in the kernel.
- **Parallel churn.** `--loc=ins/del` (and `--cost`) splits the history into one chunk of
  commits per core, each diffed by its own `git log --numstat`.
- **Streaming parsing.** `git blame --porcelain` (commit details once per commit, rather
  than once per line as `--line-porcelain`) is parsed line-by-line as it arrives, without
  regexes or buffering whole outputs.
- **Concurrent setup.** The per-repository queries (`ls-files`, `grep -I`, `shortlog`,
  trailers, ...) and repositories themselves run in parallel.

Results are merged in file order, so the output is identical for any `-j`.

| repository | files | commits | Python git-fame | this | this, `--no-commit-graph` |
|---|---:|---:|---:|---:|---:|
| [niri](https://github.com/YaLTeR/niri) | 5.6k | 2.7k | 28.3 s | **5.0 s** | 8.6 s |
| [neovim](https://github.com/neovim/neovim) | 3.8k | 36k | 139.1 s | **17.5 s** | 77.9 s |

(12-thread Linux machine, warm cache, default `--loc=surviving`.)

## Differences from the Python version

Output is byte-identical except where the Python version has bugs:

- **Non-ASCII / special file names** are blamed correctly (Python passes git's quoted
  `"caf\303\251.txt"` names to `git blame`, which fails, silently dropping such files).
- **Renames in `--loc=ins/del`** are credited to the new path (Python's rename handling
  drops renamed entries).
- **Tables stay aligned with any author name**: columns are padded by terminal display
  width (wide CJK characters, decomposed accents), as `tabulate` does with `wcwidth`
  installed, and control characters (e.g. from mis-encoded names like `â\x80\x9cname`) are
  stripped from tables & SVGs. `json`/`yaml`/`csv` keep names byte-exact.
- `-n --incl/--excl` honour `\,` escapes, as documented.
- Malformed `Co-authored-by` values (without `<email>`) don't break `.mailmap` lookups.
- Only the table styles listed above are available (not `html`, `latex`, `mediawiki`, ...).
- Floats in `json`/`yaml` may differ in the last digit on musl builds (`pow()` rounding).

## Development

Everything goes through [`just`](https://github.com/casey/just):

```sh
just check            # fmt --check, clippy -D warnings, all tests (what CI runs)
just test             # unit + golden + integration tests
just run -- -s .      # run the optimised binary
just parity <repo>    # diff against Python git-fame over a matrix of flags (needs uv)
just bench <repo>     # hyperfine: Python vs this (needs hyperfine & uv)
just bench-jobs <repo>
just golden           # regenerate tests/golden/tabulate.json from Python git-fame
```

`parity`, `bench` and `golden` run the Python implementation through `uvx`; set
`GIT_FAME_PY_SRC` (e.g. in `.env`) to a local checkout to compare against unreleased code.

The golden tests (`tests/tabulate.rs`) check every output format against expectations
generated by the Python implementation; `tests/cli.rs` ports git-fame's end-to-end tests.

### Layout

```
src/main.rs     CLI entry point
src/cli.rs      flags (clap)
src/fame.rs     orchestration: options, per-repo setup, job queue, stats aggregation
src/pool.rs     lock-free worker pool
src/git.rs      git subprocess helpers (ls-files, grep, shortlog, trailers, mailmap)
src/graph.rs    temporary commit-graph with Bloom filters
src/blame.rs    BlameBackend trait + streaming `git blame --porcelain` parser
src/churn.rs    `git log --numstat` parser (--loc=ins/del)
src/stats.rs    per-author stats & totals
src/output/     report: tables, svg, json/yaml/csv (Python-compatible formatting)
src/num.rs      Python int/float semantics & repr()/'%g' formatting
```

### Releases

```sh
just setup-cross                 # rustup targets + cargo-zigbuild (+ install zig)
just dist-all                    # all 5 targets locally via cargo-zigbuild -> dist/
just dist x86_64-unknown-linux-musl   # one target with plain cargo
just release-notes               # preview the notes of the next release
just release 0.2.0               # stamp CHANGELOG, bump, check, commit & tag; then: git push --follow-tags
```

Changes are written under `## Unreleased` in [CHANGELOG.md](CHANGELOG.md) as they land;
`just release` refuses to run while that section is empty, and renames it to
`## v0.2.0 (<date>)`.

Pushing a `v*` tag runs `.github/workflows/release.yml`: first `just check` on Linux & macOS
(the CI workflow, reused), and only if it passes, Linux targets are built with
`just dist-zig` on Ubuntu, macOS targets natively with `just dist` on macOS, and the
tarballs (+ `.sha256`) are attached to a GitHub release. Its notes
(`scripts/release-notes.sh`) are the version's CHANGELOG section, the commits since the
previous tag, and install instructions. Running the workflow by hand (Actions → Release →
Run workflow) is a dry run: everything is built and the notes are shown in the run's
summary, but nothing is published.

## Licence

[MPL-2.0](https://mozilla.org/MPL/2.0/), like the original. git-fame is
© Casper da Costa-Luis; this Rust port © Rodrigo Stuchi.
