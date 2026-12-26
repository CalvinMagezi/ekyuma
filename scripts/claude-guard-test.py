#!/usr/bin/env python3
"""The guard for AI sessions refuses what skips a hook or force pushes, and nothing else."""
import importlib.util
import sys
from pathlib import Path

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("guard", Path(__file__).with_name("claude-guard.py"))
guard = importlib.util.module_from_spec(spec)
spec.loader.exec_module(guard)

REFUSE = [
    "git commit --no-verify -m x",
    "git commit -anm x",
    "git push --no-verify",
    "git push -f origin main",
    "git push --force-with-lease",
    "git push origin +main",
    "cd x && git -C y push --mirror",
    "git -c core.hooksPath=/dev/null commit -m x",
]
ALLOW = [
    "git commit -am 'a message that says --no-verify'",
    "git push -u origin topic",
    "git status; echo -n x",
    "git log -n 5",
]
wrong = [c for c in REFUSE if not guard.refused(c)] + [c for c in ALLOW if guard.refused(c)]
for c in wrong:
    print("FAIL:", c)
print("claude-guard-test:", "failed" if wrong else "ok")
raise SystemExit(1 if wrong else 0)
