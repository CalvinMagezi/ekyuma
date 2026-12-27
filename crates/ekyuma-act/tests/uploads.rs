//! Uploading: only files the lane was given, only to the origins listed for each.

mod common;

use common::{Req, app, page, reference, session};
use ekyuma_act::{ActError, Action, DownloadLimits, Profile, Upload, UploadError};
use ekyuma_core::Secret;

const FORM: &str = "<form action=/up method=post enctype=multipart/form-data>\
    <label>Note <textarea name=note></textarea></label>\
    <label>CV <input type=file name=cv></label>\
    <label>Extra <input type=file name=extra multiple></label>\
    <button name=go value=1>Send</button></form>";

fn site(req: &Req) -> String {
    match req.path.as_str() {
        "/up" => page("<h1>Received</h1>"),
        _ => page(FORM),
    }
}

fn upload(label: &str, origin: &str, data: &str) -> Upload {
    Upload::new(
        label,
        &format!("{label}.txt"),
        "text/plain",
        &[origin],
        data.as_bytes().to_vec(),
    )
    .unwrap()
}

#[test]
fn an_attached_file_is_sent_as_a_browser_sends_it() {
    let (port, log) = app(site);
    let base = format!("http://127.0.0.1:{port}");
    let mut s = session(&[port]);
    s.add_upload(upload("cv", &base, "my work")).unwrap();
    s.add_upload(upload("photo", &base, "pixels")).unwrap();
    s.open(&base).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::Fill {
        reference: reference(&snap, "textbox \"Note\""),
        text: "one\ntwo".into(),
    })
    .unwrap();
    let cv = reference(&snap, "file \"CV\"");
    s.act(Action::Attach {
        reference: cv,
        files: vec!["cv".into()],
    })
    .unwrap();
    let extra = reference(&snap, "file \"Extra\"");
    s.act(Action::Attach {
        reference: extra,
        files: vec!["cv".into(), "photo".into()],
    })
    .unwrap();
    let shown = s.snapshot(10_000).unwrap();
    assert!(shown.contains("cv.txt, photo.txt"), "{shown}");
    assert!(!shown.contains("my work"), "{shown}");
    let send = reference(&shown, "button \"Send\"");
    assert!(s.act(Action::Click { reference: send }).unwrap().navigated);

    let log = log.lock().unwrap();
    let post = log.iter().find(|r| r.method == "POST").unwrap();
    let kind = &post.headers["content-type"];
    let boundary = kind.strip_prefix("multipart/form-data; boundary=").unwrap();
    assert_eq!(post.body.matches(boundary).count(), 6, "{}", post.body);
    assert!(post.body.contains("name=\"note\"\r\n\r\none\r\ntwo\r\n"));
    assert!(post.body.contains(
        "name=\"cv\"; filename=\"cv.txt\"\r\nContent-Type: text/plain\r\n\r\nmy work\r\n"
    ));
    assert!(post.body.contains("name=\"extra\"; filename=\"photo.txt\""));
    assert!(post.body.contains("name=\"go\"\r\n\r\n1\r\n"));
    assert!(!s.events().to_json_lines().contains("my work"));
}

#[test]
fn an_empty_box_says_so_and_a_new_page_forgets_what_was_attached() {
    let (port, log) = app(site);
    let base = format!("http://127.0.0.1:{port}");
    let mut s = session(&[port]);
    s.add_upload(upload("cv", &base, "my work")).unwrap();
    s.open(&base).unwrap();
    let cv = reference(&s.snapshot(10_000).unwrap(), "file \"CV\"");
    s.act(Action::Attach {
        reference: cv,
        files: vec!["cv".into()],
    })
    .unwrap();
    s.open(&base).unwrap();
    let send = reference(&s.snapshot(10_000).unwrap(), "button \"Send\"");
    s.act(Action::Click { reference: send }).unwrap();
    let log = log.lock().unwrap();
    let post = log.iter().find(|r| r.method == "POST").unwrap();
    assert!(!post.body.contains("my work"));
    assert!(post.body.contains("name=\"cv\"; filename=\"\"\r\n"));
}

