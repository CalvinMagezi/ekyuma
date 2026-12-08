# Page scripts: what they cannot do yet, and how they are bounded

Scripts are off unless a lane asks (`"scripts": true` in `init`). When on:

- **No wall clock budget per script.** Boa has a loop iteration limit (5,000,000) and a recursion
  limit (256), which stop `while (true) {}` and runaway recursion. Nested loops can still burn CPU for
  a long time inside those limits; the worker's `RLIMIT_CPU` is the backstop. A cooperative deadline
  needs a hook Boa does not give us yet. Close this when Boa has one, or when a real page needs it.
- **`fetch`, `XMLHttpRequest` and `WebSocket` reject.** Network for page scripts must go through the
  policy door with the lane's cookies and the secret rules; that is the next slice (E2.2), not a guess.
  Until then a single-page app that loads its data with `fetch` shows its empty shell.
- **Script files go through the door, but are GET only, no `integrity`, no `defer`/`async` ordering:**
  every script runs in document order as it is found.
- **No ES modules.** `type=module` scripts are named in the console as "unsupported" and skipped.
- **A field holding a secret reads as the empty string** to page scripts. A page that validates the
  password in script (length checks) sees an empty one. That is the price of a script never learning
  a secret; the form still sends the real value at submit, after the origin check.
- **`document.cookie` is empty and ignores writes.** The jar belongs to the session.
- **No layout.** `getBoundingClientRect`, `offsetWidth` and friends return zeros; `getComputedStyle`
  returns empty values; `IntersectionObserver` and `MutationObserver` are inert.
- **`innerHTML` scripts never run** (as in a browser); scripts added with `createElement` do.
- **One runtime per thread** (the document sits in thread-local state because Boa's native functions
  are plain function pointers and this workspace forbids `unsafe`). One lane is one process, so this
  costs nothing today. Close this if lanes ever share a process.
