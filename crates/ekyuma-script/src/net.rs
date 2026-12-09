//! The network as a page script sees it: a request goes to the host, which decides. This crate opens
//! no sockets; the host's implementation of [`Net`] is where the policy door, the cookie jar and the
//! secret rules apply.

use crate::{STATE, ScriptRuntime, clip, clip_error};
use boa_engine::{JsString, JsValue, js_string};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchRequest {
    /// Upper case: GET, POST, PUT, PATCH or DELETE. Anything else is refused before the host hears of it.
    pub method: String,
    /// Absolute, resolved against the page address.
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
    /// The address after redirects.
    pub url: String,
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

pub trait Net {
    /// Perform one request. `Err` is a short reason the page may see (a refusal, a network failure).
    fn fetch(&mut self, req: FetchRequest) -> Result<FetchResponse, String>;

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
            let mut heard = false;
            for op in sockets {
                heard |= self.run_ws_op(op, net);
            }
            if batch.is_empty() && !heard {
                return;
            }
            for (id, req) in batch {
                let result = if req.body.as_ref().is_some_and(|b| b.len() > MAX_BODY) {
                    Err("the request body is larger than 1 MB".to_owned())
                } else {
                    net.fetch(req)
                };
                self.deliver(id, result);
            }
        }
        self.note_error("a page kept making requests; the runtime stopped answering");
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
        let call = (|| {
            let api = self
                .ctx
                .global_object()
                .get(js_string!("__ek"), &mut self.ctx)?;
            let api = api.as_object().ok_or_else(|| {
                boa_engine::JsError::from(boa_engine::JsNativeError::typ().with_message("no api"))
            })?;
            let f = api.get(js_string!("wsEvent"), &mut self.ctx)?;
            let f = f.as_callable().ok_or_else(|| {
                boa_engine::JsError::from(
                    boa_engine::JsNativeError::typ().with_message("no wsEvent"),
                )
            })?;
            f.call(&JsValue::from(api.clone()), &args, &mut self.ctx)
        })();
        if let Err(e) = call {
            self.note_error(&clip_error(&e.to_string()));
        }
    }

    fn deliver(&mut self, id: u32, result: Result<FetchResponse, String>) {
        let (ok, status, body, url, headers) = match result {
            Ok(r) if r.body.len() <= MAX_BODY => (true, r.status, r.body, r.url, r.headers),
            Ok(_) => (
                false,
                0,
                "the response is larger than 1 MB".to_owned(),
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
        ];
        let call = (|| {
            let api = self
                .ctx
                .global_object()
                .get(js_string!("__ek"), &mut self.ctx)?;
            let api = api.as_object().ok_or_else(|| {
                boa_engine::JsError::from(boa_engine::JsNativeError::typ().with_message("no api"))
            })?;
            let f = api.get(js_string!("deliver"), &mut self.ctx)?;
            let f = f.as_callable().ok_or_else(|| {
                boa_engine::JsError::from(
                    boa_engine::JsNativeError::typ().with_message("no deliver"),
                )
            })?;
            f.call(&JsValue::from(api.clone()), &args, &mut self.ctx)
        })();
        if let Err(e) = call {
            self.note_error(&clip_error(&e.to_string()));
        }
    }
}

fn js_str(s: &str) -> JsValue {
    JsValue::from(JsString::from(s))
}
