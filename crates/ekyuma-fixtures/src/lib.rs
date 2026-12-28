//! A fixed web app for tests: a login form that sets a cookie, a page that echoes the account name
//! carelessly, a form with every control kind that echoes what it received, and a few links.
//!
//! The "secrets" below are public test values. They exist so a canary can be searched for.

mod shop;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;

use shop::Shop;
pub use shop::{BUYER, BUYER_PASSWORD, SELLER, SELLER_PASSWORD};

pub const USER: &str = "fixture-user@example.com";
pub const PASSWORD: &str = "fixture-pass-CANARY-1";

fn page(status: &str, body: &str, extra: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> &'a str {
    headers
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
        .unwrap_or("")
}

fn route(method: &str, path: &str, headers: &[(String, String)], body: &str) -> String {
    let cookie = headers
        .iter()
        .find(|(k, _)| k == "cookie")
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    let path_only = path.split('?').next().unwrap_or(path);
    match (method, path_only) {
        ("GET", "/") => page(
            "200 OK",
            "<title>Fixtures</title><h1>Fixtures</h1><a href=/login>Sign in</a> <a href=/form>Form</a> <a href=/two>Two</a>",
            "",
        ),
        ("GET", "/report.csv") => {
            let body = "item,total\nfeed,40\n";
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/csv; charset=utf-8\r\nContent-Disposition: attachment; filename=\"report.csv\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        }
        ("GET", "/upload") => page(
            "200 OK",
            r#"<title>Upload</title><h1>Upload</h1><form action="/upload" method="post" enctype="multipart/form-data">
            <label>CV <input type="file" name="cv"></label><button>Send</button></form>"#,
            "",
        ),
        ("POST", "/upload") => {
            let got = if body.contains("filename=\"cv.txt\"") && body.contains("my work") {
                "Received cv.txt"
            } else {
                "Nothing received"
            };
            page(
                "200 OK",
                &format!("<title>Upload</title><h1>{got}</h1>"),
                "",
            )
        }
        ("GET", "/two") => page(
            "200 OK",
            "<title>Two</title><h1>Two</h1><a href=/>Home</a>",
            "",
        ),
        ("GET", "/login") => page(
            "200 OK",
            r#"<title>Sign in</title><h1>Sign in</h1><form action="/session" method="post">
            <label>Email <input name="email" type="email"></label>
            <label>Password <input name="password" type="password"></label>
            <input type="hidden" name="csrf" value="tok123">
            <button type="submit" name="go" value="1">Sign in</button></form>"#,
            "",
        ),
        ("POST", "/session") => {
            let good = body.contains("csrf=tok123")
                && body.contains("email=fixture-user%40example.com")
                && body.contains(&format!("password={PASSWORD}"));
            if good {
                page(
                    "303 See Other",
                    "",
                    "Location: /home\r\nSet-Cookie: sid=fixture-session; Path=/; HttpOnly\r\n",
                )
            } else {
                // A careless failure page: it shows what it was sent.
                page(
                    "200 OK",
                    &format!(
                        "<title>Sign in failed</title><h1>Wrong details</h1><pre>{}</pre>",
                        escape(body)
                    ),
                    "",
                )
            }
        }
        ("GET", "/home") => {
            if cookie.contains("sid=fixture-session") {
                page(
                    "200 OK",
                    &format!(
                        "<title>Home</title><h1>Welcome</h1><p>Signed in as {USER}</p><input name=who value=\"{USER}\">"
                    ),
                    "",
                )
            } else {
                page("303 See Other", "", "Location: /login\r\n")
            }
        }
        ("GET", "/app") => page(
            "200 OK",
            r#"<title>App</title><h1>Counter</h1><p id=count>Count: 0</p><button id=inc>Add one</button>
            <script>
              let n = 0;
              document.getElementById('inc').addEventListener('click', () => { n++; document.getElementById('count').textContent = 'Count: ' + n; console.log('clicked ' + n); });
              setTimeout(() => { const p = document.createElement('p'); p.textContent = 'Loaded later'; document.body.appendChild(p); }, 300);
            </script>
            <script src="/app.js"></script>"#,
            "",
        ),
        ("GET", "/app.js") => {
            let body = "document.title = 'App (script ran)';";
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/javascript\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        }
        ("GET", "/live") => page(
            "200 OK",
            r#"<title>Live</title><h1>Live</h1><ul id=log></ul><input id=msg aria-label=Message><button id=send>Send</button>
            <script>
              const log = document.getElementById('log');
              const add = (t) => { const li = document.createElement('li'); li.textContent = t; log.appendChild(li); };
              const ws = new WebSocket('ws://' + location.host + '/ws');
              ws.onopen = () => add('open');
              ws.onmessage = (e) => add('got ' + e.data);
              ws.onclose = (e) => add('closed ' + e.code);
              document.getElementById('send').addEventListener('click', () => { if (ws.readyState === WebSocket.OPEN) ws.send(document.getElementById('msg').value); });
            </script>"#,
            "",
        ),
        ("GET", "/form") => page(
            "200 OK",
            r#"<title>Form</title><form action="/save" method="post">
            <input name="title" value="A &amp; B">
            <textarea name="notes">line one</textarea>
            <input type="checkbox" name="news" value="yes" checked>
            <input type="checkbox" name="terms">
            <input type="radio" name="plan" value="free" checked><input type="radio" name="plan" value="pro">
            <select name="country"><option value="ug">Uganda<option value="ke">Kenya</select>
            <input name="skipped" disabled value="x">
            <input type="hidden" name="csrf" value="t0">
            <button name="act" value="save">Save</button><button name="act" value="draft">Draft</button></form>"#,
            "",
        ),
        ("POST", "/save") => page(
            "200 OK",
            &format!(
                "<title>Saved</title><h1>Saved</h1><pre>{}</pre>",
                escape(body)
            ),
            "",
        ),
        // A small app with faults on purpose, for the check runner: a list that grows, a count that
        // a server error leaves unloaded, and a button that throws.
        ("GET", "/todo") => page(
            "200 OK",
            r#"<title>Todos</title><h1>Todos</h1>
            <input id=new aria-label="New todo"><button id=add>Add</button>
            <ul id=list></ul><p id=left>0 left</p><button id=sync>Sync</button>
            <script>
              const list = document.getElementById('list');
              document.getElementById('add').addEventListener('click', () => {
                const box = document.getElementById('new');
                setTimeout(() => {
                  const li = document.createElement('li');
                  li.textContent = box.value;
                  list.appendChild(li);
                  document.getElementById('left').textContent = list.children.length + ' left';
                  box.value = '';
                }, 200);
              });
              document.getElementById('sync').addEventListener('click', () => {
                fetch('/api/sync', { method: 'POST' }).then((r) => { if (!r.ok) console.error('sync failed with ' + r.status); });
              });
            </script>"#,
            "",
        ),
        ("POST", "/api/sync") => page("503 Service Unavailable", "busy", ""),
        // Words split over elements, words kept from view, and strings past where a snapshot cuts.
        ("GET", "/split") => page(
            "200 OK",
            &format!(
                r#"<title>Split</title><h1>Cart <span hidden>Payment failed</span></h1>
            <p>2 item<span>s</span> left</p><p>Hel<b>lo</b> world</p>
            <a href=/x>{long} STILL HERE</a><textarea aria-label=Long>{long}end</textarea>
            <input aria-label=Key value="{pad}{PASSWORD}">"#,
                long = "w".repeat(400),
                pad = "-".repeat(190),
            ),
            "",
        ),
        // Faults an audit finds, one carrying the account name in an attribute.
        ("GET", "/faulty") => page(
            "200 OK",
            &format!(
                r#"<title>Faulty</title><h1>Faulty</h1><input name=q class="{USER}">
            <button id=close></button><img src="/logo.png?sig=abc">"#
            ),
            "",
        ),
        // A list with a button in every row, as it is at first and after the app has moved on: the
        // same things, wrapped differently, with more beside them.
        ("GET", "/rows") => page("200 OK", &rows(false), ""),
        ("GET", "/rows-later") => page("200 OK", &rows(true), ""),
        // Buttons that nothing tells apart, and one more of them when asked.
        ("GET", "/twins") => {
            let more = if path.ends_with("?more") {
                "<button>Go</button>"
            } else {
                ""
            };
            page(
                "200 OK",
                &format!(
                    r#"<title>Twins</title>{more}<button>Go</button><button>Go</button><p id=went></p>
            <script>
              document.querySelectorAll('button').forEach((b, i) =>
                b.addEventListener('click', () => {{ document.getElementById('went').textContent = 'Went ' + (i + 1); }}));
            </script>"#
                ),
                "",
            )
        }
        // What trips up a check: a long run of text, a button that is not ready at once, and more
        // errors than a list of them holds.
        ("GET", "/awkward") => page(
            "200 OK",
            &format!(
                r#"<title>Awkward</title><h1>Awkward</h1><p>{}the very last words</p>
            <button id=later disabled>Later</button><p id=did></p>
            <script>
              const later = document.getElementById('later');
              setTimeout(() => {{ later.disabled = false; }}, 300);
              later.addEventListener('click', () => {{ document.getElementById('did').textContent = 'clicked'; }});
              for (let i = 0; i < 40; i++) console.error('noise ' + i);
              console.error('real fault');
            </script>"#,
                "and so on ".repeat(60)
            ),
            "",
        ),
        _ => page(
            "404 Not Found",
            "<title>Not found</title><h1>Not found</h1>",
            "",
        ),
    }
}

fn rows(later: bool) -> String {
    let row = |task: &str| {
        format!("<li><span>{task}</span> <button data-task=\"{task}\">Done</button></li>")
    };
    let mut list = row("Buy milk") + &row("Call the bank");
    let (mut cart, mut extra, mut open, mut close) = (2, "", "", "");
    if later {
        list = row("Water the plants") + &list;
        cart = 7;
        extra = "<aside><p>New: themes</p><button>Try it</button></aside>";
        (open, close) = ("<div class=card><div>", "</div></div>");
    }
    format!(
        r#"<title>Tasks</title><h1>Tasks</h1><a href=/two>Basket ({cart})</a>{extra}
        {open}<ul>{list}</ul>{close}<p id=done></p>
        {open}<input aria-label=Email> <input aria-label=Password type=password> <button id=invite>Invite</button>{close}
        <p id=sent></p><button id=clear>Clear all</button>
        <script>
          for (const b of document.querySelectorAll('[data-task]'))
            b.addEventListener('click', () => {{ document.getElementById('done').textContent = 'Finished: ' + b.dataset.task; }});
          document.getElementById('invite').addEventListener('click', () => {{
            document.getElementById('sent').textContent = 'Invited ' + document.querySelector('[aria-label=Email]').value;
          }});
          document.getElementById('clear').addEventListener('click', () => {{
            if (confirm('Clear them all?')) document.querySelector('ul').textContent = 'Nothing left';
          }});
        </script>"#
    )
}

fn handle(mut c: TcpStream, shop: Option<&Shop>) {
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") && buf.len() < 65_536 {
        if c.read(&mut b).unwrap_or(0) == 0 {
            return;
        }
        buf.push(b[0]);
    }
    let head = String::from_utf8_lossy(&buf).into_owned();
    let mut lines = head.lines();
    let first = lines.next().unwrap_or("");
    let mut parts = first.split(' ');
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or("/"));
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let len: usize = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    let path_only = path.split('?').next().unwrap_or(path);
    let socket = if shop.is_some() { "/chat/ws" } else { "/ws" };
    if path_only == socket
        && let Some((_, key)) = headers.iter().find(|(k, _)| k == "sec-websocket-key")
    {
        let accept = ekyuma_connect::ws_accept_key(key);
        let _ = c.write_all(
            format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n").as_bytes(),
        );
        match shop {
            Some(shop) => {
                let who = if header(&headers, "cookie").contains("shop=seller") {
                    "seller"
                } else {
                    "buyer"
                };
                if let Ok(write) = c.try_clone() {
                    shop.join(&mut c, Box::new(write), who);
                }
            }
            None => ws_session(c),
        }
        return;
    }
    let mut body = vec![0u8; len.min(1 << 20)];
    let _ = c.read_exact(&mut body);
    let body = String::from_utf8_lossy(&body);
    let reply = match shop {
        Some(shop) => shop.route(method, path_only, header(&headers, "cookie"), &body),
        None => route(method, path, &headers, &body),
    };
    let _ = c.write_all(reply.as_bytes());
}

