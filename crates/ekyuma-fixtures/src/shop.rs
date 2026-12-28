//! A small app two people use at once, for tests of more than one browser: a buyer orders, a
//! seller answers, both edit one note and both chat. It has a way of each kind for one person's
//! action to reach another: a socket (`/chat`), a page that asks again every few hundred
//! milliseconds (`/orders`) and a page that only changes when it is loaded again (`/order`).

use std::io::{Read, Write};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::{escape, page, ws_frame};

pub const BUYER: &str = "buyer@example.com";
pub const SELLER: &str = "seller@example.com";
pub const BUYER_PASSWORD: &str = "shop-buyer-CANARY-2";
pub const SELLER_PASSWORD: &str = "shop-seller-CANARY-3";

#[derive(Default)]
struct Books {
    orders: Vec<(String, bool)>,
    note: String,
    version: u32,
    chat: Vec<Box<dyn Write + Send>>,
}

#[derive(Clone, Default)]
pub(crate) struct Shop(Arc<Mutex<Books>>);

fn field(body: &str, name: &str) -> String {
    let raw = body
        .split('&')
        .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or("");
    let mut out = Vec::new();
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        match b {
            b'+' => out.push(b' '),
            b'%' => {
                let hex: Vec<u8> = bytes.by_ref().take(2).collect();
                let value = std::str::from_utf8(&hex)
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok());
                out.extend(value);
            }
            b => out.push(b),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn to(location: &str, extra: &str) -> String {
    page(
        "303 See Other",
        "",
        &format!("Location: {location}\r\n{extra}"),
    )
}

impl Shop {
    fn books(&self) -> MutexGuard<'_, Books> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn orders(&self) -> String {
        self.books()
            .orders
            .iter()
            .map(|(item, accepted)| {
                let state = if *accepted { "accepted" } else { "waiting" };
                format!("<li>{}: {state}</li>", escape(item))
            })
            .collect()
    }

    pub(crate) fn route(&self, method: &str, path: &str, cookie: &str, body: &str) -> String {
        let who = [("buyer", BUYER), ("seller", SELLER)]
            .into_iter()
            .find(|(role, _)| cookie.split("; ").any(|c| c == format!("shop={role}")))
            .map(|(_, name)| name);
        if (method, path) == ("GET", "/login") {
            return page(
                "200 OK",
                r#"<title>Sign in</title><h1>Sign in</h1><form action="/login" method="post">
                <label>Email <input name="email" type="email"></label>
                <label>Password <input name="password" type="password"></label>
                <button>Sign in</button></form>"#,
                "",
            );
        }
        if (method, path) == ("POST", "/login") {
            let (email, password) = (field(body, "email"), field(body, "password"));
            let role = match (email.as_str(), password.as_str()) {
                (BUYER, BUYER_PASSWORD) => "buyer",
                (SELLER, SELLER_PASSWORD) => "seller",
                _ => return page("200 OK", "<title>Sign in</title><h1>Wrong details</h1>", ""),
            };
            return to(
                "/",
                &format!("Set-Cookie: shop={role}; Path=/; HttpOnly\r\n"),
            );
        }
        let Some(who) = who else {
            return to("/login", "");
        };
        match (method, path) {
            ("GET", "/") => page(
                "200 OK",
                &format!("<title>Shop</title><h1>Shop</h1><p>Signed in as {who}</p>"),
                "",
            ),
            // The buyer's page: nothing on it moves until it is loaded again.
            ("GET", "/order") => page(
                "200 OK",
                &format!(
                    r#"<title>Order</title><h1>Your orders</h1><form action="/order" method="post">
                    <label>Item <input name="item"></label><button>Order</button></form><ul>{}</ul>"#,
                    self.orders()
                ),
                "",
            ),
            ("POST", "/order") => {
                self.books().orders.push((field(body, "item"), false));
                to("/order", "")
            }
            // The seller's page asks again by itself.
            ("GET", "/orders") => page(
                "200 OK",
                r#"<title>Orders</title><h1>Orders</h1><ul id=list></ul>
                <form action="/accept" method="post"><button>Accept all</button></form>
                <script>
                  const load = () => fetch('/orders/list').then((r) => r.text())
                    .then((t) => { document.getElementById('list').innerHTML = t; });
                  load();
                  setInterval(load, 300);
                </script>"#,
                "",
            ),
            ("GET", "/orders/list") => page("200 OK", &self.orders(), ""),
            ("POST", "/accept") => {
                self.books().orders.iter_mut().for_each(|o| o.1 = true);
                to("/orders", "")
            }
            // One note both edit. A save from a page that is out of date is refused.
            ("GET", "/note") => {
                let books = self.books();
                page(
                    "200 OK",
                    &format!(
                        r#"<title>Note</title><h1>Note</h1><form action="/note" method="post">
                        <input type="hidden" name="version" value="{}">
                        <textarea name="text" aria-label="Note">{}</textarea>
                        <button>Save</button></form>"#,
                        books.version,
                        escape(&books.note)
                    ),
                    "",
                )
            }
            ("POST", "/note") => {
                let mut books = self.books();
                if field(body, "version") != books.version.to_string() {
                    return page(
                        "409 Conflict",
                        "<title>Note</title><h1>Someone else saved first</h1><a href=/note>Open theirs</a>",
                        "",
                    );
                }
                books.version += 1;
                books.note = field(body, "text");
                to("/note", "")
            }
            ("GET", "/chat") => page(
                "200 OK",
                r#"<title>Chat</title><h1>Chat</h1><ul id=log></ul><p id=state>connecting</p>
                <input id=msg aria-label=Message><button id=send>Send</button>
                <script>
                  const ws = new WebSocket('ws://' + location.host + '/chat/ws');
                  ws.onopen = () => { document.getElementById('state').textContent = 'connected'; };
                  ws.onclose = () => { document.getElementById('state').textContent = 'disconnected'; };
                  ws.onmessage = (e) => { const li = document.createElement('li'); li.textContent = e.data;
                    document.getElementById('log').appendChild(li); };
                  // Sent a moment later, as an app that waits for typing to stop does.
                  document.getElementById('send').addEventListener('click', () => {
                    const text = document.getElementById('msg').value;
                    setTimeout(() => ws.send(text), 200);
                  });
                </script>"#,
                "",
            ),
            _ => page(
                "404 Not Found",
                "<title>Not found</title><h1>Not found</h1>",
                "",
            ),
        }
    }

    /// The socket behind `/chat/ws`: what one says, everyone with the page open hears.
    pub(crate) fn join(&self, read: &mut impl Read, write: Box<dyn Write + Send>, who: &str) {
        self.books().chat.push(write);
        while let Some((opcode, payload)) = crate::ws_read(read) {
            match opcode {
                0x1 => {
                    let line = format!("{who}: {}", String::from_utf8_lossy(&payload));
                    let frame = ws_frame(0x1, line.as_bytes());
                    self.books()
                        .chat
                        .retain_mut(|c| c.write_all(&frame).is_ok());
                }
                0x8 => return,
                _ => {}
            }
        }
    }
}
