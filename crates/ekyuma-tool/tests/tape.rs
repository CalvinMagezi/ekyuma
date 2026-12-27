//! A run recorded and then had again with the app gone: same pages, and nothing of the login in
//! the recording.

use std::io::{BufRead, BufReader, Lines, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

/// With the marks that each way of writing it back changes.
/// A login name that a page writes into its own form, so a played page holds its label.
const USER: &str = "sam-CANARY";
/// With the marks that each way of writing it back changes.
const PASS: &str = "pa&ss \"w~d<CANARY>";

/// An app that echoes the password it was sent, sets a session cookie, and counts its visitors.
fn app() -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut c) = conn else { return };
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                if c.read(&mut byte).unwrap_or(0) == 0 {
                    break;
                }
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0);
            let mut sent = vec![0u8; length];
            let _ = c.read_exact(&mut sent);
            let n = count.fetch_add(1, Ordering::SeqCst) + 1;
            let body = if head.starts_with("post ") {
                // As the form sent it, and as a page writes it into HTML.
                let as_html = PASS
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;")
                    .replace('"', "&quot;");
                format!(
                    "<p>you sent {}</p><input value=\"{as_html}\">",
                    String::from_utf8_lossy(&sent)
                )
            } else {
                format!(
                    "<p>visit {n}</p><form method=post action=/session>\
                     <input name=pass type=password aria-label=pass><button>Sign in</button></form>\
                     <form action=/find><input type=hidden name=u value=\"{USER}\">\
                     <button>Find me</button></form>"
                )
            };
            let _ = write!(
                c,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nSet-Cookie: sid=session-TOKEN; HttpOnly\r\n\
                 Content-Length: {}\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (port, asked)
}

struct Worker {
    child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
}

impl Worker {
    fn start(args: &[&str]) -> Self {
        Self::start_in("UTC", args)
    }

    /// On a machine set to the time zone `zone`.
    fn start_in(zone: &str, args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ekyuma"))
            .env("TZ", zone)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        lines.next();
        Self {
            child,
            stdin,
            lines,
        }
    }

    fn ask(&mut self, request: Value) -> Value {
        writeln!(self.stdin, "{request}").unwrap();
        serde_json::from_str(&self.lines.next().unwrap().unwrap()).unwrap()
    }

