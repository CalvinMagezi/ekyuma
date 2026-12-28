# Design

## The two jobs

| Job | Needs | Fits |
|---|---|---|
| An agent using the web (read, navigate, fill, act) | Cheap, fast to start, small output, safe against hostile pages, approximate rendering is fine | Ekyuma |
| A test oracle (does this behave like real users' browsers?) | Fidelity to Chromium and WebKit | Chromium and WebKit, driven through a standard tool |
| A test stage (many cheap, repeatable, reviewable runs) | Replay, fork, density, evidence a worker cannot forge, no secrets in artifacts | Ekyuma, checked against the oracle |

Ekyuma cannot be the oracle. Its value is that it can be deterministic, forkable and secret-safe in ways a
wrapped Chromium cannot, and that its differences from Chromium are findings. A host runs a flow in both
and compares.

## Layers: adopt or write

| Layer | Decision |
|---|---|
| Network, TLS, HTTP | Adopt `hyper` and `rustls`. Write the policy door: origin allowlist, budgets, SSRF protection, cookie jar, storage |
| HTML parsing | Adopt `html5ever` |
| CSS | Adopt Stylo. Do not write a cascade |
| Layout, text, paint | Adopt Taffy, Parley and Vello through Blitz. Contribute or keep a small fork |
| JavaScript | Adopt Boa behind a runtime trait. Keep QuickJS and V8 as optional swaps. A faster pure-Rust VM can replace Boa later |
| DOM, events, web APIs | Write. The long tail, guided by the specs and the web-platform tests |
| Agent layer | Write: snapshot with stable refs, typed actions, the event log, secret labels, forks, lane accounting, the tool protocol |
| CDP shim | Write, small, so existing automation tools can drive the engine |

"Pure Rust" here means pure-Rust code and crates, with two named exceptions: the assembly under the TLS
crypto library, and the operating system's windowing.

## Agent-first properties and what each needs

- **Deterministic replay.** A virtual clock, seeded randomness, network answers recorded by content, a
  logged event-loop order. Every input at the engine boundary is recorded.
- **Fork and rollback.** A single-process, single-threaded engine, so the operating system can snapshot it
  with `fork()`. Spike result: a 27 MB warm page forked in about 7 ms and cost 13 to 17 MB per lane.
  The `fork` op does this on Linux and Android: the host keeps one pipe and names a `branch` on a request,
  and the trunk passes it to that copy over a private socket. The trunk stays as it was, so going back is
  closing a branch and making another. A copy holds what is in memory and nothing else: what was sent to a
  site is sent, open sockets stay with the trunk, and the request and byte budgets are shared out, never
  doubled. `ekyuma-fork` holds the only `unsafe` code: `fork()`, made only while the process has one thread,
  and the request that a copy be killed when the trunk is. Not on macOS yet (`techdebt/branch-limits.md`).
- **Secrets as labels.** A label on a value that the network stack, the snapshot, the console and the log
  all honour. Script in the page that reads storage gets a redacted view.
- **The event log is the recording.** One typed, append-only stream; replay is a fold over it.
- **Semantic-first output.** A structured tree is the primary output; paint on request.
- **Policy in the engine.** Per-lane CPU, memory and time caps, egress through one door.
- **Sandbox-friendly.** No GPU process, no helper processes: the engine runs under an operating-system
  sandbox with no network except the policy door.

## Many lanes at once

A lane is its own process pair, so lanes share no cookies, storage or memory, and a page that ends or
holds one touches no other. Where the whole machine runs short of memory on Linux or Android, the
process that reads pages offers itself to be ended first, before its host.

Measured on Linux, 4 processors, release build, all lanes working at the same moment
(`scripts/bench.py --lanes`), memory as PSS:

| Page | 1 lane | 8 lanes | 50 lanes |
|---|---|---|---|
| Small, no scripts | 8 MB | 26 MB | 128 MB |
| 600-row table drawn by script | 25 MB, 0.3 s | 120 MB, 0.6 s | 678 MB, 4.3 s median |
| Picture of 60 styled cards | 21 MB | 62 MB | 290 MB |

On a Mac (GitHub's Apple Silicon runner, 3 processors, 7 GB), with memory as resident size added up,
which counts what processes share once for each and so reads high:

| Page | 1 lane | 8 lanes | 24 lanes | 50 lanes |
|---|---|---|---|---|
| Small, no scripts | 8 MB | 65 MB | 194 MB | 405 MB |
| 600-row table drawn by script | 32 MB, 0.2 s | 252 MB, 0.5 s | 752 MB, 1.5 s | 1.6 GB, 3.1 s median |
| Picture of 60 styled cards | 24 MB | 191 MB | 564 MB | 1.2 GB |

Nothing has been measured on a phone.

Processor time is what runs out first, not memory. The system's scheduler shares it evenly enough:
at 50 lanes the slowest was a third behind the fastest, and 8 lanes beside 16 lanes that spin for
ever were three times slower than alone and none failed. A spinning or hoarding page is ended at
`--max-request-secs` or at the memory cap.

## Files

A file (a PDF, a CSV export) is not a page. The engine does not parse or draw it: when the host asked for
downloads it keeps the bytes, within a size limit, and hands them over by number. The engine writes
nothing to disk, so no page can choose where a file lands. Reading a PDF is the host's job, in whatever
sandbox it already uses for one.

The `pdf` op saves the open page as a PDF: a screenshot of the whole page cut into A4 sheets, for
keeping a receipt or a confirmation as a document. It is a picture, so its text cannot be selected or
searched, and a page's print styles do not apply.

The engine reads no file from disk either. A file to upload is handed over by the host at `init`, with
the origins it may go to, and the agent names it. The check is made when it is attached and again when
the form is sent, like a secret's. A page's scripts get the file's name, type and size and can send it
in a `FormData`; the bytes stay in the host, which adds them to the request under the same origin
check, for files put on that page only.

## What it will not do

Tabs, sync, extensions, a password manager, a PDF reader, media, WebRTC, WebGL, print layout,
Windows builds,
stealth, and "browse the open web like Chrome". A page it cannot handle is reported as
unsupported so the host can use another browser.

## Known weak spots (measured, 2026-12-08, Linux)

- JavaScript speed. React 18 rendering a 1,000-row table: V8 17 ms, QuickJS 87 ms, Boa 0.22 about 350 ms.
  Same output. Fine for forms and dashboards, slow for heavy single-page apps. This is why the runtime is
  a trait.
- The layout stack is beta. In a headless render of a small test page, flexbox, grid, shadows and fonts
  were right, but a text input drew at the wrong width and without its placeholder.
- The renderer crates move together and break each other (the paint crate needed an older version of the
  shared render trait than the newest CPU backend). Pin every version.

## How correctness is checked

web-platform tests for the DOM, events, fetch, URL, storage and CSS; test262 for JavaScript;
html5lib-tests for parsing; and differential runs of a corpus of flows against Chromium. The passing list is
a ratchet that only grows. See `conformance/ratchet/README.md`.
