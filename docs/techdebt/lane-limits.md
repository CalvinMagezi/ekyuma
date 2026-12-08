# Lane memory cap is Linux only

The worker sets `RLIMIT_CPU` everywhere it is available and `RLIMIT_AS` on Linux only. On macOS the
address-space limit is not reliably enforced, so `--max-memory-mb` is refused there instead of
pretending. The caller (HQ) must watch the worker's resident size and kill it on macOS.
Close this when the Mac measurement checkbox in `docs/ROADMAP.md` is done and a real cap is chosen.
