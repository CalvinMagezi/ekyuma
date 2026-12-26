#!/usr/bin/env bash
# The gates that need only this machine. Run before a pull request.
set -euo pipefail
cd "$(dirname "$0")/.."

echo "== personal data"
bash scripts/ci/security-scripts-test.sh
bash scripts/ci/personal-data-commits-test.sh
python3 -I scripts/claude-guard-test.py
bash scripts/personal-data-scan.sh

echo "== format, clippy, tests"
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked

echo "== file sizes"
python3 -I scripts/ci/file-size.py
