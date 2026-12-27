//! Files a run is handed: kept when the host asked, bounded, and never in place of the page.

mod common;

use common::{Req, app, page, reference, session};
use ekyuma_act::{ActError, Action, DownloadLimits, LoadError, Profile};
use ekyuma_core::Secret;

const CANARY: &str = "fixture-pass-CANARY-7";

fn file(content_type: &str, extra: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\n{extra}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

fn site(req: &Req) -> String {
    match req.path.as_str() {
        "/" => page(
            "<a href=/statement.pdf>Statement</a>\
             <a href=/export>Export</a>\
             <a href=/terms download=terms.html>Save terms</a>\
             <a href=/gone download>Gone</a>\
             <form action=/export method=post><button>Get CSV</button></form>",
        ),
        "/statement.pdf" => file("application/pdf", "", "%PDF-1.4 statement"),
        "/export" => file(
            "text/csv; charset=utf-8",
            "Content-Disposition: attachment; filename=\"../march.csv\"\r\n",
            &format!("name,value\nkey,{CANARY}\n"),
        ),
        "/terms" => page("<h1>Terms</h1>"),
        "/notice" => file(
            "text/html",
            "Content-Disposition: attachment\r\n",
            "<h1>Notice</h1>",
        ),
        _ => "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}"
            .to_owned(),
    }
}

#[test]
fn without_downloads_a_file_is_still_an_error() {
    let (port, _) = app(site);
    let mut s = session(&[port]);
    let e = s
        .open(&format!("http://127.0.0.1:{port}/statement.pdf"))
        .unwrap_err();
    assert!(
        matches!(e, ActError::Load(LoadError::NotHtml { .. })),
        "{e}"
    );
    assert!(s.new_downloads().is_empty());
}

#[test]
fn a_link_to_a_file_keeps_it_and_leaves_the_page() {
    let (port, _) = app(site);
    let mut s = session(&[port]);
    s.allow_downloads(DownloadLimits::new(None, None));
    let home = format!("http://127.0.0.1:{port}/");
    s.open(&home).unwrap();
    let link = reference(&s.snapshot(10_000).unwrap(), "\"Statement\"");
    let done = s.act(Action::Click { reference: link }).unwrap();
    assert!(!done.navigated);
    assert_eq!(done.url, home);

    let new = s.new_downloads();
    assert_eq!(new.len(), 1);
    assert_eq!(new[0].name, "statement.pdf");
    assert_eq!(new[0].content_type, "application/pdf");
    assert!(s.new_downloads().is_empty(), "told once");
    let got = s.download(new[0].number).unwrap();
    assert_eq!(got.data, b"%PDF-1.4 statement");
    assert!(!got.altered);
    assert!(matches!(s.download(2), Err(ActError::NoDownload)));
    assert!(matches!(s.download(0), Err(ActError::NoDownload)));
}

#[test]
fn a_form_can_answer_with_a_file_and_a_secret_in_it_is_blanked() {
    let (port, _) = app(site);
    let mut s = session(&[port]);
    s.allow_downloads(DownloadLimits::new(None, None));
    s.add_profile(
        Profile::new("demo", &[&format!("http://127.0.0.1:{port}")])
            .unwrap()
            .with_secret("pass", Secret::new("pass", CANARY)),
    );
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let button = reference(&s.snapshot(10_000).unwrap(), "\"Get CSV\"");
    s.act(Action::Click { reference: button }).unwrap();

    let new = s.new_downloads();
    assert_eq!(new[0].name, "march.csv");
    assert_eq!(new[0].content_type, "text/csv");
    let got = s.download(1).unwrap();
    let text = String::from_utf8(got.data).unwrap();
    assert!(got.altered);
    assert!(!text.contains(CANARY), "{text}");
    assert!(text.contains("[secret:pass]"), "{text}");
}

#[test]
fn a_download_link_saves_a_page_and_an_attachment_is_not_shown() {
    let (port, _) = app(site);
    let mut s = session(&[port]);
    s.allow_downloads(DownloadLimits::new(None, None));
    let base = format!("http://127.0.0.1:{port}");
    s.open(&format!("{base}/")).unwrap();
    let link = reference(&s.snapshot(10_000).unwrap(), "\"Save terms\"");
    assert!(!s.act(Action::Click { reference: link }).unwrap().navigated);
    s.open(&format!("{base}/notice")).unwrap();
    let names: Vec<String> = s.new_downloads().into_iter().map(|d| d.name).collect();
    assert_eq!(names, ["terms.html", "notice"]);
    assert_eq!(s.download(1).unwrap().data, b"<h1>Terms</h1>");

    let gone = reference(&s.snapshot(10_000).unwrap(), "\"Gone\"");
    let e = s.act(Action::Click { reference: gone }).unwrap_err();
    assert!(matches!(e, ActError::DownloadFailed(404)), "{e}");
}

#[test]
fn an_error_answer_is_not_kept_as_a_file() {
    let (port, _) = app(site);
    let mut s = session(&[port]);
    s.allow_downloads(DownloadLimits::new(None, None));
    let e = s
        .open(&format!("http://127.0.0.1:{port}/api/missing"))
        .unwrap_err();
    assert!(
        matches!(e, ActError::Load(LoadError::NotHtml { status: 404, .. })),
        "{e}"
    );
    assert!(s.new_downloads().is_empty());
}

#[test]
fn a_secret_cannot_ride_out_in_a_name_or_a_type() {
    let secret = "Aa?bb:CCdd99";
    let (port, _) = app(move |_| {
        file(
            &format!("application/{secret}"),
            &format!("Content-Disposition: attachment; filename=\"{secret}.csv\"\r\n"),
            "x",
        )
    });
    let mut s = session(&[port]);
    s.allow_downloads(DownloadLimits::new(None, None));
    let base = format!("http://127.0.0.1:{port}");
    s.add_profile(
        Profile::new("demo", &[&base])
            .unwrap()
            .with_secret("pass", Secret::new("pass", secret)),
    );
    s.open(&format!("{base}/x")).unwrap();
    let new = s.new_downloads();
    let shown = format!("{} {}", new[0].name, new[0].content_type).to_lowercase();
    assert!(!shown.contains("bbccdd99"), "{shown}");
    assert!(!shown.contains("ccdd99"), "{shown}");
}

#[test]
fn a_listener_that_fetches_the_file_is_not_followed_by_the_default_action() {
    let (port, log) = app(|req: &Req| match req.path.as_str() {
        "/" => page(
            "<form action=/export method=post><button onclick=\"this.form.submit()\">Go</button></form>",
        ),
        _ => file("application/json", "", "{}"),
    });
    let mut s = session(&[port]);
    s.enable_scripts();
    s.allow_downloads(DownloadLimits::new(None, None));
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let button = reference(&s.snapshot(10_000).unwrap(), "\"Go\"");
    s.act(Action::Click { reference: button }).unwrap();
    assert_eq!(s.new_downloads().len(), 1);
    let posts = log
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.method == "POST")
        .count();
    assert_eq!(posts, 1);
}

