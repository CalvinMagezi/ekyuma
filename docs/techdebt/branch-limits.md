# Branching a run: what is not copied, and where it stops

`fork` copies the engine process. Everything in its memory is in the branch, and after that neither
side can see what the other does. What is not memory is not copied.

**Not copied, by nature**

- **What a site holds.** Branches send with the same cookies, so to a site they are one visitor. A
  form sent from two branches is sent twice. A one-use token (some CSRF tokens, payment or reset
  links) works in the first branch to use it and fails in the others. A step one branch takes on the
  site is there for the rest.
- **Values a page made before branching**, and what it makes next. `Math.random` and
  `crypto.randomUUID` carry on from the same state, so two branches can produce the same "unique" id. A
  site that drops a repeated id as a resend would then keep only the first branch's submission.
- **Open WebSockets** stay with the trunk. A branch's page is told its connection was lost (code 1006)
  and may open its own, as it would after a dropped connection.
- **A recording** (`--record`) holds the trunk's answers only, so a replay cannot give a branch what it
  fetched while recording. Each branch writing its own file would close this.

- **What branches spent, in the trunk's `usage`.** A branch's `usage` counts the run up to the fork and
  its own requests since. The trunk's counts the trunk only, so ask each branch before closing it when
  the data cost of the whole run matters.
- **Branches, when the trunk's own page ends or holds the lane.** The worker starts a new lane, and
  every branch goes with the old one. A branch's page that does the same costs that branch only.
- **The log of a branch that dies.** `close` answers with what the branch did, but a branch that stops
  by a limit or a fault takes its log with it, although what it sent was sent. Read `log` as you go
  where that matters.

**Shared out**

- The request and byte budgets left are divided among the trunk and the new branches, and closing a
  branch gives back what it did not use. A branch that dies keeps its share. The time budget is one
  deadline for all.
- The room for kept files (`downloads`) is divided the same way. Closing a branch, or losing it, frees
  its whole share, because its files go with it: fetch a file with `download` before closing the branch
  that holds it.
- The CPU and memory limits are per process: each branch gets the same memory limit and a fresh CPU
  allowance. Memory is shared until written, so the usual cost is far below the limit, but the worst case
  is nine lanes' worth. A run holds 8 branches at a time and makes 32 in all.

**Left out for now**

- **macOS.** A copied process there may not safely call the system libraries, name lookup among them,
  and there is no `/proc` to check for other threads. `fork` answers `fork_unsupported`. To close: on a
  real Mac, check the thread count through the system and show that a branch can look up names, or
  have branches ask the trunk to do it.
- A branch cannot be branched. Branch the trunk again, or ask for this when a flow needs it.
- A branch cannot `sign_in`, because the three-try limit is counted per copy and branches would
  multiply it. Sign in on the trunk first. Typing a login with `fill_secret` still works.
- A branch ends with `std::process::exit`, which runs the host program's exit handlers once per branch.
  The `ekyuma` binary has none. A host that does would need the branch to end without them.
- The `fork` op has no recorded transcript in `conformance/protocol/`, because the host replays those
  on macOS too. `crates/ekyuma-tool/tests/fork.rs` holds the shape.
