# Changelog

One section per released version, newest first, headed `## X.Y.Z`. The section for the version in
`Cargo.toml` becomes the release notes (`scripts/ci/release-notes.sh`). A version with no notes is
refused by CI. While the workspace version is 0.0.0 nothing is released.

## Unreleased

- The policy door (`ekyuma-net`), the secret and event log core (`ekyuma-core`), CI guards.

- Release path: a version bump plus its changelog section is released from `main` by CI.
