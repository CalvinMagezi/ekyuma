# Changelog

One section per released version, newest first, headed `## X.Y.Z`. The section for the version in
`Cargo.toml` becomes the release notes (`scripts/ci/release-notes.sh`). A version with no notes is
refused by CI. While the workspace version is 0.0.0 nothing is released.

## 0.1.1

- `ekyuma_tool::run_worker(args)`: the worker's entry point as a library function, so a host can run the worker as a subcommand of its own binary instead of installing a second one. The `ekyuma` binary is now one line over it. Protocol version is still 1.

## 0.1.0

First version HQ can build in. Stage 1 of the roadmap: no layout and no scripts yet, so it reads and
acts on server-rendered pages. Tool protocol version 1.

- The policy door (`ekyuma-net`), the secret and event log core (`ekyuma-core`), CI guards.

- Release path: a version bump plus its changelog section is released from `main` by CI.
- The connector (`ekyuma-connect`): dials only what the door pinned, HTTP/1.1 over rustls, bytes counted as they arrive.
- The page (`ekyuma-dom`): decode, html5ever into an arena DOM, a loader that logs every hop with queries and token-like path segments redacted. Pages nested over 2,000 deep are refused.
- The snapshot (`ekyuma-snapshot`): roles, names, states and stable references, secrets shown as labels, a character budget, a diff, display URLs with credential-looking values masked.
- Actions (`ekyuma-act`): click, fill, select, check, press Enter, submit, back; a cookie jar per session; profiles whose labelled secrets are typed only on listed origins (checked at fill and again at send) and scrubbed from everything an agent reads. Debug output of requests, responses and the jar shows no values.
- The tool worker (`ekyuma-tool`, binary `ekyuma`): one process per lane, JSON-lines protocol version 1 (init, open, snapshot, diff, act, log, close), CPU and memory caps, replayable transcripts in `conformance/protocol/`, and `ekyuma-fixtures`, a local test site.
