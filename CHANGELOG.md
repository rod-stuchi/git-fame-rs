# Changelog

Write changes under `## Unreleased`; `just release X.Y.Z` stamps them with the version and
date, and they become the notes of the GitHub release (followed by the list of commits).

## Unreleased

## v0.0.3 (2026-11-26)

Faster, with identical output: niri 12.3 s → 5.0 s, neovim 26.0 s → 17.5 s, neovim
`--loc=ins,del` 30.6 s → 7.9 s (see `PERF_ASSESSMENT.md`).

- Files are blamed from the last commit to change them, found by one pass over the history,
  rather than from the branch tip; files created whole by that commit aren't blamed at all.
- `--loc=ins/del` and `--cost` diff the history in parallel, one chunk of commits per core.
- `git` children run with glibc malloc tuned to not map & unmap memory for every large
  object (a third less time in the kernel).
- The temporary commit-graph directory links to the repository's objects instead of
  attaching them as an alternate.
- New release binary: `x86_64-unknown-linux-gnu`, built against glibc 2.17.

## v0.0.2 (2026-11-17)

First release: a drop-in Rust rewrite of [git-fame](https://github.com/casperdcl/git-fame),
with the same flags and byte-identical `json`/`yaml`/`csv`/table output, typically 2–5×
faster.

- Tables & SVGs are aligned by terminal display width (wide CJK characters, decomposed
  accents), and control characters (e.g. from mis-encoded names) are stripped from them.
- Static Linux (musl, x86_64/aarch64) and macOS (x86_64/arm64) binaries.