    fn snapshot(&mut self) -> String {
        let reply = self.ask(json!({"id":0,"op":"snapshot","max_chars":4000}));
        reply["result"]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("no snapshot: {reply}"))
            .to_owned()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The reference on the snapshot line that contains `needle`.
fn reference(text: &str, needle: &str) -> String {
    let line = text.lines().find(|l| l.contains(needle)).unwrap();
    line[line.rfind(" [e").unwrap() + 2..line.len() - 1].to_owned()
}

/// Open the app and sign in: what was seen before and after.
fn journey(args: &[&str], port: u16) -> (String, String) {
    let origin = format!("http://127.0.0.1:{port}");
    let mut w = Worker::start(args);
    let init = w.ask(json!({"id":1,"op":"init",
        "policy":{"scope":"listed","allow_private":[origin]},
        "profiles":[{"name":"app","origins":[origin],"secrets":{"user":USER,"pass":PASS}}]}));
    assert!(init.get("error").is_none(), "{init}");
    let open = w.ask(json!({"id":2,"op":"open","url":format!("{origin}/")}));
    assert!(open.get("error").is_none(), "{open}");
    let before = w.snapshot();
    let find = reference(&before, "Find me");
    let found = w.ask(json!({"id":6,"op":"act","action":{"type":"click","reference":find}}));
    assert!(found.get("error").is_none(), "{found}");
    let open = w.ask(json!({"id":7,"op":"open","url":format!("{origin}/")}));
    assert!(open.get("error").is_none(), "{open}");
    let before = w.snapshot();
    let field = reference(&before, "textbox");
    let filled = w.ask(json!({"id":3,"op":"act","action":
        {"type":"fill_secret","reference":field,"profile":"app","secret":"pass"}}));
    assert!(filled.get("error").is_none(), "{filled}");
    let button = reference(&w.snapshot(), "Sign in");
    let clicked = w.ask(json!({"id":4,"op":"act","action":{"type":"click","reference":button}}));
    assert!(clicked.get("error").is_none(), "{clicked}");
    (before, w.snapshot())
}

fn temp(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("ekyuma-{name}-{}.jsonl", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

#[test]
fn a_recorded_run_plays_again_without_the_app_and_holds_no_login() {
    let (port, asked) = app();
    let file = temp("journey");
    let path = file.to_str().unwrap();
    let first = journey(&["--record", path], port);
    assert!(first.0.contains("visit 3"), "{}", first.0);
    assert!(first.1.contains("you sent"), "{}", first.1);
    let requests = asked.load(Ordering::SeqCst);

    let kept = std::fs::read_to_string(&file).unwrap();
    assert!(!kept.contains("CANARY"), "{kept}");
    assert!(!kept.contains("session-TOKEN"), "{kept}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0);
    }

    // A worker stopped while writing leaves half a line, which is passed over.
    std::fs::write(&file, format!("{kept}{{\"method\":\"GET\",\"ur")).unwrap();
    let second = journey(&["--replay", path], port);
    assert_eq!(first, second);
    assert_eq!(
        asked.load(Ordering::SeqCst),
        requests,
        "nothing left the run"
    );

    // What was never recorded is not fetched instead.
    let mut w = Worker::start(&["--replay", path]);
    let origin = format!("http://127.0.0.1:{port}");
    w.ask(json!({"id":1,"op":"init","policy":{"scope":"listed","allow_private":[origin]}}));
    let other = w.ask(json!({"id":2,"op":"open","url":format!("{origin}/elsewhere")}));
    assert!(other.to_string().contains("no answer"), "{other}");
    assert_eq!(asked.load(Ordering::SeqCst), requests);

    // A recording is never written over.
    let status = Command::new(env!("CARGO_BIN_EXE_ekyuma"))
        .args(["--record", path])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(2));
    std::fs::remove_file(&file).unwrap();
}

/// A page that shows the time, and puts it in an address it asks for after a while.
const TIMED: &str = r#"<p id="loaded"></p><p id="later">waiting</p><script>
document.getElementById('loaded').textContent =
  'loaded at ' + Date.now() + ', hour ' + new Date().getHours();
setTimeout(async () => {
  const answer = await fetch('/data?t=' + Date.now());
  document.getElementById('later').textContent =
    'got ' + await answer.text() + ' at ' + Date.now() + ' after ' + performance.now();
}, 3000);
</script>"#;

fn timed_app() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut c) = conn else { return };
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && c.read(&mut byte).unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            let (kind, body) = if head.starts_with(b"GET /data") {
                ("text/plain", "news")
            } else {
                ("text/html", TIMED)
            };
            let _ = write!(
                c,
                "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
        }
    });
    port
}

/// Open the timed page, wait for its timer and read it, in the time zone `zone` and taking `pause`
/// between the steps.
fn timed_journey(args: &[&str], port: u16, zone: &str, pause: Duration) -> (Value, String) {
    let origin = format!("http://127.0.0.1:{port}");
    let mut w = Worker::start_in(zone, args);
    let init = w.ask(json!({"id":1,"op":"init",
        "policy":{"scope":"listed","allow_private":[origin],"scripts":true}}));
    assert!(init.get("error").is_none(), "{init}");
    thread::sleep(pause);
    let open = w.ask(json!({"id":2,"op":"open","url":format!("{origin}/")}));
    assert!(open.get("error").is_none(), "{open}");
    thread::sleep(pause);
    let waited = w.ask(json!({"id":3,"op":"wait","ms":10000}));
    (waited, w.snapshot())
}

