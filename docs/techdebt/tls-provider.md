# TLS crypto provider has no post-quantum key exchange

`ekyuma-connect` builds its rustls config on the `ring` provider through `default_provider()`, which
rustls deprecated in 0.23.48 because it lacks post-quantum key exchange. A server that requires it would
fail to connect. The replacement providers are `aws-lc-rs` (C code, a heavier build) or a pure-Rust one
once it is mature. Revisit when the first real target needs it, or at the next rustls minor.
