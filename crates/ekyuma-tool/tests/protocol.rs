//! The worker as a host sees it: hygiene on the pipe, hostile input, the canary, and fifty lanes.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

struct Worker {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    seen: Vec<String>,
}

impl Worker {
    fn start(args: &[&str]) -> Worker {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ekyuma"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start the worker");
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut w = Worker {
            child,
            stdin,
            stdout,
            seen: Vec::new(),
        };
        let hello = w.read();
        assert!(hello.contains("\"hello\":\"ekyuma\""), "{hello}");
        w
    }

    fn read(&mut self) -> String {
        let mut l = String::new();
        self.stdout.read_line(&mut l).unwrap();
        let l = l.trim_end().to_owned();
        self.seen.push(l.clone());
        l
    }

    fn call(&mut self, v: Value) -> Value {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{v}").unwrap();
        stdin.flush().unwrap();
        let l = self.read();
        serde_json::from_str(&l).unwrap_or_else(|_| panic!("not JSON on stdout: {l}"))
    }

    fn text(&mut self, op: &str) -> String {
        let r = self.call(json!({"id": 1, "op": op}));
        r["result"]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{r}"))
            .to_owned()
    }

    fn finish(mut self) -> (Vec<String>, String) {
        drop(self.stdin.take());
        let mut err = String::new();
        self.child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut err)
            .unwrap();
        let _ = self.child.wait();
        (std::mem::take(&mut self.seen), err)
    }
}

fn reference(snapshot: &str, needle: &str) -> String {
    let line = snapshot
        .lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no {needle} in\n{snapshot}"));
    let start = line.rfind(" [e").unwrap() + 2;
    line[start..line.len() - 1].to_owned()
}

fn init(w: &mut Worker, base: &str, profile_origin: &str) {
    let r = w.call(json!({"id": 0, "op": "init",
        "policy": {"scope": "listed", "allow_private": [base]},
        "profiles": [{"name": "p", "origins": [profile_origin],
            "secrets": {"user": ekyuma_fixtures::USER, "pass": ekyuma_fixtures::PASSWORD}}]}));
    assert_eq!(r["ok"], true, "{r}");
}

#[test]
fn bad_input_gets_an_error_and_the_pipe_stays_clean() {
    let mut w = Worker::start(&[]);
    for line in [
        "not json",
        "[]",
        "{\"op\":\"open\"}",
        "{\"id\":7,\"op\":\"open\",\"url\":\"x\",\"extra\":1}",
        "{\"id\":8}",
    ] {
        let stdin = w.stdin.as_mut().unwrap();
        writeln!(stdin, "{line}").unwrap();
        let l = w.read();
        let v: Value = serde_json::from_str(&l).unwrap();
        assert_eq!(v["ok"], false, "{line} -> {l}");
        assert!(v["error"]["code"].as_str().is_some());
    }
    // The id is echoed when there was one.
    let stdin = w.stdin.as_mut().unwrap();
    writeln!(stdin, "{{\"id\":42,\"op\":\"nope\"}}").unwrap();
    let v: Value = serde_json::from_str(&w.read()).unwrap();
    assert_eq!(v["id"], 42);
    let (lines, err) = w.finish();
    assert!(
        lines
            .iter()
            .all(|l| serde_json::from_str::<Value>(l).is_ok())
    );
    assert_eq!(err, "");
}

#[test]
fn an_endless_line_stops_the_worker_instead_of_filling_memory() {
    // Before `init`, which carries files, a line may be far longer than after it.
    for (set_up, mib) in [(false, 17), (true, 2)] {
        let mut w = Worker::start(&[]);
        if set_up {
            let r = w.call(json!({"id": 0, "op": "init", "policy": {"scope": "listed"}}));
            assert_eq!(r["ok"], true, "{r}");
        }
        let stdin = w.stdin.as_mut().unwrap();
        let chunk = vec![b'a'; 64 * 1024];
        for _ in 0..mib * 16 {
            if stdin.write_all(&chunk).is_err() {
                break;
            }
        }
        let _ = stdin.flush();
        let l = w.read();
        assert!(l.contains("line_too_long"), "{l}");
        assert_eq!(w.read(), "", "the worker must have stopped");
    }
}

