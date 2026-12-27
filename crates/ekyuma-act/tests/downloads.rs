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
