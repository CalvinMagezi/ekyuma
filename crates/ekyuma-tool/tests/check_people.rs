//! `ekyuma check` playing several people at once: each with a browser and a login of their own,
//! and each waiting for what another did.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use ekyuma_fixtures::{BUYER, BUYER_PASSWORD, SELLER, SELLER_PASSWORD};
use serde_json::{Value, json};

fn file(name: &str, check: &Value) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.json"));
    std::fs::write(&path, check.to_string()).unwrap();
    path
}

/// Run `ekyuma check` on `path`, with both logins set up for the shop the file names.
fn ekyuma(args: &[&str], path: &Path) -> Output {
    let check: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let origin = check["base"].as_str().unwrap().to_owned();
    let mut command = Command::new(env!("CARGO_BIN_EXE_ekyuma"));
    command.arg("check").args(args).arg(path);
    for (login, user, password) in [
        ("BUYER", BUYER, BUYER_PASSWORD),
        ("SELLER", SELLER, SELLER_PASSWORD),
    ] {
        command
            .env(format!("EKYUMA_LOGIN_{login}_ORIGINS"), &origin)
            .env(format!("EKYUMA_LOGIN_{login}_USER"), user)
            .env(format!("EKYUMA_LOGIN_{login}_PASS"), password);
    }
    command.output().expect("run ekyuma check")
}

/// A check against a shop of its own, so that no test sees what another did, with both people
/// signed in first.
fn check(steps: Value) -> Value {
    let mut all = vec![
        json!({"as": "buyer", "sign_in": "buyer", "url": "/login"}),
        json!({"as": "seller", "sign_in": "seller", "url": "/login"}),
    ];
    all.extend(steps.as_array().unwrap().clone());
    json!({"base": shop(), "people": ["buyer", "seller"], "steps": all})
}

fn shop() -> String {
    format!("http://127.0.0.1:{}", ekyuma_fixtures::start_shop())
}

fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn a_chat_reaches_the_other_person_and_each_signs_in_as_themselves() {
    let path = file(
        "chat",
        &check(json!([
            {"as": "buyer", "open": "/chat"},
            {"as": "seller", "open": "/chat"},
            {"as": "buyer", "expect_text": "connected"},
            {"as": "seller", "expect_text": "connected"},
            // The page sends after a moment, so this arrives only if the buyer's browser is
            // still running while the seller waits.
            {"as": "buyer", "fill": {"name": "Message"}, "text": "is it in stock {run}"},
            {"as": "buyer", "click": {"name": "Send"}},
            {"as": "seller", "expect_text": "buyer: is it in stock {run}"},
            {"as": "seller", "fill": {"name": "Message"}, "text": "yes {run}"},
            {"as": "seller", "click": {"name": "Send"}},
            {"as": "buyer", "expect_text": "seller: yes {run}"},
            {"as": "buyer", "open": "/"},
            {"as": "buyer", "expect_text": "Signed in as buyer@"},
            {"as": "seller", "open": "/"},
            {"as": "seller", "expect_text": "Signed in as seller@"},
            {"expect_no_problems": true},
        ])),
    );
    // Twice on the same shop: the second run is not fooled by what the first left.
    for _ in 0..2 {
        let out = ekyuma(&[], &path);
        assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    }
}

#[test]
fn an_order_reaches_a_page_that_asks_and_an_answer_one_that_is_loaded_again() {
    let path = file(
        "order",
        &check(json!([
            {"as": "seller", "open": "/orders"},
            {"as": "buyer", "open": "/order"},
            {"as": "buyer", "fill": {"name": "Item"}, "text": "seed {run}"},
            {"as": "buyer", "click": {"name": "Order"}},
            {"as": "seller", "expect_text": "seed {run}: waiting"},
            {"as": "seller", "click": {"name": "Accept all"}},
            {"as": "buyer", "expect_text": "seed {run}: accepted", "reloading": true},
        ])),
    );
    let out = ekyuma(&[], &path);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
}

#[test]
fn two_edits_of_one_thing_do_not_overwrite_each_other() {
    let path = file(
        "note",
        &check(json!([
            {"as": "buyer", "open": "/note"},
            {"as": "seller", "open": "/note"},
            {"as": "buyer", "fill": {"role": "textbox", "name": "Note"}, "text": "deliver Monday {run}"},
            {"as": "buyer", "click": {"name": "Save"}},
            {"as": "seller", "fill": {"role": "textbox", "name": "Note"}, "text": "deliver Friday {run}"},
            {"as": "seller", "click": {"name": "Save"}},
            {"as": "seller", "expect_text": "Someone else saved first"},
            {"as": "seller", "click": {"name": "Open theirs"}},
            {"as": "seller", "expect": {"role": "textbox", "name": "Note"}, "value": "deliver Monday {run}"},
        ])),
    );
    let out = ekyuma(&[], &path);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
}