#[test]
fn a_replay_tells_the_page_the_times_the_recording_did() {
    let port = timed_app();
    let dir = std::env::temp_dir().join(format!("ekyuma-tape-clock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("run.jsonl");
    let file = file.to_str().unwrap();

    let pause = Duration::from_millis(250);
    let recorded = timed_journey(&["--record", file], port, "UTC", pause);
    assert!(recorded.1.contains("got news at "), "{}", recorded.1);
    for (zone, pause) in [("UTC", 0), ("Asia/Kolkata", 600)] {
        let pause = Duration::from_millis(pause);
        let replayed = timed_journey(&["--replay", file], port, zone, pause);
        assert_eq!(replayed, recorded);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_lost_answer_is_recorded_and_costs_the_same_played_again() {
    let (port, asked) = app();
    let origin = format!("http://127.0.0.1:{port}");
    let file = std::env::temp_dir().join(format!("ekyuma-lossy-{}.tape", std::process::id()));
    let path = file.to_str().unwrap();
    let run = |args: &[&str]| {
        let mut w = Worker::start(args);
        w.ask(json!({"id":1,"op":"init",
            "policy":{"scope":"listed","allow_private":[origin],"network":"lossy"}}));
        for _ in 0..5 {
            w.ask(json!({"id":2,"op":"open","url":format!("{origin}/")}));
        }
        let mut used = w.ask(json!({"id":3,"op":"usage"}))["result"].clone();
        used["broke"] = w.ask(json!({"id":4,"op":"problems"}))["result"]["requests"].clone();
        used
    };
    let live = run(&["--record", path]);
    assert_eq!(asked.load(Ordering::SeqCst), 5);
    assert_eq!(live["broke"][0]["error"], "refused: answer_lost", "{live}");
    let again = run(&["--replay", path]);
    assert_eq!(asked.load(Ordering::SeqCst), 5, "a replay asks nothing");
    let _ = std::fs::remove_file(&file);
    // The time is added up as the bytes arrive, so it can round a millisecond apart.
    let mut same = again.clone();
    same["network_ms"] = live["network_ms"].clone();
    assert_eq!(live, same);
    let apart = live["network_ms"]
        .as_u64()
        .unwrap()
        .abs_diff(again["network_ms"].as_u64().unwrap());
    assert!(apart <= 10, "{live} {again}");
}

/// What the server below hands out: none of it may be in a recording.
const ISSUED: [&str; 3] = [
    "access-9f8e7d6c5b4a",
    "c2lnbmF0dXJlLWJ5dGVz",
    "sess-1a2b3c4d5e6f",
];
const JWT: &str = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJzYW0ifQ.c2lnbmF0dXJlLWJ5dGVz";

/// A page that gets tokens from its server and sends them back in addresses, as apps do.
const TOKENED: &str = r#"<p id="out">waiting</p><script>
(async () => {
  const t = await (await fetch('/token')).json();
  const sub = JSON.parse(atob(t.id_token.split('.')[1])).sub;
  const a = await (await fetch('/me?access_token=' + t.access_token)).text();
  const b = await (await fetch('/session/' + t.access_token + '/name')).text();
  document.getElementById('out').textContent = [sub, a, b].join(' ');
})();
</script>"#;

fn token_app() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut c) = conn else { return };
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && c.read(&mut byte).unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            let (kind, body) = if head.starts_with(b"GET /token") {
                let body = format!(r#"{{"access_token":"{}","id_token":"{JWT}"}}"#, ISSUED[0]);
                ("application/json", body)
            } else if head.starts_with(b"GET /me") {
                ("text/plain", "first".to_owned())
            } else if head.starts_with(b"GET /session") {
                ("text/plain", "second".to_owned())
            } else {
                ("text/html", TOKENED.to_owned())
            };
            let _ = write!(
                c,
                "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nSet-Cookie: sid={}\r\n\
                 X-CSRF-Token: {}\r\nContent-Length: {}\r\n\r\n{body}",
                ISSUED[2],
                ISSUED[2],
                body.len()
            );
        }
    });
    port
}