/// Start the app on a free loopback port and return the port. It runs until the process ends.
pub fn start() -> u16 {
    serve(None)
}

/// Start the app two people use at once, with books of its own.
pub fn start_shop() -> u16 {
    serve(Some(Shop::default()))
}

fn serve(shop: Option<Shop>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let shop = shop.clone();
            thread::spawn(move || handle(conn, shop.as_ref()));
        }
    });
    port
}

fn ws_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = vec![0x80 | opcode];
    if payload.len() < 126 {
        f.push(payload.len() as u8);
    } else {
        f.push(126);
        f.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    }
    f.extend_from_slice(payload);
    f
}

/// The next frame a browser sent, unmasked, or nothing once the connection is over.
fn ws_read(c: &mut impl Read) -> Option<(u8, Vec<u8>)> {
    let mut head = [0u8; 2];
    c.read_exact(&mut head).ok()?;
    let opcode = head[0] & 0x0f;
    let mut len = usize::from(head[1] & 0x7f);
    if len == 126 {
        let mut l = [0u8; 2];
        c.read_exact(&mut l).ok()?;
        len = usize::from(u16::from_be_bytes(l));
    }
    let mut mask = [0u8; 4];
    c.read_exact(&mut mask).ok()?;
    let mut payload = vec![0u8; len];
    c.read_exact(&mut payload).ok()?;
    for (i, b) in payload.iter_mut().enumerate() {
        *b ^= mask[i % 4];
    }
    Some((opcode, payload))
}

