# Why this copy is here

This is `boa_engine` 0.22.0 as published (Unlicense or MIT, https://github.com/boa-dev/boa), with two
fixes.
Its tests and benchmarks are left out.

**The fault.** A class field whose initialiser wrote to the class itself stopped the whole engine:

```js
class A { id = (A.next = (A.next || 0) + 1); }
new A();
```

The engine held the constructor while it ran the field initialisers, then panicked on the write.
Angular and other libraries number their objects this way. Boa's main branch still had it on
2026-12-27.

**The fix**, marked `Ekyuma:` in `src/object/operations.rs`: `initialize_instance_elements` copies the
list of fields and private methods and lets the constructor go before running them. The format
hook also reordered one import in `jsfinalization_registry.rs`; nothing else differs.

**The second fault.** `new Date(2026, 2, 8, 6, 0)` in a zone with summer time was an hour out: a
local time was looked up in the zone's rules as though it were UTC. The fix, marked `Ekyuma:`, adds
`HostHooks::local_to_utc_offset_seconds` (`src/context/hooks.rs`) and uses it in `utc_t`
(`src/builtins/date/utils.rs`). Its test is `local_times_are_right_on_the_days_the_clocks_change`.

**When to delete it.** When a Boa release carries both fixes. Remove this folder and its
`[patch.crates-io]` line in the root `Cargo.toml`, then run the test
`a_class_field_may_write_to_its_class` in `ekyuma-script`.
