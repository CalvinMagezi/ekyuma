//! What a redirected navigation tells the site it is sent to.

mod common;

use common::{Req, app, page, redirect, reference, session};
use ekyuma_act::Action;

#[test]
fn a_token_in_a_page_address_does_not_follow_a_redirect_off_the_site() {
    let (other, seen) = app(|_: &Req| page("<title>There</title>"));
    let away = format!("http://127.0.0.1:{other}/in");
    let (port, _) = app(move |r: &Req| match r.path.as_str() {
        "/out" => redirect(&away, None),
        _ => page("<a href=/out>Leave</a>"),
    });
    let mut s = session(&[port, other]);
    s.open(&format!("http://127.0.0.1:{port}/reset?token=abc123"))
        .unwrap();
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::Click {
        reference: reference(&snap, "link \"Leave\""),
    })
    .unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(
        seen[0].headers.get("referer"),
        Some(&format!("http://127.0.0.1:{port}/"))
    );
}
