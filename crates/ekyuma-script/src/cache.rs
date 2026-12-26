//! The Cache API's storage, held by the host so a page and its service worker see the same
//! entries, and so they outlive both. `cache.js` is the API over it and does the matching.

use crate::net::foreign_page;
use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

use boa_engine::object::builtins::JsArray;
use boa_engine::{Context, JsNativeError, JsResult, JsString, JsValue};

/// The most one origin's caches hold, in bytes, its names, addresses and headers included.
const MAX_BYTES: usize = 48 * 1024 * 1024;
const MAX_ENTRIES: usize = 5_000;
const MAX_CACHES: usize = 100;

/// One origin's caches. Pages and workers of the origin share one through a [`CacheHandle`].
#[derive(Default)]
pub struct CacheStore {
    caches: Vec<Cache>,
    bytes: usize,
}

pub type CacheHandle = Rc<RefCell<CacheStore>>;

impl CacheStore {
    /// Whether nothing was ever opened here, or all of it deleted.
    pub fn is_empty(&self) -> bool {
        self.caches.is_empty()
    }
}

struct Cache {
    name: String,
    entries: Vec<Entry>,
}

struct Entry {
    url: String,
    method: String,
    request_headers: Vec<String>,
    status: u16,
    status_text: String,
    headers: Vec<String>,
    body: String,
    /// The address the response came from, empty for one a script made.
    response_url: String,
    redirected: bool,
}

impl Entry {
    fn size(&self) -> usize {
        let flat = |h: &[String]| h.iter().map(|s| s.len() + 16).sum::<usize>();
        self.url.len()
            + self.method.len()
            + self.status_text.len()
            + self.body.len()
            + self.response_url.len()
            + flat(&self.request_headers)
            + flat(&self.headers)
            + 128
    }

    /// The value of `Vary`, which says which request headers must be the same for a match.
    fn vary(&self) -> String {
        self.headers
            .chunks(2)
            .filter(|h| h[0].eq_ignore_ascii_case("vary"))
            .filter_map(|h| h.get(1).cloned())
            .collect::<Vec<_>>()
            .join(",")
    }
}

/// Sizes only: cached responses can hold anything a server sent.
impl fmt::Debug for CacheStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "CacheStore {{ caches: {}, bytes: {} }}",
            self.caches.len(),
            self.bytes
        )
    }
}

fn text(args: &[JsValue], i: usize) -> String {
    args.get(i)
        .and_then(JsValue::as_string)
        .map(|s| s.to_std_string_lossy())
        .unwrap_or_default()
}

fn index(args: &[JsValue], i: usize) -> usize {
    args.get(i).and_then(JsValue::as_number).unwrap_or(-1.0) as usize
}

/// A flat `[name, value, ...]` array of strings. Read before the store is borrowed: reading an
/// array can run page code.
fn list(args: &[JsValue], i: usize, ctx: &mut Context) -> JsResult<Vec<String>> {
    let Some(obj) = args.get(i).and_then(JsValue::as_object) else {
        return Ok(Vec::new());
    };
    let array = JsArray::from_object(obj)?;
    let len = array.length(ctx)?.min(400);
    let mut out = Vec::new();
    for n in 0..len {
        let v = array.get(n, ctx)?;
        out.push(
            v.as_string()
                .map(|s| s.to_std_string_lossy())
                .unwrap_or_default(),
        );
    }
    if out.len() % 2 == 1 {
        out.pop();
    }
    Ok(out)
}

fn string(s: &str) -> JsValue {
    JsValue::from(JsString::from(s))
}

fn strings(items: &[String], ctx: &mut Context) -> JsValue {
    let values: Vec<JsValue> = items.iter().map(|s| string(s)).collect();
    JsArray::from_iter(values, ctx).into()
}

fn quota() -> boa_engine::JsError {
    JsNativeError::range()
        .with_message("QuotaExceededError: the cache is full")
        .into()
}

