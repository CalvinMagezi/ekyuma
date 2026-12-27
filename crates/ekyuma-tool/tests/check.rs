//! `ekyuma check` as someone building an app uses it: files in, a verdict and its reasons out.

use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::{Value, json};

fn file(name: &str, check: &Value) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.json"));
    std::fs::write(&path, check.to_string()).unwrap();
    path
}

fn ekyuma(args: &[&str], env: &[(&str, &str)]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ekyuma"))
        .arg("check")
        .args(args)
        .envs(env.iter().copied())
        .output()
        .expect("run ekyuma check")
}

fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn base() -> String {
    format!("http://127.0.0.1:{}", ekyuma_fixtures::start())
}

#[test]
fn a_check_that_holds_passes_and_waits_for_what_comes_late() {
    let path = file(
        "passes",
        &json!({ "name": "add a todo", "base": base(), "steps": [
            {"open": "/todo"},
            {"fill": {"role": "textbox", "name": "New todo"}, "text": "milk"},
            {"click": {"role": "button", "name": "Add"}},
            {"expect_text": "1 left"},
            {"expect": {"role": "textbox", "name": "New todo"}, "value": ""},
            {"expect_gone": {"role": "button", "name": "Delete"}},
            {"expect_url": "/todo"},
            {"expect_no_problems": true},
        ]}),
    );
    let out = ekyuma(&[path.to_str().unwrap()], &[]);
    let text = said(&out);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("PASS  add a todo"), "{text}");
    assert!(text.contains("8 steps passed"), "{text}");
}

#[test]
fn a_failure_says_why_what_is_near_and_what_broke_on_the_way() {
    let path = file(
        "fails",
        &json!({ "base": base(), "timeout_ms": 1000, "steps": [
            {"open": "/todo"},
            {"click": {"role": "button", "name": "Sync"}},
            {"click": {"role": "button", "name": "Add todo"}},
            {"expect_text": "never reached"},
        ]}),
    );
    let shots = path.parent().unwrap().join("shots");
    let out = ekyuma(
        &[
            "--json",
            "--screenshots",
            shots.to_str().unwrap(),
            path.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["ok"], false);
    let check = &report["checks"][0];
    assert_eq!(check["name"], "fails");
    assert_eq!(check["not_run"], 1);
    let sync = &check["steps"][1]["problems"];
    assert_eq!(sync["requests"][0]["status"], 503, "{sync}");
    assert_eq!(sync["errors"][0]["text"], "sync failed with 503", "{sync}");
    let failure = &check["failure"];
    let why = failure["why"].as_str().unwrap();
    assert!(
        why.starts_with("nothing on the page is button \"Add todo\""),
        "{why}"
    );
    assert_eq!(failure["closest"][0], "button \"Add\"", "{failure}");
    assert!(
        failure["page"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l.as_str().unwrap().contains("Todos")),
        "{failure}"
    );
    if let Some(picture) = failure["screenshot"].as_str() {
        assert!(std::fs::read(picture).unwrap().starts_with(b"\x89PNG"));
    } else {
        panic!("no picture: {failure}");
    }
}

#[test]
fn a_login_comes_from_the_person_running_the_check_and_is_never_shown() {
    let base = base();
    let path = file(
        "signs-in",
        &json!({ "base": base, "scripts": false, "timeout_ms": 500, "steps": [
            {"sign_in": "test user", "url": "/login"},
            {"expect_text": "not on this page"},
        ]}),
    );
    let path = path.to_str().unwrap();
    let out = ekyuma(&[path], &[]);
    assert_eq!(out.status.code(), Some(2), "{}", said(&out));
    assert!(
        said(&out).contains("EKYUMA_LOGIN_TEST_USER_ORIGINS"),
        "{}",
        said(&out)
    );

    let login = [
        ("EKYUMA_LOGIN_TEST_USER_ORIGINS", base.as_str()),
        ("EKYUMA_LOGIN_TEST_USER_USER", ekyuma_fixtures::USER),
        ("EKYUMA_LOGIN_TEST_USER_PASS", ekyuma_fixtures::PASSWORD),
    ];
    let out = ekyuma(&[path], &login);
    let text = said(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("1. sign in as test user  ok"), "{text}");
    assert!(!text.contains(ekyuma_fixtures::PASSWORD), "{text}");
    assert!(!text.contains(ekyuma_fixtures::USER), "{text}");
}

#[test]
fn a_file_that_cannot_be_run_says_so_before_anything_runs() {
    let good = file("good", &json!({ "base": base(), "steps": [{"open": "/"}] }));
    let bad = file(
        "bad",
        &json!({ "base": base(), "steps": [{"open": "/"}, {"tap": 1}] }),
    );
    let out = ekyuma(&[good.to_str().unwrap(), bad.to_str().unwrap()], &[]);
    assert_eq!(out.status.code(), Some(2), "{}", said(&out));
    assert!(said(&out).contains("step 2"), "{}", said(&out));
    assert!(out.stdout.is_empty(), "{}", said(&out));
}

#[test]
fn a_recorded_check_runs_again_with_no_app() {
    let base = base();
    let path = file(
        "replayed",
        &json!({ "base": base, "steps": [
            {"open": "/todo"},
            {"expect": {"role": "heading", "name": "Todos"}},
        ]}),
    );
    let tape = path.with_extension("tape");
    let _ = std::fs::remove_file(&tape);
    let (path, tape) = (path.to_str().unwrap(), tape.to_str().unwrap());
    let out = ekyuma(&["--record", tape, path], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    let out = ekyuma(&["--replay", tape, path], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
}

#[test]
fn long_text_late_buttons_and_fragments_are_judged_rightly() {
    let base = base();
    let path = file(
        "awkward",
        &json!({ "base": base, "steps": [
            {"open": "/awkward#done"},
            {"click": {"role": "button", "name": "Later"}},
            {"expect_text": "clicked"},
            {"expect_text": "the very last words"},
            {"expect_url": "/awkward#done"},
            {"expect_no_problems": true, "ignore": ["noise", "real fault"]},
        ]}),
    );
    let out = ekyuma(&[path.to_str().unwrap()], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));

    // Words past the point where a snapshot cuts are still there to be found.
    let path = file(
        "still-says",
        &json!({ "base": base, "timeout_ms": 500, "steps": [
            {"open": "/awkward"},
            {"expect_no_text": "the very last words"},
        ]}),
    );
    let out = ekyuma(&[path.to_str().unwrap()], &[]);
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));

    // An error past the thirtieth counts, when the first ones are let pass.
    let path = file(
        "past-thirty",
        &json!({ "base": base, "steps": [
            {"open": "/awkward"},
            {"expect_no_problems": true, "ignore": ["noise"]},
        ]}),
    );
    let out = ekyuma(&[path.to_str().unwrap()], &[]);
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(said(&out).contains("errors (1)"), "{}", said(&out));
}

