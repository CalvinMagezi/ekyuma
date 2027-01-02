#!/usr/bin/env bash
# Fails when a commit in a range was authored or committed under an address that is not a GitHub
# or Anthropic no-reply address. A personal email in commit metadata is public the moment it is
# pushed, and no scan of the files sees it.
#
#   commit-identity-check.sh BASE HEAD     checks the commits in BASE..HEAD
#   commit-identity-check.sh --all         checks every commit
#
# Output names commits, never the address.
set -euo pipefail
export LC_ALL=C

ok_re='^([0-9]+\+)?[A-Za-z0-9-]+(\[bot\])?@users\.noreply\.github\.com$|^noreply@github\.com$|^noreply@anthropic\.com$'

if [ "${1:-}" = "--all" ]; then
    range="--all"
elif [ -n "${1:-}" ] && [ -n "${2:-}" ]; then
    base="$1"
    # A new branch or a first push has no usable base: check everything reachable from head.
    if [ "$base" = "0000000000000000000000000000000000000000" ] || ! git cat-file -e "$base^{commit}" 2>/dev/null; then
        range="$2"
    else
        range="$base..$2"
    fi
else
    echo "usage: commit-identity-check.sh BASE HEAD | --all" >&2
    exit 2
fi

bad=0
while IFS=' ' read -r sha author committer; do
    for who in "$author" "$committer"; do
        if ! printf '%s\n' "$who" | grep -qE "$ok_re"; then
            echo "commit ${sha:0:10} carries a personal-looking address in its author or committer field"
            bad=$((bad + 1))
            break
        fi
    done
done < <(git log --format='%H %ae %ce' $range)

if [ "$bad" -gt 0 ]; then
    echo "commit-identity-check: $bad commit(s); set a no-reply address (git config user.email) and rewrite them" >&2
    exit 1
fi
echo "commit-identity-check: clean"
