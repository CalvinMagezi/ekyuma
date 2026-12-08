#!/usr/bin/env bash
# The ratchet: every line of conformance/ratchet/passing.txt at BASE must still be there now.
# The list may only grow. A removal needs a person to approve it in review, and then a person
# edits this check's base, not a script.
#
#   ratchet-check.sh BASE
set -euo pipefail
export LC_ALL=C

file="conformance/ratchet/passing.txt"
base="${1:-}"
if [ -z "$base" ] || [ "$base" = "0000000000000000000000000000000000000000" ] || ! git cat-file -e "$base^{commit}" 2>/dev/null; then
    echo "ratchet-check: no base to compare with, nothing to check"
    exit 0
fi
if ! git cat-file -e "$base:$file" 2>/dev/null; then
    echo "ratchet-check: $file is new, nothing to check"
    exit 0
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
git show "$base:$file" | grep -vE '^(#|[[:space:]]*$)' | sort -u > "$tmp/old" || [ $? -eq 1 ]
grep -vE '^(#|[[:space:]]*$)' "$file" | sort -u > "$tmp/new" || [ $? -eq 1 ]

removed=$(comm -23 "$tmp/old" "$tmp/new")
if [ -n "$removed" ]; then
    echo "ratchet-check: these tests passed before and are no longer listed:" >&2
    printf '%s\n' "$removed" >&2
    exit 1
fi
echo "ratchet-check: ok ($(wc -l < "$tmp/old") before, $(wc -l < "$tmp/new") now)"
