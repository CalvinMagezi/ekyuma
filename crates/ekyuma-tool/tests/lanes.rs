//! A page that ends the lane, or never gives it back, costs that page and not the run.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

struct Worker {
    child: Child,
    stdout: BufReader<ChildStdout>,
}

impl Worker {
    fn start(args: &[&str]) -> Worker {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ekyuma"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("start the worker");
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut w = Worker { child, stdout };
        assert!(w.read().contains("\"hello\":\"ekyuma\""));
        w
    }

    fn read(&mut self) -> String {
        let mut l = String::new();
        self.stdout.read_line(&mut l).unwrap();
        l
    }

    fn call(&mut self, v: Value) -> Value {
        let stdin = self.child.stdin.as_mut().unwrap();
        writeln!(stdin, "{v}").unwrap();
        stdin.flush().unwrap();
        let l = self.read();
        serde_json::from_str(&l).unwrap_or_else(|_| panic!("not a reply: {l:?}"))
    }

    /// Start a run with scripts against `base`, and say whether `/` opens and shows `fine`.
    fn init(&mut self, base: &str) {
        let r = self.call(json!({"id": 0, "op": "init",
            "policy": {"scope": "listed", "allow_private": [base], "scripts": true}}));
        assert_eq!(r["ok"], true, "{r}");
    }

    fn open(&mut self, url: &str) -> Value {
        self.call(json!({"id": "o", "op": "open", "url": url}))
    }

