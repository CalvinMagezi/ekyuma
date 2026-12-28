#!/usr/bin/env python3
"""What a lane costs: time, CPU, peak memory and program size.

    cargo build --release -p ekyuma-tool
    python3 -I scripts/bench.py --json /tmp/before.json
    # change something, build again
    python3 -I scripts/bench.py --compare /tmp/before.json

    python3 -I scripts/bench.py --lanes 1,8,32     # many workers at once

Each run starts a fresh worker, as a host does, against pages served on loopback by this script, so
nothing leaves the machine. Times are medians of --runs runs, taken round by round. The CPU column is the worker's own
user and system time, which moves less than the wall clock on a busy machine. Peak memory is the
most the worker ever held (VmHWM on Linux, the kernel's maxrss elsewhere).

--lanes starts that many workers, has them all work at the same time on a page each, and prints what
they hold together and how evenly they were served. Memory held is PSS on Linux, which counts a page
shared by several processes once between them. Elsewhere it is resident size added up, which counts
shared pages again for each process and so reads high.

Numbers belong to the machine they were taken on: compare two builds on one machine, never two
machines. A shared machine can move by a fifth from one minute to the next: for a small change,
run the two builds in turn, twice. --worker takes a whole command, so a host's own subcommand can be measured:
--worker "hq e2e-worker". Needs Python 3.9 and nothing else.
"""

import argparse
import json
import os
import platform
import shlex
import shutil
import statistics
import subprocess
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


def page(title, body):
    return f"<!doctype html><html><head><title>{title}</title></head><body>{body}</body></html>"


ROWS = "".join(
    f"<tr><td>{i}</td><td><a href=/i/{i}>Item {i}</a></td><td>{i * 37 % 1000}</td>"
    f"<td><button>Buy</button></td></tr>"
    for i in range(3000)
)

APP = """<div id=root></div><script>
  const root = document.getElementById('root');
  let selected = -1;
  const rows = Array.from({length: 600}, (_, i) => ({id: i, name: 'Item ' + i, price: i * 37 % 1000}));
  function render() {
    root.innerHTML = '';
    const table = document.createElement('table');
    for (const r of rows) {
      const tr = document.createElement('tr');
      tr.className = r.id === selected ? 'row on' : 'row';
      for (const v of [r.id, r.name, r.price]) {
        const td = document.createElement('td');
        td.textContent = v;
        tr.appendChild(td);
      }
      const b = document.createElement('button');
      b.textContent = 'Pick ' + r.id;
      b.addEventListener('click', () => { selected = r.id; render(); });
      tr.appendChild(b);
      table.appendChild(tr);
    }
    root.appendChild(table);
  }
  render();
</script>"""

PAGES = {
    "/plain": page("Plain", "<h1>Plain</h1><p>Hello</p><a href=/plain2>Next</a>"),
    "/small": page("Small", "<h1>Small</h1><p id=o>-</p><script>document.getElementById('o').textContent='ran'</script>"),
    "/long": page("Long", f"<h1>Long</h1><table>{ROWS}</table>"),
    "/app": page("App", APP),
    "/styled": page(
        "Styled",
        "<style>body{font:14px sans-serif}.g{display:grid;grid-template-columns:repeat(4,1fr);gap:8px}"
        ".c{border:1px solid #888;border-radius:6px;padding:8px;box-shadow:0 1px 3px #0003}</style>"
        "<h1>Styled</h1><div class=g>"
        + "".join(f"<div class=c><h3>Card {i}</h3><p>Some words about card {i}.</p><button>Open</button></div>" for i in range(60))
        + "</div>",
    ),
}


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        body = PAGES.get(self.path.split("?")[0])
        data = (body or "no").encode()
        self.send_response(200 if body else 404)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *args):
        pass


