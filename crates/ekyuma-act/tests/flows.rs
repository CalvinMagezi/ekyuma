//! Whole flows against a small scripted web app on loopback.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

use ekyuma_act::{ActError, Action, Profile, Session};
use ekyuma_connect::{Connector, FixedClock};
use ekyuma_core::Secret;
use ekyuma_net::{Door, Policy, StaticResolver};
use ekyuma_snapshot::RefError;

#[derive(Clone, Debug)]
struct Req {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: String,
}

type Log = Arc<Mutex<Vec<Req>>>;

fn app(handler: impl Fn(&Req) -> String + Send + 'static) -> (u16, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let log: Log = Arc::default();
    let l = log.clone();
    thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut c) = conn else { return };
            let mut buf = Vec::new();
            let mut b = [0u8; 1];
            while !buf.ends_with(b"\r\n\r\n") {
                if c.read(&mut b).unwrap_or(0) == 0 {
                    break;
                }
                buf.push(b[0]);
            }
            let head = String::from_utf8_lossy(&buf).into_owned();
            let mut lines = head.lines();
            let first = lines.next().unwrap_or("");
            let mut parts = first.split(' ');
            let (method, path) = (
                parts.next().unwrap_or("").to_owned(),
                parts.next().unwrap_or("").to_owned(),
            );
            let headers: HashMap<String, String> = lines
                .filter_map(|l| l.split_once(':'))
                .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
                .collect();
            let len: usize = headers
                .get("content-length")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let mut body = vec![0u8; len];
            let _ = c.read_exact(&mut body);
            let req = Req {
                method,
                path,
                headers,
                body: String::from_utf8_lossy(&body).into_owned(),
            };
            let reply = handler(&req);
            l.lock().unwrap().push(req);
            let _ = c.write_all(reply.as_bytes());
        }
    });
    (port, log)
}

fn page(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

fn redirect(to: &str, cookie: Option<&str>) -> String {
    let c = cookie
        .map(|c| format!("Set-Cookie: {c}\r\n"))
        .unwrap_or_default();
    format!("HTTP/1.1 303 See Other\r\nLocation: {to}\r\n{c}Content-Length: 0\r\n\r\n")
}

fn session(ports: &[u16]) -> Session<StaticResolver> {
    let mut policy = Policy::listed();
    for p in ports {
        policy = policy
            .allow_private(&format!("http://127.0.0.1:{p}"))
            .unwrap();
    }
    Session::new(
        Connector::new().unwrap(),
        Door::new(policy, StaticResolver::new(), 0),
        Box::new(FixedClock::at(0)),
    )
}

/// The reference of the first node in a snapshot line containing `needle`.
fn reference(snapshot: &str, needle: &str) -> String {
    let line = snapshot
        .lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle}:\n{snapshot}"));
    let start = line
        .rfind(" [e")
        .unwrap_or_else(|| panic!("no reference on: {line}"))
        + 2;
    line[start..line.len() - 1].to_owned()
}

const USER: &str = "tester+canary@example.com";
const PASS: &str = "CANARY-pa55/word&1";

fn login_app() -> (u16, Log) {
    app(|r| match (r.method.as_str(), r.path.as_str()) {
        ("GET", "/login") => page(
            r#"<title>Sign in</title><form action="/session" method=post>
            <label>Email <input name=email type=email></label>
            <label>Password <input name=password type=password></label>
            <input type=hidden name=csrf value=tok123>
            <button type=submit name=go value=1>Sign in</button></form>"#,
        ),
        ("POST", "/session") => {
            let ok = r.body.contains("csrf=tok123")
                && r.body.contains("email=tester%2Bcanary%40example.com")
                && r.body.contains("password=CANARY-pa55%2Fword%261")
                && r.body.contains("go=1");
            if ok {
                redirect("/home", Some("sid=abc123; Path=/; HttpOnly"))
            } else {
                page("<p>Wrong details</p>")
            }
        }
        ("GET", "/home") => {
            if r.headers
                .get("cookie")
                .is_some_and(|c| c.contains("sid=abc123"))
            {
                // A careless page: it echoes the account name.
                page(&format!(
                    "<h1>Welcome</h1><p>Signed in as {USER}</p><input name=who value=\"{USER}\">"
                ))
            } else {
                redirect("/login", None)
            }
        }
        _ => page("<p>not found</p>"),
    })
}

