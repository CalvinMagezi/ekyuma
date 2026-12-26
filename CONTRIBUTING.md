# Contributing

Read `CLAUDE.md` first: the rules there apply to people and to AI assistants alike.

Much of this code is written with AI assistance under human direction, and every change is reviewed
before it merges. Say in the pull request if a change was AI-assisted, and what you checked yourself.

Good first contributions: a failing web-platform test that you make pass and add to
`conformance/ratchet/passing.txt`; a bug found by comparing a page in Ekyuma and in a major browser;
a clearer error for a page the engine cannot handle.

## Guards that keep personal data out

This repository is public, so a push is publication. Install the hooks once in every clone:

```sh
./scripts/install-hooks.sh
```

| When | What it reads |
|------|---------------|
| commit | what is staged: personal data, keys, refused file types. Staged Rust files are formatted |
| commit message | the message |
| push | every commit about to leave: message, author address, file names, every added line |
| pull request | every commit it adds, its title, description and branch name, against the private list |
| push to `main` | every tracked file, against the private list |

The patterns are home folder paths, email addresses, phone numbers, private-network and Mac host names
(`scripts/personal-data-baseline.txt`) and the shapes of common keys (`scripts/secret-shapes.txt`).
Databases, logs, key files, `.env` files and photos that say where or on what they were taken are
refused outright. gitleaks reads the new commits in CI as well. Output names files and lines, never
what was found.

Names of people and companies cannot live in a public file. Put your own list, one extended regex per
line, in `~/.config/ekyuma/denylist` (or point `EKYUMA_DENYLIST` at it). The owner's list is a
repository secret, so only the two CI checks see it. A fork's pull request is not scanned against it.

Commit with a GitHub no-reply address (`git config user.email`). Use `example.com` and
`<owner>/<repo>` in docs, tests and fixtures. A made-up key in a test carries `gitleaks:allow` on its
line.

## What CI checks

`./scripts/check.sh` runs the local part. CI adds compile checks for macOS and 64-bit Android (both on
Linux, so no merge waits for a Mac runner), `cargo audit` and `cargo deny`, actionlint, zizmor and the
repository's own workflow rules. `CI gate` passes only when every job did. The conformance ratchet
(`scripts/ci/ratchet-check.sh`) fails a change that removes a line from `conformance/ratchet/passing.txt`.
