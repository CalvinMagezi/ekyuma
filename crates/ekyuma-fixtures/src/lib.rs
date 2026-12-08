//! A fixed web app for tests: a login form that sets a cookie, a page that echoes the account name
//! carelessly, a form with every control kind that echoes what it received, and a few links.
//!
//! The "secrets" below are public test values. They exist so a canary can be searched for.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;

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
        _ => page(
            "404 Not Found",
            "<title>Not found</title><h1>Not found</h1>",
            "",
        ),
    }
}

fn handle(mut c: TcpStream) {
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
    let mut body = vec![0u8; len.min(1 << 20)];
    let _ = c.read_exact(&mut body);
    let reply = route(method, path, &headers, &String::from_utf8_lossy(&body));
    let _ = c.write_all(reply.as_bytes());
}

/// Start the app on a free loopback port and return the port. It runs until the process ends.
pub fn start() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            thread::spawn(move || handle(conn));
        }
    });
    port
}