#[test]
fn a_recording_keeps_no_token_the_server_gave_and_still_replays() {
    let port = token_app();
    let origin = format!("http://127.0.0.1:{port}");
    let dir = std::env::temp_dir().join(format!("ekyuma-tape-tokens-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("run.jsonl");
    let file = file.to_str().unwrap();

    for args in [["--record", file], ["--replay", file]] {
        let mut w = Worker::start(&args);
        let init = w.ask(json!({"id":1,"op":"init",
            "policy":{"scope":"listed","allow_private":[origin],"scripts":true}}));
        assert!(init.get("error").is_none(), "{init}");
        let open = w.ask(json!({"id":2,"op":"open","url":format!("{origin}/")}));
        assert!(open.get("error").is_none(), "{open}");
        let seen = w.snapshot();
        assert!(seen.contains("sam first second"), "{args:?}: {seen}");
    }
    let kept = std::fs::read_to_string(file).unwrap();
    for token in ISSUED {
        assert!(!kept.contains(token), "{token} is in the recording: {kept}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Cuts off the first request for its data without a word, and answers the next.
const RETRYING: &str = r#"<p id="out">waiting</p><script>
(async () => {
  const seen = [];
  for (let tries = 0; tries < 2; tries++) {
    try { seen.push(await (await fetch('/data')).text()); }
    catch (e) { seen.push('failed (' + e.message + ')'); }
  }
  document.getElementById('out').textContent = seen.join(' then ');
})();
</script>"#;

fn cutting_app() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        let mut cut = false;
        for conn in listener.incoming() {
            let Ok(mut c) = conn else { return };
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && c.read(&mut byte).unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            let data = head.starts_with(b"GET /data");
            if data && !cut {
                cut = true;
                continue;
            }
            let (kind, body) = if data {
                ("text/plain", "news")
            } else {
                ("text/html", RETRYING)
            };
            let _ = write!(
                c,
                "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
        }
    });
    port
}

#[test]
fn a_request_that_failed_fails_the_same_way_in_a_replay() {
    let origin = format!("http://127.0.0.1:{}", cutting_app());
    // Nothing listens here.
    let gone = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port())
    };
    let dir = std::env::temp_dir().join(format!("ekyuma-tape-failed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("run.jsonl");
    let file = file.to_str().unwrap();

    let runs: Vec<(String, Value)> = [["--record", file], ["--replay", file]]
        .iter()
        .map(|args| {
            let mut w = Worker::start(args);
            let init = w.ask(json!({"id":1,"op":"init",
                "policy":{"scope":"listed","allow_private":[origin, gone],"scripts":true}}));
            assert!(init.get("error").is_none(), "{init}");
            let open = w.ask(json!({"id":2,"op":"open","url":format!("{origin}/")}));
            assert!(open.get("error").is_none(), "{open}");
            let seen = w.snapshot();
            let refused = w.ask(json!({"id":3,"op":"open","url":format!("{gone}/")}));
            (seen, refused)
        })
        .collect();
    assert!(
        runs[0].0.contains("failed (") && runs[0].0.contains("then news"),
        "{}",
        runs[0].0
    );
    assert_eq!(runs[0].1["error"]["code"], "fetch_failed", "{}", runs[0].1);
    assert_eq!(runs[1], runs[0]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A page that talks over a WebSocket, and notes what it heard and when.
const CHATTING: &str = r#"<p id="out">waiting</p><script>
const seen = [];
const show = () => { document.getElementById('out').textContent = seen.join(' | '); };
const socket = new WebSocket('ws://' + location.host + '/ws');
const say = (text) => socket.send(text);
socket.onmessage = (event) => {
  const data = event.data.startsWith('{') ? 'welcome' : event.data;
  seen.push(data + ' at ' + Date.now());
  if (data === 'welcome') say('one');
  if (data === 'you said one') setTimeout(() => say('two'), 2000);
  show();
};
socket.onclose = (event) => { seen.push('closed ' + event.code); show(); };
</script>"#;

fn frame(out: &mut impl Write, opcode: u8, payload: &[u8]) {
    let mut bytes = vec![0x80 | opcode, payload.len() as u8];
    bytes.extend_from_slice(payload);
    let _ = out.write_all(&bytes);
}

/// What the client sent next, unmasked.
fn heard(from: &mut impl Read) -> Option<Vec<u8>> {
    let mut head = [0u8; 6];
    from.read_exact(&mut head).ok()?;
    let mut payload = vec![0u8; usize::from(head[1] & 0x7f)];
    from.read_exact(&mut payload).ok()?;
    for (i, b) in payload.iter_mut().enumerate() {
        *b ^= head[2 + i % 4];
    }
    Some(payload)
}

fn chat_app() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut c) = conn else { return };
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && c.read(&mut byte).unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).into_owned();
            if !head.starts_with("GET /ws") {
                let _ = write!(
                    c,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{CHATTING}",
                    CHATTING.len()
                );
                continue;
            }
            let key = head
                .lines()
                .find_map(|l| l.strip_prefix("Sec-WebSocket-Key: "))
                .unwrap()
                .trim();
            let _ = write!(
                c,
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
                 Sec-WebSocket-Accept: {}\r\n\r\n",
                ekyuma_connect::ws_accept_key(key)
            );
            thread::spawn(move || {
                frame(
                    &mut c,
                    1,
                    format!(r#"{{"access_token":"{}"}}"#, ISSUED[0]).as_bytes(),
                );
                while let Some(said) = heard(&mut c) {
                    let said = String::from_utf8_lossy(&said).into_owned();
                    // A slow server, on the machine's clock.
                    thread::sleep(Duration::from_millis(200));
                    frame(&mut c, 1, format!("you said {said}").as_bytes());
                    if said == "two" {
                        frame(&mut c, 8, &1000u16.to_be_bytes());
                    }
                }
            });
        }
    });
    port
}

