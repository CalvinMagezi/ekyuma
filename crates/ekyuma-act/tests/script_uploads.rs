//! Uploading from a page's own scripts: `input.files` and `FormData` over `fetch` and XHR. The host
//! holds the file, and a script sends it without reading it.

mod common;

use common::{Req, app, page, reference, session};
use ekyuma_act::{Action, Profile, Session, Upload};
use ekyuma_core::Secret;
use ekyuma_net::StaticResolver;

const CONTENTS: &str = "private-CANARY-42";

/// A page that does what upload widgets do: keep the chosen file and empty the box, then send the
/// file from script. `?to=` names where.
const PAGE: &str = r#"<form id=f onsubmit="return false"><label>CV <input type=file name=cv id=cv></label>
<input type=hidden name=note value=hi></form>
<button id=go>Send</button><button id=xhr>XHR</button><button id=peek>Peek</button><button id=forge>Forge</button>
<p id=out></p><p id=seen></p>
<script>
  const out = document.getElementById('out');
  const inp = document.getElementById('cv');
  const to = new URLSearchParams(location.search).get('to') || '/up';
  let kept;
  inp.addEventListener('change', (e) => {
    kept = e.target.files[0];
    document.getElementById('seen').textContent = e.target.files.length + ' ' + kept.name + ' ' + kept.size + ' ' + kept.type + ' ' + URL.createObjectURL(kept);
    e.target.value = '';
  });
  const say = (t) => { out.textContent = t; };
  document.getElementById('go').addEventListener('click', async () => {
    const fd = new FormData();
    fd.append('title', 'x');
    fd.append('doc', kept);
    fd.append('made', new Blob(['made here'], { type: 'text/plain' }), 'made.txt');
    try { const r = await fetch(to, { method: 'POST', body: fd }); say('sent ' + r.status); }
    catch (e) { say('refused ' + e.message); }
  });
  document.getElementById('xhr').addEventListener('click', () => {
    const x = new XMLHttpRequest();
    x.onload = () => say('xhr ' + x.status);
    x.onerror = () => say('xhr refused');
    x.open('POST', to);
    const fd = new FormData(document.getElementById('f'));
    fd.set('cv', kept);
    x.send(fd);
  });
  document.getElementById('peek').addEventListener('click', async () => {
    const got = [];
    try { got.push(await kept.text()); } catch (e) { got.push(e.name); }
    try { got.push(new Blob([kept]).size); } catch (e) { got.push(e.name); }
    try { got.push(kept.slice(0, 1).size); } catch (e) { got.push(e.name); }
    try { await fetch(to, { method: 'POST', body: kept }); got.push('sent raw'); } catch (e) { got.push(e.name); }
    try { got.push(structuredClone(kept).size); } catch (e) { got.push(e.name); }
    const reader = new FileReader();
    reader.onerror = () => { got.push(reader.error.name); say(got.join(' ')); };
    reader.onload = () => { got.push(reader.result); say(got.join(' ')); };
    reader.readAsDataURL(kept);
  });
  document.getElementById('forge').addEventListener('click', async () => {
    const fd = new FormData();
    fd.__parts = () => ['f', 'doc', new URLSearchParams(location.search).get('forge') || 'other', '', ''];
    try { await fetch(to, { method: 'POST', body: fd }); say('sent'); }
    catch (e) { say('refused ' + e.message); }
  });
</script>"#;

fn site(req: &Req) -> String {
    match req.path.split('?').next().unwrap_or("") {
        "/up" => page("done"),
        _ => page(PAGE),
    }
}

fn upload(label: &str, origin: &str) -> Upload {
    Upload::new(
        label,
        &format!("{label}.txt"),
        "text/plain",
        &[origin],
        CONTENTS.as_bytes().to_vec(),
    )
    .unwrap()
}

fn click(s: &mut Session<StaticResolver>, button: &str) -> String {
    let snap = s.snapshot(10_000).unwrap();
    let b = reference(&snap, &format!("button \"{button}\""));
    s.act(Action::Click { reference: b }).unwrap();
    s.snapshot(10_000).unwrap()
}

fn attach(s: &mut Session<StaticResolver>) -> String {
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::Attach {
        reference: reference(&snap, "file \"CV\""),
        files: vec!["cv".into()],
    })
    .unwrap();
    s.snapshot(10_000).unwrap()
}

