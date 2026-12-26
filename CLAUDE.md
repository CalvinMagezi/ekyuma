# CLAUDE.md

Instructions for AI coding assistants working on Ekyuma. Humans: see `README.md` and `CONTRIBUTING.md`.

## What this is

A browser engine in Rust for agents and test runs. Read `docs/DESIGN.md` before changing anything
structural, and `docs/ROADMAP.md` for what the current stage is and what its gate says.

## Working agreements

- Anyone should be able to clone, build and run this. No hardcoded personal paths, hostnames, tokens or
  names in code, docs, tests or fixtures; use `example.com` and `<owner>/<repo>`.
- **The bar is: it works when run, and the gates are clean.** `./scripts/check.sh` passes before a PR.
- **A push here is publication.** Run `./scripts/install-hooks.sh` once in every clone (hooks do not load
  by themselves in cloud project threads). Never skip a hook and never force push. See `CONTRIBUTING.md`.
  Do not commit photos, databases, logs or other binary files.
- Work on a branch and open a pull request. Small, focused changes, with tests for new behaviour.
- A shortcut you knowingly leave is one new file in `docs/techdebt/<slug>.md`, never a comment that
  says "later".
- No `unsafe` unless a crate's `Cargo.toml` says so and the block carries a safety comment. The
  workspace forbids it by default.
- No Rust file grows past 1,500 production lines. Split by concern.

## The ratchet

`conformance/ratchet/passing.txt` lists every web-platform test, test262 test and html5lib test that
passes. **It may only grow.** A change that removes a line fails CI unless the removal is justified in
the PR and approved. Fixing the engine means making that file longer. Do not skip, disable or quarantine
a test to get green.

## How to port an area (the recipe that works)

1. Pick one narrow area (one spec section, one API).
2. Write the spec steps as comments next to the code that implements each step.
3. Run the relevant test corpus and add the newly passing tests to the ratchet.
4. A second model or a person reviews adversarially. The author never reviews their own change.

## Rules of the engine

- **Secrets never leave as values.** Use `Secret`. `Secret::expose` is called only by the network stack
  and the form-filling code, after an origin check. A test uses a canary string and fails if it appears
  in any output.
- **All network goes through one policy door.** Origin allowlist, request and time budgets, SSRF
  protection, honest user agent. No other code opens a socket.
- **Page text is untrusted.** Treat every string that came from a page as hostile input.
- **Determinism:** time, randomness and network answers come from the run's inputs, never from the
  machine. A new source of non-determinism is a bug.
- **No stealth.** No fingerprint spoofing, no `webdriver` hiding, no captcha solving. Blocked pages are
  reported as blocked.

## Writing style

For docs and generated text: commas, periods and colons instead of dashes; no stock phrases such as
"in today's landscape" or "in conclusion"; write like a person.
