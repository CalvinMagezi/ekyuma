//! The network as a page script sees it: a request goes to the host, which decides. This crate opens
//! no sockets; the host's implementation of [`Net`] is where the policy door, the cookie jar and the
//! secret rules apply.

use crate::worker::{MAX_WORKER_BODY, PageCall, PageEvent};
use crate::{STATE, ScriptRuntime, clip, clip_error};
use boa_engine::{JsString, JsValue, js_string};
use url::Url;

/// One entry of a `FormData`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormPart {
    Text {
        name: String,
        value: String,
    },
    /// A file the script made itself.
    Blob {
        name: String,
        file_name: String,
        content_type: String,
        text: String,
    },
    /// A file the host put in a file box, by its label. The script never had its contents.
    Held {
        name: String,
        label: String,
    },
}

impl FormPart {
    fn text_len(&self) -> usize {
        match self {
            FormPart::Text { name, value } => name.len() + value.len(),
            FormPart::Blob {
                name,
                file_name,
                content_type,
                text,
            } => name.len() + file_name.len() + content_type.len() + text.len(),
            FormPart::Held { name, label } => name.len() + label.len(),
        }
    }
}

/// A file in a file box: what a script may know of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldFile {
    pub label: String,
    pub name: String,
    pub content_type: String,
    pub size: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchRequest {
    /// Upper case: GET, POST, PUT, PATCH or DELETE. Anything else is refused before the host hears of it.
    pub method: String,
    /// Absolute, resolved against the page address.
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    /// A `FormData` body, for the host to encode: `body` is then `None`.
    pub form: Option<Vec<FormPart>>,
    /// What the answer is for, as a service worker is told: `script`, or empty for `fetch`.
    pub destination: &'static str,
    /// `cors`, `no-cors`, `same-origin` or `navigate`, as `Request.mode`.
    pub mode: &'static str,
    /// `omit`, `same-origin` or `include`, as `Request.credentials`.
    pub credentials: &'static str,
    /// `follow`, `manual` or `error`, as `Request.redirect`.
    pub redirect: &'static str,
    /// `default`, `no-cache` (ask the server again) or `no-store` (leave the HTTP cache alone), as
    /// `Request.cache`.
    pub cache: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
    /// The address after redirects.
    pub url: String,
    /// Whether a redirect led there.
    pub redirected: bool,
    /// `basic`, `cors`, `opaque` or `opaqueredirect`, as `Response.type`.
    pub kind: &'static str,
}

impl FetchResponse {
    /// A redirect the page asked to be told of rather than taken through: it does not say where to.
    pub fn held_redirect(url: String) -> Self {
        Self {
            status: 0,
            headers: Vec::new(),
            body: String::new(),
            url,
            redirected: false,
            kind: "opaqueredirect",
        }
    }
}

/// What a socket tells the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsEvent {
    /// The handshake finished. The string is the subprotocol the server chose (possibly empty).
    Opened(String),
    Text(String),
    Binary(Vec<u8>),
    /// The socket is over. `clean` is false when the connection dropped without a closing handshake.
    Closed {
        code: u16,
        reason: String,
        clean: bool,
    },
    /// The socket could not open or broke; a `Closed` follows.
    Failed(String),
}

/// Another origin's page, reached by a redirect, never enters a worker, which could serve it again
/// as its own, under its own address. The worker is handed the redirect instead, so whatever it
/// makes of it, the page is loaded where the server sent it. A browser mostly refuses such a fetch.
fn hand_back(mut r: FetchResponse, own: &url::Origin) -> FetchResponse {
    let content_type = r
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"));
    if r.redirected && foreign_page(content_type.map(|(_, v)| v.as_str()), &r.url, own) {
        r.status = 302;
        r.headers = vec![("location".to_owned(), r.url.clone())];
        r.body.clear();
    }
    r
}