#[test]
fn a_websocket_replays_what_it_heard_and_when() {
    let origin = format!("http://127.0.0.1:{}", chat_app());
    let dir = std::env::temp_dir().join(format!("ekyuma-tape-socket-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("run.jsonl");
    let file = file.to_str().unwrap();

    let journey = |args: &[&str]| {
        let mut w = Worker::start(args);
        let init = w.ask(json!({"id":1,"op":"init",
            "policy":{"scope":"listed","allow_private":[origin],"scripts":true}}));
        assert!(init.get("error").is_none(), "{init}");
        let open = w.ask(json!({"id":2,"op":"open","url":format!("{origin}/")}));
        assert!(open.get("error").is_none(), "{open}");
        let mut seen = vec![w.snapshot()];
        for id in 3..9 {
            let waited = w.ask(json!({"id":id,"op":"wait","ms":10000}));
            assert!(waited.get("error").is_none(), "{waited}");
            seen.push(w.snapshot());
            if seen.last().unwrap().contains("closed 1000") {
                break;
            }
        }
        seen
    };
    let recorded = journey(&["--record", file]);
    let last = recorded.last().unwrap();
    for part in [
        "welcome at ",
        "you said one at ",
        "you said two at ",
        "closed 1000",
    ] {
        assert!(last.contains(part), "{recorded:#?}");
    }
    let replayed = journey(&["--replay", file]);
    assert_eq!(replayed, recorded);
    let kept = std::fs::read_to_string(file).unwrap();
    assert!(!kept.contains(ISSUED[0]), "{kept}");
    let _ = std::fs::remove_dir_all(&dir);
}
