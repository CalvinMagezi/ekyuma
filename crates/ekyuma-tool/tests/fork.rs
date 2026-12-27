//! Branching a lane, as a host does it: one worker process on the pipe, and requests that name the
//! branch they are for.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

struct Worker {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    base: String,
    id: u64,
}

impl Worker {
    /// A worker on the fixture app. `policy` adds to the lane's policy.
    fn start(args: &[&str], policy: Value) -> Worker {
        let base = format!("http://127.0.0.1:{}", ekyuma_fixtures::start());
        let mut child = Command::new(env!("CARGO_BIN_EXE_ekyuma"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start the worker");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut w = Worker {
            child,
            stdin,
            stdout,
            base,
            id: 0,
        };
        w.read();
        let mut full = json!({"scope": "listed", "allow_private": [w.base]});
        for (k, v) in policy.as_object().unwrap() {
            full[k] = v.clone();
        }
        let base = w.base.clone();
        w.ok(
            None,
            json!({"op": "init", "policy": full, "profiles": [{"name": "p", "origins": [base],
                "secrets": {"user": ekyuma_fixtures::USER, "pass": ekyuma_fixtures::PASSWORD}}]}),
        );
        w
    }

    fn read(&mut self) -> Value {
        let mut l = String::new();
        self.stdout.read_line(&mut l).unwrap();
        serde_json::from_str(&l).unwrap_or_else(|_| panic!("not a JSON line: {l:?}"))
    }

    fn call(&mut self, branch: Option<&str>, mut request: Value) -> Value {
        self.id += 1;
        request["id"] = json!(self.id);
        if let Some(branch) = branch {
            request["branch"] = json!(branch);
        }
        writeln!(self.stdin, "{request}").unwrap();
        self.stdin.flush().unwrap();
        let reply = self.read();
        assert_eq!(reply["id"], self.id, "a reply out of step: {reply}");
        reply
    }

    fn ok(&mut self, branch: Option<&str>, request: Value) -> Value {
        let reply = self.call(branch, request);
        assert_eq!(reply["ok"], true, "{reply}");
        reply["result"].clone()
    }

    fn code(&mut self, branch: Option<&str>, request: Value) -> String {
        let reply = self.call(branch, request);
        reply["error"]["code"]
            .as_str()
            .unwrap_or_else(|| panic!("not refused: {reply}"))
            .to_owned()
    }

    fn open(&mut self, branch: Option<&str>, path: &str) -> Value {
        let url = format!("{}{path}", self.base);
        self.ok(branch, json!({"op": "open", "url": url}))
    }

    fn look(&mut self, branch: Option<&str>) -> String {
        let result = self.ok(branch, json!({"op": "snapshot"}));
        result["text"].as_str().unwrap().to_owned()
    }

    /// The reference on the snapshot line that contains `needle`.
    fn reference(&mut self, branch: Option<&str>, needle: &str) -> String {
        let page = self.look(branch);
        let line = page
            .lines()
            .find(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("no {needle} in\n{page}"));
        let start = line
            .rfind(" [e")
            .unwrap_or_else(|| panic!("no reference for {needle} in\n{page}"))
            + 2;
        line[start..line.len() - 1].to_owned()
    }

    /// Do `action` to the thing on the snapshot line that contains `needle`.
    fn act(&mut self, branch: Option<&str>, needle: &str, mut action: Value) {
        action["reference"] = json!(self.reference(branch, needle));
        self.ok(branch, json!({"op": "act", "action": action}));
    }

    fn fork(&mut self, count: u32) -> Vec<String> {
        let result = self.ok(None, json!({"op": "fork", "count": count}));
        let names = result["branches"].as_array().unwrap();
        names
            .iter()
            .map(|n| n.as_str().unwrap().to_owned())
            .collect()
    }

    /// The processes that are branches of this worker. The worker the host talks to hands the run
    /// to a lane process of its own, and that is what is copied.
    fn branch_pids(&self) -> Vec<u32> {
        let [id] = children(self.child.id())[..] else {
            panic!("the worker does not have one lane");
        };
        // The engine keeps to one thread, which is also what makes it copyable.
        let threads = std::fs::read_dir(format!("/proc/{id}/task"))
            .unwrap()
            .count();
        assert_eq!(threads, 1, "the worker has more than one thread");
        children(id)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Gone, or ended and waiting to be collected.
/// The processes the main thread of `id` has started.
fn children(id: u32) -> Vec<u32> {
    std::fs::read_to_string(format!("/proc/{id}/task/{id}/children"))
        .unwrap_or_default()
        .split_whitespace()
        .map(|p| p.parse().unwrap())
        .collect()
}

fn ended(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .map_or(true, |s| s.rsplit_once(") ").unwrap().1.starts_with('Z'))
}

fn all_end(pids: &[u32]) -> bool {
    let until = Instant::now() + Duration::from_secs(10);
    while !pids.iter().all(|p| ended(*p)) {
        if Instant::now() > until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

#[test]
fn a_half_filled_form_is_tried_several_ways_from_the_same_start() {
    let mut w = Worker::start(&[], json!({}));
    w.open(None, "/form");
    w.act(
        None,
        "A & B",
        json!({"type": "fill", "text": "shared title"}),
    );
    let save = w.reference(None, "button \"Save\"");
    let branches = w.fork(3);
    assert_eq!(branches, ["b1", "b2", "b3"]);
    let [one, two, three] = [Some("b1"), Some("b2"), Some("b3")];

    w.act(
        one,
        "line one",
        json!({"type": "fill", "text": "notes from one"}),
    );
    w.act(
        two,
        "combobox \"country\"",
        json!({"type": "select", "option": "Kenya"}),
    );
    w.act(three, "button \"Draft\"", json!({"type": "click"}));
    // A reference read on the trunk before branching means the same in each branch.
    let click_save = json!({"op": "act", "action": {"type": "click", "reference": save}});
    w.ok(one, click_save.clone());
    w.ok(two, click_save);

    let sent_by_one = w.look(one);
    assert!(sent_by_one.contains("title=shared+title"), "{sent_by_one}");
    assert!(
        sent_by_one.contains("notes=notes+from+one"),
        "{sent_by_one}"
    );
    assert!(sent_by_one.contains("country=ug"), "{sent_by_one}");
    let sent_by_two = w.look(two);
    assert!(sent_by_two.contains("notes=line+one"), "{sent_by_two}");
    assert!(sent_by_two.contains("country=ke"), "{sent_by_two}");
    assert!(w.look(three).contains("act=draft"));
    // The trunk is still on the form, as it was when it branched.
    let trunk = w.look(None);
    assert!(
        trunk.contains("shared title") && trunk.contains("line one"),
        "{trunk}"
    );
    assert!(trunk.contains("button \"Save\""), "{trunk}");
}

#[test]
fn what_scripts_hold_in_memory_is_branched_too() {
    let mut w = Worker::start(&[], json!({"scripts": true}));
    w.open(None, "/app");
    w.act(None, "Add one", json!({"type": "click"}));
    w.act(None, "Add one", json!({"type": "click"}));
    w.fork(2);
    w.act(Some("b1"), "Add one", json!({"type": "click"}));
    w.act(Some("b2"), "Add one", json!({"type": "click"}));
    w.act(Some("b2"), "Add one", json!({"type": "click"}));
    assert!(w.look(Some("b1")).contains("Count: 3"));
    assert!(w.look(Some("b2")).contains("Count: 4"));
    assert!(w.look(None).contains("Count: 2"));
    // The log goes on from the trunk's in each.
    let log = w.ok(Some("b1"), json!({"op": "log"}))["events"].to_string();
    assert!(
        log.contains("clicked 3") && !log.contains("clicked 4"),
        "{log}"
    );
    // A picture starts a thread of its own, in a branch as in the trunk.
    let picture = w.ok(
        Some("b1"),
        json!({"op": "screenshot", "width": 320, "height": 240}),
    );
    assert_eq!(picture["width"], 320);
}

#[test]
fn a_sign_in_in_one_branch_is_not_seen_by_the_others() {
    let mut w = Worker::start(&[], json!({}));
    w.open(None, "/login");
    w.fork(2);
    let one = Some("b1");
    w.act(
        one,
        "Email",
        json!({"type": "fill_secret", "profile": "p", "secret": "user"}),
    );
    w.act(
        one,
        "Password",
        json!({"type": "fill_secret", "profile": "p", "secret": "pass"}),
    );
    w.act(one, "button \"Sign in\"", json!({"type": "click"}));
    let signed_in = w.open(one, "/home");
    assert!(signed_in["url"].as_str().unwrap().ends_with("/home"));
    for other in [None, Some("b2")] {
        let turned_away = w.open(other, "/home");
        assert!(
            turned_away["url"].as_str().unwrap().ends_with("/login"),
            "{turned_away}"
        );
    }
    // One login tried from eight branches would be eight tries on the account.
    assert_eq!(w.code(one, json!({"op": "sign_in"})), "in_a_branch");
    let seen = w.look(one);
    assert!(!seen.contains(ekyuma_fixtures::PASSWORD), "{seen}");
}

#[test]
fn an_open_socket_stays_with_the_trunk() {
    let mut w = Worker::start(&[], json!({"scripts": true}));
    w.open(None, "/live");
    w.ok(None, json!({"op": "wait", "ms": 1000}));
    assert!(w.look(None).contains("got hello"));
    w.fork(1);
    let branch = w.look(Some("b1"));
    assert!(branch.contains("closed 1006"), "{branch}");
    // The trunk's connection still works, after the branch let go of it and after it has ended.
    w.ok(Some("b1"), json!({"op": "close"}));
    w.act(
        None,
        "Message",
        json!({"type": "fill", "text": "still here"}),
    );
    w.act(None, "Send", json!({"type": "click"}));
    w.ok(None, json!({"op": "wait", "ms": 1000}));
    let trunk = w.look(None);
    assert!(trunk.contains("got echo:still here"), "{trunk}");
    assert!(!trunk.contains("closed"), "{trunk}");
}

#[test]
fn branching_shares_the_request_budget_and_never_adds_to_it() {
    let mut w = Worker::start(&[], json!({"max_requests": 10}));
    w.open(None, "/two");
    w.fork(2);
    // Nine are left: three each.
    let url = format!("{}/two", w.base);
    let again = json!({"op": "open", "url": url});
    for branch in [Some("b1"), None] {
        for _ in 0..3 {
            w.ok(branch, again.clone());
        }
        assert_eq!(w.code(branch, again.clone()), "refused_request_budget");
    }
    // The other branch used none, so closing it gives the trunk its three.
    let closed = w.ok(Some("b2"), json!({"op": "close"}));
    assert_eq!(closed["returned"]["requests"], 3);
    for _ in 0..3 {
        w.ok(None, again.clone());
    }
    assert_eq!(w.code(None, again), "refused_request_budget");
}

#[test]
fn branching_shares_the_room_for_kept_files() {
    let mut w = Worker::start(&[], json!({"downloads": {"max_files": 3}}));
    w.open(None, "/two");
    w.fork(2);
    // One file each.
    let url = format!("{}/report.csv", w.base);
    let report = json!({"op": "open", "url": url});
    for branch in [Some("b1"), None] {
        let reply = w.call(branch, report.clone());
        assert_eq!(reply["downloads"][0]["file"], 1, "{reply}");
        assert_eq!(w.code(branch, report.clone()), "too_many_downloads");
    }
    let file = w.ok(Some("b1"), json!({"op": "download", "file": 1}));
    assert_eq!(file["name"], "report.csv");
    // A closed branch takes its files with it, so the room it was lent is the trunk's again.
    w.ok(Some("b1"), json!({"op": "close"}));
    w.ok(Some("b2"), json!({"op": "close"}));
    w.ok(None, report.clone());
    w.ok(None, report.clone());
    assert_eq!(w.code(None, report), "too_many_downloads");
}

#[test]
fn branches_are_named_counted_and_closed() {
    let mut w = Worker::start(&[], json!({}));
    assert_eq!(w.code(Some("b1"), json!({"op": "snapshot"})), "no_branch");
    assert_eq!(
        w.code(None, json!({"op": "fork", "count": 0})),
        "bad_request"
    );
    assert_eq!(
        w.code(None, json!({"op": "fork", "count": 9})),
        "too_many_branches"
    );
    let names = w.fork(8);
    assert_eq!(w.branch_pids().len(), 8);
    assert_eq!(w.code(None, json!({"op": "fork"})), "too_many_branches");
    assert_eq!(w.code(Some("b1"), json!({"op": "fork"})), "in_a_branch");
    assert_eq!(
        w.code(
            Some("b1"),
            json!({"op": "init", "policy": {"scope": "listed"}})
        ),
        "already_initialized"
    );
    for name in &names {
        w.ok(Some(name), json!({"op": "close"}));
    }
    assert_eq!(w.code(Some("b1"), json!({"op": "snapshot"})), "no_branch");
    assert_eq!(w.branch_pids(), Vec::<u32>::new());
    // A name is not used again.
    assert_eq!(w.fork(1), ["b9"]);
}

#[test]
fn a_branch_that_dies_takes_nothing_with_it() {
    let mut w = Worker::start(&["--max-memory-mb", "2048"], json!({}));
    w.open(None, "/two");
    w.fork(1);
    let first = w.branch_pids();
    w.fork(1);
    assert!(
        Command::new("kill")
            .args(["-9", &first[0].to_string()])
            .status()
            .unwrap()
            .success()
    );
    assert!(all_end(&first));
    assert_eq!(w.code(Some("b1"), json!({"op": "snapshot"})), "branch_gone");
    assert_eq!(w.code(Some("b1"), json!({"op": "snapshot"})), "no_branch");
    assert!(w.look(Some("b2")).contains("Two"));
    assert!(w.look(None).contains("Two"));
}

#[test]
fn no_branch_outlives_the_run() {
    // Closed by the host.
    let mut w = Worker::start(&[], json!({}));
    w.fork(3);
    let pids = w.branch_pids();
    assert_eq!(pids.len(), 3);
    w.ok(None, json!({"op": "close"}));
    assert!(all_end(&pids), "after close");
    // Killed by the host, which is what it does to a worker that takes too long.
    let mut w = Worker::start(&[], json!({}));
    w.fork(3);
    let pids = w.branch_pids();
    w.child.kill().unwrap();
    w.child.wait().unwrap();
    assert!(all_end(&pids), "after a kill");
}

#[test]
fn a_killed_run_stops_a_branch_in_the_middle_of_a_request() {
    let mut w = Worker::start(&[], json!({"scripts": true}));
    w.fork(1);
    let pids = w.branch_pids();
    // A page with a socket, then a wait that would hold the branch for half a minute.
    w.open(Some("b1"), "/live");
    w.look(Some("b1"));
    let wait = json!({"id": 99, "branch": "b1", "op": "wait", "ms": 30000});
    writeln!(w.stdin, "{wait}").unwrap();
    w.stdin.flush().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    w.child.kill().unwrap();
    w.child.wait().unwrap();
    assert!(all_end(&pids), "the branch went on by itself");
}

#[test]
fn closing_says_what_the_branch_did_and_a_misspelt_branch_closes_nothing() {
    let mut w = Worker::start(&[], json!({}));
    w.open(None, "/form");
    w.fork(1);
    w.act(Some("b1"), "button \"Save\"", json!({"type": "click"}));
    for typo in [
        json!({"op": "close", "brnach": "b1"}),
        json!({"op": "close", "branches": ["b1"]}),
    ] {
        assert_eq!(w.code(None, typo), "bad_request");
    }
    let closed = w.ok(Some("b1"), json!({"op": "close"}));
    let events = closed["events"].to_string();
    assert!(events.contains("/save"), "{events}");
    assert!(
        !events.contains("/form"),
        "only what the branch did: {events}"
    );
    w.ok(None, json!({"op": "snapshot"}));
}

#[test]
fn a_recorded_run_keeps_the_trunk_only_and_a_played_one_still_branches() {
    let dir = std::env::temp_dir().join(format!("ekyuma-fork-tape-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("run.jsonl");
    let _ = std::fs::remove_file(&file);
    let path = file.to_str().unwrap().to_owned();
    let base;
    {
        let mut w = Worker::start(&["--record", &path], json!({}));
        base = w.base.clone();
        w.open(None, "/form");
        w.fork(1);
        w.open(Some("b1"), "/two");
        w.ok(None, json!({"op": "close"}));
    }
    let tape = std::fs::read_to_string(&file).unwrap();
    assert_eq!(tape.lines().count(), 1, "{tape}");
    let mut w = Worker::start(&["--replay", &path], json!({"allow_private": [base]}));
    w.base = base;
    w.open(None, "/form");
    w.fork(2);
    w.act(
        Some("b1"),
        "line one",
        json!({"type": "fill", "text": "offline"}),
    );
    w.open(Some("b2"), "/form");
    assert!(w.look(Some("b2")).contains("line one"));
    std::fs::remove_dir_all(&dir).unwrap();
}
