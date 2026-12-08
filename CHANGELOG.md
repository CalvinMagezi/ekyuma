# Changelog

One section per released version, newest first, headed `## X.Y.Z`. The section for the version in
`Cargo.toml` becomes the release notes (`scripts/ci/release-notes.sh`). A version with no notes is
refused by CI. While the workspace version is 0.0.0 nothing is released.

## 0.1.2

- Page scripts, off unless a lane sends `"scripts": true` in `init` (protocol stays 1: the field is optional and a host that never sends it sees nothing new).
- `ekyuma-script`: Boa with a DOM written in JavaScript over one native; elements, text, events with capture and bubble, `onclick` attributes, `classList`, `style`, `dataset`, `querySelector`, timers on a virtual clock, `location`, storage, a seeded `Math.random`, and a `console` that is recorded (200 entries, 200 characters).
- `ekyuma-dom`: an edit API (`create_element`, `append_child`, `insert_before`, `detach`, `set_attr`, `set_inner_html`, `clone_node`, `inner_html`, `outer_html`) with cycle, node (500,000) and depth (2,000) checks, a selector engine (`query_selector_all`, `closest`), and `fetch_text` for scripts.
- `fetch`, `XMLHttpRequest` (asynchronous), `Headers`, `Response`, `URL` and `URLSearchParams` for page scripts, through the policy door with the lane's cookie jar. `ekyuma-connect` sends PUT, PATCH and DELETE too.
- A field holding a secret reads to page scripts as a placeholder. The real value replaces it only inside a request to an origin the profile lists, so a page that signs in with `fetch` works and no script, console line or snapshot ever holds the secret.
- ES modules: `type=module` scripts and their static and literal dynamic imports are fetched through the door before the script runs, then linked and evaluated (400 files, 16 MB at most).
- Unhandled promise rejections and thrown errors are reported in the log with a short stack, so a page whose startup fails no longer looks like a page that did nothing.
- Platform surface that real apps assume: per-tag element classes (`HTMLInputElement`, `HTMLButtonElement`, and so on), `FormData`, `Blob`, `File`, `FileReader`, `MessageChannel`, `DOMParser`, `DOMException`, `TextEncoder`, `TextDecoder`, `btoa`, `atob`, `structuredClone`, a small English-only `Intl`, a `WebSocket` that fails to open, live `attributes`, `createElementNS`, `insertAdjacentHTML`. Feature detection answers no for what is missing (`'serviceWorker' in navigator` is false).
- Measured on HQ's own built web app (prerendered, then React hydrates): the real sign-in screen renders and a click changes state, about 0.5 s to open on Linux.
- Scripts are fetched through the policy door like any request; refusals are logged. See `docs/techdebt/script-limits.md` for what is not there yet (layout, binary bodies, import maps).
- New fixture pages `/app` and `/app.js`, and a transcript `conformance/protocol/scripts.jsonl`.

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
