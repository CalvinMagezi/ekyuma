# Why this copy is here

This is `boa_engine` 0.22.0 as published (Unlicense or MIT, https://github.com/boa-dev/boa), with one fix.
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

**When to delete it.** When a Boa release carries the fix. Remove this folder and its
`[patch.crates-io]` line in the root `Cargo.toml`, then run the test
`a_class_field_may_write_to_its_class` in `ekyuma-script`.