class Worker:
    def __init__(self, command):
        self.started = time.perf_counter()
        self.child = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.next_id = 0
        hello = json.loads(self.child.stdout.readline() or "{}")
        if hello.get("hello") != "ekyuma":
            raise SystemExit(f"not an ekyuma worker: {command}")
        self.steps = {"start": (time.perf_counter() - self.started) * 1000}

    def call(self, label, op, **fields):
        self.next_id += 1
        line = json.dumps({"id": self.next_id, "op": op, **fields}) + "\n"
        began = time.perf_counter()
        self.child.stdin.write(line.encode())
        self.child.stdin.flush()
        reply = json.loads(self.child.stdout.readline() or "{}")
        took = (time.perf_counter() - began) * 1000
        if not reply.get("ok"):
            raise SystemExit(f"{label}: {reply.get('error', 'the worker stopped')}")
        self.steps[label] = self.steps.get(label, 0.0) + took
        return reply["result"]

    def finish(self):
        wall = (time.perf_counter() - self.started) * 1000
        peak = None
        try:
            with open(f"/proc/{self.child.pid}/status") as status:
                for line in status:
                    if line.startswith("VmHWM:"):
                        peak = int(line.split()[1]) / 1024
        except OSError:
            pass
        self.child.stdin.close()
        _, code, usage = os.wait4(self.child.pid, 0)
        self.child.returncode = code
        if peak is None:
            # Bytes on macOS, kilobytes on the other systems.
            peak = usage.ru_maxrss / (1024 * 1024 if sys.platform == "darwin" else 1024)
        cpu = (usage.ru_utime + usage.ru_stime) * 1000
        return {"wall_ms": wall, "cpu_ms": cpu, "peak_mb": peak, "steps": self.steps}


def init(w, base, scripts):
    w.call("init", "init", policy={"scope": "listed", "allow_private": [base], "scripts": scripts})


def idle(w, base):
    init(w, base, False)


def plain(w, base):
    init(w, base, False)
    w.call("open", "open", url=f"{base}/plain")
    w.call("snapshot", "snapshot")


def long_page(w, base):
    init(w, base, False)
    w.call("open", "open", url=f"{base}/long")
    w.call("snapshot", "snapshot")


def script_page(w, base):
    init(w, base, True)
    w.call("open", "open", url=f"{base}/small")
    w.call("snapshot", "snapshot")


def ten_script_pages(w, base):
    init(w, base, True)
    for i in range(10):
        w.call("open", "open", url=f"{base}/small?{i}")
    w.call("snapshot", "snapshot")


def app(w, base):
    init(w, base, True)
    w.call("open", "open", url=f"{base}/app")
    for _ in range(3):
        text = w.call("snapshot", "snapshot", max_chars=200000)["text"]
        line = next(l for l in text.splitlines() if 'button "Pick 3"' in l)
        reference = line[line.rindex(" [") + 2 : -1]
        w.call("click", "act", action={"type": "click", "reference": reference})


def screenshot(w, base):
    init(w, base, False)
    w.call("open", "open", url=f"{base}/styled")
    w.call("screenshot", "screenshot")


SCENARIOS = {
    "idle": (idle, "start and init, no page"),
    "plain": (plain, "a small page, no scripts"),
    "long": (long_page, "a 3,000 row table, no scripts"),
    "script": (script_page, "a small page with one script"),
    "script10": (ten_script_pages, "ten such pages in one lane"),
    "app": (app, "a 600 row table drawn by script, three clicks"),
    "screenshot": (screenshot, "a picture of 60 styled cards"),
}


def family(pid):
    """A process and all that came from it: the one a host starts, its lane, and any branches."""
    out = subprocess.run(["ps", "-A", "-o", "pid=,ppid="], capture_output=True, text=True).stdout
    children = {}
    for line in out.split("\n"):
        if line.strip():
            child, parent = map(int, line.split())
            children.setdefault(parent, []).append(child)
    found = [pid]
    for p in found:
        found.extend(children.get(p, []))
    return found


def held_mb(pid):
    try:
        with open(f"/proc/{pid}/smaps_rollup") as rollup:
            return next(int(line.split()[1]) for line in rollup if line.startswith("Pss:")) / 1024
    except (OSError, StopIteration):
        out = subprocess.run(["ps", "-o", "rss=", "-p", str(pid)], capture_output=True, text=True).stdout
        return int(out.strip() or 0) / 1024


class Server(ThreadingHTTPServer):
    # The default holds five waiting connections, and a sixth lane would wait a second to try again.
    request_queue_size = 128


def all_at_once(things, work):
    """Runs `work` for each thing on a thread of its own, and gives each one's time in ms."""
    took = [None] * len(things)

    def one(i):
        began = time.perf_counter()
        work(things[i])
        took[i] = (time.perf_counter() - began) * 1000

    threads = [threading.Thread(target=one, args=(i,)) for i in range(len(things))]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    if None in took:
        raise SystemExit("a lane failed")
    return took


# What each of many lanes does: the page it opens, whether scripts run, and whether it takes a picture.
LANE_PAGES = {
    "plain": ("/plain", False, False),
    "app": ("/app", True, False),
    "screenshot": ("/styled", False, True),
}