#[test]
fn the_canary_appears_nowhere_a_host_or_a_model_can_see() {
    let port = ekyuma_fixtures::start();
    let base = format!("http://127.0.0.1:{port}");
    let mut w = Worker::start(&[]);
    init(&mut w, &base, &base);
    w.call(json!({"id": 1, "op": "open", "url": format!("{base}/login")}));
    let snap = w.text("snapshot");
    let email = reference(&snap, "textbox \"Email\"");
    let pass = reference(&snap, "textbox \"Password\"");
    let go = reference(&snap, "button \"Sign in\"");

    // The first attempt types the wrong thing as plain text so the failure page echoes the body.
    w.call(json!({"id": 2, "op": "act", "action": {"type": "fill", "reference": email, "text": "someone"}}));
    w.call(json!({"id": 3, "op": "act", "action": {"type": "fill_secret", "reference": pass, "profile": "p", "secret": "pass"}}));
    let r = w.call(json!({"id": 4, "op": "act", "action": {"type": "click", "reference": go}}));
    assert_eq!(r["ok"], true, "{r}");
    let echoed = w.text("snapshot");
    assert!(
        echoed.contains("[secret:pass]"),
        "the failure page echoes the password, which must be scrubbed:\n{echoed}"
    );

    // Now sign in properly, then try every way of reading things back.
    w.call(json!({"id": 50, "op": "open", "url": format!("{base}/login")}));
    let snap = w.text("snapshot");
    let email = reference(&snap, "textbox \"Email\"");
    w.call(json!({"id": 5, "op": "act", "action": {"type": "fill_secret", "reference": email, "profile": "p", "secret": "user"}}));
    let pass = reference(&snap, "textbox \"Password\"");
    w.call(json!({"id": 6, "op": "act", "action": {"type": "fill_secret", "reference": pass, "profile": "p", "secret": "pass"}}));
    let go = reference(&snap, "button \"Sign in\"");
    w.call(json!({"id": 7, "op": "act", "action": {"type": "click", "reference": go}}));
    w.text("snapshot");
    w.text("diff");
    w.call(json!({"id": 8, "op": "log"}));
    w.call(json!({"id": 9, "op": "act", "action": {"type": "fill_secret", "reference": "e1-000000", "profile": "p", "secret": "pass"}}));
    w.call(json!({"id": 10, "op": "act", "action": {"type": "fill_secret", "reference": "e1-000000", "profile": "other", "secret": "pass"}}));
    w.call(json!({"id": 11, "op": "open", "url": format!("{base}/home?token={}", ekyuma_fixtures::PASSWORD)}));
    w.text("snapshot");
    w.call(json!({"id": 12, "op": "log"}));

    let (lines, err) = w.finish();
    let everything = format!("{}\n{err}", lines.join("\n"));
    for canary in [
        ekyuma_fixtures::PASSWORD,
        ekyuma_fixtures::USER,
        "fixture-pass",
        "fixture-user",
        "fixture-session",
    ] {
        assert!(
            !everything.contains(canary),
            "{canary} reached the output:\n{everything}"
        );
    }
    assert!(everything.contains("[secret:pass]"));
}

#[test]
fn a_secret_for_another_origin_is_never_typed_here() {
    let port = ekyuma_fixtures::start();
    let base = format!("http://127.0.0.1:{port}");
    let mut w = Worker::start(&[]);
    init(&mut w, &base, "https://staging.example.com");
    w.call(json!({"id": 1, "op": "open", "url": format!("{base}/login")}));
    let snap = w.text("snapshot");
    let pass = reference(&snap, "textbox \"Password\"");
    let r = w.call(json!({"id": 2, "op": "act", "action": {"type": "fill_secret", "reference": pass, "profile": "p", "secret": "pass"}}));
    assert_eq!(r["error"]["code"], "secret_origin", "{r}");
}

#[test]
#[cfg(target_os = "linux")]
fn fifty_lanes_fit_in_two_gigabytes() {
    let port = ekyuma_fixtures::start();
    let base = format!("http://127.0.0.1:{port}");
    let mut workers: Vec<Worker> = (0..50).map(|_| Worker::start(&[])).collect();
    for w in &mut workers {
        init(w, &base, &base);
        let r = w.call(json!({"id": 1, "op": "open", "url": format!("{base}/form")}));
        assert_eq!(r["ok"], true, "{r}");
        assert!(w.text("snapshot").contains("combobox"));
    }
    let mut total_kb = 0u64;
    for w in &workers {
        for pid in [w.child.id(), lane_of(&w.child)] {
            // The two share the program's own pages, which a plain resident size counts twice.
            let status = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).unwrap();
            let pss = status.lines().find(|l| l.starts_with("Pss:")).unwrap();
            total_kb += pss
                .split_whitespace()
                .nth(1)
                .unwrap()
                .parse::<u64>()
                .unwrap();
        }
    }
    eprintln!(
        "50 lanes: {} MB resident in total, {} MB each",
        total_kb / 1024,
        total_kb / 1024 / 50
    );
    assert!(total_kb < 2 * 1024 * 1024, "{} MB", total_kb / 1024);
}

