# The system caps a lane's memory on Linux and Android only

The worker sets `RLIMIT_CPU` everywhere it is available, `RLIMIT_AS` on Linux and `RLIMIT_DATA` on
Android. On macOS the address-space limit is not reliably enforced, so `--max-memory-mb` is refused
there. Instead the process the host started looks at the lane's resident size twice a second while it
answers, and once when it has, and ends it past `--max-resident-mb` (2048 on macOS unless named, off elsewhere). A page
that takes memory faster than that gets further than the cap before it is stopped, and memory the
system has compressed or swapped out is not counted. Where the size cannot be asked for, there is
no cap and nothing says so. Close this when the Mac measurement checkbox in
`docs/ROADMAP.md` is done and the figure is chosen from it.

# A page that ends its lane costs the run its state

Some pages end a process in ways nothing inside it can catch: the stack runs out, an allocation
fails, a call into the engine never comes back. So pages are read in a second process of the program,
and the one the host started answers `page_crashed` or `page_hung` (after `--max-request-secs`, 50 by
default) and starts a new lane. What that costs:

- The new lane has the run's `init` and `network`, and nothing else: no page, cookies, stored data,
  or log, and none of the files the run was handed. Its request and byte budgets start again. A run gets
  three new lanes, then ends.
- Tries at a login are counted in the lane, so a restarted run that has already asked to `sign_in`
  three times is refused a fourth.
- A request that is only slow, on a very poor connection, looks the same as one that hangs. A host
  that waits longer than 60 seconds raises `--max-request-secs`.
- A branch that hangs takes the whole lane, its other branches with it.
- A cap too tight to start a second process (about 110 MB) leaves the run unsupervised.
- A run that records or plays a recording gets none, and ends.
- A script that hangs is not stopped by itself: the whole lane is. Boa offers no way to interrupt
  one, apart from its loop and recursion limits.
- One more process per lane, a few MB.
