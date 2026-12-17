#!/usr/bin/env bash
# Publishes rwatch to crates.io.
# Reads RWATCH_CARGO_CRATES_TOKEN from .env in the same directory.
#
# Usage:  ./publish.sh

set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")"
env_file="$PWD/.env"

if [[ ! -f "$env_file" ]]; then
    echo "error: .env file not found at $env_file" >&2
    exit 1
fi

# Parse the one line we need instead of sourcing .env, so nothing else in
# the file gets executed. Surrounding quotes and whitespace are allowed.
token=$(sed -n 's/^RWATCH_CARGO_CRATES_TOKEN=//p' "$env_file" | head -n 1 | tr -d '[:space:]"'\''')

if [[ -z "$token" ]]; then
    echo "error: RWATCH_CARGO_CRATES_TOKEN not found in .env" >&2
    exit 1
fi

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
echo "Publishing rwatch $version to crates.io..."

# Pass the token through the environment rather than --token, so it doesn't
# show up in the process list.
CARGO_REGISTRY_TOKEN="$token" cargo publish
