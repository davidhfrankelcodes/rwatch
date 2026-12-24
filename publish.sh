#!/usr/bin/env bash
# Releases rwatch: publishes the crate to crates.io, then tags the release
# (vX.Y.Z) and creates a GitHub release whose notes are that version's
# section of CHANGELOG.md.
#
# Reads RWATCH_CARGO_CRATES_TOKEN from .env in the same directory, and uses
# the GitHub CLI (gh), logged in, for the release. Set GH to its path if
# it isn't on PATH.
#
# Run it from an up-to-date main with the release merged. Steps that are
# already done (version on crates.io, tag pushed, release created) are
# skipped, so after a failure it can simply be run again.
#
# Usage:  ./publish.sh            release
#         ./publish.sh --dry-run  check everything and show what it would do

set -euo pipefail

dry_run=false
case "${1:-}" in
    "") ;;
    --dry-run) dry_run=true ;;
    *) echo "usage: $0 [--dry-run]" >&2; exit 1 ;;
esac

cd "$(dirname "${BASH_SOURCE[0]}")"

die() { echo "error: $*" >&2; exit 1; }

# ── checks, before anything is published ─────────────────────────────────────

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
[[ -n "$version" ]] || die "no version found in Cargo.toml"
tag="v$version"

# The GitHub CLI: $GH, else gh on PATH, else the default Windows install.
gh=${GH:-$(command -v gh || true)}
if [[ -z "$gh" && -x "/c/Program Files/GitHub CLI/gh.exe" ]]; then
    gh="/c/Program Files/GitHub CLI/gh.exe"
fi
[[ -n "$gh" ]] || die "the GitHub CLI (gh) was not found; install it or set GH to its path"
"$gh" auth status >/dev/null 2>&1 || die "gh is not logged in; run: gh auth login"

# Release exactly what's on GitHub's main.
[[ "$(git rev-parse --abbrev-ref HEAD)" == "main" ]] || die "not on main"
[[ -z "$(git status --porcelain)" ]] || die "uncommitted changes; commit or stash them first"
git fetch --quiet origin main
[[ "$(git rev-parse HEAD)" == "$(git rev-parse origin/main)" ]] \
    || die "main is not the same as origin/main; pull or push first"

# The release notes: the CHANGELOG section for this version, up to the next one.
notes=$(awk -v head="## [$version]" '
    index($0, head) == 1 { found = 1; next }
    found && /^## \[/   { exit }
    found               { print }
' CHANGELOG.md)
[[ -n "${notes//[[:space:]]/}" ]] || die "CHANGELOG.md has no section for [$version]"
notes=${notes#"${notes%%[![:space:]]*}"}  # drop the blank line(s) after the heading
notes+=$'\n\n'"Install or upgrade with \`cargo install rwatch\`. Full history in [CHANGELOG.md](https://github.com/davidhfrankelcodes/rwatch/blob/$tag/CHANGELOG.md)."

# An existing tag is fine only if it's this commit (a re-run after a failure).
head_sha=$(git rev-parse HEAD)
remote_tag=$(git ls-remote origin "refs/tags/$tag^{}")
remote_tag=${remote_tag%%[[:space:]]*}
if [[ -n "$remote_tag" && "$remote_tag" != "$head_sha" ]]; then
    die "$version was already released from commit ${remote_tag:0:7} (tag $tag); to release this commit, bump the version in Cargo.toml and add a CHANGELOG section for it"
fi
if git rev-parse -q --verify "refs/tags/$tag" >/dev/null \
    && [[ "$(git rev-parse "$tag^{}")" != "$head_sha" ]]; then
    die "local tag $tag points at another commit; delete it with: git tag -d $tag"
fi

# Parse the one line we need instead of sourcing .env, so nothing else in
# the file gets executed. Surrounding quotes and whitespace are allowed.
token=""
if [[ -f .env ]]; then
    token=$(sed -n 's/^RWATCH_CARGO_CRATES_TOKEN=//p' .env | head -n 1 | tr -d '[:space:]"'\''')
fi

on_crates_io() {
    [[ "$(curl -s -o /dev/null -w '%{http_code}' -A 'rwatch-publish-script' \
        "https://crates.io/api/v1/crates/rwatch/$version")" == "200" ]]
}

# ── 1. crates.io ─────────────────────────────────────────────────────────────

if on_crates_io; then
    echo "rwatch $version is already on crates.io; skipping."
elif $dry_run; then
    echo "Would publish rwatch $version to crates.io. Checking the package:"
    cargo publish --dry-run
else
    [[ -n "$token" ]] || die "RWATCH_CARGO_CRATES_TOKEN not found in .env"
    echo "Publishing rwatch $version to crates.io..."
    # Pass the token through the environment rather than --token, so it
    # doesn't show up in the process list.
    CARGO_REGISTRY_TOKEN="$token" cargo publish
fi

# ── 2. tag ───────────────────────────────────────────────────────────────────

if [[ -n "$remote_tag" ]]; then
    echo "Tag $tag is already on GitHub; skipping."
elif $dry_run; then
    echo "Would tag $head_sha as $tag and push it."
else
    git rev-parse -q --verify "refs/tags/$tag" >/dev/null || git tag -a "$tag" -m "rwatch $version"
    git push --quiet origin "$tag"
    echo "Pushed tag $tag."
fi

# ── 3. GitHub release ────────────────────────────────────────────────────────

if "$gh" release view "$tag" >/dev/null 2>&1; then
    echo "GitHub release $tag already exists; skipping."
elif $dry_run; then
    echo "Would create the GitHub release \"rwatch $version\" with these notes:"
    echo "----"
    echo "$notes"
    echo "----"
else
    printf '%s\n' "$notes" | "$gh" release create "$tag" --title "rwatch $version" \
        --notes-file - --verify-tag
fi

$dry_run && echo "Dry run: nothing was published." || echo "Released rwatch $version."