#[test]
fn a_file_goes_only_where_it_was_allowed() {
    let (here, _) = app(site);
    let (there, stolen) = app(site);
    let here_base = format!("http://127.0.0.1:{here}");
    let there_base = format!("http://127.0.0.1:{there}");

    // Attaching on a page the file does not list.
    let mut s = session(&[here, there]);
    s.add_upload(upload("cv", &here_base, "my work")).unwrap();
    s.open(&there_base).unwrap();
    let cv = reference(&s.snapshot(10_000).unwrap(), "file \"CV\"");
    let attach = Action::Attach {
        reference: cv,
        files: vec!["cv".into()],
    };
    assert!(matches!(s.act(attach), Err(ActError::FileOrigin)));

    // A form on an allowed page that posts somewhere else.
    let away = format!(
        "<form action={there_base}/up method=post enctype=multipart/form-data><input type=file name=f aria-label=F><button>Send</button></form>"
    );
    let (trap, _) = app(move |_| page(&away));
    let trap_base = format!("http://127.0.0.1:{trap}");
    let mut s = session(&[trap, there]);
    s.add_upload(upload("cv", &trap_base, "my work")).unwrap();
    s.open(&trap_base).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::Attach {
        reference: reference(&snap, "file \"F\""),
        files: vec!["cv".into()],
    })
    .unwrap();
    let send = reference(&snap, "button \"Send\"");
    let e = s.act(Action::Click { reference: send }).unwrap_err();
    assert!(matches!(e, ActError::FileOrigin), "{e}");
    assert!(
        stolen
            .lock()
            .unwrap()
            .iter()
            .all(|r| !r.body.contains("my work"))
    );
}

#[test]
fn a_redirect_cannot_carry_a_file_elsewhere() {
    let (there, stolen) = app(site);
    let (here, _) = app(move |req: &Req| match req.path.as_str() {
        "/up" => format!(
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://127.0.0.1:{there}/take\r\nContent-Length: 0\r\n\r\n"
        ),
        _ => page(FORM),
    });
    let base = format!("http://127.0.0.1:{here}");
    let mut s = session(&[here, there]);
    s.add_upload(upload("cv", &base, "my work")).unwrap();
    s.open(&base).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::Attach {
        reference: reference(&snap, "file \"CV\""),
        files: vec!["cv".into()],
    })
    .unwrap();
    let send = reference(&snap, "button \"Send\"");
    assert!(s.act(Action::Click { reference: send }).is_err());
    assert!(stolen.lock().unwrap().is_empty());
}

#[test]
fn what_cannot_be_attached_is_refused() {
    let (port, log) = app(|req: &Req| match req.path.as_str() {
        "/" => page(
            "<form action=/q><input type=file name=f aria-label=F><input aria-label=T name=t><button>Go</button></form>",
        ),
        _ => page("ok"),
    });
    let base = format!("http://127.0.0.1:{port}");
    let mut s = session(&[port]);
    s.add_upload(upload("a", &base, "secret text")).unwrap();
    s.add_upload(upload("b", &base, "b")).unwrap();
    assert!(matches!(
        s.add_upload(upload("a", &base, "x")),
        Err(UploadError::Duplicate)
    ));
    s.open(&base).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    let file = reference(&snap, "file \"F\"");
    let text = reference(&snap, "textbox \"T\"");
    let attach = |r: &str, f: &[&str]| Action::Attach {
        reference: r.to_owned(),
        files: f.iter().map(|s| (*s).to_owned()).collect(),
    };
    assert!(matches!(
        s.act(attach(&text, &["a"])),
        Err(ActError::NotApplicable(_))
    ));
    assert!(matches!(
        s.act(attach(&file, &["nope"])),
        Err(ActError::UnknownFile)
    ));
    assert!(matches!(
        s.act(attach(&file, &["a", "b"])),
        Err(ActError::NotApplicable(_))
    ));
    s.act(attach(&file, &["a"])).unwrap();
    // A form that is not multipart sends the file's name, never its contents.
    let go = reference(&snap, "button \"Go\"");
    s.act(Action::Click { reference: go }).unwrap();
    let log = log.lock().unwrap();
    let last = log.last().unwrap();
    assert_eq!(last.path, "/q?f=a.txt&t=");
    assert_eq!(last.body, "");
}