    fn assert_works(&mut self, base: &str) {
        let r = self.open(base);
        assert_eq!(r["ok"], true, "{r}");
        let r = self.call(json!({"id": 1, "op": "snapshot"}));
        assert!(
            r["result"]["text"].as_str().unwrap().contains("fine"),
            "{r}"
        );
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `/` is a good page. `/hang` backtracks for ever, `/memory` asks for 48 GB and `/deep` nests past
/// any stack.
fn site() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0u8; 4096];
            let n = stream.read(&mut request).unwrap_or(0);
            let request = String::from_utf8_lossy(&request[..n]).into_owned();
            let mut cookie = String::new();
            let body = match request.split(' ').nth(1) {
                Some("/hang") => "<script>/(a+)+$/.test('a'.repeat(50) + 'b')</script>".to_owned(),
                // Takes memory and keeps it, long enough to be looked at.
                Some("/hoard") => "<script>var s = 'x'; for (var i = 0; i < 28; i++) s += s; s.charCodeAt(0); /(a+)+$/.test('a'.repeat(50) + 'b')</script>".to_owned(),
                Some("/keep") => "<script>var s = 'x'; for (var i = 0; i < 28; i++) s += s; s.charCodeAt(0);</script>".to_owned(),
                Some("/memory") => "<script>'x'.repeat(2 ** 31)</script>".to_owned(),
                Some("/deep") => format!(
                    "<script>var x = {}1{};</script>",
                    "(".repeat(200_000),
                    ")".repeat(200_000)
                ),
                // Keeps a cookie and a stored value under `name`.
                Some(path) if path.starts_with("/keep-as/") => {
                    let name = &path["/keep-as/".len()..];
                    cookie = format!("Set-Cookie: who={name}; Path=/\r\n");
                    format!("<script>localStorage.setItem('who', '{name}')</script><p>kept</p>")
                }
                Some("/who") => {
                    let sent = request
                        .lines()
                        .find_map(|l| l.strip_prefix("cookie: ").or_else(|| l.strip_prefix("Cookie: ")))
                        .unwrap_or("none");
                    format!(
                        "<p>cookie {sent}</p><p id=s></p><script>document.getElementById('s').textContent = 'stored ' + localStorage.getItem('who')</script>"
                    )
                }
                _ => "<p>fine</p>".to_owned(),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n{cookie}Connection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn assert_refused(r: &Value, code: &str, says: &str) {
    assert_eq!(r["ok"], false, "{r}");
    assert_eq!(r["id"], "o", "{r}");
    assert_eq!(r["error"]["code"], code, "{r}");
    assert!(
        r["error"]["message"].as_str().unwrap().contains(says),
        "{r}"
    );
}

#[test]
fn a_page_that_nests_past_the_stack_costs_the_page_and_not_the_run() {
    let base = site();
    let mut w = Worker::start(&[]);
    w.init(&base);
    let r = w.open(&format!("{base}/deep"));
    assert_refused(&r, "page_crashed", "nested deeper");
    assert_refused(&r, "page_crashed", "started again");
    w.assert_works(&base);
}

#[test]
#[cfg(target_os = "linux")]
fn a_page_that_runs_out_of_memory_costs_the_page_and_not_the_run() {
    let base = site();
    let mut w = Worker::start(&["--max-memory-mb", "2048"]);
    w.init(&base);
    let r = w.open(&format!("{base}/memory"));
    assert_refused(&r, "page_crashed", "memory");
    w.assert_works(&base);
}

/// For a system that caps nothing itself, the lane is watched from outside.
#[test]
fn a_page_that_holds_too_much_memory_is_stopped() {
    let base = site();
    let mut w = Worker::start(&["--max-resident-mb", "200"]);
    w.init(&base);
    // One that never answers, and one that answers at once and keeps what it took.
    for page in ["/hoard", "/keep"] {
        let r = w.open(&format!("{base}{page}"));
        assert_refused(&r, "page_crashed", "memory");
        w.assert_works(&base);
    }
}

#[test]
fn a_page_that_never_finishes_is_stopped_and_only_so_often() {
    let base = site();
    let mut w = Worker::start(&["--max-request-secs", "5"]);
    w.init(&base);
    for _ in 0..3 {
        let r = w.open(&format!("{base}/hang"));
        assert_refused(&r, "page_hung", "started again");
    }
    w.assert_works(&base);
    let r = w.open(&format!("{base}/hang"));
    assert_refused(&r, "page_hung", "start a new one");
    assert_eq!(w.read(), "", "the worker must have stopped");
}

#[test]
#[cfg(target_os = "linux")]
fn a_run_whose_lane_has_gone_still_closes() {
    let base = site();
    let mut w = Worker::start(&[]);
    w.init(&base);
    let lane = lanes_of(&w.child)[0];
    let killed = Command::new("kill")
        .args(["-9", &lane.to_string()])
        .status();
    assert!(killed.unwrap().success());
    let r = w.call(json!({"id": 9, "op": "close"}));
    assert_eq!(r, json!({"id": 9, "ok": true, "result": {}}));
    assert!(w.child.wait().unwrap().success());
}

/// The same pages in a branch cost that branch and nothing else.
#[test]
#[cfg(target_os = "linux")]
fn a_page_that_ends_or_holds_a_branch_costs_only_that_branch() {
    let base = site();
    let mut w = Worker::start(&["--max-request-secs", "5"]);
    w.init(&base);
    w.assert_works(&base);
    let r = w.call(json!({"id": 3, "op": "fork", "count": 3}));
    assert_eq!(r["ok"], true, "{r}");
    for (branch, page) in [("b1", "/deep"), ("b2", "/hang")] {
        let url = format!("{base}{page}");
        let r = w.call(json!({"id": "o", "op": "open", "url": url, "branch": branch}));
        assert_refused(&r, "branch_gone", "the branch stopped");
    }
    for branch in [json!("b3"), Value::Null] {
        let mut look = json!({"id": 4, "op": "snapshot"});
        if !branch.is_null() {
            look["branch"] = branch;
        }
        let r = w.call(look);
        assert!(
            r["result"]["text"].as_str().unwrap().contains("fine"),
            "{r}"
        );
    }
}

/// A page that ends the lane must not hand out another three tries at a login.
#[test]
fn a_new_lane_gives_no_new_tries_at_a_login() {
    let base = site();
    let mut w = Worker::start(&[]);
    w.init(&base);
    let sign_in = json!({"id": 2, "op": "sign_in"});
    for _ in 0..3 {
        let r = w.call(sign_in.clone());
        assert_ne!(r["error"]["code"], "too_many_tries", "{r}");
    }
    let r = w.open(&format!("{base}/deep"));
    assert_eq!(r["error"]["code"], "page_crashed", "{r}");
    let r = w.call(sign_in);
    assert_eq!(r["error"]["code"], "too_many_tries", "{r}");
    w.assert_works(&base);
}

/// Many testers on one computer: each lane has its own cookies and storage, and a page that ends or
/// holds one lane touches no other.
#[test]
fn lanes_side_by_side_share_nothing_and_fail_alone() {
    let base = site();
    let mut lanes: Vec<Worker> = (0..4)
        .map(|_| {
            let mut w = Worker::start(&["--max-request-secs", "5"]);
            w.init(&base);
            w
        })
        .collect();
    let who = |w: &mut Worker| {
        assert_eq!(w.open(&format!("{base}/who"))["ok"], true);
        let r = w.call(json!({"id": 1, "op": "snapshot"}));
        r["result"]["text"].as_str().unwrap().to_owned()
    };
    for (i, w) in lanes.iter_mut().enumerate().take(2) {
        assert_eq!(w.open(&format!("{base}/keep-as/lane{i}"))["ok"], true);
    }
    std::thread::scope(|s| {
        let [_, _, ends, held] = &mut lanes[..] else {
            panic!("four lanes")
        };
        let base = &base;
        s.spawn(move || {
            assert_refused(&ends.open(&format!("{base}/deep")), "page_crashed", "again")
        });
        s.spawn(move || assert_refused(&held.open(&format!("{base}/hang")), "page_hung", "again"));
    });
    for (i, w) in lanes.iter_mut().enumerate() {
        let text = who(w);
        let (cookie, stored) = if i < 2 {
            (format!("cookie who=lane{i}"), format!("stored lane{i}"))
        } else {
            ("cookie none".to_owned(), "stored null".to_owned())
        };
        assert!(
            text.contains(&cookie) && text.contains(&stored),
            "{i}: {text}"
        );
    }
}

/// When the machine runs short, the system ends a lane before the process that answers the host.
#[test]
#[cfg(target_os = "linux")]
fn a_lane_is_given_up_before_its_host_when_memory_runs_short() {
    let score = |pid: u32| -> i32 {
        let read = std::fs::read_to_string(format!("/proc/{pid}/oom_score_adj")).unwrap();
        read.trim().parse().unwrap()
    };
    let w = Worker::start(&[]);
    let lane = lanes_of(&w.child)[0];
    assert!(score(lane) > score(w.child.id()) || score(w.child.id()) == 1000);
}

/// The processes `worker` has started.
#[cfg(target_os = "linux")]
fn lanes_of(worker: &Child) -> Vec<u32> {
    let parent = worker.id().to_string();
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().parse::<u32>().ok())
        .filter(|pid| {
            std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| {
                s.rsplit_once(") ")
                    .is_some_and(|(_, rest)| rest.split(' ').nth(1) == Some(parent.as_str()))
            })
        })
        .collect()
}

