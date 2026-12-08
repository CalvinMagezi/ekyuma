# Dependencies

Every dependency is pinned by `Cargo.lock` (CI builds with `--locked`) and listed here with the reason
it is allowed. A new one needs a line in the same pull request. `cargo audit` runs on every pull request.

| Crate | Used by | Why |
|-------|---------|-----|
| `url` | `ekyuma-net` | WHATWG URL parsing. It also normalises decimal, hex and octal IPv4 spellings and refuses IPv6 zone ids, which the policy door relies on and tests. |
