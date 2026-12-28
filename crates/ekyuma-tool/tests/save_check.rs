//! A run of the worker saved as a check: it runs again, it still finds its way after the page has
//! changed, and it holds nothing that was typed or that belongs to anyone.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

struct Worker {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    base: String,
}

impl Worker {
    fn start() -> Worker {
        Worker::start_in(None)
    }

    fn start_in(time_zone: Option<&str>) -> Worker {
        Worker::in_zone_on(ekyuma_fixtures::start(), time_zone)
    }

    /// A worker that may reach the app on `port` of this machine.
    fn on(port: u16) -> Worker {
        Worker::in_zone_on(port, None)
    }

    fn in_zone_on(port: u16, time_zone: Option<&str>) -> Worker {
        let base = format!("http://127.0.0.1:{port}");
        let mut child = Command::new(env!("CARGO_BIN_EXE_ekyuma"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start the worker");
        let stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        stdout.read_line(&mut String::new()).unwrap();
        let mut w = Worker {
            child,
            stdin,
            stdout,
            base,
        };
        let base = w.base.clone();
        let mut policy = json!({"scope": "listed", "allow_private": [base], "scripts": true});
        if let Some(zone) = time_zone {
            policy["time_zone"] = json!(zone);
        }
        w.ok(json!({"op": "init",
            "policy": policy,
            "profiles": [{"name": "test", "origins": [base],
                "secrets": {"user": ekyuma_fixtures::USER, "pass": ekyuma_fixtures::PASSWORD}}]}));
        w
    }

    fn call(&mut self, request: Value) -> Value {
        writeln!(self.stdin, "{request}").unwrap();
        self.stdin.flush().unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn ok(&mut self, request: Value) -> Value {
        let reply = self.call(request.clone());
        assert_eq!(reply["ok"], true, "{request} got {reply}");
        reply["result"].clone()
    }

    fn open(&mut self, path: &str) {
        let url = format!("{}{path}", self.base);
        self.ok(json!({"op": "open", "url": url}));
    }

    /// Act on the thing whose snapshot line has `needle`, the `nth` such line from 0.
    fn act(&mut self, needle: &str, nth: usize, mut action: Value) {
        let text = self.ok(json!({"op": "snapshot"}))["text"]
            .as_str()
            .unwrap()
            .to_owned();
        let line = text
            .lines()
            .filter(|l| l.contains(needle) && l.contains(" [e"))
            .nth(nth)
            .unwrap_or_else(|| panic!("no {needle} in\n{text}"));
        let start = line.rfind(" [e").unwrap() + 2;
        action["reference"] = json!(line[start..line.len() - 1]);
        self.ok(json!({"op": "act", "action": action}));
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Run a saved check with `ekyuma check`, as anyone would.
fn run(name: &str, check: &Value) -> (i32, String) {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("saved");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.json"));
    std::fs::write(&path, check.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ekyuma"))
        .args(["check", path.to_str().unwrap()])
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr),
    )
}

/// The same check against the app as it looks after it has changed.
fn moved(check: &Value) -> Value {
    let text = check.to_string().replace("\"/rows\"", "\"/rows-later\"");
    serde_json::from_str(&text).unwrap()
}

#[test]
fn a_forced_action_is_saved_as_forced() {
    let page = r#"<!doctype html><title>t</title><h1>Cart</h1>
        <div style="pointer-events:none"><button onclick="document.querySelector('h1')
        .textContent='Paid'">Pay</button></div>"#;
    let port = ekyuma_fixtures::serve_pages(vec![("/cart".to_owned(), page.to_owned())]);
    let mut w = Worker::on(port);
    w.open("/cart");
    let text = w.ok(json!({"op": "snapshot"}))["text"]
        .as_str()
        .unwrap()
        .to_owned();
    let line = text.lines().find(|l| l.contains("button \"Pay\"")).unwrap();
    let start = line.rfind(" [e").unwrap() + 2;
    let reference = &line[start..line.len() - 1];
    w.ok(json!({"op": "act", "force": true,
        "action": {"type": "click", "reference": reference}}));
    let saved = w.ok(json!({"op": "save_check", "name": "pay",
        "expect": [{"expect_text": "Paid"}]}));
    let check = &saved["check"];
    assert_eq!(check["steps"][1]["force"], true, "{saved}");
    let (code, said) = run("forced", check);
    assert_eq!(code, 0, "{said}");
}

#[test]
fn a_saved_run_passes_again_and_after_the_page_has_changed() {
    let mut w = Worker::start();
    w.open("/rows");
    w.act("button \"Done\"", 1, json!({"type": "click"}));
    let saved = w.ok(json!({"op": "save_check", "name": "finish a task",
        "expect": [{"expect_text": "Finished: Call the bank"}]}));
    let check = &saved["check"];
    assert_eq!(saved["now"][0]["holds"], true, "{saved}");
    assert_eq!(check["base"], w.base);
    assert_eq!(check["steps"][0], json!({"open": "/rows"}));
    // The row is told apart by what it says, not by its place in the list.
    assert_eq!(
        check["steps"][1]["click"],
        json!({"role": "button", "name": "Done",
            "within": {"role": "listitem", "holding": "Call the bank"}}),
        "{check}"
    );
    let (code, said) = run("rows", check);
    assert_eq!(code, 0, "{said}");
    let (code, said) = run("rows-moved", &moved(check));
    assert_eq!(code, 0, "{said}");
}

#[test]
fn a_run_in_a_time_zone_is_saved_with_it() {
    let mut w = Worker::start_in(Some("Africa/Kampala"));
    w.open("/rows");
    let saved = w.ok(json!({"op": "save_check", "name": "rows",
        "expect": [{"expect_text": "Call the bank"}]}));
    assert_eq!(saved["check"]["time_zone"], "Africa/Kampala", "{saved}");
    let (code, said) = run("rows-zone", &saved["check"]);
    assert_eq!(code, 0, "{said}");
    let mut odd = saved["check"].clone();
    odd["time_zone"] = json!("Nowhere/Town");
    let (code, said) = run("rows-zone-odd", &odd);
    assert_ne!(code, 0, "{said}");
    assert!(said.contains("time_zone"), "{said}");
}

#[test]
fn a_count_in_a_name_is_not_held_against_the_next_run() {
    let mut w = Worker::start();
    w.open("/rows");
    w.act("link \"Basket", 0, json!({"type": "click"}));
    let saved = w.ok(json!({"op": "save_check", "name": "open the basket",
        "expect": [{"expect_url": "/two"}]}));
    let (code, said) = run("basket", &moved(&saved["check"]));
    assert_eq!(code, 0, "{said}");
}

#[test]
fn what_was_typed_is_not_in_the_file() {
    let mut w = Worker::start();
    let typed = "jane.doe@personal.example";
    w.open("/rows");
    w.act(
        "textbox \"Email\"",
        0,
        json!({"type": "fill", "text": "jane"}),
    );
    w.act(
        "textbox \"Email\"",
        0,
        json!({"type": "fill", "text": typed}),
    );
    w.act(
        "textbox \"Password\"",
        0,
        json!({"type": "fill", "text": "hunter2-made-up"}),
    );
    w.act("button \"Invite\"", 0, json!({"type": "click"}));
    let saved = w.ok(json!({"op": "save_check", "name": "invite someone",
        "keep": ["hunter2-made-up"],
        "expect": [{"expect_text": format!("Invited {typed}")}]}));
    let text = saved.to_string();
    for private in ["jane", "personal.example", "hunter2"] {
        assert!(!text.contains(private), "{private}: {text}");
    }
    assert_eq!(saved["now"][0]["holds"], true, "{saved}");
    assert_eq!(saved["made_up"].as_array().unwrap().len(), 3, "{saved}");
    assert_eq!(saved["steps"].as_array().unwrap().len(), 5, "{saved}");
    let (code, said) = run("invite", &saved["check"]);
    assert_eq!(code, 0, "{said}");
}

#[test]
fn a_word_of_what_was_typed_is_held_back_unless_the_page_had_it_first() {
    let mut w = Worker::start();
    w.open("/rows");
    w.act(
        "textbox \"Email\"",
        0,
        json!({"type": "fill", "text": "jane clear"}),
    );
    w.act("button \"Invite\"", 0, json!({"type": "click"}));
    let refused = w.call(json!({"op": "save_check", "name": "invite",
        "expect": [{"expect_text": "jane"}]}));
    let why = refused["error"]["message"].as_str().unwrap();
    assert!(why.contains("part of what was typed"), "{why}");
    // "Clear all" was on the page before anyone typed "clear", so it stays a way to name it.
    let saved = w.ok(json!({"op": "save_check", "name": "invite",
        "expect": [{"expect": {"role": "button", "name": "Clear all"}}]}));
    assert!(!saved.to_string().contains("jane"), "{saved}");
}

#[test]
fn a_login_is_named_and_what_carries_it_is_refused() {
    let mut w = Worker::start();
    let login = format!("{}/login", w.base);
    w.ok(json!({"op": "sign_in", "url": login}));
    let saved = w.ok(json!({"op": "save_check", "name": "signs in",
        "expect": [{"expect_text": "Welcome"}]}));
    assert_eq!(
        saved["check"]["steps"][0],
        json!({"sign_in": "test", "url": "/login"})
    );
    assert_eq!(
        saved["needs"][0],
        "EKYUMA_LOGIN_TEST_ORIGINS, EKYUMA_LOGIN_TEST_USER, EKYUMA_LOGIN_TEST_PASS"
    );
    let refused = w.call(json!({"op": "save_check", "name": "shows who",
        "expect": [{"expect_text": format!("Signed in as {}", ekyuma_fixtures::USER)}]}));
    assert_eq!(refused["ok"], false, "{refused}");
    let why = refused["error"]["message"].as_str().unwrap();
    assert!(why.contains("expect 1: carries a login"), "{why}");
    assert!(!why.contains(ekyuma_fixtures::USER), "{why}");
}

#[test]
fn a_bug_is_saved_as_a_check_that_fails_until_it_is_fixed() {
    let mut w = Worker::start();
    w.open("/todo");
    w.act("button \"Sync\"", 0, json!({"type": "click"}));
    w.ok(json!({"op": "wait", "ms": 500}));
    let saved = w.ok(json!({"op": "save_check", "name": "sync works",
        "expect": [{"expect_no_problems": true}]}));
    assert_eq!(saved["now"][0]["holds"], false, "{saved}");
    let (code, said) = run("sync", &saved["check"]);
    assert_eq!(code, 1, "{said}");
}

#[test]
fn a_pop_up_answered_yes_is_answered_yes_again() {
    let mut w = Worker::start();
    w.open("/rows");
    let text = w.ok(json!({"op": "snapshot"}))["text"]
        .as_str()
        .unwrap()
        .to_owned();
    let line = text.lines().find(|l| l.contains("Clear all")).unwrap();
    let start = line.rfind(" [e").unwrap() + 2;
    w.ok(json!({"op": "act", "accept_dialogs": true,
        "action": {"type": "click", "reference": &line[start..line.len() - 1]}}));
    let saved = w.ok(json!({"op": "save_check", "name": "clear",
        "expect": [{"expect_text": "Nothing left"}]}));
    let (code, said) = run("clear", &saved["check"]);
    assert_eq!(code, 0, "{said}");
}

#[test]
fn a_save_says_what_is_missing_and_leaves_out_what_it_is_told_to() {
    let mut w = Worker::start();
    w.open("/rows");
    w.open("/two");
    let none = w.call(json!({"op": "save_check", "name": "nothing seen"}));
    assert!(
        none["error"]["message"]
            .as_str()
            .unwrap()
            .contains("expectation"),
        "{none}"
    );
    let act = w.call(json!({"op": "save_check", "name": "acts",
        "expect": [{"click": {"name": "x"}}]}));
    assert_eq!(act["ok"], false, "{act}");
    let saved = w.ok(json!({"op": "save_check", "name": "two", "skip": [1],
        "expect": [{"expect_text": "Two"}]}));
    assert_eq!(saved["steps"], json!([{"step": 2, "does": "open /two"}]));
}

#[test]
fn what_was_typed_in_a_step_left_out_is_still_held_back() {
    let mut w = Worker::start();
    w.open("/rows");
    w.act(
        "textbox \"Password\"",
        0,
        json!({"type": "fill", "text": "made-up-word-9"}),
    );
    let refused = w.call(json!({"op": "save_check", "name": "left out", "skip": [2],
        "expect": [{"expect_no_text": "your word is made-up-word-9x"}]}));
    assert_eq!(refused["ok"], false, "{refused}");
    let saved = w.ok(json!({"op": "save_check", "name": "left out", "skip": [2],
        "expect": [{"expect_no_text": "made-up-word-9"}]}));
    assert!(!saved.to_string().contains("made-up-word"), "{saved}");
}

#[test]
fn a_credential_in_an_expected_address_is_refused() {
    let mut w = Worker::start();
    w.open("/rows");
    for part in [
        "/cb?access_token=Xy7Qp2abc",
        "/a?next=%2Freset%3Ftoken%3DXy7Qp2abc",
        "/find?who=jane%40personal.example",
    ] {
        let refused = w.call(json!({"op": "save_check", "name": "address",
            "expect": [{"expect_url": part}]}));
        assert_eq!(refused["ok"], false, "{part}: {refused}");
    }
}

#[test]
fn a_thing_told_apart_only_by_number_is_not_acted_on_when_there_are_more() {
    let mut w = Worker::start();
    w.open("/twins");
    w.act("button \"Go\"", 1, json!({"type": "click"}));
    let saved = w.ok(json!({"op": "save_check", "name": "second of two",
        "expect": [{"expect_text": "Went 2"}]}));
    let check = &saved["check"];
    assert_eq!(check["steps"][1]["click"]["of"], 2, "{check}");
    let (code, said) = run("twins", check);
    assert_eq!(code, 0, "{said}");
    let more = check.to_string().replace("\"/twins\"", "\"/twins?more\"");
    let (code, said) = run("twins-more", &serde_json::from_str(&more).unwrap());
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("3 such things, not 2"), "{said}");
}