#[test]
#[cfg(target_os = "linux")]
fn the_process_caps_are_really_set() {
    let w = Worker::start(&["--max-memory-mb", "4096", "--max-cpu-secs", "7"]);
    let limits = std::fs::read_to_string(format!("/proc/{}/limits", lane_of(&w.child))).unwrap();
    let line = |name: &str| {
        limits
            .lines()
            .find(|l| l.starts_with(name))
            .unwrap_or_default()
            .to_owned()
    };
    assert!(line("Max address space").contains("4294967296"), "{limits}");
    assert!(line("Max cpu time").contains(" 7 "), "{limits}");
}

#[test]
fn flags_are_checked() {
    for args in [["--max-cpu-secs", "nope"], ["--frobnicate", "1"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_ekyuma"))
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
    }
    let v = Command::new(env!("CARGO_BIN_EXE_ekyuma"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&v.stdout).starts_with("ekyuma "));
}

#[test]
fn sign_in_answers_in_one_word_and_shows_no_login() {
    let port = ekyuma_fixtures::start();
    let base = format!("http://127.0.0.1:{port}");
    let mut w = Worker::start(&[]);
    init(&mut w, &base, &base);
    let done = w.call(json!({"id": 1, "op": "sign_in", "url": format!("{base}/login")}));
    assert_eq!(done["result"]["outcome"], "signed_in", "{done}");
    assert_eq!(done["result"]["login"], "p");
    let none = w.call(json!({"id": 2, "op": "sign_in", "url": format!("{base}/two")}));
    assert_eq!(none["error"]["code"], "no_form", "{none}");
    let (seen, err) = w.finish();
    for text in seen.iter().chain([&err]) {
        assert!(
            !text.contains(ekyuma_fixtures::PASSWORD) && !text.contains(ekyuma_fixtures::USER),
            "{text}"
        );
    }
}

#[cfg(feature = "screenshot")]
#[test]
fn a_screenshot_is_a_png_of_the_asked_size_and_a_bad_size_is_refused() {
    use base64::Engine as _;
    let base = format!("http://127.0.0.1:{}", ekyuma_fixtures::start());
    let mut w = Worker::start(&[]);
    w.call(json!({"id": 1, "op": "init", "policy": {"scope": "listed", "allow_private": [base]}}));
    let early = w.call(json!({"id": 2, "op": "screenshot"}));
    assert_eq!(early["error"]["code"], "no_page", "{early}");
    w.call(json!({"id": 3, "op": "open", "url": format!("{base}/login")}));
    let shot = w.call(json!({"id": 4, "op": "screenshot", "width": 390, "height": 600}));
    let png = base64::engine::general_purpose::STANDARD
        .decode(
            shot["result"]["png"]
                .as_str()
                .unwrap_or_else(|| panic!("{shot}")),
        )
        .unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(png[16..24], [0, 0, 1, 134, 0, 0, 2, 88]);
    assert_eq!(shot["result"]["missing"], 0);
    let bad = w.call(json!({"id": 5, "op": "screenshot", "width": 5}));
    assert_eq!(bad["error"]["code"], "bad_size", "{bad}");
    let saved = w.call(json!({"id": 6, "op": "pdf", "width": 390}));
    let pdf = base64::engine::general_purpose::STANDARD
        .decode(
            saved["result"]["pdf"]
                .as_str()
                .unwrap_or_else(|| panic!("{saved}")),
        )
        .unwrap();
    assert!(pdf.starts_with(b"%PDF-1.5"));
    assert_eq!(saved["result"]["pages"], 1);
    assert_eq!(saved["result"]["cut"], false);
    w.finish();
}

#[test]
fn a_run_on_a_named_network_says_what_it_used_and_why_it_failed() {
    let port = ekyuma_fixtures::start();
    let base = format!("http://127.0.0.1:{port}");
    let mut w = Worker::start(&[]);
    let started = w.call(json!({"id": 0, "op": "init", "policy": {"scope": "listed", "allow_private": [base], "network": "2g"}}));
    assert_eq!(started["ok"], true, "{started}");
    let open = w.call(json!({"id": 1, "op": "open", "url": format!("{base}/login")}));
    assert!(open["result"]["data_kb"].as_u64().unwrap() >= 1, "{open}");
    assert!(
        open["result"]["network_ms"].as_u64().unwrap() >= 1_600,
        "{open}"
    );
    let cut = w.call(json!({"id": 2, "op": "network", "network": "offline"}));
    assert_eq!(cut["result"]["network"], "offline", "{cut}");
    let none = w.call(json!({"id": 3, "op": "open", "url": format!("{base}/login")}));
    assert_eq!(none["error"]["code"], "offline", "{none}");
    let bad = w.call(json!({"id": 4, "op": "network", "network": "5g"}));
    assert_eq!(bad["error"]["code"], "bad_request", "{bad}");

    let usage = w.call(json!({"id": 5, "op": "usage"}));
    let r = &usage["result"];
    assert_eq!(r["network"], "offline", "{usage}");
    assert!(r["data_kb"].as_u64().unwrap() >= 1, "{usage}");
    // Only the first left the machine.
    assert_eq!(r["requests"], 1, "{usage}");
    assert!(r["heaviest"][0]["kb"].as_u64().unwrap() >= 1, "{usage}");
    let broke = w.call(json!({"id": 6, "op": "problems"}));
    assert_eq!(
        broke["result"]["requests"][0]["error"], "refused: offline",
        "{broke}"
    );
    w.finish();
}

/// A page's script can nest far past what 8 MB of stack holds. The lane must live through it.
#[test]
fn deeply_nested_script_runs_instead_of_ending_the_lane() {
    let brackets = 600;
    let functions = 200;
    let page = format!(
        "<p id=a>a</p><p id=b>b</p><script>document.getElementById('a').textContent = String({}41 + 1{});</script><script>{}document.getElementById('b').textContent = 'deep';{}</script>",
        "(".repeat(brackets),
        ")".repeat(brackets),
        "(function(){".repeat(functions),
        "})()".repeat(functions),
    );
    let base = one_page(page);
    for args in [&[][..], &["--max-memory-mb", "2048"]] {
        if !args.is_empty() && !cfg!(target_os = "linux") {
            continue;
        }
        let mut w = Worker::start(args);
        let r = w.call(json!({"id": 0, "op": "init",
            "policy": {"scope": "listed", "allow_private": [base], "scripts": true}}));
        assert_eq!(r["ok"], true, "{r}");
        let r = w.call(json!({"id": 1, "op": "open", "url": base}));
        assert_eq!(r["ok"], true, "{r}");
        let snap = w.text("snapshot");
        assert!(snap.contains("42") && snap.contains("deep"), "{snap}");
    }
}

/// A cap too tight for the large stack keeps the small one, and the lane still works as it did.
#[test]
#[cfg(target_os = "linux")]
fn a_tightly_capped_lane_still_runs_scripts() {
    let base = one_page(
        "<p id=a>a</p><script>document.getElementById('a').textContent = 'ran';</script>"
            .to_owned(),
    );
    let mut w = Worker::start(&["--max-memory-mb", "192"]);
    w.call(json!({"id": 0, "op": "init",
        "policy": {"scope": "listed", "allow_private": [base], "scripts": true}}));
    let r = w.call(json!({"id": 1, "op": "open", "url": base}));
    assert_eq!(r["ok"], true, "{r}");
    assert!(w.text("snapshot").contains("ran"));
}

/// The process that reads the pages, which the one the host started has started.
#[cfg(target_os = "linux")]
fn lane_of(worker: &Child) -> u32 {
    let parent = worker.id().to_string();
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().parse::<u32>().ok())
        .find(|pid| {
            // "pid (name) state ppid ..."
            std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| {
                s.rsplit_once(") ")
                    .is_some_and(|(_, rest)| rest.split(' ').nth(1) == Some(parent.as_str()))
            })
        })
        .expect("a lane process")
}

