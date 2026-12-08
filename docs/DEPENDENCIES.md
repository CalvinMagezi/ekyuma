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
