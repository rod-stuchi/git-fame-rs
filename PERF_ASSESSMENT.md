# Performance assessment

Date: 2026-11-17 · Version assessed: v0.0.2 (`628f76e`) · Focus: wall-clock speed

## Status (branch `perf`)

#1–#5 are implemented; #6 and #7 are not started. Output is byte-identical to v0.0.2 on
niri, neovim, fzf, glow, dunst, entr and this repository across the flag matrix
(including `-w -M`, `-C`, `--ignore-rev`, `--ignore-author`, `--since`, `-R`, and repositories
with absolute and relative alternates).

| | v0.0.2 | `perf` |
|---|---:|---:|
| niri, default | 12.3 s | **5.0 s** |
| neovim, default | 26.0 s | **17.5 s** |
| niri, `--loc=ins,del` | 1.35 s | **0.42 s** |
| neovim, `--loc=ins,del` | 30.6 s | **7.9 s** |
| neovim, `--no-commit-graph` | 129 s | **78 s** |

Differences from the plan below:

- **#4:** only `MALLOC_TOP_PAD_` and `MALLOC_TRIM_THRESHOLD_` are set. glibc caps
  `MALLOC_MMAP_THRESHOLD_` at 32 MiB on 64-bit, and setting it measured no different.
- **#1/#2:** the history pass uses `--pretty=raw --diff-merges=separate`. Custom formats
  don't say which parent a merge's diff is against, and `-m` omits the header of empty
  diffs even with `--always`. The pass stops after 64 commits per file, so a narrow
  `--incl` on a long history can't cost more than it saves.
- **#1** is also disabled when a `diff.*.textconv` driver is configured: `git blame`
  counts the lines after textconv.
- **#3:** one chunk per job; more, smaller chunks measured slower (12 → 96 chunks:
  8.9 s → 10.3 s).

## Summary

The Rust side is already at the floor: the tool takes the same time as a bare
`xargs -P12 git blame > /dev/null` over the same files. All remaining time is CPU spent
inside `git blame` children (and, for `--loc=ins,del`, inside one single-threaded `git log`).
So every worthwhile improvement is about **running fewer or cheaper git processes**, not
about the Rust code.

| # | Change | niri | neovim | Effort | Parity risk |
|---|---|---|---|---|---|
| 1 | Skip `git blame` for files still exactly as first added | **−35 %** | −3 % | M | low, with the guard below |
| 2 | Blame from each file's last-touching commit, not `HEAD` | **−24 %** (of what #1 leaves) | **−14 %** | M | low (verified identical) |
| 3 | Parallelise `git log --numstat` for `--loc=ins,del` | – | **35.5 s → 8.9 s** | S | none (byte-identical) |
| 4 | glibc malloc env vars on git children | −7 % | −8 % | XS | none |
| 5 | Symlink-mirror object dir instead of alternates | −5 % | not measured | S | low |
| 6 | Persistent blame cache keyed by start commit | re-runs ≈ setup time only (estimate) | same | L | medium |
| 7 | Persist the temporary commit-graph between runs | ~0.1 s | 1.7 s per run | S–M | low |

Percentages are wall-time changes on a 6-core/12-thread i7-9750H, git 2.56.1, warm cache.
#1 + #4 were measured together on niri (13.7 s → 7.7 s, −44 %). Other combinations are
not measured; multiplying the rows suggests roughly 12.3 s → 5–6 s for niri and
25 s → 18–19 s for neovim on a cold run, but treat that as an estimate.

#1, #2 and #6 share one new building block (a single `git log --raw` pass, section 2),
so they are best built in that order.

## 1. Where the time goes today

| | niri (5.6k files, 2.7k commits, linear) | neovim (3.7k files, 36k commits, 5.7k merges) |
|---|---|---|
| Tool, default mode | 12.3–13.0 s wall, 100 s user + 39 s sys | 24.8–25.2 s wall, 204 s user + 62 s sys |
| Same blames via `xargs -P12 … > /dev/null` | 12.1–12.4 s | – |
| All setup queries (`ls-files`, `grep -I`, `ls-tree`, `shortlog`) | < 0.1 s | < 0.4 s |
| Temporary commit-graph build | 0.09 s | 1.7 s (serial, blames wait for it) |
| Slowest single blame | 0.56 s (`src/niri.rs`) | 2.1 s (`src/nvim/eval.c`) |
| Median blame (12 running at once) | 33 ms | 60 ms |

What this shows:

- **Parsing, the pool and output cost nothing measurable.** Micro-optimising
  `parse_porcelain`, the accumulator's `String` clones, or the allocator will not show up.
