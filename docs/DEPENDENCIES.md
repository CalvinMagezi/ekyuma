# Dependencies

Every dependency is pinned by `Cargo.lock` (CI builds with `--locked`) and listed here with the reason
it is allowed. A new one needs a line in the same pull request. `cargo audit` runs on every pull request.

| Crate | Used by | Why |
|-------|---------|-----|
| `percent-encoding` | `ekyuma-act` | Decodes the file name a site gives a download. Already in the tree under `url`. |
| `url` | `ekyuma-net` | WHATWG URL parsing. It also normalises decimal, hex and octal IPv4 spellings and refuses IPv6 zone ids, which the policy door relies on and tests. |
| `rustls` (feature `ring`, no default features) | `ekyuma-connect` | TLS in Rust. The `ring` provider avoids a C build of aws-lc; it has no post-quantum key exchange (`techdebt/tls-provider.md`). |
| `webpki-roots` | `ekyuma-connect` | The Mozilla root set as data, so two machines trust the same authorities. An owner's own authority is added explicitly. |
| `ring` | `ekyuma-script` | The digests, HMAC, PBKDF2 and signature checks behind `crypto.subtle`. Already in the tree under `rustls`. No cipher or hash is written here. |
| `jiff` | `ekyuma-script` | Time zone rules, with the database compiled in (`jiff-tzdb`) and no system zone, so a run is the same on every machine. |
| `httparse` | `ekyuma-connect` | Parses the HTTP/1.1 response head. It does not read or write a socket. |
| `rcgen` (dev only) | `ekyuma-connect` tests | Makes a throwaway authority and certificate for the TLS tests. |
| `html5ever` | `ekyuma-dom` | The HTML parsing algorithm from the standard, as browsers run it. Used through its tree-builder interface into our own arena. Its cost grows faster than nesting depth, so `ekyuma-dom` refuses pages nested over 2,000 deep before parsing. |
| `regress` | `ekyuma-dom` | Runs an input's `pattern` as a browser would, as a JavaScript regular expression. Already in the tree under `boa_engine`. |
| `encoding_rs` | `ekyuma-dom` | Character set decoding from the Encoding Standard. |
| `serde`, `serde_json` | `ekyuma-tool`, `ekyuma-render` | The line protocol between HQ and a lane: one JSON object per line. Typed requests, so a malformed line is a refusal, not a guess. A look at a page's layout travels on it, and may be handed back from an earlier run. |
| `nix` (Linux and Android only) | `ekyuma-fork` | `fork`, to branch a lane, and the safe calls to wait for a branch, end it and cut its stdin and stdout off. |
| `stacker` | `ekyuma-tool` | Gives the lane a large stack on its own thread, so deeply nested script runs and the process can still be copied. It brings `psm`, a few lines of assembly per processor. |
| `rustix` (Linux and Android only) | `ekyuma-tool`, `ekyuma-fork` | The safe call that ends a lane with the process that started it, and a branch with its trunk, without a second thread. |
| `rlimit` | `ekyuma-tool` | Sets the worker's CPU-seconds and address-space caps from inside the process before it reads a request. Memory cap is enforced on Linux only (`techdebt/lane-limits.md`). |
| `boa_engine` | `ekyuma-script` | The JavaScript engine, in Rust, with no C code. Page scripts run on it; it is the "pure Rust" answer, and the engine can be swapped behind `ekyuma-script` if it proves too slow (`ROADMAP.md`, kill criteria). It brings a large tree of crates (see `Cargo.lock`); `cargo audit` and `cargo deny` run over all of them. Measured: about 4x slower than QuickJS, 20x slower than V8 on React server rendering (`DESIGN.md`). |
| `blitz-dom`, `blitz-html`, `blitz-paint`, `blitz-traits` | `ekyuma-render` | Style (Stylo), layout (Taffy), text (Parley) and painting for screenshots, in Rust. Pinned to exactly `0.3.0-beta.6` (`techdebt/screenshot-limits.md`). |
| `anyrender`, `anyrender_vello_cpu` | `ekyuma-render` | The painter Blitz draws into, on the CPU, so no GPU or window system is needed. Versions must match the Blitz release. |
| `parley` | `ekyuma-render` | Only to hand Blitz a font collection that does not scan the machine. |
| `dejavu` | `ekyuma-render` | DejaVu Sans compiled in (free licence, Bitstream Vera derived), for the symbols and scripts Liberation lacks. |
| `pdf-substitute-fonts` | `ekyuma-render` | The Liberation 2.1.5 fonts compiled in, so text takes the width it does in Arial, Times and Courier and a picture does not depend on the machine's fonts. A small crate of font files, pinned to exactly `1.2.0`; its advance widths were compared with a Linux distribution's copy and match. The fonts are under the SIL Open Font License 1.1 (`FONTS.md`). |
| `zenith-fonts-fallback` | `ekyuma-render` | Noto subsets for Chinese, Japanese and Korean, and monochrome Noto Emoji, pinned to exactly `0.4.0`. A small, young crate of font files, taken because it is a subset of 6.5 MB where the whole families are several times that. SIL Open Font License 1.1 (`FONTS.md`). |
| `miniz_oxide` | `ekyuma-render` | Packs those faces at build time and unpacks them for a page that needs them. Already in the tree under `png`. |
| `png` | `ekyuma-render` | Writes the picture. |
| `base64` | `ekyuma-render`, `ekyuma-tool` | Reads `data:` URLs and puts the PNG on the JSON line. |
