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
    assert!(failure["page"].as_str().unwrap().contains("Todos"));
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
