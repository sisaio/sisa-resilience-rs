#!/usr/bin/env bash
# Select the extra Rust jobs for changes to their build inputs.
# Usage: code-changed.sh <base sha> <head sha>
set -euo pipefail

# --no-renames lists a moved file under its old path too, so moving one out of crates/ counts.
files=$(git diff --no-renames --name-only "$1...$2")
printf '%s\n' "$files" >&2

if grep -qE '^(crates|benches|examples|fuzz|\.cargo|\.config)/|^(Cargo\.toml|Cargo\.lock|rust-toolchain\.toml|rustfmt\.toml|clippy\.toml|deny\.toml)$|^\.github/(workflows/(ci|codeql)\.yml|scripts/(code-changed|pr-tested)\.sh)$' <<<"$files"; then
  echo true
else
  echo false
fi