- **Scheduling is not a bottleneck.** The slowest blame is under 10 % of wall time on both
  repositories, and biggest-blob-first starts it within the first second
  (neovim's slowest file is only rank 47 by size, but that is early enough).
- **`-j` above core count does not help** (`-j16`: −2.7 %, within noise; `-j24`: none).
- **`--porcelain` vs `--incremental`** makes no difference (210 ms vs 213 ms on `src/niri.rs`).
- **There is a high per-file floor.** In niri, 80 % of blame time is the floor
  (10th-percentile time × file count); in neovim, 29 %. A 2 KB file touched by one
  commit still costs 13 ms in niri and 43 ms in neovim (`LICENSE.txt`), because git walks
  from `HEAD` down to the commit that touched it:
  - niri: `src/tests/snapshots` is a single 551 KB tree object (5,280 entries). Each
    commit the Bloom filter cannot rule out makes git inflate that tree again; 38 of the
    879 commits walked for one snapshot file were such cases.
  - neovim: `LICENSE.txt` (6 commits) triggers 18,504 Bloom queries, of which 1,306 are
    not ruled out and need a tree diff.
- **28 % of CPU is system time**, mostly page faults from git's large short-lived
  allocations (see #4) plus process creation.

## 2. Recommendations

### #1 Skip blame for files that are exactly as first added

If only one commit ever touched a file, every line belongs to that commit, and the
`git blame` process is pure overhead. One `git log --raw -m --no-renames` pass finds
these files; it takes 0.09 s on niri and 2.2 s on neovim and can run alongside the
commit-graph build.

- **Eligibility:** the file is touched by exactly one commit (counting merges against
  every parent, `-m`), with status `A`, and **that commit deletes no files**.
- **Why the deletion guard:** `git blame` follows renames, so a file "added" by a commit
  that also deletes files may really be blamed to earlier commits. Without the guard,
  dozens of single-commit files in each repository disagreed with real blame. The guard
  is conservative: it drops 40 of niri's 2,226 single-commit files and 96 of neovim's
  206, and all remaining 2,186 (niri) and 110 (neovim) matched real `git blame` in both
  commit and line count.
- **Line counts:** read the blobs through one `git cat-file --batch` fed with blob IDs
  from the existing `ls-tree` output. Feeding `HEAD:<path>` instead took 0.64 s on niri
  because each lookup re-inflates the big tree.
- **Disable the fast path** when any of `-w`, `-M`, `-C`, `--since`, `--until`,
  `--ignore-rev`, `--ignore-revs-file`, `--ignore-author` is given, or when
  `blame.ignoreRevsFile` is configured. Author name/email must come from `%aN`/`%aE`
  so mailmap is applied as blame does.
- **Measured:** blaming only the non-eligible files takes 8.9 s instead of 13.7 s on niri
  (−35 %). On neovim only 3 % of files qualify.

The gain depends heavily on the repository: large on repos with many generated,
vendored or snapshot files, small on old repos where most files have been edited.

### #2 Blame from the last-touching commit instead of `HEAD`

`git blame HEAD -- f` and `git blame C -- f` give the same result when `C` is the commit
`git rev-list -1 HEAD -- f` returns, but the second skips the walk from `HEAD` to `C`.

- **Verified:** porcelain output (ignoring `previous` lines) is identical for all 3,392
  niri and 3,620 neovim files outside the #1 fast path, merges included.
- **Measured:** niri 10.0 s → 7.6 s (−24 %), neovim 34.2 s → 29.4 s (−14 %, CPU −15 %)
  for those files. These runs used a bash wrapper per file, so absolute numbers are
  higher than the tool's; the ratio is what matters.
- **Getting `C` for every file in one pass:** parse
  `git log --raw -m --parents --topo-order --no-renames` and move each file through the
  history: start with all files at `HEAD`; at each commit, a file not in the diff against
  the first parent that has it unchanged moves to that parent; a file changed against
  every parent stops there, and that commit is `C`. Each file is in one place at a time,
  so the cost is linear in the log output. This mirrors git's own history
  simplification; the test suite should compare it against `git rev-list -1` per file.
- **Same exclusions as #1** for `--since`/`--until` (a `C` older than the range changes
  boundary handling). `-w`, `-M`, `-C` and `--ignore-rev` should be safe in principle but
  I did not test them.

The same pass gives #1 for free: a file whose `C` adds it (status `A`, no deletions in
`C`) needs no blame at all.

### #3 Parallelise `--loc=ins,del`

Churn mode runs a single `git log --numstat` (`src/fame.rs:276-286`), which is
single-threaded: 35.5 s on neovim with eleven cores idle.

- **Fix:** `git rev-list <branch> <range>` (10 ms), split the list into contiguous
  chunks, run `git log <format> --numstat --no-walk=unsorted --stdin` per chunk on the
  existing pool, and parse the outputs in order.
- **Measured on neovim:** 12 contiguous chunks 8.9 s (4.0× faster); 256-commit chunks
  on 12 workers 11.1 s. Concatenated output is byte-identical to the single
  `git log` (same md5).
- `--since`/`--until` must go to `rev-list`, the `-w`/`-M`/`-C` flags to `log`.

This is the largest single win in the list, but only for `--loc=ins/del` and `--cost`.

### #4 Tune glibc malloc in the git children

Setting three environment variables in `Git::command()` (`src/git.rs:43`) stops glibc
from mapping and unmapping memory for every large tree or blob git inflates:

```
MALLOC_TOP_PAD_=16777216
MALLOC_MMAP_THRESHOLD_=1073741824
MALLOC_TRIM_THRESHOLD_=1073741824
```

