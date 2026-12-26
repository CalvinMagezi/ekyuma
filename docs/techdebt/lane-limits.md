# Lane memory cap is Linux and Android only

The worker sets `RLIMIT_CPU` everywhere it is available, `RLIMIT_AS` on Linux and `RLIMIT_DATA` on
Android. On macOS the
address-space limit is not reliably enforced, so `--max-memory-mb` is refused there instead of
pretending. The caller (HQ) must watch the worker's resident size and kill it on macOS.
Close this when the Mac measurement checkbox in `docs/ROADMAP.md` is done and a real cap is chosen.
