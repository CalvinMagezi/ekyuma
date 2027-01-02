#!/usr/bin/env bash
# Proves the two scans fail when they should. They are the guard against a leak, so a guard that
# silently stopped matching would be worse than none.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
here=$PWD
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

fail() { echo "FAIL: $*" >&2; exit 1; }

# 1. personal-data-scan: a clean copy passes, a planted address fails, a denylist word fails.
(cd "$here" && git ls-files -z -co --exclude-standard | xargs -0 cp --parents -t "$tmp/")
cd "$tmp"
git init -q . && git add -A >/dev/null 2>&1
bash scripts/personal-data-scan.sh >/dev/null || fail "clean tree flagged"

# Built from pieces so this file does not itself look like a leak to the scan it tests.
at='@'
printf 'contact: someone.real%sgmail.com\n' "$at" > planted.txt
git add planted.txt
if bash scripts/personal-data-scan.sh >/dev/null 2>&1; then fail "planted email not caught"; fi
rm planted.txt; git rm -q --cached planted.txt

printf 'the word zebracorn appears here\n' > word.txt
git add word.txt
bash scripts/personal-data-scan.sh >/dev/null || fail "plain word flagged without a denylist"
if PERSONAL_DENYLIST='zebracorn' bash scripts/personal-data-scan.sh >/dev/null 2>&1; then fail "denylist word not caught"; fi
rm word.txt; git rm -q --cached word.txt

printf '/%s/carol/x and /%s/dave/y\n' home Users > path.txt
git add path.txt
if bash scripts/personal-data-scan.sh >/dev/null 2>&1; then fail "home path not caught"; fi
rm path.txt; git rm -q --cached path.txt

# 2. commit-identity-check
git config user.name t
git config user.email "12345+someone${at}users.noreply.github.com"
git commit -q -m ok --allow-empty
base=$(git rev-parse HEAD)
bash scripts/ci/commit-identity-check.sh "$base~0" "$base" >/dev/null || fail "no-reply commit flagged"
git commit -q -m ok2 --allow-empty
bash scripts/ci/commit-identity-check.sh "$base" HEAD >/dev/null || fail "no-reply commit flagged (range)"
git config user.email "12345+some-app[bot]${at}users.noreply.github.com"
git commit -q -m bot --allow-empty
bash scripts/ci/commit-identity-check.sh "$base" HEAD >/dev/null || fail "bot no-reply commit flagged"
git config user.email "personal${at}gmail.com"
git commit -q -m bad --allow-empty
if bash scripts/ci/commit-identity-check.sh "$base" HEAD >/dev/null 2>&1; then fail "personal address not caught"; fi
out=$(bash scripts/ci/commit-identity-check.sh "$base" HEAD 2>&1 || true)
case "$out" in *personal*gmail*) fail "the address was printed" ;; esac

# 3. ratchet-check: growing passes, removing a line fails.
mkdir -p conformance/ratchet
printf 'a/one\na/two\n' > conformance/ratchet/passing.txt
git add -A >/dev/null 2>&1; git commit -q -m r1
r1=$(git rev-parse HEAD)
printf 'a/one\na/two\na/three\n' > conformance/ratchet/passing.txt
bash scripts/ci/ratchet-check.sh "$r1" >/dev/null || fail "growing list flagged"
printf 'a/one\na/three\n' > conformance/ratchet/passing.txt
if bash scripts/ci/ratchet-check.sh "$r1" >/dev/null 2>&1; then fail "removed line not caught"; fi

echo "security-scripts-test: ok"