#[test]
fn an_account_name_that_is_a_word_on_the_page_does_not_hide_it_from_the_check() {
    let base = base();
    let path = file(
        "common-name",
        &json!({ "base": base, "timeout_ms": 500, "steps": [
            {"open": "/login"},
            {"fill_secret": {"role": "textbox", "name": "Email"}, "login": "t", "secret": "user"},
            {"open": "/todo"},
            {"expect": {"role": "heading", "name": "Todos"}},
            {"expect_text": "Todos"},
        ]}),
    );
    let login = [
        ("EKYUMA_LOGIN_T_ORIGINS", base.as_str()),
        ("EKYUMA_LOGIN_T_USER", "Todos"),
        ("EKYUMA_LOGIN_T_PASS", ekyuma_fixtures::PASSWORD),
    ];
    let out = ekyuma(&[path.to_str().unwrap()], &login);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
}

#[test]
fn what_the_file_itself_says_is_shown_as_written_and_cannot_forge_the_report() {
    let base = base();
    let path = file(
        "as-written",
        &json!({ "name": "x\r\u{1b}[2JPASS", "base": base, "timeout_ms": 500, "steps": [
            {"open": "/login"},
            {"fill_secret": {"role": "textbox", "name": "Email"}, "login": "t", "secret": "user"},
            {"expect_text": ekyuma_fixtures::PASSWORD},
        ]}),
    );
    let login = [
        ("EKYUMA_LOGIN_T_ORIGINS", base.as_str()),
        ("EKYUMA_LOGIN_T_USER", ekyuma_fixtures::USER),
        ("EKYUMA_LOGIN_T_PASS", ekyuma_fixtures::PASSWORD),
    ];
    let out = ekyuma(&[path.to_str().unwrap()], &login);
    let text = said(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    // A guess is not marked right or wrong by whether it comes back blanked.
    assert!(text.contains(ekyuma_fixtures::PASSWORD), "{text}");
    // What the page holds still is blanked, and no control codes reach the terminal.
    assert!(!text.contains(ekyuma_fixtures::USER), "{text}");
    assert!(!text.contains('\u{1b}') && !text.contains('\r'), "{text:?}");
}

#[test]
fn an_accessibility_step_names_each_fault_and_blanks_what_is_secret() {
    let base = base();
    let path = file(
        "faulty",
        &json!({ "base": base, "steps": [
            {"open": "/login"},
            {"fill_secret": {"role": "textbox", "name": "Email"}, "login": "t", "secret": "user"},
            {"open": "/faulty"},
            {"expect_accessible": true, "ignore": ["img-alt"]},
        ]}),
    );
    let login = [
        ("EKYUMA_LOGIN_T_ORIGINS", base.as_str()),
        ("EKYUMA_LOGIN_T_USER", ekyuma_fixtures::USER),
        ("EKYUMA_LOGIN_T_PASS", ekyuma_fixtures::PASSWORD),
    ];
    let out = ekyuma(&[path.to_str().unwrap()], &login);
    let text = said(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("no-name: <input name=\"q\""), "{text}");
    assert!(text.contains("no-name: <button id=\"close\">"), "{text}");
    assert!(!text.contains("img-alt"), "{text}");
    assert!(!text.contains(ekyuma_fixtures::USER), "{text}");

    let path = file(
        "faults-let-pass",
        &json!({ "base": base, "steps": [
            {"open": "/faulty"},
            {"expect_accessible": true, "ignore": ["img-alt", "name=\"q\"", "id=\"close\"", "page-lang"]},
        ]}),
    );
    let out = ekyuma(&[path.to_str().unwrap()], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
}

#[test]
fn words_are_read_as_the_page_shows_them_and_no_part_of_a_secret_is_left_by_a_cut() {
    let base = base();
    let path = file(
        "split",
        &json!({ "base": base, "timeout_ms": 500, "steps": [
            {"open": "/login"},
            {"fill_secret": {"role": "textbox", "name": "Email"}, "login": "t", "secret": "user"},
            {"open": "/split"},
            {"expect_text": "2 items left"},
            {"expect_text": "Hello world"},
            {"expect_no_text": "Payment failed"},
            {"expect": {"role": "link", "name_has": "STILL HERE"}},
            {"expect": {"role": "textbox", "name": "Long"}, "value": format!("{}end", "w".repeat(400))},
            {"expect_text": "not on this page"},
        ]}),
    );
    let login = [
        ("EKYUMA_LOGIN_T_ORIGINS", base.as_str()),
        ("EKYUMA_LOGIN_T_USER", ekyuma_fixtures::USER),
        ("EKYUMA_LOGIN_T_PASS", ekyuma_fixtures::PASSWORD),
    ];
    let out = ekyuma(&["--json", path.to_str().unwrap()], &login);
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let check = &report["checks"][0];
    assert_eq!(check["steps"].as_array().unwrap().len(), 9, "{check}");
    assert_eq!(check["steps"][7]["ok"], true, "{check}");
    let page = check["failure"]["page"].to_string();
    assert!(page.contains("Key"), "{page}");
    assert!(!said(&out).contains("fixture-p"), "{}", said(&out));
}

#[test]
fn an_account_name_in_the_address_can_still_be_expected() {
    let base = base();
    let path = file(
        "name-in-address",
        &json!({ "base": base, "timeout_ms": 500, "steps": [
            {"open": "/login"},
            {"fill_secret": {"role": "textbox", "name": "Email"}, "login": "t", "secret": "user"},
            {"open": "/todo"},
            {"expect_url": "/todo"},
        ]}),
    );
    let login = [
        ("EKYUMA_LOGIN_T_ORIGINS", base.as_str()),
        ("EKYUMA_LOGIN_T_USER", "todo"),
        ("EKYUMA_LOGIN_T_PASS", ekyuma_fixtures::PASSWORD),
    ];
    let out = ekyuma(&[path.to_str().unwrap()], &login);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
}

#[test]
fn a_control_a_person_could_not_use_fails_the_step_unless_the_step_insists() {
    let page = r#"<!doctype html><title>t</title><h1>Cart</h1>
        <div style="pointer-events:none"><button onclick="document.title='paid';
        new Path2D()">Pay</button></div>"#;
    let port = ekyuma_fixtures::serve_pages(vec![("/".to_owned(), page.to_owned())]);
    let base = format!("http://127.0.0.1:{port}");
    let steps = |force: bool| {
        json!({ "base": base, "timeout_ms": 500, "steps": [
            {"open": "/"},
            {"click": {"role": "button", "name": "Pay"}, "force": force},
            {"expect_no_problems": true},
        ]})
    };

    let refused = ekyuma(&[file("blocked", &steps(false)).to_str().unwrap()], &[]);
    let text = said(&refused);
    assert_eq!(refused.status.code(), Some(1), "{text}");
    assert!(text.contains("add \"force\": true to the step"), "{text}");

    // Forced, the click goes through, and the error it sets off says whose limit it may be.
    let forced = ekyuma(&[file("forced", &steps(true)).to_str().unwrap()], &[]);
    let text = said(&forced);
    assert!(text.contains("2. click button \"Pay\"  ok"), "{text}");
    assert!(
        text.contains("may be Ekyuma's own limit: the page uses Path2D"),
        "{text}"
    );

    let wrong = file(
        "force-elsewhere",
        &json!({ "base": base, "steps": [{"open": "/", "force": true}] }),
    );
    let out = ekyuma(&[wrong.to_str().unwrap()], &[]);
    assert_eq!(out.status.code(), Some(2), "{}", said(&out));
    assert!(said(&out).contains("force does not go with this step"));
}
