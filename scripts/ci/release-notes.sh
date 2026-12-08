#!/usr/bin/env bash
# Prints the CHANGELOG.md section for a version, and fails when there is none or it is empty.
#
#   release-notes.sh [VERSION]    (default: the workspace version in Cargo.toml)
#
# A version in Cargo.toml without notes cannot be released, so CI runs this on every pull request.
set -euo pipefail
export LC_ALL=C

version="${1:-}"
if [ -z "$version" ]; then
    version=$(sed -n '/^\[workspace.package\]/,/^\[/{s/^version *= *"\([^"]*\)".*/\1/p}' Cargo.toml | head -n1)
fi
[ -n "$version" ] || { echo "release-notes: no version found" >&2; exit 2; }

notes=$(awk -v v="$version" '
    $0 ~ "^## \\[?" v "\\]?( |$)" { on = 1; next }
    on && /^## / { exit }
    on { print }
' CHANGELOG.md)

if [ -z "$(printf '%s' "$notes" | tr -d '[:space:]')" ]; then
    echo "release-notes: CHANGELOG.md has no notes for $version" >&2
    exit 1
fi
printf '%s\n' "$notes"