/// Whether what came from `url` is a page of another origin than `own`.
pub(crate) fn foreign_page(content_type: Option<&str>, url: &str, own: &url::Origin) -> bool {
    ekyuma_dom::is_html(content_type) && !Url::parse(url).is_ok_and(|u| u.origin() == *own)
}

pub trait Net {
    /// Perform one request. `Err` is a short reason the page may see (a refusal, a network failure).
    fn fetch(&mut self, req: FetchRequest) -> Result<FetchResponse, String>;

    /// How long the connection would have taken over the last [`Net::fetch`]. The page is given
    /// the answer that much later on its own clock. A host on a good connection leaves this alone.
    fn took_ms(&mut self) -> u32 {
        0
    }

    /// Open socket `id` to `url` (`ws:` or `wss:`), offering `protocols`. Returns the subprotocol the
    /// server chose. A host that has no sockets leaves this alone and every page sees one that fails.
    fn ws_open(&mut self, id: u32, url: &str, protocols: &[String]) -> Result<String, String> {
        let _ = (id, url, protocols);
        Err("WebSocket is not available here".to_owned())
    }

    /// Send one message on socket `id`.
    fn ws_send(&mut self, id: u32, data: &[u8], binary: bool) -> Result<(), String> {
        let _ = (id, data, binary);
        Err("WebSocket is not available here".to_owned())
    }

    /// Start closing socket `id`.
    fn ws_close(&mut self, id: u32, code: u16, reason: &str) {
        let _ = (id, code, reason);
    }

    /// Everything that has arrived on any open socket, waiting up to `wait_ms` of real time for the
    /// first byte when nothing is buffered.
    fn ws_poll(&mut self, wait_ms: u32) -> Vec<(u32, WsEvent)> {
        let _ = wait_ms;
        Vec::new()
    }

    /// Whether any socket is open (so a caller knows listening can matter).
    fn ws_any_open(&self) -> bool {
        false
    }

    /// The page asked something of service workers. `Err` is what its promise is refused with.
    fn worker_call(&mut self, call: PageCall) -> Result<(), String> {
        let _ = call;
        Err("Service workers are not available here".to_owned())
    }

    /// What workers have to tell the page since last asked.
    fn worker_events(&mut self) -> Vec<PageEvent> {
        Vec::new()
    }
}

/// A socket call a page made, waiting for the host.
#[derive(Debug, Clone)]
pub(crate) enum WsOp {
    Open {
        id: u32,
        url: String,
        protocols: Vec<String>,
    },
    Send {
        id: u32,
        data: Vec<u8>,
        binary: bool,
    },
    Close {
        id: u32,
        code: u16,
        reason: String,
    },
}

/// Largest request body a page script may send, and response body it may read.
pub const MAX_BODY: usize = 1024 * 1024;
/// How many rounds of "run, answer requests" one call may take, so a page that fetches forever stops.
const MAX_ROUNDS: usize = 200;

impl ScriptRuntime {
    /// Answer the requests the page has made, run what that unblocks, and repeat until quiet.
    pub(crate) fn pump(&mut self, net: &mut dyn Net) {
        for _ in 0..MAX_ROUNDS {
            if let Err(e) = self.ctx.run_jobs() {
                self.note_error(&clip_error(&e.to_string()));
            }
            let batch = STATE
                .with(|s| std::mem::take(&mut s.borrow_mut().as_mut().expect("state").pending));
            let sockets =
                STATE.with(|s| std::mem::take(&mut s.borrow_mut().as_mut().expect("state").ws_ops));
            let calls = STATE
                .with(|s| std::mem::take(&mut s.borrow_mut().as_mut().expect("state").host_calls));
            let mut heard = false;
            for op in sockets {
                heard |= self.run_ws_op(op, net);
            }
            for (id, call) in calls {
                let result = net.worker_call(call);
                self.worker_answer(id, result);
                heard = true;
            }
            heard |= self.worker_news(net);
            if batch.is_empty() && !heard {
                return;
            }
            for (id, req) in batch {
                let text = req.body.as_ref().map_or(0, String::len)
                    + req
                        .form
                        .iter()
                        .flatten()
                        .map(FormPart::text_len)
                        .sum::<usize>();
                let (result, took) = if text > MAX_BODY {
                    (Err("the request body is larger than 1 MB".to_owned()), 0)
                } else {
                    let result = net.fetch(req);
                    (result, net.took_ms())
                };
                self.answer(id, result, took);
            }
        }
        self.note_error("a page kept making requests; the runtime stopped answering");
    }

