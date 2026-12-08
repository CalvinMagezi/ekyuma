# Contributing

Read `CLAUDE.md` first: the rules there apply to people and to AI assistants alike.

Much of this code is written with AI assistance under human direction, and every change is reviewed
before it merges. Say in the pull request if a change was AI-assisted, and what you checked yourself.

Good first contributions: a failing web-platform test that you make pass and add to
`conformance/ratchet/passing.txt`; a bug found by comparing a page in Ekyuma and in a major browser;
a clearer error for a page the engine cannot handle.

## Guards that keep personal data out

CI refuses a change that carries personal data, and these run on every pull request:

- `scripts/personal-data-scan.sh` checks tracked files against `scripts/personal-data-baseline.txt`
  (home paths, email addresses, private-network host names). Run it before you push. The owner also
  keeps a private denylist of names and hosts as a repository secret; it is checked on every pull
  request from `personal-data-pr.yml` and on every push to `main`. Output names files and lines,
  never the matched text.
- `scripts/ci/commit-identity-check.sh` fails a commit whose author or committer address is not a
  GitHub or Anthropic no-reply address. Set one with `git config user.email` before you commit.
- gitleaks scans new commits for keys and tokens.
- actionlint and zizmor lint the workflows; actions are pinned to a commit.

Use `example.com` and `<owner>/<repo>` in docs, tests and fixtures. The conformance ratchet
(`scripts/ci/ratchet-check.sh`) fails a change that removes a line from `conformance/ratchet/passing.txt`.