/// Serves `body` to every request.
fn one_page(body: String) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    format!("http://127.0.0.1:{port}")
}

#[test]
fn the_audit_op_lists_what_cannot_be_made_out() {
    let base = format!("http://127.0.0.1:{}", ekyuma_fixtures::start());
    let mut w = Worker::start(&[]);
    let r = w.call(
        json!({"id": 1, "op": "init", "policy": {"scope": "listed", "allow_private": [base]}}),
    );
    assert_eq!(r["ok"], true, "{r}");
    let r = w.call(json!({"id": 2, "op": "audit"}));
    assert_eq!(r["ok"], false, "{r}");
    let r = w.call(json!({"id": 3, "op": "open", "url": format!("{base}/faulty")}));
    assert_eq!(r["ok"], true, "{r}");
    let r = w.call(json!({"id": 4, "op": "audit"}));
    let found = r["result"]["findings"].as_array().unwrap();
    assert!(
        found
            .iter()
            .any(|f| f["rule"] == "img-alt" && f["element"] == "<img src=\"/logo.png\">"),
        "{r}"
    );
    assert_eq!(r["result"]["left_out"], 0, "{r}");
}

#[test]
fn a_reply_lists_the_pop_ups_even_when_the_action_failed() {
    let base = one_page(
        "<input type=checkbox aria-label=Agree onclick=\"return confirm('Sure?')\">".to_owned(),
    );
    let mut w = Worker::start(&[]);
    let started = w.call(json!({"id": 0, "op": "init",
        "policy": {"scope": "listed", "allow_private": [base], "scripts": true}}));
    assert_eq!(started["ok"], true, "{started}");
    w.call(json!({"id": 1, "op": "open", "url": format!("{base}/")}));
    let snap = w.text("snapshot");
    let agree = reference(&snap, "checkbox \"Agree\"");
    let check = json!({"type": "check", "reference": agree, "checked": true});
    let refused = w.call(json!({"id": 2, "op": "act", "action": check}));
    assert_eq!(refused["error"]["code"], "not_applicable", "{refused}");
    assert_eq!(
        refused["error"]["dialogs"][0],
        json!({"kind": "confirm", "message": "Sure?", "answered": "no"}),
        "{refused}"
    );
    let done = w.call(json!({"id": 3, "op": "act", "action": check, "accept_dialogs": true}));
    assert_eq!(done["result"]["dialogs"][0]["answered"], "yes", "{done}");
    w.finish();
}

