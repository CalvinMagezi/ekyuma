#!/usr/bin/env python3
"""Rules for the workflow files that actionlint and zizmor do not enforce.

  permissions   every workflow declares a top-level `permissions:` that grants nothing but read.
  no-target     no `pull_request_target`: it runs with a write token on a fork's content.
  timeout       every job sets `timeout-minutes`.
  secrets       a secret is read only by the jobs listed in SECRET_JOBS.
  gate          every job of ci.yml is a need of `CI gate`, or is listed in NOT_IN_GATE.
  no-mac        no job that can hold up a merge asks for a macOS runner.
  gate-cannot-lie  no job of ci.yml sets `continue-on-error: true`.

Usage: python3 -I scripts/ci/workflow-policy.py
"""

import re
import sys
from pathlib import Path

try:
    import yaml
except ImportError:
    print("workflow-policy: PyYAML is needed (pip install pyyaml)", file=sys.stderr)
    sys.exit(2)

SECRET_JOBS = {
    ("ci.yml", "personal-data-denylist"),  # push to main only, a read-only scan
    ("personal-data-pr.yml", "scan"),  # runs main's script on the pull request's files, read as text
}
NOT_IN_GATE = {
    "ci-gate",  # the gate itself
    "release",  # runs after the gate
}


def check(path):
    wf = yaml.safe_load(path.read_text())
    name = path.name
    # YAML 1.1 reads the bare key `on` as the boolean True.
    triggers = wf.get("on", wf.get(True)) or {}
    perms = wf.get("permissions")
    if perms is None or not (perms == "read-all" or (isinstance(perms, dict) and set(perms.values()) <= {"read", "none"})):
        yield "permissions: the top level must be declared and grant read at most"
    if "pull_request_target" in triggers:
        yield "no-target: pull_request_target is not allowed"
    jobs = wf.get("jobs") or {}
    for jid, job in jobs.items():
        if "timeout-minutes" not in job:
            yield f"timeout: job {jid} has no timeout-minutes"
        if re.search(r"secrets\.(?!GITHUB_TOKEN\b)\w+", repr(job)) and (name, jid) not in SECRET_JOBS:
            yield f"secrets: job {jid} reads a secret and is not listed in SECRET_JOBS"
        if "macos" in repr(job.get("runs-on")) + repr(job.get("strategy")):
            yield f"no-mac: job {jid} waits for a macOS runner"
        if name == "ci.yml" and job.get("continue-on-error") is True:
            yield f"gate-cannot-lie: job {jid} sets continue-on-error"
    if name == "ci.yml":
        needs = (jobs.get("ci-gate") or {}).get("needs") or []
        for jid in jobs:
            if jid not in needs and jid not in NOT_IN_GATE:
                yield f"gate: job {jid} is not a need of `CI gate`, so it would not block a merge"


def main():
    files = sorted(Path(".github/workflows").glob("*.y*ml"))
    problems = [f"{f.name}: {p}" for f in files for p in check(f)]
    for p in problems:
        print(p, file=sys.stderr)
    if problems or not files:
        return 1
    print(f"workflow-policy: {len(files)} workflow files follow the policy")
    return 0


if __name__ == "__main__":
    sys.exit(main())
