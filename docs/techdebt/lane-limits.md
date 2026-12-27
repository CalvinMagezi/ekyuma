# Lane memory cap is Linux and Android only

The worker sets `RLIMIT_CPU` everywhere it is available, `RLIMIT_AS` on Linux and `RLIMIT_DATA` on
Android. On macOS the
address-space limit is not reliably enforced, so `--max-memory-mb` is refused there instead of
pretending. The caller (HQ) must watch the worker's resident size and kill it on macOS.
Close this when the Mac measurement checkbox in `docs/ROADMAP.md` is done and a real cap is chosen.

# A page that ends its lane costs the run its state

Some pages end a process in ways nothing inside it can catch: the stack runs out, an allocation
fails, a call into the engine never comes back. So pages are read in a second process of the program,
and the one the host started answers `page_crashed` or `page_hung` (after `--max-request-secs`, 50 by
default, plus the time a `wait` asks for) and starts a new lane. What that costs:

- The new lane has the run's `init` and `network`, and nothing else: no page, cookies, stored data or
  log. Its request and byte budgets start again. A run gets three new lanes, then ends.
- A run that records or plays a recording gets none, and ends.
- A script that hangs is not stopped by itself: the whole lane is. Boa offers no way to interrupt
  one, apart from its loop and recursion limits.
- One more process per lane, a few MB.
