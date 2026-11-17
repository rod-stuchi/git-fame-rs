#!/usr/bin/env python
"""Generate `tests/golden/tabulate.json` from the Python `git-fame` (the reference implementation).

Usage: just golden   (or: <python with git-fame, pyyaml & wcwidth installed> scripts/gen_golden.py)

`wcwidth` makes `tabulate` pad by display width (as this port does) rather than by code points.
"""
import json
import sys
from pathlib import Path

from gitfame import _gitfame

OUT = Path(__file__).resolve().parent.parent / "tests" / "golden" / "tabulate.json"

# same data as git-fame's tests/test_gitfame.py
AUTH_STATS = {
    'Not Committed Yet': {
        'files': ['gitfame/_gitfame.py', 'gitfame/_utils.py', 'Makefile', 'MANIFEST.in'], 'loc': 75, 'atimes': [],
        'commits': 0},
    'Casper da Costa-Luis': {
        'files': [
            'gitfame/_utils.py', 'gitfame/__main__.py', 'setup.cfg', 'gitfame/_gitfame.py', 'gitfame/__init__.py',
            'git-fame_completion.bash', 'Makefile', 'MANIFEST.in', '.gitignore', 'setup.py'], 'loc': 538,
        'atimes': [
            1510942009, 1517426360, 1532103452, 1543323944, 1548030670, 1459558286, 1510942009, 1459559144, 1481150373,
            1510942009, 1548030670, 1517178199, 1481150379, 1517426360, 1548030670, 1459625059, 1510942009, 1517426360,
            1481150373, 1517337751, 1517426360, 1510942009, 1548030670, 1459099074, 1459598664, 1517337751, 1517176447,
            1552697404, 1546630326, 1543326881, 1459558286, 1481150373, 1510930168, 1459598664, 1517596988],
        'commits': 35}}
STATS_TOT = {'files': 14, 'loc': 613, 'commits': 35}

# `--auth=share`-style fractional credit, ties, non-ASCII & YAML-unfriendly names
SHARE_STATS = {
    'pytest': {'files': ['a.txt', 'b.txt'], 'loc': 4.5, 'atimes': [100, 200, 9000], 'commits': 1.5},
    'assist <x>': {'files': ['b.txt'], 'loc': 1.5, 'atimes': [200], 'commits': 0.5},
    'Gina Häußge': {'files': ['c.txt'], 'loc': 2, 'atimes': [300], 'commits': 1},
    'yes': {'files': ['c.txt'], 'loc': 2, 'atimes': [300], 'commits': 1},
    '- dash: colon #hash': {'files': [], 'loc': 0, 'atimes': [], 'commits': 3},
    'सौगात': {'files': ['d.txt'], 'loc': 1, 'atimes': [1], 'commits': 1}}
SHARE_TOT = {'files': 6, 'atimes': 7, 'loc': 11.0, 'commits': 8.0}

# names whose display width differs from their length: wide (CJK) & decomposed (NFD) accents
WIDE_STATS = {
    'Jose\u0301 Sa\u0303o': {'files': ['a.txt'], 'loc': 3, 'atimes': [1], 'commits': 2},
    '李小龙': {'files': ['b.txt'], 'loc': 2, 'atimes': [2], 'commits': 1},
    'ascii': {'files': ['c.txt'], 'loc': 1, 'atimes': [3], 'commits': 1}}
WIDE_TOT = {'files': 3, 'atimes': 3, 'loc': 6, 'commits': 4}

SVG_ESCAPE_STATS = {'<script/> & co': {'files': ['setup.py'], 'loc': 1, 'atimes': [], 'commits': 1}}
SVG_ESCAPE_TOT = {'files': 1, 'loc': 1, 'commits': 1}


def to_py(stats):
    return {k: {**v, 'files': set(v['files'])} for k, v in stats.items()}


def case(name, stats, tot, **opts):
    kwargs = dict(opts)
    if 'cost' in kwargs:
        kwargs['cost'] = set(kwargs['cost'])
    try:
        expected = _gitfame.tabulate(to_py(stats), dict(tot), **kwargs)
    except ValueError as exc:
        expected = {"error": str(exc)}
    return {"name": name, "stats": stats, "tot": tot, "opts": opts, "expected": expected}


def main():
    ours = sys.argv[1:] # formats supported by the Rust port
    cases = []
    for fmt in ours:
        cases.append(case(f"format:{fmt}", AUTH_STATS, STATS_TOT, backend=fmt))
        cases.append(case(f"share:{fmt}", SHARE_STATS, SHARE_TOT, backend=fmt))
    for fmt in ('md', 'json', 'yaml', 'csv', 'svg'):
        cases.append(case(f"cost:{fmt}", AUTH_STATS, STATS_TOT, backend=fmt, cost=['hours', 'months'], width=256))
        cases.append(case(f"enum:{fmt}", AUTH_STATS, STATS_TOT, backend=fmt, row_nums=True))
        cases.append(
            case(f"share-cost-enum:{fmt}", SHARE_STATS, SHARE_TOT, backend=fmt, cost=['hours'], row_nums=True))
    cases.append(case("cost-months", AUTH_STATS, STATS_TOT, cost=['months'], width=256))
    cases.append(case("cost-hours", AUTH_STATS, STATS_TOT, cost=['hours'], width=256))
    cases.append(case("min", AUTH_STATS, STATS_TOT, min_sort_val=76))
    for sort in ('commits', 'files', 'hours', 'months'):
        cases.append(case(f"sort:{sort}", SHARE_STATS, SHARE_TOT, sort=sort, cost=['hours', 'months']))
    for width in (40, 30, 10):
        cases.append(case(f"width:{width}", AUTH_STATS, STATS_TOT, width=width))
    import wcwidth # noqa: F401 # required for display-width padding
    for fmt in ours:
        if not fmt.startswith('svg'): # git-fame's SVG layout counts code points
            cases.append(case(f"wide:{fmt}", WIDE_STATS, WIDE_TOT, backend=fmt))
    cases.append(case("svg-escape", SVG_ESCAPE_STATS, SVG_ESCAPE_TOT, backend='svg'))
    cases.append(case("empty", {}, {}, backend='md'))
    cases.append(case("unknown", AUTH_STATS, STATS_TOT, backend='1337'))
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps(cases, indent=1, ensure_ascii=False) + "\n")
    print(f"{len(cases)} cases -> {OUT}")


if __name__ == "__main__":
    main()