#[test]
fn an_upload_can_answer_with_a_file_but_a_login_cannot() {
    let (port, _) = app(|req: &Req| match req.path.as_str() {
        "/up" => {
            "HTTP/1.1 200 OK\r\nContent-Type: application/pdf\r\nContent-Length: 4\r\n\r\n%PDF"
                .to_owned()
        }
        _ => page(
            "<form action=/up method=post enctype=multipart/form-data><input type=file name=f aria-label=F><input type=password name=p aria-label=P><button>Convert</button></form>",
        ),
    });
    let base = format!("http://127.0.0.1:{port}");
    let mut s = session(&[port]);
    s.allow_downloads(DownloadLimits::new(None, None));
    s.add_upload(upload("a", &base, "doc")).unwrap();
    s.add_profile(
        Profile::new("demo", &[&base])
            .unwrap()
            .with_secret("pass", Secret::new("pass", "fixture-pass-CANARY-9")),
    );
    s.open(&base).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    let file = Action::Attach {
        reference: reference(&snap, "file \"F\""),
        files: vec!["a".into()],
    };
    s.act(file).unwrap();
    let go = reference(&snap, "button \"Convert\"");
    s.act(Action::Click {
        reference: go.clone(),
    })
    .unwrap();
    assert_eq!(s.new_downloads().len(), 1);
    s.act(Action::FillSecret {
        reference: reference(&snap, "textbox \"P\""),
        profile: "demo".into(),
        secret: "pass".into(),
    })
    .unwrap();
    assert!(s.act(Action::Click { reference: go }).is_err());
    assert!(s.new_downloads().is_empty());
}

#[test]
fn one_request_cannot_be_made_to_hold_a_file_many_times() {
    let (port, _) = app(site);
    let base = format!("http://127.0.0.1:{port}");
    let mut s = session(&[port]);
    let big = "a".repeat(6 * 1024 * 1024);
    s.add_upload(upload("big", &base, &big)).unwrap();
    s.open(&base).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    let attach = |r: &str, f: &[&str]| Action::Attach {
        reference: r.to_owned(),
        files: f.iter().map(|s| (*s).to_owned()).collect(),
    };
    let extra = reference(&snap, "file \"Extra\"");
    assert!(s.act(attach(&extra, &["big", "big"])).is_err());
    s.act(attach(&extra, &["big"])).unwrap();
    s.act(attach(&reference(&snap, "file \"CV\""), &["big"]))
        .unwrap();
    let send = reference(&snap, "button \"Send\"");
    let e = s.act(Action::Click { reference: send }).unwrap_err();
    assert!(matches!(e, ActError::UploadTooLarge), "{e}");
}

#[test]
fn a_script_that_empties_the_box_is_obeyed_and_cannot_fill_one() {
    let (port, log) = app(|req: &Req| match req.path.as_str() {
        "/up" => page("ok"),
        _ => page(
            "<form action=/up method=post enctype=multipart/form-data><input type=file name=a aria-label=A onchange=\"this.value=''\"><input type=file name=b aria-label=B><input type=file name=c aria-label=C><button type=button onclick=\"this.form.c.value='fake.pdf'\">Fake</button><button>Send</button></form>",
        ),
    });
    let base = format!("http://127.0.0.1:{port}");
    let mut s = session(&[port]);
    s.enable_scripts();
    s.add_upload(upload("one", &base, "first")).unwrap();
    s.add_upload(upload("two", &base, "second")).unwrap();
    s.open(&base).unwrap();
    for (name, file) in [("A", "one"), ("B", "two")] {
        let snap = s.snapshot(10_000).unwrap();
        s.act(Action::Attach {
            reference: reference(&snap, &format!("file \"{name}\"")),
            files: vec![file.to_owned()],
        })
        .unwrap();
    }
    let fake = reference(&s.snapshot(10_000).unwrap(), "button \"Fake\"");
    s.act(Action::Click { reference: fake }).unwrap();
    let shown = s.snapshot(10_000).unwrap();
    assert!(shown.contains("two.txt"), "{shown}");
    assert!(!shown.contains("one.txt"), "{shown}");
    assert!(!shown.contains("fake.pdf"), "{shown}");
    let send = reference(&shown, "button \"Send\"");
    s.act(Action::Click { reference: send }).unwrap();
    let log = log.lock().unwrap();
    let post = log.iter().find(|r| r.method == "POST").unwrap();
    assert!(!post.body.contains("first"), "{}", post.body);
    assert!(post.body.contains("second"), "{}", post.body);
}

#[test]
fn a_file_needs_an_origin_a_plain_type_and_a_small_size() {
    let origin = &["https://app.example.com"];
    let make = |kind: &str, origins: &[&str], len: usize| {
        Upload::new("a", "a", kind, origins, vec![0; len]).map(|_| ())
    };
    assert!(matches!(
        make("text/plain", &[], 1),
        Err(UploadError::NoOrigins)
    ));
    for kind in ["text", "text/plain\r\nX: y", "a/b/c", "/"] {
        assert!(
            matches!(make(kind, origin, 1), Err(UploadError::ContentType)),
            "{kind}"
        );
    }
    assert!(matches!(
        make("text/plain", origin, 11 * 1024 * 1024),
        Err(UploadError::TooLarge)
    ));
}
