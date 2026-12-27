# There is no `Temporal`

Boa's `temporal` feature is off: its code and time zone data cost a megabyte of program. Pages see no
`Temporal` and no `Date.prototype.toTemporalInstant`, so one that uses them without bringing a
polyfill fails. Turn the feature back on in `crates/ekyuma-script/Cargo.toml` if a real page needs it.