    fn worker_answer(&mut self, id: u32, result: Result<(), String>) {
        let (ok, message) = match result {
            Ok(()) => (true, String::new()),
            Err(e) => (false, clip(&e)),
        };
        let args = [
            JsValue::from(f64::from(id)),
            JsValue::from(ok),
            js_str(&message),
        ];
        self.call_api("workerAnswer", &args);
    }

    /// Tell the page what its worker did. Returns whether there was anything.
    fn worker_news(&mut self, net: &mut dyn Net) -> bool {
        let events = net.worker_events();
        let empty = String::new();
        for event in &events {
            let (kind, a, b) = match event {
                PageEvent::Controller(Some((script, scope))) => ("controller", script, scope),
                PageEvent::Controller(None) => ("controller", &empty, &empty),
                PageEvent::Waiting { script, scope } => ("waiting", script, scope),
                PageEvent::Activated { script, scope } => ("activated", script, scope),
                PageEvent::Message(data) => ("message", data, &empty),
                PageEvent::Port { port, data } => {
                    let args = [
                        js_str("port"),
                        js_str(data),
                        JsValue::from(f64::from(*port)),
                    ];
                    self.call_api("workerEvent", &args);
                    continue;
                }
            };
            self.call_api("workerEvent", &[js_str(kind), js_str(a), js_str(b)]);
        }
        !events.is_empty()
    }

    /// Call `__ek[name](...args)`, noting what it throws.
    pub(crate) fn call_api(&mut self, name: &str, args: &[JsValue]) {
        let call = (|| {
            let api = self
                .ctx
                .global_object()
                .get(js_string!("__ek"), &mut self.ctx)?;
            let api = api.as_object().ok_or_else(|| {
                boa_engine::JsError::from(boa_engine::JsNativeError::typ().with_message("no api"))
            })?;
            let f = api.get(JsString::from(name), &mut self.ctx)?;
            // A page that is not secure has nothing to hear about workers.
            match f.as_callable() {
                Some(f) => f.call(&JsValue::from(api.clone()), args, &mut self.ctx),
                None => Ok(JsValue::undefined()),
            }
        })();
        if let Err(e) = call {
            self.note_error(&clip_error(&e.to_string()));
        }
    }

    /// Tell the page what has happened beside it: its worker did something.
    pub fn catch_up(&mut self, net: &mut dyn Net) -> crate::Report {
        self.pump(net);
        self.take_report()
    }

    /// Do one socket call the page made and tell the page what came of it. Returns whether the page
    /// was told anything (so the pump runs what that unblocks).
    fn run_ws_op(&mut self, op: WsOp, net: &mut dyn Net) -> bool {
        match op {
            WsOp::Open { id, url, protocols } => {
                match net.ws_open(id, &url, &protocols) {
                    Ok(protocol) => self.ws_event(id, &WsEvent::Opened(protocol)),
                    Err(e) => {
                        self.ws_event(id, &WsEvent::Failed(clip(&e)));
                        self.ws_event(
                            id,
                            &WsEvent::Closed {
                                code: 1006,
                                reason: String::new(),
                                clean: false,
                            },
                        );
                    }
                }
                true
            }
            WsOp::Send { id, data, binary } => {
                if let Err(e) = net.ws_send(id, &data, binary) {
                    self.ws_event(id, &WsEvent::Failed(clip(&e)));
                    return true;
                }
                false
            }
            WsOp::Close { id, code, reason } => {
                net.ws_close(id, code, &reason);
                false
            }
        }
    }

