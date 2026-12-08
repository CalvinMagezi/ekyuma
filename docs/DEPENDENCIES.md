# Dependencies

Every dependency is pinned by `Cargo.lock` (CI builds with `--locked`) and listed here with the reason
it is allowed. A new one needs a line in the same pull request. `cargo audit` runs on every pull request.

| Crate | Used by | Why |
|-------|---------|-----|
| `url` | `ekyuma-net` | WHATWG URL parsing. It also normalises decimal, hex and octal IPv4 spellings and refuses IPv6 zone ids, which the policy door relies on and tests. |
| `rustls` (feature `ring`, no default features) | `ekyuma-connect` | TLS in Rust. The `ring` provider avoids a C build of aws-lc; it has no post-quantum key exchange (`techdebt/tls-provider.md`). |
| `webpki-roots` | `ekyuma-connect` | The Mozilla root set as data, so two machines trust the same authorities. An owner's own authority is added explicitly. |
| `httparse` | `ekyuma-connect` | Parses the HTTP/1.1 response head. It does not read or write a socket. |
| `rcgen` (dev only) | `ekyuma-connect` tests | Makes a throwaway authority and certificate for the TLS tests. |
| `html5ever` | `ekyuma-dom` | The HTML parsing algorithm from the standard, as browsers run it. Used through its tree-builder interface into our own arena. Its cost grows faster than nesting depth, so `ekyuma-dom` refuses pages nested over 2,000 deep before parsing. |
| `encoding_rs` | `ekyuma-dom` | Character set decoding from the Encoding Standard. |
| `serde`, `serde_json` | `ekyuma-tool` | The line protocol between HQ and a lane: one JSON object per line. Typed requests, so a malformed line is a refusal, not a guess. |
| `rlimit` | `ekyuma-tool` | Sets the worker's CPU-seconds and address-space caps from inside the process before it reads a request. Memory cap is enforced on Linux only (`techdebt/lane-limits.md`). |
| `boa_engine` | `ekyuma-script` | The JavaScript engine, in Rust, with no C code. Page scripts run on it; it is the "pure Rust" answer, and the engine can be swapped behind `ekyuma-script` if it proves too slow (`ROADMAP.md`, kill criteria). It brings a large tree of crates (see `Cargo.lock`); `cargo audit` and `cargo deny` run over all of them. Measured: about 4x slower than QuickJS, 20x slower than V8 on React server rendering (`DESIGN.md`). |