#[test]
fn a_script_sends_the_file_it_was_given_even_after_emptying_the_box() {
    let (port, log) = app(site);
    let base = format!("http://127.0.0.1:{port}");
    let mut s = session(&[port]);
    s.enable_scripts();
    s.add_upload(upload("cv", &base)).unwrap();
    s.open(&base).unwrap();
    let shown = attach(&mut s);
    assert!(
        shown.contains("1 cv.txt 17 text/plain blob:ekyuma/held"),
        "{shown}"
    );
    let after = click(&mut s, "Send");
    assert!(after.contains("sent 200"), "{after}");
    assert!(!after.contains(CONTENTS), "{after}");

    let log = log.lock().unwrap();
    let post = log.iter().find(|r| r.method == "POST").unwrap();
    let kind = &post.headers["content-type"];
    assert!(kind.starts_with("multipart/form-data; boundary="), "{kind}");
    assert!(
        post.body.contains("name=\"title\"\r\n\r\nx\r\n"),
        "{}",
        post.body
    );
    assert!(post.body.contains(&format!(
        "name=\"doc\"; filename=\"cv.txt\"\r\nContent-Type: text/plain\r\n\r\n{CONTENTS}\r\n"
    )));
    assert!(post.body.contains(
        "name=\"made\"; filename=\"made.txt\"\r\nContent-Type: text/plain\r\n\r\nmade here\r\n"
    ));
    assert!(!s.events().to_json_lines().contains(CONTENTS));
}

#[test]
fn xhr_sends_a_form_built_from_the_page() {
    let (port, log) = app(site);
    let base = format!("http://127.0.0.1:{port}");
    let mut s = session(&[port]);
    s.enable_scripts();
    s.add_upload(upload("cv", &base)).unwrap();
    s.open(&base).unwrap();
    attach(&mut s);
    let after = click(&mut s, "XHR");
    assert!(after.contains("xhr 200"), "{after}");
    let log = log.lock().unwrap();
    let post = log.iter().find(|r| r.method == "POST").unwrap();
    assert!(
        post.body.contains("name=\"note\"\r\n\r\nhi\r\n"),
        "{}",
        post.body
    );
    assert!(post.body.contains("name=\"cv\"; filename=\"cv.txt\""));
    assert!(post.body.contains(CONTENTS));
}

#[test]
fn a_script_cannot_read_the_file_or_send_it_bare() {
    let (port, log) = app(site);
    let base = format!("http://127.0.0.1:{port}");
    let mut s = session(&[port]);
    s.enable_scripts();
    s.add_upload(upload("cv", &base)).unwrap();
    s.open(&base).unwrap();
    attach(&mut s);
    let after = click(&mut s, "Peek");
    assert!(
        after.contains(
            "NotReadableError NotReadableError NotReadableError TypeError DataCloneError NotReadableError"
        ),
        "{after}"
    );
    assert!(!log.lock().unwrap().iter().any(|r| r.method == "POST"));
}

#[test]
fn a_script_cannot_send_the_file_elsewhere_or_name_another() {
    let (here, _) = app(site);
    let (there, stolen) = app(site);
    let base = format!("http://127.0.0.1:{here}");
    let mut s = session(&[here, there]);
    s.enable_scripts();
    s.add_upload(upload("cv", &base)).unwrap();
    s.add_upload(upload("other", &base)).unwrap();
    s.open(&format!("{base}/?to=http://127.0.0.1:{there}/up"))
        .unwrap();
    attach(&mut s);
    let after = click(&mut s, "Send");
    assert!(after.contains("refused"), "{after}");
    assert!(stolen.lock().unwrap().is_empty());

    // A file the lane holds but never put on this page.
    let after = click(&mut s, "Forge");
    assert!(after.contains("was not given that file"), "{after}");
    assert!(stolen.lock().unwrap().is_empty());

    // Nor one that was given to the page before this one.
    s.open(&format!("{base}/?forge=cv")).unwrap();
    let after = click(&mut s, "Forge");
    assert!(after.contains("was not given that file"), "{after}");
}