#[test]
fn a_failure_says_whose_it_is_where_the_others_were_and_whether_a_reload_shows_it() {
    let path = file(
        "stale",
        &check(json!([
            {"as": "seller", "open": "/order"},
            {"as": "buyer", "open": "/order"},
            {"as": "buyer", "fill": {"name": "Item"}, "text": "hoe {run}"},
            {"as": "buyer", "click": {"name": "Order"}},
            {"as": "seller", "expect_text": "hoe {run}", "timeout_ms": 1000},
        ])),
    );
    let shots = path.parent().unwrap().join("shots");
    let out = ekyuma(&["--json", "--screenshots", shots.to_str().unwrap()], &path);
    let text = said(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let failure = &report["checks"][0]["failure"];
    assert_eq!(failure["as"], "seller", "{text}");
    assert!(
        failure["why"]
            .as_str()
            .unwrap()
            .contains("nothing left to do"),
        "{text}"
    );
    assert!(
        failure["note"].as_str().unwrap().contains("after a reload"),
        "{text}"
    );
    assert_eq!(failure["others"][0]["as"], "buyer", "{text}");
    for picture in [&failure["screenshot"], &failure["others"][0]["screenshot"]] {
        let picture = std::path::Path::new(picture.as_str().unwrap());
        assert!(picture.is_file(), "{text}");
    }
    assert!(!text.contains("CANARY"), "{text}");
}

#[test]
fn each_person_has_their_own_connection() {
    let path = file(
        "offline",
        &check(json!([
            {"as": "seller", "open": "/orders"},
            {"as": "buyer", "open": "/order"},
            {"as": "seller", "network": "offline"},
            {"as": "buyer", "fill": {"name": "Item"}, "text": "jerrycan {run}"},
            {"as": "buyer", "click": {"name": "Order"}},
            {"as": "buyer", "expect_text": "jerrycan {run}: waiting"},
            {"as": "seller", "expect_no_text": "jerrycan {run}"},
            {"as": "seller", "network": "online"},
            {"as": "seller", "expect_text": "jerrycan {run}: waiting"},
        ])),
    );
    let out = ekyuma(&[], &path);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
}

#[test]
fn a_recording_is_for_one_person_and_a_run_name_has_to_be_given_with_it() {
    let path = file("record", &check(json!([{"as": "buyer", "open": "/"}])));
    let tape = path.with_extension("jsonl");
    let out = ekyuma(&["--record", tape.to_str().unwrap()], &path);
    assert_eq!(out.status.code(), Some(2), "{}", said(&out));
    assert!(
        said(&out).contains("not for a check with people"),
        "{}",
        said(&out)
    );

    let one = file(
        "named",
        &json!({"base": shop(), "steps": [{"open": "/login"}, {"expect_no_text": "{run}"}]}),
    );
    let out = ekyuma(&["--record", tape.to_str().unwrap()], &one);
    assert_eq!(out.status.code(), Some(2), "{}", said(&out));
    assert!(said(&out).contains("--run-id"), "{}", said(&out));
}

#[test]
fn a_reloading_step_judges_only_a_page_loaded_again() {
    // The buyer's page is out of date and lacks the order: the seller must still be found to have
    // it on a fresh one.
    let path = file(
        "leak",
        &check(json!([
            {"as": "seller", "open": "/order"},
            {"as": "buyer", "open": "/order"},
            {"as": "buyer", "fill": {"name": "Item"}, "text": "private {run}"},
            {"as": "buyer", "click": {"name": "Order"}},
            {"as": "seller", "expect_no_text": "private {run}", "reloading": true, "timeout_ms": 1500},
        ])),
    );
    let out = ekyuma(&[], &path);
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(said(&out).contains("still says"), "{}", said(&out));
}

#[test]
fn each_file_of_a_run_has_a_run_name_of_its_own() {
    let shop = shop();
    let steps = |last: &str| {
        let mut all = vec![
            json!({"sign_in": "buyer", "url": "/login"}),
            json!({"open": "/order"}),
        ];
        if last == "add" {
            all.push(json!({"fill": {"name": "Item"}, "text": "once {run}"}));
            all.push(json!({"click": {"name": "Order"}}));
        }
        all.push(json!({"expect_text": "once {run}", "timeout_ms": 500}));
        json!({"base": shop, "steps": all})
    };
    let first = file("first", &steps("add"));
    let second = file("second", &steps("look"));
    let out = ekyuma(&[first.to_str().unwrap()], &second);
    let text = said(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("1 of 2 checks passed"), "{text}");
}

// The cap is one the system enforces on Linux and Android only.
#[cfg(any(target_os = "linux", target_os = "android"))]
#[test]
fn a_memory_cap_leaves_each_browser_a_stack_to_run_on() {
    let path = file(
        "capped",
        &check(json!([
            {"as": "buyer", "open": "/chat"},
            {"as": "seller", "open": "/chat"},
            {"as": "seller", "expect_text": "connected"},
        ])),
    );
    let out = ekyuma(&["--max-memory-mb", "900"], &path);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
}
