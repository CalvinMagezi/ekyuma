# A patched copy of one Boa crate

`third_party/boa_ast` is `boa_ast` 0.22.0 with two fixes, for `this` in arrow functions inside arrow
functions and for computed class method names. Delete it when a Boa release carries the fix: `third_party/boa_ast/ABOUT-EKYUMA.md` says how.
While it is here, a new `boa_engine` version needs the copy redone or dropped.

`third_party/boa_engine` is a second copy, of `boa_engine` 0.22.0, with one fix for class fields that
write to their class. `third_party/boa_engine/ABOUT-EKYUMA.md` says how to drop it.

## Engine faults seen and not fixed

All in Boa 0.22.0, found while reviewing the fix, none to do with nesting:
`eval('arguments[0]')` and `class K { [arguments[0]]() {} }` inside a function, `super` in a class
field initializer, a tagged template on a `super` method, and a default parameter that closes over a
parameter the body declares again with `var`.

Seen in review on 2026-12-27 and not fixed, all in `boa_engine` 0.22.0. Each ends the lane, and none
is something an ordinary library does:

- A borrow held while script runs, as class fields had it: `Symbol.hasInstance` through a bound
  function, a getter that advances the array iterator reading it, and `valueOf` writing to the
  `DataView` being set.
- A buffer shrunk by `valueOf` inside `ArrayBuffer.prototype.slice` or an `Atomics` call.
- A proxy that is its own prototype overflows the stack.

Seen on 2026-12-28: a throw caught in the same long-running function, through a call that threw, does
not give its stack back until that function returns. A few thousand of them in one loop (a few
hundred for invalid dates given to `Intl`) end in "maximum stack size", and later scripts fail too.