    /// Give the page what has arrived on its sockets, waiting up to `wait_ms` of real time for the
    /// first byte. The page's handlers run, and what they ask for is answered, before this returns.
    pub fn listen(&mut self, wait_ms: u32, net: &mut dyn Net) -> crate::Report {
        let mut rounds = 0;
        let mut wait = wait_ms;
        while net.ws_any_open() && rounds < MAX_ROUNDS {
            let events = net.ws_poll(wait);
            if events.is_empty() {
                break;
            }
            wait = 0;
            rounds += 1;
            for (id, ev) in &events {
                self.ws_event(*id, ev);
            }
            self.pump(net);
        }
        self.take_report()
    }

    fn ws_event(&mut self, id: u32, ev: &WsEvent) {
        STATE.with(|s| s.borrow_mut().as_mut().expect("state").report.messages += 1);
        let args: Vec<JsValue> = match ev {
            WsEvent::Opened(p) => vec![
                JsValue::from(f64::from(id)),
                js_str("open"),
                js_str(p),
                JsValue::undefined(),
            ],
            WsEvent::Text(t) => vec![
                JsValue::from(f64::from(id)),
                js_str("text"),
                js_str(t),
                JsValue::undefined(),
            ],
            WsEvent::Binary(b) => {
                let arr = boa_engine::object::builtins::JsArray::from_iter(
                    b.iter().map(|x| JsValue::from(f64::from(*x))),
                    &mut self.ctx,
                );
                vec![
                    JsValue::from(f64::from(id)),
                    js_str("binary"),
                    arr.into(),
                    JsValue::undefined(),
                ]
            }
            WsEvent::Closed {
                code,
                reason,
                clean,
            } => vec![
                JsValue::from(f64::from(id)),
                js_str("close"),
                JsValue::from(f64::from(*code)),
                js_str(&format!("{}{}", if *clean { "1" } else { "0" }, reason)),
            ],
            WsEvent::Failed(why) => vec![
                JsValue::from(f64::from(id)),
                js_str("error"),
                js_str(why),
                JsValue::undefined(),
            ],
        };
        self.call_api("wsEvent", &args);
    }

    pub(crate) fn deliver(&mut self, id: u32, result: Result<FetchResponse, String>) {
        // A worker reads an app's whole files to keep them.
        let own = STATE.with(|s| {
            let state = s.borrow();
            let state = state.as_ref()?;
            state.worker.as_ref().map(|_| state.url.origin())
        });
        let worker = own.is_some();
        let result = result.map(|r| match &own {
            Some(own) => hand_back(r, own),
            None => r,
        });
        let max = if worker { MAX_WORKER_BODY } else { MAX_BODY };
        let redirected = result.as_ref().is_ok_and(|r| r.redirected);
        let kind = result.as_ref().map_or("basic", |r| r.kind);
        let (ok, status, body, url, headers) = match result {
            Ok(r) if r.body.len() <= max => (true, r.status, r.body, r.url, r.headers),
            Ok(_) => (
                false,
                0,
                format!("the response is larger than {} MB", max / (1024 * 1024)),
                String::new(),
                Vec::new(),
            ),
            Err(e) => (false, 0, clip(&e), String::new(), Vec::new()),
        };
        let flat: Vec<JsValue> = headers
            .iter()
            .flat_map(|(k, v)| [js_str(k), js_str(v)])
            .collect();
        let headers = boa_engine::object::builtins::JsArray::from_iter(flat, &mut self.ctx);
        let args = [
            JsValue::from(f64::from(id)),
            JsValue::from(ok),
            JsValue::from(f64::from(status)),
            js_str(&body),
            js_str(&url),
            headers.into(),
            JsValue::from(redirected),
            js_str(kind),
        ];
        self.call_api("deliver", &args);
    }
}

pub(crate) fn js_str(s: &str) -> JsValue {
    JsValue::from(JsString::from(s))
}
