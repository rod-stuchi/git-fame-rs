#!/usr/bin/env bash
# Compare this port against Python git-fame on a real repository, over a matrix of flags.
# Usage: scripts/parity.sh <repo> [rust-binary]
# Env:   PY_GIT_FAME  command running the Python implementation
#                     (default: uvx -q --with pyyaml --from git-fame git-fame)
set -euo pipefail

repo=${1:?usage: parity.sh <repo> [rust-binary]}
rust=${2:-target/release/git-fame}
read -r -a py <<<"${PY_GIT_FAME:-uvx -q --with pyyaml --from git-fame git-fame}"

matrix=(
  ""
  "--format=md"
  "--format=yaml"
  "--format=csv"
  "--format=svg"
  "--format=fame --enum --sort=commits"
  "--loc=ins,del"
  "--loc=del"
  "--cost=hour,month"
  "--auth=share"
  "--auth=first"
  "-e"
  "--show=name,email"
  "-t"
  "-w -M"
  "--since=3.years"
  "--until=1.year"
  "--excl=\\.(md|rst)$"
  "-n --incl=README.rst,LICENCE"
  "--min=10 --sort=files"
)

fail=0
for flags in "${matrix[@]}"; do
  read -r -a args <<<"$flags"
  # json unless the flags pick another format
  [[ $flags == *--format* ]] || args+=(--format=json)
  want=$("${py[@]}" -s "${args[@]}" "$repo" 2>/dev/null) || { echo "SKIP  ${args[*]} (python failed)"; continue; }
  got=$("$rust" -s "${args[@]}" "$repo" 2>/dev/null)
  if [[ "$want" == "$got" ]]; then
    echo "OK    ${args[*]}"
  else
    echo "DIFF  ${args[*]}"
    diff <(echo "$want") <(echo "$got") | head -20 || true
    fail=1
  fi
done
exit $fail
