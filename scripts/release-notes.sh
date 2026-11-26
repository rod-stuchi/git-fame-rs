#!/usr/bin/env bash
# Release notes for <tag> (default: a preview of the unreleased changes): its CHANGELOG.md
# section, the commits since the previous tag, and install instructions.
set -euo pipefail

tag=${1:-}
cd "$(git rev-parse --show-toplevel)"

if [[ -n $tag ]]; then
  section=$tag ref=$tag
  version=${tag#v}
else
  section=Unreleased ref=HEAD
  version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)
fi
prev=$(git describe --tags --abbrev=0 "$ref^" 2>/dev/null || true)

# the section's body, without leading blank lines (`$(...)` drops trailing ones)
notes=$(awk -v name="$section" '
  /^## / { if (found) exit; if ($2 == name) { found = 1; next } }
  found { print }
' CHANGELOG.md | sed '/./,$!d')
if [[ -z ${notes//[[:space:]]/} ]]; then
  echo "release-notes: no \`## $section\` section (or it is empty) in CHANGELOG.md" >&2
  exit 1
fi

if [[ -n ${GITHUB_REPOSITORY:-} ]]; then
  url="${GITHUB_SERVER_URL:-https://github.com}/$GITHUB_REPOSITORY"
else
  url=$(git remote get-url origin | sed -e 's#^git@github.com:#https://github.com/#' -e 's#\.git$##')
fi
download="$url/releases/download/v$version"

echo "$notes"
echo
echo "### Commits"
echo
git log --no-merges --invert-grep --grep='^release v' --format='- %s (%h)' "${prev:+$prev..}$ref"
echo
cat <<EOF
### Install

| Platform | Archive |
|---|---|
| Linux x86_64 (static, any distro) | [git-fame-$version-x86_64-unknown-linux-musl.tar.gz]($download/git-fame-$version-x86_64-unknown-linux-musl.tar.gz) |
| Linux aarch64 (static, any distro) | [git-fame-$version-aarch64-unknown-linux-musl.tar.gz]($download/git-fame-$version-aarch64-unknown-linux-musl.tar.gz) |
| Linux x86_64 (glibc ≥ 2.17) | [git-fame-$version-x86_64-unknown-linux-gnu.tar.gz]($download/git-fame-$version-x86_64-unknown-linux-gnu.tar.gz) |
| macOS Apple silicon | [git-fame-$version-aarch64-apple-darwin.tar.gz]($download/git-fame-$version-aarch64-apple-darwin.tar.gz) |
| macOS Intel | [git-fame-$version-x86_64-apple-darwin.tar.gz]($download/git-fame-$version-x86_64-apple-darwin.tar.gz) |

Each archive has a \`.sha256\` next to it. For example:

\`\`\`sh
base=$download
name=git-fame-$version-x86_64-unknown-linux-musl
curl -fsSL -O "\$base/\$name.tar.gz" -O "\$base/\$name.tar.gz.sha256"
sha256sum -c \$name.tar.gz.sha256   # macOS: shasum -a 256 -c
tar xzf \$name.tar.gz && install -m 755 \$name/git-fame ~/.local/bin/   # then \`git fame\` works
\`\`\`
EOF
echo
if [[ -n $prev ]]; then
  echo "**Full Changelog**: $url/compare/$prev...$([[ -n $tag ]] && echo "$tag" || git rev-parse --short HEAD)"
else
  echo "**Full Changelog**: $url/commits/$ref"
fi
