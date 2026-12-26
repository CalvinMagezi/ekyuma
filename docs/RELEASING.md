# Releasing, and how HQ takes a version

Ekyuma is built from source by the program that uses it. HQ does not download a binary: it depends on a
tagged commit of this repository, builds it into its own binary, and the lock file records the exact
commit. Improving Ekyuma then means: merge here, release, raise one line in HQ.

## Making a version

1. A pull request raises `version` under `[workspace.package]` in `Cargo.toml` and adds a section
   `## X.Y.Z` to `CHANGELOG.md`. CI refuses a version with no notes (`scripts/ci/release-notes.sh`).
2. The pull request merges like any other: every check passes, including the personal-data scans.
3. On the push to `main`, the `release` job in `ci.yml` runs after the `CI gate` passed. If `vX.Y.Z` does
   not exist yet it tags that exact commit and publishes a GitHub release with the changelog section,
   a source tarball and `SHA256SUMS`. If the tag exists it does nothing, so a re-run is safe.
4. Nothing else tags. Version `0.0.0` is never released.

Versioning is semver. While the major is 0, a breaking change to the tool protocol or to a public type
raises the minor; anything else raises the patch. A release is never edited or deleted afterwards: fix
forward with the next patch. Ask the owner to protect `v*` tags so they cannot be moved.

## How HQ takes it

HQ depends on the tool crate by tag:

```toml
ekyuma-tool = { git = "https://github.com/CalvinMagezi/ekyuma", tag = "v0.1.0" }
```

HQ runs the worker as a hidden subcommand of its own binary that calls `ekyuma_tool::run_worker`, so there is no second binary to install or keep in step. `Cargo.lock` then pins the commit, and HQ builds with `--locked`. Updating the engine is a one-line pull
request in HQ (new tag, `cargo update -p ekyuma-tool`) that runs HQ's own gates plus the checks below.

What crosses the line between the two programs is only the tool protocol, so a version bump cannot change
HQ's behaviour in ways its tests do not see:

- The tool speaks JSON lines on stdio (`open`, `snapshot`, `act`, `log`, `close`). Its first message
  carries `protocol: N`. HQ refuses to start a worker whose `N` it does not know.
- `conformance/protocol/` (added with the tool crate) holds recorded transcripts. HQ replays them against
  the engine it just built, and Ekyuma's own CI replays the same files, so a protocol change fails here
  first.
- Secrets never cross: HQ sends profile names, the engine labels values, and the canary test runs in both
  repositories against the built worker.
- A version is promoted in HQ only after the engine's replay of HQ's recorded runs shows no new
  divergence from the previous version (the differential check from the design).

## The first version worth taking

`v0.1.0` is the smallest engine HQ can start using, so the update loop begins early and every later
version is an upgrade, not a first integration:

- Fetch under the policy door, parse with html5ever, and a semantic snapshot with stable references. No
  layout and no page scripts: a snapshot needs the DOM, not pixels.
- Click a link, fill and submit a form, a cookie jar per lane, the event log, secrets as labels.
- The stdio tool and its protocol fixtures, and the canary test.

That covers server-rendered pages and forms. HQ's own web app needs page scripts, so it stays on the
Chromium lane until the script stages land (see `ROADMAP.md`); the `e2e` tool already takes
`engine: own | chromium | both`, so the same flow moves over when the engine can run it.

## What a person has to do once

- Add the `PERSONAL_DENYLIST` repository secret and require the `CI gate` and
  `Personal-data scan (private denylist, PR)` checks on `main`.
- Protect `v*` tags with a ruleset (restrict updates and deletions), and turn on secret scanning with push
  protection.
