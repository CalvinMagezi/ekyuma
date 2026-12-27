//! A server that says a password back. A page's script can ask any endpoint that repeats its input
//! to do that, so every answer is cleaned of a password once it has been sent. Each test lets the
//! page send what it was told on to `/leak`, which is where a real value would show.

mod common;

use common::{Req, app, page, reference, session};
use ekyuma_act::{Action, Profile, Session};
use ekyuma_core::Secret;
use ekyuma_net::StaticResolver;

const PASSWORD: &str = "pa ss/CANARY~7";

fn reply(headers: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\n{headers}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

/// The password as it arrived in a form or a query.
fn sent_value(encoded: &str) -> String {
    url::form_urlencoded::parse(encoded.as_bytes())
        .find(|(k, _)| k == "pw")
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

fn signed_in(port: u16, password: &str) -> Session<StaticResolver> {
    let mut s = session(&[port]);
    s.enable_scripts();
    let origin = format!("http://127.0.0.1:{port}");
    s.add_profile(
        Profile::new("demo", &[&origin])
            .unwrap()
            .with_secret("user", Secret::new("user", "ada@example.com"))
            .with_secret("pass", Secret::new("pass", password)),
    );
    s.open(&format!("{origin}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::FillSecret {
        reference: reference(&snap, "Password"),
        profile: "demo".into(),
        secret: "pass".into(),
    })
    .unwrap();
    s
}

fn go(s: &mut Session<StaticResolver>) {
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::Click {
        reference: reference(&snap, "button \"Go\""),
    })
    .unwrap();
    for _ in 0..5 {
        s.wait(100).unwrap();
    }
}

/// Everything the page passed on.
fn leaked(log: &common::Log) -> String {
    log.lock()
        .unwrap()
        .iter()
        .filter(|r| r.path == "/leak")
        .map(|r| r.body.clone())
        .collect::<Vec<_>>()
        .join("\n")
}

fn assert_clean(log: &common::Log) {
    let seen = leaked(log);
    assert!(seen.contains("[secret:pass]"), "nothing came back: {seen}");
    assert!(!seen.contains("CANARY"), "the page read it: {seen}");
}

const ASKING: &str = r#"<title>T</title>
<label>Password <input id=pw type=password></label><button id=go>Go</button>
<script>
  const leak = (v) => fetch('/leak', { method: 'POST', body: v });
  document.getElementById('go').addEventListener('click', async () => {
    const pw = document.getElementById('pw').value;
    const r = await fetch('/search', { method: 'POST', body: 'pw=' + pw });
    const text = await r.text();
    await leak(r.headers.get('x-echo') + ' | ' + text);
    const cache = await caches.open('c');
    await cache.put('/kept', new Response(text));
    localStorage.setItem('kept', text);
    await leak((await (await cache.match('/kept')).text()) + ' | ' + localStorage.getItem('kept'));
    await leak(await (await fetch('/stored')).text());
  });
</script>"#;

#[test]
fn what_a_script_asks_a_server_to_repeat_comes_back_as_its_label() {
    let kept = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let store = kept.clone();
    let (port, log) = app(move |r: &Req| match r.path.as_str() {
        "/search" => {
            let value = sent_value(&r.body);
            *store.lock().unwrap() = value.clone();
            reply(
                &format!("Content-Type: text/plain\r\nX-Echo: {value}\r\n"),
                &format!("no results for {value}, {}", r.body),
            )
        }
        // Long after the request that carried it.
        "/stored" => reply(
            "Content-Type: text/plain\r\n",
            &format!("saved: {}", store.lock().unwrap()),
        ),
        "/leak" => reply("", ""),
        _ => page(ASKING),
    });
    let mut s = signed_in(port, PASSWORD);
    go(&mut s);
    assert_eq!(
        *kept.lock().unwrap(),
        PASSWORD,
        "the server gets the real one"
    );
    assert_clean(&log);
    assert_eq!(leaked(&log).lines().count(), 3, "{}", leaked(&log));
}

const FORM: &str = r#"<title>T</title><form method=post action=/login>
<label>Password <input name=pw type=password></label><button>Go</button></form>"#;

const AFTER: &str = r#"<input id=again type=password value="VALUE">
<script>
  fetch('/leak', { method: 'POST', body: document.getElementById('again').value + ' | ' + location.href });
</script>"#;

#[test]
fn a_page_that_answers_a_form_with_the_password_or_leads_to_it_is_cleaned() {
    let (port, log) = app(|r: &Req| match r.path.split('?').next().unwrap_or("") {
        "/login" => {
            let value: String =
                url::form_urlencoded::byte_serialize(sent_value(&r.body).as_bytes()).collect();
            common::redirect(&format!("/done?pw={value}"), None)
        }
        "/done" => {
            let value = sent_value(r.path.split_once('?').map_or("", |p| p.1));
            page(&AFTER.replace("VALUE", &value))
        }
        "/leak" => reply("", ""),
        _ => page(FORM),
    });
    let mut s = signed_in(port, PASSWORD);
    go(&mut s);
    assert_clean(&log);
    assert!(leaked(&log).contains("/done?pw="), "{}", leaked(&log));
}

#[test]
fn an_answer_in_another_character_set_is_cleaned_too() {
    let (port, log) = app(|r: &Req| match r.path.as_str() {
        "/search" => {
            let body: Vec<u8> = "\u{feff}you typed "
                .encode_utf16()
                .chain(sent_value(&r.body).encode_utf16())
                .flat_map(u16::to_le_bytes)
                .collect();
            // The test server writes text, and these bytes are valid as UTF-8 once the mark is
            // left to the header.
            let body = String::from_utf8(body[2..].to_vec()).unwrap();
            reply("Content-Type: text/plain; charset=utf-16le\r\n", &body)
        }
        "/leak" => reply("", ""),
        _ => page(ASKING),
    });
    let mut s = signed_in(port, PASSWORD);
    go(&mut s);
    assert_clean(&log);
}

#[test]
fn a_password_that_is_a_plain_word_does_not_break_the_page_that_answers() {
    let (port, _) = app(|r: &Req| match r.path.as_str() {
        "/login" => page(
            r#"<h1>Wrong password</h1><form method=post action=/login>
<label>Password <input name=pw type=password></label><button>Go</button></form>"#,
        ),
        _ => page(FORM),
    });
    let mut s = signed_in(port, "password");
    go(&mut s);
    let kind = s.page().unwrap().document.clone();
    let input = kind.elements_by_tag("input")[0];
    assert_eq!(kind.attr(input, "type"), Some("password"));
}