#[test]
fn a_run_can_be_given_a_time_zone() {
    let base = one_page(
        "<p id=o></p><script>document.getElementById('o').textContent = \
         'at ' + new Date('2026-03-05T14:07:00Z').toLocaleTimeString('en-GB');</script>"
            .to_owned(),
    );
    let mut w = Worker::start(&[]);
    let refused = w.call(json!({"id": 0, "op": "init",
        "policy": {"scope": "listed", "time_zone": "Nowhere/Town"}}));
    assert_eq!(refused["error"]["code"], "bad_policy", "{refused}");
    let started = w.call(json!({"id": 1, "op": "init", "policy": {"scope": "listed",
        "allow_private": [base], "scripts": true, "time_zone": "Africa/Kampala"}}));
    assert_eq!(started["ok"], true, "{started}");
    w.call(json!({"id": 2, "op": "open", "url": format!("{base}/")}));
    let snap = w.text("snapshot");
    assert!(snap.contains("at 17:07:00"), "{snap}");
    w.finish();
}

#[cfg(feature = "screenshot")]
#[test]
fn layout_is_told_and_compared_over_the_pipe_without_the_login() {
    let base = format!("http://127.0.0.1:{}", ekyuma_fixtures::start());
    let mut w = Worker::start(&[]);
    init(&mut w, &base, &base);
    let done = w.call(json!({"id": 1, "op": "sign_in", "url": format!("{base}/login")}));
    assert_eq!(done["result"]["outcome"], "signed_in", "{done}");
    let early = w.call(json!({"id": 2, "op": "layout_diff"}));
    assert_eq!(early["error"]["code"], "bad_request", "{early}");

    let first = w.call(json!({"id": 3, "op": "layout", "data": true}));
    assert_eq!(first["result"]["looks"][0]["width"], 390, "{first}");
    assert_eq!(first["result"]["looks"][1]["width"], 1280, "{first}");
    let kept = first["result"]["looks"].clone();
    for again in [
        json!({"id": 4, "op": "layout_diff"}),
        json!({"id": 5, "op": "layout_diff", "before": kept}),
    ] {
        let told = w.call(again);
        assert_eq!(told["result"]["verdict"], "same", "{told}");
        assert!(told["result"]["report"].as_str().unwrap().contains("phone"));
    }
    let resized = w.call(json!({"id": 6, "op": "window", "width": 390}));
    assert!(resized["error"].is_null(), "{resized}");
    let odd = w.call(json!({"id": 7, "op": "window", "width": 5}));
    assert_eq!(odd["error"]["code"], "bad_size", "{odd}");
    let nonsense = w.call(json!({"id": 8, "op": "layout_diff", "before": "yesterday"}));
    assert_eq!(nonsense["error"]["code"], "bad_request", "{nonsense}");

    let (seen, err) = w.finish();
    for text in seen.iter().chain([&err]) {
        assert!(
            !text.contains(ekyuma_fixtures::PASSWORD) && !text.contains(ekyuma_fixtures::USER),
            "{text}"
        );
    }
}
