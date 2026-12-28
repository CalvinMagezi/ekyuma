# Ekyuma

A small browser engine in Rust, built for software agents to drive and for test runs to trust.

Ekyuma is not a browser for people. It does not try to replace Chrome or Safari, and it has no tabs,
extensions or sync. It is an engine that an agent (or a test runner) can load a page into, read as
structure instead of pixels, act on with typed actions, record exactly, replay exactly, and fork.

Status: early. It reads and acts on pages, runs their scripts with gaps, and draws screenshots approximately. See [docs/ROADMAP.md](docs/ROADMAP.md) for the stages and the
gate each one must pass, and [docs/DESIGN.md](docs/DESIGN.md) for why it is built this way.

## What makes it different

- **Deterministic by construction.** A virtual clock, seeded randomness and recorded network answers,
  so the same run can be replayed byte for byte.
- **Forkable.** One process per page, so a signed-in page can be forked into many lanes with the
  operating system's copy-on-write, and rolled back after a risky step.
- **Secrets as labels.** A secret can be used inside the engine and can never appear in a snapshot, log,
  trace or agent result. Enforced in the engine, not by convention.
- **The event log is the recording.** One typed, append-only stream per page. No trace-file conversion.
- **Semantic first.** The primary output is a structured tree with stable element references. Painting
  is optional and on request.
- **Honest.** A truthful user agent, no fingerprint spoofing, no bot-challenge evasion, no telemetry.
  Pages it cannot handle are reported as unsupported, not faked.

## Testing a web app

`ekyuma check flow.json` walks your app by the names on the screen and says pass, or why not: what was
looked for, what was near, the page as it was, and the errors and failed requests on the way.
One file can play several people at once, each with their own login and browser, and have one wait
for what another did.
[docs/TESTING_A_WEB_APP.md](docs/TESTING_A_WEB_APP.md) has the file format.

## Record and replay

`ekyuma --record run.jsonl` keeps what a run is answered, and `ekyuma --replay run.jsonl` runs the same
requests against it with no network. What the file holds and leaves out is in
[docs/techdebt/replay-limits.md](docs/techdebt/replay-limits.md).

## Branching a run

`{"op":"fork","count":3}` answers with three branch names. Add `"branch":"b1"` to any later request to
send it to that copy, which starts with the page as it stood: what was typed, what scripts hold in
memory, cookies and storage. `{"op":"close","branch":"b1"}` ends one. Linux and Android. What is not
copied is in [docs/techdebt/branch-limits.md](docs/techdebt/branch-limits.md).

## Why is this app slow?

`{"op":"speed"}` visits the open page as a first-time visitor and says what it weighs, what holds
back the first paint, what to fix, how long it would take on 3g and 2g, and what changed since an
earlier look. See [docs/SPEED.md](docs/SPEED.md).

## Catching visual changes

`{"op":"layout"}` looks at the open page at phone and wide widths (390 and 1280, or `widths`) and says
in plain words what is wrong with how it sits: things drawn over each other, cut off, past the edge,
words too long for their button, or a page that scrolls sideways. Change the page, then `{"op":"layout_diff"}` says what broke, what
changed and what was put right:

```text
At 390 wide (phone):
  Broke:
  - The button "Attach" and the field "Message" overlap.
  Changed:
  - The field "Message" moved 40px left.
```

`verdict` is `same`, `changed` or `broke`. To compare across runs or deployments, ask `layout` for
`"data": true`, keep its `looks`, and hand them back as `before`. `{"op":"window","width":390}` (or
`window` in `init`) sets the size scripts and `@media` see, and tells an open page. Pixels are not
compared, and what a phone look leaves out is in
[docs/techdebt/layout-compare-limits.md](docs/techdebt/layout-compare-limits.md).

## What it is built on

Mature pure-Rust crates where they exist (html5ever, Stylo, Taffy, Parley, Vello through Blitz, Boa for
JavaScript behind a swappable runtime trait), and its own code for the engine core, the DOM and web
APIs, and the agent layer. The check on correctness is the web-platform tests, test262, and
differential runs against Chromium.

## Build

```
cargo test --workspace
```

To send changes, run `./scripts/install-hooks.sh` once in your clone and `./scripts/check.sh` before a
pull request. The repository is public, so the hooks stop personal data before a push.
[CONTRIBUTING.md](CONTRIBUTING.md) says what they read.

## Licence

MIT or Apache-2.0, at your option.
