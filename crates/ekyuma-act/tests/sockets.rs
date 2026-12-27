//! WebSockets through the policy door, against the fixture app's `/ws` echo socket.

mod common;

use common::{Req, app, page, reference, session};
use ekyuma_act::{Action, Session};
use ekyuma_core::Event;
use ekyuma_net::StaticResolver;

fn live_session() -> (Session<StaticResolver>, u16) {
    let port = ekyuma_fixtures::start();
    let mut s = session(&[port]);
    s.enable_scripts();
    (s, port)
}

fn send(s: &mut Session<StaticResolver>, text: &str) {
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::Fill {
        reference: reference(&snap, "textbox \"Message\""),
        text: text.to_owned(),
    })
    .unwrap();
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::Click {
        reference: reference(&snap, "button \"Send\""),
    })
    .unwrap();
}

#[test]
fn a_page_hears_the_server_and_its_own_messages_are_echoed() {
    let (mut s, port) = live_session();
    s.open(&format!("http://127.0.0.1:{port}/live")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    assert!(snap.contains("listitem \"open\""), "{snap}");
    assert!(snap.contains("got hello"), "{snap}");
    send(&mut s, "ping");
    let snap = s.snapshot(10_000).unwrap();
    assert!(snap.contains("got echo:ping"), "{snap}");
}

#[test]
fn messages_that_arrive_together_arrive_in_order() {
    let (mut s, port) = live_session();
    s.open(&format!("http://127.0.0.1:{port}/live")).unwrap();
    send(&mut s, "three");
    let snap = s.snapshot(10_000).unwrap();
    let at = |t: &str| snap.find(t).unwrap_or_else(|| panic!("{t} in {snap}"));
    assert!(
        at("got n1") < at("got n2") && at("got n2") < at("got n3"),
        "{snap}"
    );
}

#[test]
fn the_server_closing_and_the_connection_dropping_are_told_apart() {
    let (mut s, port) = live_session();
    s.open(&format!("http://127.0.0.1:{port}/live")).unwrap();
    send(&mut s, "bye");
    assert!(s.snapshot(10_000).unwrap().contains("closed 1000"));
    drop(s); // one page runtime per thread

    let (mut s, port) = live_session();
    s.open(&format!("http://127.0.0.1:{port}/live")).unwrap();
    send(&mut s, "drop");
    assert!(s.snapshot(10_000).unwrap().contains("closed 1006"));
}

#[test]
fn the_log_shows_the_socket_as_a_request_with_the_query_removed() {
    let port = ekyuma_fixtures::start();
    let html = format!(
        "<title>t</title><script>new WebSocket('ws://127.0.0.1:{port}/ws?ticket=SECRETTICKET');</script>"
    );
    let (p2, _) = app(move |_: &Req| page(&html));
    // The page is served from another port that the session also allows.
    let mut s2 = session(&[port, p2]);
    s2.enable_scripts();
    s2.open(&format!("http://127.0.0.1:{p2}/")).unwrap();
    let text = format!("{:?}", s2.events().events());
    assert!(text.contains("/ws?[query]"), "{text}");
    assert!(!text.contains("SECRETTICKET"), "{text}");
    assert!(
        s2.events()
            .events()
            .iter()
            .any(|e| matches!(e, Event::Response { status: 101, .. })),
        "{text}"
    );
}

#[test]
fn a_socket_to_an_address_the_door_does_not_list_is_refused_and_the_page_sees_it_fail() {
    let (p2, _) = app(|_: &Req| {
        page(
            "<title>t</title><p id=o>waiting</p><script>
            const w = new WebSocket('ws://192.0.2.1:9/x');
            w.onerror = () => { document.getElementById('o').textContent = 'error'; };
            w.onclose = (e) => { document.getElementById('o').textContent += ' closed ' + e.code + ' ' + w.readyState; };
            </script>",
        )
    });
    let mut s = session(&[p2]);
    s.enable_scripts();
    s.open(&format!("http://127.0.0.1:{p2}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    assert!(snap.contains("error closed 1006 3"), "{snap}");
    assert!(
        s.events()
            .events()
            .iter()
            .any(|e| matches!(e, Event::Refused { .. })),
        "{:?}",
        s.events().events()
    );
}

#[test]
fn wait_returns_when_the_page_hears_something_and_at_once_when_nothing_can_happen() {
    let port = ekyuma_fixtures::start();
    let html = format!(
        "<title>t</title><ul id=l></ul><script>
        const w = new WebSocket('ws://127.0.0.1:{port}/ws');
        w.onmessage = (e) => {{ const li = document.createElement('li'); li.textContent = e.data; document.getElementById('l').appendChild(li); }};
        w.onopen = () => setTimeout(() => w.send('later'), 3000);
        </script>"
    );
    let (p2, _) = app(move |_: &Req| page(&html));
    let mut s = session(&[port, p2]);
    s.enable_scripts();
    s.open(&format!("http://127.0.0.1:{p2}/")).unwrap();
    // `hello` came while loading; the page's own timer sends `later` after 3 seconds of page time.
    let w = s.wait(10_000).unwrap();
    assert!(w.changed);
    let snap = s.snapshot(10_000).unwrap();
    assert!(snap.contains("later") || snap.contains("echo"), "{snap}");

    // No script, no socket, no timer: nothing can happen, so wait does not sleep.
    let (p3, _) = app(|_: &Req| page("<title>plain</title><p>x</p>"));
    let mut s = session(&[p3]);
    s.enable_scripts();
    s.open(&format!("http://127.0.0.1:{p3}/")).unwrap();
    let t = std::time::Instant::now();
    let w = s.wait(5_000).unwrap();
    assert!(!w.changed && t.elapsed().as_millis() < 500);
}
