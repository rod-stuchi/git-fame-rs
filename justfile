set shell := ["bash", "-euo", "pipefail", "-c"]
set dotenv-load

version := `sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1`
# a `.2.17` suffix is the glibc version cargo-zigbuild links against
targets := "x86_64-unknown-linux-musl aarch64-unknown-linux-musl x86_64-unknown-linux-gnu.2.17 x86_64-apple-darwin aarch64-apple-darwin"
# Python reference implementation: a pip spec or local checkout (e.g. GIT_FAME_PY_SRC=../git-fame in .env)
py_src := env("GIT_FAME_PY_SRC", "git-fame")
py_git_fame := "uvx -q --with pyyaml --from " + py_src + " git-fame"

# list recipes
default:
    @just --list

# print the crate version
version:
    @echo {{version}}

# debug build
build:
    cargo build

# optimised build
build-release:
    cargo build --release --locked

# run the optimised binary
run *args:
    cargo run --release -q -- {{args}}

# unit, golden & integration tests
test:
    cargo test --locked

# format sources
fmt:
    cargo fmt

# formatting & clippy (warnings are errors)
lint:
    cargo fmt --check
    cargo clippy --locked --all-targets -- -D warnings

# everything CI runs
check: lint test

# install into ~/.cargo/bin (`git fame` then works)
install:
    cargo install --locked --path .

# build optimised & copy into `dir` (default ~/.local/bin) so `git fame` works
deploy dir=(home_directory() / ".local" / "bin"): build-release
    mkdir -p "{{dir}}"
    install -m 755 target/release/git-fame "{{dir}}/git-fame"
    @echo "installed {{dir}}/git-fame ($("{{dir}}/git-fame" --version))"
    @case ":$PATH:" in *":{{dir}}:"*) ;; *) echo "warning: {{dir}} is not on PATH" >&2;; esac

# print a shell completion script (bash, zsh, fish, elvish, powershell)
completions shell:
    cargo run -q -- --print-completion {{shell}}

# regenerate tests/golden/tabulate.json from Python git-fame (needs uv)
golden:
    cargo build -q
    uv run -q --no-project --with {{py_src}} --with pyyaml --with wcwidth python scripts/gen_golden.py $(target/debug/git-fame --list-formats)

# compare output with Python git-fame over a matrix of flags (needs uv)
parity repo=".": build-release
    PY_GIT_FAME="{{py_git_fame}}" scripts/parity.sh {{repo}} target/release/git-fame

# benchmark against Python git-fame (needs hyperfine & uv)
bench repo=".": build-release
    hyperfine -N --warmup 1 --runs 3 \
        '{{py_git_fame}} -s {{repo}}' \
        'target/release/git-fame -s --no-commit-graph {{repo}}' \
        'target/release/git-fame -s {{repo}}'

# benchmark --jobs values
bench-jobs repo=".": build-release
    hyperfine -N --runs 3 -L j 1,2,4,8,16,32 'target/release/git-fame -s -j {j} {{repo}}'

# install cross-compilation tooling (also needs `zig`, e.g. `pacman -S zig` / `brew install zig`)
setup-cross:
    for t in {{targets}}; do rustup target add "${t%%.*}"; done
    cargo install --locked cargo-zigbuild

# build & package one target with plain cargo (native toolchain)
dist target: (_package "build" target)

# build & package one target with cargo-zigbuild (cross-compiling)
dist-zig target: (_package "zigbuild" target)

# build & package every release target with cargo-zigbuild
dist-all:
    for t in {{targets}}; do just dist-zig "$t"; done

_package cargo_cmd target:
    #!/usr/bin/env bash
    set -euo pipefail
    cargo {{cargo_cmd}} --release --locked --target {{target}}
    triple="$(echo "{{target}}" | cut -d. -f1)"  # without a glibc version
    name="git-fame-{{version}}-$triple"
    staging="$(mktemp -d)"
    trap 'rm -rf "$staging"' EXIT
    mkdir -p "$staging/$name" dist
    cp "target/$triple/release/git-fame" README.md LICENCE "$staging/$name/"
    tar -C "$staging" -czf "dist/$name.tar.gz" "$name"
    cd dist
    if command -v sha256sum >/dev/null; then sha256sum "$name.tar.gz"; else shasum -a 256 "$name.tar.gz"; fi > "$name.tar.gz.sha256"
    echo "dist/$name.tar.gz"

# print the notes of a release (default: preview the unreleased changes)
release-notes tag="":
    @scripts/release-notes.sh {{tag}}

# stamp CHANGELOG.md, bump the version, commit & tag; `git push --follow-tags` then triggers the release workflow
release new_version:
    #!/usr/bin/env bash
    set -euo pipefail
    test -z "$(git status --porcelain)" || { echo "working tree not clean" >&2; exit 1; }
    scripts/release-notes.sh >/dev/null  # refuses an empty `## Unreleased`
    awk -v heading="## v{{new_version}} ($(date +%F))" '{ print } /^## Unreleased$/ { print ""; print heading }' \
        CHANGELOG.md > CHANGELOG.md.new && mv CHANGELOG.md.new CHANGELOG.md
    sed -i.bak 's/^version = ".*"/version = "{{new_version}}"/' Cargo.toml && rm Cargo.toml.bak
    cargo update --workspace -q
    just check
    git commit -qam "release v{{new_version}}"
    git tag -a "v{{new_version}}" -m "v{{new_version}}"
    echo "tagged v{{new_version}}: run \`git push --follow-tags\` to publish"

# remove build outputs
clean:
    cargo clean
    rm -rf dist