def many(command, base, count, name):
    path, scripts, picture = LANE_PAGES[name]
    workers = [Worker(command) for _ in range(count)]

    def load(w):
        w.call("open", "open", url=f"{base}{path}")
        w.call("snapshot", "snapshot", max_chars=200000)
        if picture:
            w.call("screenshot", "screenshot")

    all_at_once(workers, lambda w: init(w, base, scripts))
    took = all_at_once(workers, load)
    pids = [p for w in workers for p in family(w.child.pid)]
    total = sum(held_mb(p) for p in pids)
    for w in workers:
        w.finish()
    took.sort()
    return {
        "lanes": count,
        "processes": len(pids),
        "total_mb": round(total, 1),
        "per_lane_mb": round(total / count, 1),
        "fastest_ms": round(took[0]),
        "median_ms": round(statistics.median(took)),
        "slowest_ms": round(took[-1]),
    }


def measure(command, base, runs, only):
    names = [name for name in SCENARIOS if not only or name in only]
    samples = {name: [] for name in names}
    # Round by round rather than scenario by scenario, so a slow minute on the machine falls on all.
    for _ in range(runs):
        for name in names:
            w = Worker(command)
            SCENARIOS[name][0](w, base)
            samples[name].append(w.finish())
    results = {}
    for name, taken in samples.items():
        results[name] = {
            key: round(statistics.median(s[key] for s in taken), 1) for key in ("wall_ms", "cpu_ms", "peak_mb")
        }
        results[name]["steps"] = {
            step: round(statistics.median(s["steps"][step] for s in taken), 1) for step in taken[0]["steps"]
        }
    return results


def change(now, before):
    if not before:
        return ""
    return f" ({(now - before) / before * 100:+.0f}%)"


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument("--worker", default="target/release/ekyuma", help="the worker command")
    args.add_argument("--runs", type=int, default=7, help="runs of each scenario (default 7)")
    args.add_argument("--only", action="append", choices=list(SCENARIOS), help="one scenario; repeatable")
    args.add_argument("--lanes", help="counts of workers to run at once, such as 1,8,32")
    args.add_argument("--json", help="write the results here")
    args.add_argument("--compare", help="results from an earlier --json to show the change against")
    opts = args.parse_args()

    command = shlex.split(opts.worker)
    program = shutil.which(command[0])
    if not program:
        raise SystemExit(f"no such program: {command[0]} (cargo build --release -p ekyuma-tool)")
    command[0] = program

    server = Server(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{server.server_address[1]}"

    if opts.lanes:
        print(f"{platform.system()} {platform.machine()}, {os.cpu_count()} CPUs")
        print(f"{'page':<12}{'lanes':>6}{'procs':>7}{'all MB':>9}{'MB each':>9}{'fastest':>9}{'median':>8}{'slowest':>9}  (ms)")
        table = []
        for name in LANE_PAGES:
            for count in (int(n) for n in opts.lanes.split(",")):
                r = many(command, base, count, name)
                table.append({"page": name, **r})
                print(
                    f"{name:<12}{r['lanes']:>6}{r['processes']:>7}{r['total_mb']:>9}{r['per_lane_mb']:>9}"
                    f"{r['fastest_ms']:>9}{r['median_ms']:>8}{r['slowest_ms']:>9}"
                )
        server.shutdown()
        if opts.json:
            with open(opts.json, "w") as f:
                json.dump(table, f, indent=1)
        return

    out = {
        "machine": f"{platform.system()} {platform.machine()}, {os.cpu_count()} CPUs",
        "program_mb": round(os.path.getsize(program) / 1_000_000, 1),
        "runs": opts.runs,
        "scenarios": measure(command, base, opts.runs, opts.only),
    }
    server.shutdown()

    before = None
    if opts.compare:
        with open(opts.compare) as f:
            before = json.load(f)
        if before["machine"] != out["machine"]:
            print(f"warning: the earlier results are from another machine: {before['machine']}")

    old = before or {}
    print(out["machine"])
    print(f"program: {out['program_mb']} MB{change(out['program_mb'], old.get('program_mb'))}")
    print(f"{'scenario':<12}{'wall ms':>16}{'cpu ms':>16}{'peak MB':>16}  steps (ms)")
    for name, r in out["scenarios"].items():
        was = old.get("scenarios", {}).get(name, {})
        cells = "".join(
            f"{str(r[k]) + change(r[k], was.get(k)):>16}" for k in ("wall_ms", "cpu_ms", "peak_mb")
        )
        steps = " ".join(f"{k} {v}" for k, v in r["steps"].items())
        print(f"{name:<12}{cells}  {steps}")

    if opts.json:
        with open(opts.json, "w") as f:
            json.dump(out, f, indent=1)


if __name__ == "__main__":
    main()