#[test]
fn a_login_answer_is_never_a_file_and_a_file_is_not_a_sign_in_page() {
    let (port, _) = app(|req: &Req| match req.path.as_str() {
        "/" => page(
            "<form method=post action=/session><input name=email type=email><input name=password type=password><button>Sign in</button></form>",
        ),
        _ => file("application/json", "", "{}"),
    });
    let mut s = session(&[port]);
    s.allow_downloads(DownloadLimits::new(None, None));
    let base = format!("http://127.0.0.1:{port}");
    s.add_profile(
        Profile::new("demo", &[&base])
            .unwrap()
            .with_secret("user", Secret::new("user", "someone@example.com"))
            .with_secret("pass", Secret::new("pass", CANARY)),
    );
    s.open(&format!("{base}/")).unwrap();
    // The file leaves the form up: signing in "there" must not use it.
    let e = s
        .sign_in(Some("demo"), Some(&format!("{base}/data")))
        .unwrap_err();
    assert!(matches!(e, ActError::NoForm), "{e}");
    let e = s.sign_in(Some("demo"), None).unwrap_err();
    assert!(
        matches!(e, ActError::Load(LoadError::NotHtml { .. })),
        "{e}"
    );
    assert_eq!(
        s.new_downloads().len(),
        1,
        "only the one asked for by address"
    );
}

#[test]
fn a_page_that_follows_a_login_can_still_hand_over_a_file() {
    let (port, _) = app(|req: &Req| match req.path.as_str() {
        "/" => page(
            "<form method=post action=/session><input name=password type=password aria-label=P><button>Go</button></form>",
        ),
        "/session" => page("<script>location.href='/report'</script>"),
        _ => file("text/csv", "", "a,b"),
    });
    let mut s = session(&[port]);
    s.enable_scripts();
    s.allow_downloads(DownloadLimits::new(None, None));
    let base = format!("http://127.0.0.1:{port}");
    s.add_profile(
        Profile::new("demo", &[&base])
            .unwrap()
            .with_secret("pass", Secret::new("pass", CANARY)),
    );
    s.open(&format!("{base}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::FillSecret {
        reference: reference(&snap, "textbox \"P\""),
        profile: "demo".into(),
        secret: "pass".into(),
    })
    .unwrap();
    let go = reference(&snap, "button \"Go\"");
    s.act(Action::Click { reference: go }).unwrap();
    assert_eq!(s.new_downloads().len(), 1);
}

#[test]
fn without_downloads_an_html_attachment_still_loads() {
    let (port, _) = app(site);
    let mut s = session(&[port]);
    let done = s.open(&format!("http://127.0.0.1:{port}/notice")).unwrap();
    assert!(done.navigated);
}

#[test]
fn a_run_holds_only_as_much_as_the_host_allowed() {
    let (port, _) = app(site);
    let pdf = format!("http://127.0.0.1:{port}/statement.pdf");

    let mut s = session(&[port]);
    s.allow_downloads(DownloadLimits::new(Some(30), None));
    s.open(&pdf).unwrap();
    let e = s.open(&pdf).unwrap_err();
    assert!(matches!(e, ActError::DownloadTooLarge), "{e}");

    let mut s = session(&[port]);
    s.allow_downloads(DownloadLimits::new(None, Some(1)));
    s.open(&pdf).unwrap();
    let e = s.open(&pdf).unwrap_err();
    assert!(matches!(e, ActError::TooManyDownloads), "{e}");
    assert_eq!(s.new_downloads().len(), 1);
}
