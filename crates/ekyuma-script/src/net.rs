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

pub trait Net {
    /// Perform one request. `Err` is a short reason the page may see (a refusal, a network failure).
    fn fetch(&mut self, req: FetchRequest) -> Result<FetchResponse, String>;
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
            if batch.is_empty() {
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
