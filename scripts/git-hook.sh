#!/bin/sh
# ekyuma hook
# scripts/install-hooks.sh copies this file into .git/hooks as pre-commit, commit-msg and pre-push.
# It runs the script of the same name from whichever worktree git was called in.
hook=$(basename "$0")
script="$(git rev-parse --show-toplevel)/scripts/$hook"
if [ ! -f "$script" ]; then
    echo "$hook: this branch is older than the check, so nothing was checked. Merge main into it." >&2
    exit 0
fi
exec bash "$script" "$@"