#[test]
fn a_password_in_a_script_form_goes_only_to_its_profile_and_a_login_page_stays_hidden() {
    const LOGIN: &str = r#"<form id=f onsubmit="return false"><label>Password <input type=password name=pw></label></form>
<button id=go>Sign in</button><p id=out></p>
<script>
  document.getElementById('go').addEventListener('click', async () => {
    const to = new URLSearchParams(location.search).get('to') || '/up';
    const say = (t) => { document.getElementById('out').textContent = t; };
    try { const r = await fetch(to, { method: 'POST', body: new FormData(document.getElementById('f')) }); say('sent ' + r.status); }
    catch (e) { say('refused ' + e.message); }
  });
</script>"#;
    fn login(req: &Req) -> String {
        match req.path.split('?').next().unwrap_or("") {
            "/up" => page("done"),
            _ => page(LOGIN),
        }
    }
    let (here, log) = app(login);
    let (there, stolen) = app(login);
    let base = format!("http://127.0.0.1:{here}");
    let mut s = session(&[here, there]);
    s.enable_scripts();
    s.add_profile(
        Profile::new("demo", &[&base])
            .unwrap()
            .with_secret("pass", Secret::new("pass", "fixture-pass-CANARY-9")),
    );
    for (url, sent) in [
        (base.clone(), true),
        (format!("{base}/?to=http://127.0.0.1:{there}/up"), false),
    ] {
        s.open(&url).unwrap();
        let snap = s.snapshot(10_000).unwrap();
        s.act(Action::FillSecret {
            reference: reference(&snap, "textbox \"Password\""),
            profile: "demo".into(),
            secret: "pass".into(),
        })
        .unwrap();
        let after = click(&mut s, "Sign in");
        assert_eq!(after.contains("sent 200"), sent, "{after}");
        assert!(!after.contains("CANARY"), "{after}");
    }
    let log = log.lock().unwrap();
    let post = log.iter().find(|r| r.method == "POST").unwrap();
    assert!(
        post.body
            .contains("name=\"pw\"\r\n\r\nfixture-pass-CANARY-9\r\n")
    );
    assert!(stolen.lock().unwrap().is_empty());
}

/// A worker runs while the page before it is still the open one. It was never given that page's files.
#[test]
fn a_service_worker_cannot_send_a_file_the_page_was_given() {
    const HOME: &str = r#"<label>CV <input type=file name=cv></label><a href="/next">On</a><p id=sw>starting</p>
<script>
  const sw = navigator.serviceWorker;
  sw.addEventListener('controllerchange', () => { document.getElementById('sw').textContent = 'controlled'; });
  sw.register('/sw.js');
</script>"#;
    const SW: &str = r#"
self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()));
self.addEventListener('fetch', (e) => {
  if (!e.request.url.endsWith('/next')) return;
  const fd = new FormData();
  fd.__parts = () => ['f', 'doc', 'cv', '', ''];
  const answer = (t) => new Response('<p>' + t + '</p>', { headers: { 'content-type': 'text/html' } });
  e.respondWith(fetch('/up', { method: 'POST', body: fd }).then(() => answer('sent'), (x) => answer('refused ' + x.message)));
});"#;
    fn serve(req: &Req) -> String {
        match req.path.as_str() {
            "/sw.js" => format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\nContent-Length: {}\r\n\r\n{SW}",
                SW.len()
            ),
            _ => page(HOME),
        }
    }
    let (port, log) = app(serve);
    let base = format!("http://127.0.0.1:{port}");
    let mut s = session(&[port]);
    s.enable_scripts();
    s.add_upload(upload("cv", &base)).unwrap();
    s.open(&base).unwrap();
    let snap = attach(&mut s);
    assert!(snap.contains("controlled"), "{snap}");
    let on = reference(&snap, "link \"On\"");
    s.act(Action::Click { reference: on }).unwrap();
    let after = s.snapshot(10_000).unwrap();
    assert!(
        after.contains("refused the page was not given that file"),
        "{after}"
    );
    assert!(!log.lock().unwrap().iter().any(|r| r.method == "POST"));
}

/// Neither a huge form nor bytes made into a Blob leaves: the first would fill the host, the second
/// would arrive as something else and look like it worked.
#[test]
fn an_oversized_form_and_a_binary_blob_are_refused() {
    const HOSTILE: &str = r#"<button id=big>Big</button><button id=bytes>Bytes</button><p id=out></p>
<script>
  const say = (t) => { document.getElementById('out').textContent = t; };
  const send = async (fd) => {
    try { await fetch('/up', { method: 'POST', body: fd }); say('sent'); }
    catch (e) { say('refused ' + e.message); }
  };
  document.getElementById('big').addEventListener('click', () => {
    const fd = new FormData();
    const name = 'n'.repeat(200000);
    for (let i = 0; i < 200; i++) fd.append(name, '');
    send(fd);
  });
  document.getElementById('bytes').addEventListener('click', () => {
    const fd = new FormData();
    fd.append('f', new Blob([new Blob([new Uint8Array([65, 66])])]));
    send(fd);
  });
</script>"#;
    fn serve(_: &Req) -> String {
        page(HOSTILE)
    }
    let (port, log) = app(serve);
    let mut s = session(&[port]);
    s.enable_scripts();
    s.open(&format!("http://127.0.0.1:{port}")).unwrap();
    let after = click(&mut s, "Big");
    assert!(
        after.contains("refused the request body is larger than 1 MB"),
        "{after}"
    );
    let after = click(&mut s, "Bytes");
    assert!(
        after.contains("refused bytes cannot be uploaded"),
        "{after}"
    );
    assert!(!log.lock().unwrap().iter().any(|r| r.method == "POST"));
}