/// The socket behind `/ws`: says `hello` on open, answers `echo:<text>`, answers `three` with three
/// messages in one write (so a reader sees them together), answers `bye` by closing, and drops the
/// connection without a closing handshake on `drop`.
fn ws_session(mut c: TcpStream) {
    let _ = c.write_all(&ws_frame(0x1, b"hello"));
    while let Some((opcode, payload)) = ws_read(&mut c) {
        match opcode {
            0x1 => {
                let text = String::from_utf8_lossy(&payload).into_owned();
                match text.as_str() {
                    "bye" => {
                        let mut body = 1000u16.to_be_bytes().to_vec();
                        body.extend_from_slice(b"bye");
                        let _ = c.write_all(&ws_frame(0x8, &body));
                        return;
                    }
                    "drop" => return,
                    "three" => {
                        let mut all = Vec::new();
                        for n in 1..=3 {
                            all.extend(ws_frame(0x1, format!("n{n}").as_bytes()));
                        }
                        let _ = c.write_all(&all);
                    }
                    _ => {
                        let _ = c.write_all(&ws_frame(0x1, format!("echo:{text}").as_bytes()));
                    }
                }
            }
            0x8 => {
                let _ = c.write_all(&ws_frame(0x8, &payload[..payload.len().min(2)]));
                return;
            }
            0x9 => {
                let _ = c.write_all(&ws_frame(0xa, &payload));
            }
            _ => {}
        }
    }
}

/// Serve fixed HTML pages, each at its path, on a free loopback port. Anything else is a 404.
pub fn serve_pages(pages: Vec<(String, String)>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    let pages = std::sync::Arc::new(pages);
    thread::spawn(move || {
        for mut conn in listener.incoming().flatten() {
            let pages = std::sync::Arc::clone(&pages);
            thread::spawn(move || {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && head.len() < 16 * 1024 {
                    match conn.read(&mut byte) {
                        Ok(1) => head.push(byte[0]),
                        _ => return,
                    }
                }
                let head = String::from_utf8_lossy(&head);
                let path = head.split(' ').nth(1).unwrap_or("");
                let path = path.split('?').next().unwrap_or(path);
                let reply = match pages.iter().find(|(p, _)| p == path) {
                    Some((_, body)) => page("200 OK", body, ""),
                    None => page("404 Not Found", "<h1>Not found</h1>", ""),
                };
                let _ = conn.write_all(reply.as_bytes());
            });
        }
    });
    port
}