- **Measured with the real tool:** niri 13.0 → 11.8–12.2 s in three interleaved pairs
  (system time 39 s → 24 s); neovim 25.2 → 23.1 s (−8.4 %). Output is identical.
- Peak memory of the largest blame is unchanged (239 MB vs 227–230 MB on `eval.c`).
- Ignored by non-glibc gits (macOS, musl, Windows), so harmless there. Only set them if
  the user has not already set them.

### #5 Avoid the alternates indirection for the temporary graph

The temp object directory is empty and the repository is attached as an alternate
(`src/graph.rs:100-105`). Git probes the empty directory for a loose object on every
object read: about 200 failed `openat` calls per blame.

- **Alternative:** fill the temp directory with symlinks to the repository's `pack/` and
  `xx/` fan-out directories, copy `info/alternates` if present, and set only
  `GIT_OBJECT_DIRECTORY`.
- **Measured on a niri clone:** 139.6 → 133.2 CPU-seconds, 13.3–13.9 s → 12.6–12.9 s wall.
  An in-repository Bloom graph gives the same gain, so this recovers the full cost.
- **Caveats to test:** repositories that already use alternates, and loose-object
  directories created while the tool runs (not visible through the mirror).

### #6 Persistent blame cache

With #2 in place, a blame result is fully determined by `(C, path, blame flags)` plus
the mailmap, and `C` does not change for a file until someone touches it. Caching
`FileBlame` under that key in `$XDG_CACHE_HOME/git-fame/` needs no invalidation logic:
after new commits, only files they touched miss.

- A re-run on an unchanged `HEAD` would cost the setup queries plus the log pass
  (0.2 s niri, ~2.5 s neovim). I did not prototype this; it is an estimate.
- The key must also cover: `.mailmap` content and `mailmap.*` config, ignore-revs
  inputs, replace refs/grafts, and the git version.
- This is a product decision as much as a performance one (disk state, a `--no-cache`
  flag, cache size limits), and the repository itself stays untouched.

### #7 Keep the temporary commit-graph between runs

`git commit-graph write --changed-paths` is single-threaded and blames wait for it:
1.7 s of neovim's 25 s, and it grows with history (minutes on a kernel-sized repo).
Keeping the graph in the cache directory, keyed by repository path, and extending it
when `HEAD` moves would remove that from every run after the first. A graph that lags
behind `HEAD` is still valid; newer commits just lack filters.

Small related point: on glow (36 files, 651 commits) the graph makes the run slower
(72.8 ms vs 65.6 ms). The `GRAPH_MIN_FILES = 32` threshold could also consider commit
count, but the absolute difference is 7 ms.

## 3. Considered and not recommended

- **Rust-side tuning** (parser allocations, allocator, `-j` default, stack sizes, build
  profile): the tool already matches bare `xargs`; nothing to gain.
- **`core.deltaBaseCacheLimit=1g`:** no change (12.1 s vs 12.2–12.4 s on niri).
- **`GLIBC_TUNABLES=glibc.malloc.hugetlb=1`:** helps about as much as #4 on its own
  (11.2 s vs 11.1 s, from 12.4 s) and adds only 2 % on top of it, which is within noise.
- **Oversubscribing `-j`:** no gain, confirming the note in `src/pool.rs`.
- **Better scheduling predictor than blob size:** not needed at 12 threads. It would
  only matter on machines with far more cores, where the single slowest blame
  (2.1 s on neovim) becomes the lower bound.
- **Single-pass whole-history engine** (one `git log -p` instead of per-file blames):
  still the only route to a different order of magnitude on shallow-history repos
  (`git log --numstat` over all of niri: 1.5 s), but on neovim the same pass takes 31 s
  single-threaded against 25 s today, and exact parity with `git blame` is hard. #1 and
  #2 take most of the benefit for niri-like repositories at a fraction of the risk.

## 4. Small repositories

Already fast and dominated by process start-up: this repository 29 ms, glow 73 ms,
fzf (115 files, 2.9k commits) 351 ms with the graph vs 603 ms without. Nothing to do.

## 5. Method

- Machine: i7-9750H (6 cores / 12 threads), Linux 7.2.15, git 2.56.1, warm page cache.
  The machine had background load (load average 5–14), so repeated runs vary by about
  ±5 %; comparisons were interleaved or repeated for that reason.
- Repositories: `~/github/niri` at `599db847`, `~/github/neovim`. Neither was modified;
  temporary graphs and a niri clone lived in a scratch directory.
- Tool timings: `hyperfine` or `/usr/bin/time` on `target/release/git-fame -s`.
- Per-file timings and the #1, #2, #4, #5 experiments: `xargs -0 -P12 -n1 git blame
  --porcelain` over the tool's own file list, with the same temporary Bloom commit-graph
  environment the tool sets up.
- Correctness checks: #1 compared commit and line count against `git blame -l -s` per
  eligible file; #2 compared full porcelain output per file; #3 compared md5 of the
  concatenated output.
- Not measured: Windows/macOS, repositories larger than neovim, the progress bar's cost
  on a real terminal (all runs used `-s`), and #6/#7, which are design estimates.