/// `__ek('cache', verb, ...)`.
pub(crate) fn op(
    store: &CacheHandle,
    own: &url::Origin,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let verb = text(args, 1);
    let name = text(args, 2);
    let (request_headers, headers) = if verb == "put" {
        (list(args, 5, ctx)?, list(args, 8, ctx)?)
    } else {
        (Vec::new(), Vec::new())
    };
    let mut store = store.borrow_mut();
    let store = &mut *store;
    let at = store.caches.iter().position(|c| c.name == name);
    Ok(match verb.as_str() {
        "open" => {
            if at.is_none() {
                if store.caches.len() >= MAX_CACHES || store.bytes + name.len() > MAX_BYTES {
                    return Err(quota());
                }
                store.bytes += name.len();
                store.caches.push(Cache {
                    name,
                    entries: Vec::new(),
                });
            }
            JsValue::undefined()
        }
        "has" => JsValue::from(at.is_some()),
        "delete" => match at {
            Some(at) => {
                let gone = store.caches.remove(at);
                store.bytes -=
                    gone.name.len() + gone.entries.iter().map(Entry::size).sum::<usize>();
                JsValue::from(true)
            }
            None => JsValue::from(false),
        },
        "names" => {
            let names: Vec<String> = store.caches.iter().map(|c| c.name.clone()).collect();
            strings(&names, ctx)
        }
        // What matching needs of each entry, without the bodies.
        "index" => {
            let mut rows = Vec::new();
            for e in at.map(|at| &store.caches[at].entries).into_iter().flatten() {
                let row = [
                    string(&e.url),
                    string(&e.method),
                    strings(&e.request_headers, ctx),
                    string(&e.vary()),
                ];
                rows.push(JsValue::from(JsArray::from_iter(row, ctx)));
            }
            JsArray::from_iter(rows, ctx).into()
        }
        "get" => {
            let entry = at.and_then(|at| store.caches[at].entries.get(index(args, 3)));
            match entry {
                Some(e) => {
                    let row = [
                        string(&e.url),
                        string(&e.method),
                        strings(&e.request_headers, ctx),
                        JsValue::from(i32::from(e.status)),
                        string(&e.status_text),
                        strings(&e.headers, ctx),
                        string(&e.body),
                        string(&e.response_url),
                        JsValue::from(e.redirected),
                    ];
                    JsArray::from_iter(row, ctx).into()
                }
                None => JsValue::null(),
            }
        }
        "remove" => {
            if let Some(cache) = at.map(|at| &mut store.caches[at]) {
                let i = index(args, 3);
                if i < cache.entries.len() {
                    store.bytes -= cache.entries.remove(i).size();
                }
            }
            JsValue::undefined()
        }
        "put" => {
            let mut entry = Entry {
                url: text(args, 3),
                method: text(args, 4),
                request_headers,
                status: args.get(6).and_then(JsValue::as_number).unwrap_or(200.0) as u16,
                status_text: text(args, 7),
                headers,
                body: text(args, 9),
                response_url: text(args, 10),
                redirected: args.get(11).is_some_and(JsValue::to_boolean),
            };
            // The page and its worker share the store, so what a redirect fetched from another
            // origin is kept as the redirect alone, or the worker could serve it as its own.
            let content_type = entry
                .headers
                .chunks(2)
                .find(|h| h[0].eq_ignore_ascii_case("content-type"))
                .map(|h| h[1].as_str());
            if entry.redirected && foreign_page(content_type, &entry.response_url, own) {
                entry.status = 302;
                entry.headers = vec!["location".to_owned(), entry.response_url.clone()];
                entry.body.clear();
            }
            // A cache deleted while the response was on its way keeps nothing.
            if let Some(cache) = at.map(|at| &mut store.caches[at]) {
                if cache.entries.len() >= MAX_ENTRIES || store.bytes + entry.size() > MAX_BYTES {
                    return Err(quota());
                }
                store.bytes += entry.size();
                cache.entries.push(entry);
            }
            JsValue::undefined()
        }
        _ => JsValue::undefined(),
    })
}