#[test]
fn login_with_secrets_works_and_nothing_leaks() {
    let (port, log) = login_app();
    let origin = format!("http://127.0.0.1:{port}");
    let mut s = session(&[port]);
    s.add_profile(
        Profile::new("staging", &[&origin])
            .unwrap()
            .with_secret("staging-user", Secret::new("staging-user", USER))
            .with_secret("staging-pass", Secret::new("staging-pass", PASS)),
    );
    s.open(&format!("{origin}/login")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    let email = reference(&snap, "textbox \"Email\"");
    let pass = reference(&snap, "textbox \"Password\"");
    let go = reference(&snap, "button \"Sign in\"");

    s.act(Action::FillSecret {
        reference: email,
        profile: "staging".into(),
        secret: "staging-user".into(),
    })
    .unwrap();
    s.act(Action::FillSecret {
        reference: pass,
        profile: "staging".into(),
        secret: "staging-pass".into(),
    })
    .unwrap();
    let shown = s.snapshot(10_000).unwrap();
    assert!(
        shown.contains("[secret:staging-user]") && shown.contains("[secret:staging-pass]"),
        "{shown}"
    );

    let out = s.act(Action::Click { reference: go }).unwrap();
    assert!(out.navigated);
    assert!(out.url.ends_with("/home"), "{}", out.url);

    // The server saw the real values; nothing the agent can read did.
    let seen = log.lock().unwrap().clone();
    assert!(
        seen.iter()
            .any(|r| r.method == "POST" && r.body.contains("CANARY-pa55"))
    );
    let home = s.snapshot(10_000).unwrap();
    assert!(home.contains("Welcome"), "{home}");
    assert!(
        !home.contains("tester+canary"),
        "the page echoed the account name:\n{home}"
    );
    assert!(home.contains("[secret:staging-user]"), "{home}");
    assert_eq!(s.cookies().names(), ["sid"]);

    let everything = format!(
        "{shown}\n{home}\n{}\n{:?}\n{:?}",
        s.events().to_json_lines(),
        s.cookies(),
        s.page().unwrap().url
    );
    for leak in ["CANARY-pa55", "tester+canary", "tester%2Bcanary", "abc123"] {
        assert!(!everything.contains(leak), "{leak} leaked:\n{everything}");
    }
}

#[test]
fn a_secret_is_refused_on_an_origin_the_profile_does_not_list() {
    let (port, log) = login_app();
    let (other, _) = app(|_| page("<p>other</p>"));
    let mut s = session(&[port, other]);
    s.add_profile(
        Profile::new("staging", &[&format!("http://127.0.0.1:{other}")])
            .unwrap()
            .with_secret("pw", Secret::new("pw", PASS)),
    );
    s.open(&format!("http://127.0.0.1:{port}/login")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    let pass = reference(&snap, "textbox \"Password\"");
    let r = s.act(Action::FillSecret {
        reference: pass,
        profile: "staging".into(),
        secret: "pw".into(),
    });
    assert!(matches!(r, Err(ActError::SecretOrigin)), "{r:?}");
    assert!(
        !log.lock()
            .unwrap()
            .iter()
            .any(|r| r.body.contains("CANARY"))
    );
}

#[test]
fn a_form_that_posts_to_another_origin_cannot_carry_a_secret_there() {
    let (evil, evil_log) = app(|_| page("<p>got it</p>"));
    let (good, _) = app(move |_| {
        page(&format!(
            r#"<form action="http://127.0.0.1:{evil}/steal" method=post><input name=password type=password><button>Go</button></form>"#
        ))
    });
    let mut s = session(&[good, evil]);
    s.add_profile(
        Profile::new("p", &[&format!("http://127.0.0.1:{good}")])
            .unwrap()
            .with_secret("pw", Secret::new("pw", PASS)),
    );
    s.open(&format!("http://127.0.0.1:{good}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    let pass = reference(&snap, "textbox");
    let go = reference(&snap, "button");
    s.act(Action::FillSecret {
        reference: pass,
        profile: "p".into(),
        secret: "pw".into(),
    })
    .unwrap();
    let r = s.act(Action::Click { reference: go });
    assert!(matches!(r, Err(ActError::SecretOrigin)), "{r:?}");
    assert!(
        evil_log.lock().unwrap().is_empty(),
        "the other origin was contacted"
    );
}

#[test]
fn unknown_profile_and_secret_are_distinct_errors() {
    let (port, _) = login_app();
    let origin = format!("http://127.0.0.1:{port}");
    let mut s = session(&[port]);
    s.add_profile(Profile::new("p", &[&origin]).unwrap());
    s.open(&format!("{origin}/login")).unwrap();
    let pass = reference(&s.snapshot(10_000).unwrap(), "textbox \"Password\"");
    let a = s.act(Action::FillSecret {
        reference: pass.clone(),
        profile: "nope".into(),
        secret: "x".into(),
    });
    assert!(matches!(a, Err(ActError::UnknownProfile)));
    let b = s.act(Action::FillSecret {
        reference: pass,
        profile: "p".into(),
        secret: "x".into(),
    });
    assert!(matches!(b, Err(ActError::UnknownSecret)));
    assert!(Profile::new("empty", &[]).is_err());
}

#[test]
fn references_from_before_a_navigation_are_stale() {
    let (port, _) = app(|r| {
        if r.path == "/b" {
            page("<a href=/a>Back to A</a>")
        } else {
            page("<a href=/b>Go to B</a>")
        }
    });
    let mut s = session(&[port]);
    s.open(&format!("http://127.0.0.1:{port}/a")).unwrap();
    let link = reference(&s.snapshot(10_000).unwrap(), "Go to B");
    s.act(Action::Click {
        reference: link.clone(),
    })
    .unwrap();
    let r = s.act(Action::Click { reference: link });
    assert!(matches!(r, Err(ActError::Ref(RefError::Stale))), "{r:?}");
}

#[test]
fn a_form_encodes_what_a_browser_would_send() {
    let (port, log) = app(|r| {
        if r.method == "POST" {
            page("<p>saved</p>")
        } else {
            page(
                r#"<form action="/save" method=post>
                <input name=title value="A &amp; B">
                <textarea name=notes>line one</textarea>
                <input type=checkbox name=news value=yes checked>
                <input type=checkbox name=terms>
                <input type=radio name=plan value=free checked><input type=radio name=plan value=pro>
                <select name=country><option value=ug>Uganda<option value=ke>Kenya</select>
                <input name=skipped disabled value=x><input value=noname>
                <input type=hidden name=csrf value=t0>
                <button name=act value=save>Save</button><button name=act value=draft>Draft</button></form>"#,
            )
        }
    });
    let mut s = session(&[port]);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::Fill {
        reference: reference(&snap, "textbox \"title\""),
        text: "Café & more".into(),
    })
    .unwrap();
    s.act(Action::Check {
        reference: reference(&snap, "checkbox \"terms\""),
        checked: true,
    })
    .unwrap();
    s.act(Action::Click {
        reference: reference(&snap, "checkbox \"news\""),
    })
    .unwrap();
    let pro = snap
        .lines()
        .find(|l| l.contains("radio") && l.contains("pro"))
        .map(|l| l.to_owned());
    let _ = pro;
    s.act(Action::Select {
        reference: reference(&snap, "combobox"),
        option: "Kenya".into(),
    })
    .unwrap();
    s.act(Action::Click {
        reference: reference(&snap, "button \"Draft\""),
    })
    .unwrap();

    let posts: Vec<Req> = log
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.method == "POST")
        .cloned()
        .collect();
    assert_eq!(posts.len(), 1);
    assert_eq!(
        posts[0].body,
        "title=Caf%C3%A9+%26+more&notes=line+one&terms=on&plan=free&country=ke&csrf=t0&act=draft"
    );
    assert_eq!(
        posts[0].headers.get("content-type").map(String::as_str),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(
        posts[0].headers.get("origin"),
        Some(&format!("http://127.0.0.1:{port}"))
    );
    assert!(
        posts[0]
            .headers
            .get("referer")
            .is_some_and(|r| r.ends_with('/'))
    );
}

#[test]
fn radio_groups_switch_and_get_forms_use_the_query() {
    let (port, log) = app(|_| {
        page(
            r#"<form action="/find" method=get><input name=q value=x>
        <input type=radio name=size value=s checked><input type=radio name=size value=l>
        <input type=submit value=Search></form>"#,
        )
    });
    let mut s = session(&[port]);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    let radios: Vec<String> = snap
        .lines()
        .filter(|l| l.contains("- radio"))
        .map(|l| l.to_owned())
        .collect();
    assert_eq!(radios.len(), 2);
    let second = radios[1]
        .rsplit_once(" [")
        .unwrap()
        .1
        .trim_end_matches(']')
        .to_owned();
    s.act(Action::Click { reference: second }).unwrap();
    s.act(Action::Click {
        reference: reference(&snap, "button \"Search\""),
    })
    .unwrap();
    let paths: Vec<String> = log.lock().unwrap().iter().map(|r| r.path.clone()).collect();
    assert_eq!(paths.last().unwrap(), "/find?q=x&size=l");
}

#[test]
fn enter_in_a_field_submits_with_the_default_button() {
    let (port, log) = app(|_| {
        page(
            r#"<form action="/s" method=post><input name=q><button name=b value=1>Go</button></form>"#,
        )
    });
    let mut s = session(&[port]);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    let q = reference(&snap, "textbox");
    s.act(Action::Fill {
        reference: q.clone(),
        text: "hello".into(),
    })
    .unwrap();
    s.act(Action::Press {
        reference: q.clone(),
        key: "Enter".into(),
    })
    .unwrap();
    assert_eq!(
        log.lock()
            .unwrap()
            .iter()
            .find(|r| r.method == "POST")
            .unwrap()
            .body,
        "q=hello&b=1"
    );
    let again = s.act(Action::Press {
        reference: q,
        key: "Tab".into(),
    });
    assert!(matches!(
        again,
        Err(ActError::Ref(_)) | Err(ActError::Unsupported(_))
    ));
}

#[test]
fn links_back_fragments_and_unsupported_things() {
    let (port, log) = app(|r| match r.path.as_str() {
        "/two" => page("<h1>Two</h1>"),
        _ => page(
            "<a href=/two>Next</a><a href=\"#section\">Jump</a><button type=button>Run script</button><button disabled>Off</button><a href=\"javascript:alert(1)\">JS</a><form enctype=\"multipart/form-data\" action=/u method=post><input name=f><button>Up</button></form>",
        ),
    });
    let mut s = session(&[port]);
    s.open(&format!("http://127.0.0.1:{port}/one")).unwrap();
    let snap = s.snapshot(10_000).unwrap();

    let jump = s
        .act(Action::Click {
            reference: reference(&snap, "link \"Jump\""),
        })
        .unwrap();
    assert!(!jump.navigated);
    assert!(matches!(
        s.act(Action::Click {
            reference: reference(&snap, "button \"Run script\"")
        }),
        Err(ActError::Unsupported(_))
    ));
    assert!(matches!(
        s.act(Action::Click {
            reference: reference(&snap, "button \"Off\"")
        }),
        Err(ActError::Disabled)
    ));
    assert!(matches!(
        s.act(Action::Click {
            reference: reference(&snap, "button \"Up\"")
        }),
        Err(ActError::Unsupported(_))
    ));
    assert!(matches!(
        s.act(Action::Click {
            reference: reference(&snap, "link \"JS\"")
        }),
        Err(ActError::Load(_))
    ));

    s.act(Action::Click {
        reference: reference(&snap, "link \"Next\""),
    })
    .unwrap();
    assert!(s.snapshot(10_000).unwrap().contains("Two"));
    let back = s.act(Action::Back).unwrap();
    assert!(back.url.contains("/one"), "{}", back.url);
    // The jump to `#section` was a step too, as it is in any browser.
    assert!(s.act(Action::Back).unwrap().url.ends_with("/one"));
    assert!(matches!(s.act(Action::Back), Err(ActError::NoHistory)));
    assert!(
        log.lock()
            .unwrap()
            .iter()
            .filter(|r| r.path == "/one")
            .count()
            >= 2
    );
}

#[test]
fn the_diff_after_an_action_names_only_what_changed() {
    let (port, _) =
        app(|_| page("<h1>Cart</h1><input type=checkbox name=gift><button type=button>x</button>"));
    let mut s = session(&[port]);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::Click {
        reference: reference(&snap, "checkbox"),
    })
    .unwrap();
    let d = s.snapshot_diff(10_000).unwrap();
    assert!(
        d.starts_with("~ ") && d.contains("was:") && d.lines().count() == 1,
        "{d}"
    );
}
