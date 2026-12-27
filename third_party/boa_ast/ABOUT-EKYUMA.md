# Why this copy is here

This is `boa_ast` 0.22.0 as published (Unlicense or MIT, https://github.com/boa-dev/boa), with three fixes.
Its tests are left out.

**The fault.** An arrow function inside another arrow function lost the `this` of the method around
them, when the outer arrow did not use `this` itself. `list.map((row) => row.cells.map((c) => this.draw(c)))`
threw "not a callable function", or read `undefined` without a word.

**The fix**, marked `Ekyuma:` in `src/scope.rs` and `src/scope_analyzer.rs`: the search for the
function whose `this` is captured passes over arrow functions, which have none of their own.

**A second fix**, also marked: a computed class method name (`class K { [key]() {} }`) was left out
of the same analysis, so `key` read as `undefined` or as not defined.

**A third fix**, also marked: the analysis did not carry strictness from a function or a class into
what is inside it. With `annex-b` on, a function declared in a block of such code got an outer
binding that nothing ever filled, and a call to the same name threw `access of uninitialized
binding`. The test is `a_function_in_a_block_of_strict_code_stays_in_the_block`.

**When to delete it.** When a Boa release carries the fix (upstream pull request 5691 was open on
2026-12-26). Check all three fixes, then remove this folder and the `[patch.crates-io]` entry in the root `Cargo.toml`, then run the
test `an_arrow_in_an_arrow_keeps_the_methods_this` in `ekyuma-script`.