/// The first line carries the files a run may upload, so it may be far longer than the rest.
#[test]
fn a_long_first_line_reaches_the_lane() {
    let mut w = Worker::start(&[]);
    let stdin = w.child.stdin.as_mut().unwrap();
    let space = " ".repeat(3 << 20);
    writeln!(
        stdin,
        "{{\"id\":0,\"op\":\"init\",{space}\"policy\":{{\"scope\":\"listed\"}}}}"
    )
    .unwrap();
    let r: Value = serde_json::from_str(&w.read()).unwrap();
    assert_eq!(r["ok"], true, "{r}");
    let r = w.call(json!({"id": 1, "op": "log"}));
    assert_eq!(r["ok"], true, "{r}");
}

/// A host that kills the worker must not leave the lane running behind it.
#[test]
#[cfg(target_os = "linux")]
fn killing_the_worker_ends_a_busy_lane() {
    let base = site();
    let mut w = Worker::start(&[]);
    w.init(&base);
    let lane = lanes_of(&w.child)[0];
    let stdin = w.child.stdin.as_mut().unwrap();
    writeln!(
        stdin,
        "{}",
        json!({"id": 1, "op": "open", "url": format!("{base}/hang")})
    )
    .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    w.child.kill().unwrap();
    w.child.wait().unwrap();
    // Gone, or a zombie that nobody here has to collect.
    let running = || {
        std::fs::read_to_string(format!("/proc/{lane}/stat"))
            .is_ok_and(|s| !s.rsplit_once(") ").is_some_and(|(_, r)| r.starts_with('Z')))
    };
    for _ in 0..50 {
        if !running() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the lane was still running");
}
