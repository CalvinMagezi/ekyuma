//! Service workers. A worker is a runtime of its own with no document (`sw.js`), alive beside the
//! page's and asked about the page's requests. The host decides when; this runs it.
//!
//! One runtime owns the thread's [`STATE`] at a time, so a worker keeps its own state aside and
//! puts it there for as long as it runs.

use boa_engine::object::builtins::JsArray;
use boa_engine::{Context, JsNativeError, JsResult, JsString, JsValue};
use url::Url;

use crate::cache::CacheHandle;
use crate::net::js_str;
use crate::{Config, Net, Report, STATE, ScriptError, ScriptRuntime, State};

/// The most virtual time a worker is given to answer one event.
const MAX_WAIT_MS: u32 = 30_000;
/// The most times its timers are waited for in one event.
const MAX_WAIT_ROUNDS: u32 = 500;
/// The most virtual time an event lasts while an answer is on its way: a browser gives a worker
/// about five minutes. A worker's own timers count against [`MAX_WAIT_MS`] only when nothing is.
const MAX_NETWORK_WAIT_MS: u32 = 300_000;
/// The most turns its timers get while an answer is on its way.
const MAX_NETWORK_ROUNDS: u32 = 5_000;
/// The largest reply a worker may read, so that it can cache an app's files.
pub(crate) const MAX_WORKER_BODY: usize = 8 * 1024 * 1024;
/// The most messages held for the page, and the most text in them.
const MAX_POSTS: usize = 100;
const MAX_POSTED: usize = 4 * 1024 * 1024;
/// Virtual time a worker's timers are run after it has handled a message.
const LINGER_MS: u32 = 1_000;

/// What a page asks the host to do about workers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageCall {
    Register {
        script: String,
        scope: String,
    },
    /// `registration.update()`: fetch the script again.
    Update {
        scope: String,
    },
    Unregister {
        scope: String,
    },
    /// `postMessage` to a worker of the registration at `scope`, the waiting one when `waiting`.
    /// `data` is a structured clone as text. `port` is the page's number for a `MessagePort` sent
    /// along, 0 for none.
    Post {
        scope: String,
        waiting: bool,
        port: u32,
        data: String,
    },
}

/// What the host tells a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageEvent {
    /// The registration that now controls the page, as `(script, scope)`.
    Controller(Option<(String, String)>),
    /// A newer worker of a registration installed and is waiting.
    Waiting {
        script: String,
        scope: String,
    },
    /// A worker of a registration became the active one.
    Activated {
        script: String,
        scope: String,
    },
    Message(String),
    /// Something sent back on a port the page gave a worker.
    Port {
        port: u32,
        data: String,
    },
}

/// A request put to a worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerRequest {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    /// `navigate`, `cors`, `no-cors` or `same-origin`.
    pub mode: &'static str,
    /// `omit`, `same-origin` or `include`.
    pub credentials: &'static str,
    /// `follow`, `manual` or `error`.
    pub redirect: &'static str,
    pub destination: &'static str,
    /// As `Request.cache`, so that a worker passing the request on asks the same way.
    pub cache: &'static str,
}

/// What the worker said to a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// It left the request alone.
    Network,
    Response {
        url: String,
        status: u16,
        headers: Vec<(String, String)>,
        body: String,
        /// The answer came through a redirect, so it is not the address that was asked for.
        redirected: bool,
    },
    Failed(String),
}

/// What a runtime knows of service workers and their caches. The host keeps all of it: a runtime
/// lives only as long as its page or its worker.
#[derive(Debug, Clone, Default)]
pub struct Service {
    /// The origin's Cache Storage. `None` for an origin that is not secure, which has neither caches
    /// nor workers.
    pub caches: Option<CacheHandle>,
    /// The origin's registrations.
    pub known: Vec<Known>,
    /// The scope of the registration that controls this page.
    pub controller: Option<String>,
    /// Set when the runtime is a worker rather than a page.
    pub worker: Option<WorkerId>,
}

/// A registration a page is told of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub script: String,
    pub scope: String,
    /// A newer worker has installed and is waiting to take over.
    pub waiting: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerId {
    pub script: String,
    pub scope: String,
}

/// Which worker a runtime is, and what it has said so far.
#[derive(Debug, Clone, Default)]
pub struct WorkerState {
    pub scope: String,
    pub script: String,
    /// The page's address, when there is a page.
    pub(crate) client: Option<String>,
    /// What it posted: the page's port number (0 for `client.postMessage`) and the data.
    pub(crate) posts: Vec<(u32, String)>,
    pub(crate) skip: bool,
    pub(crate) claim: bool,
    pub(crate) done: Option<(u32, Done)>,
}

#[derive(Debug, Clone)]
pub(crate) enum Done {
    Ok,
    Failed(String),
    Answer(Answer),
}

fn text(args: &[JsValue], i: usize) -> String {
    args.get(i)
        .and_then(JsValue::as_string)
        .map(|s| s.to_std_string_lossy())
        .unwrap_or_default()
}

fn pairs(args: &[JsValue], i: usize, ctx: &mut Context) -> JsResult<Vec<(String, String)>> {
    let Some(obj) = args.get(i).and_then(JsValue::as_object) else {
        return Ok(Vec::new());
    };
    let array = JsArray::from_object(obj)?;
    let len = array.length(ctx)?.min(400);
    let mut flat = Vec::new();
    for n in 0..len {
        let v = array.get(n, ctx)?;
        flat.push(
            v.as_string()
                .map(|s| s.to_std_string_lossy())
                .unwrap_or_default(),
        );
    }
    Ok(flat
        .chunks_exact(2)
        .map(|p| (p[0].clone(), p[1].clone()))
        .collect())
}

/// `__ek('sw', verb, ...)`, for a worker runtime only.
pub(crate) fn op(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let verb = text(args, 1);
    // Arrays are read before the state is borrowed.
    let headers = if verb == "done" && text(args, 3) == "response" {
        pairs(args, 7, ctx)?
    } else {
        Vec::new()
    };
    STATE.with(|s| {
        let mut b = s.borrow_mut();
        let st = b.as_mut().expect("state");
        let Some(worker) = st.worker.as_mut() else {
            return Err(JsNativeError::typ().with_message("not a worker").into());
        };
        let string = |s: &str| Ok(JsValue::from(JsString::from(s)));
        match verb.as_str() {
            "scope" => string(&worker.scope),
            "script" => string(&worker.script),
            "client" => string(worker.client.as_deref().unwrap_or("")),
            "skip" => {
                worker.skip = true;
                Ok(JsValue::undefined())
            }
            "claim" => {
                worker.claim = true;
                Ok(JsValue::undefined())
            }
            "post" => {
                let data = text(args, 2);
                let port = args.get(3).and_then(JsValue::as_number).unwrap_or(0.0) as u32;
                let held: usize = worker.posts.iter().map(|(_, d)| d.len()).sum();
                if worker.posts.len() < MAX_POSTS && held + data.len() <= MAX_POSTED {
                    worker.posts.push((port, data));
                }
                Ok(JsValue::undefined())
            }
            "done" => {
                let id = args.get(2).and_then(JsValue::as_number).unwrap_or(0.0) as u32;
                let done = match text(args, 3).as_str() {
                    "ok" => Done::Ok,
                    "network" => Done::Answer(Answer::Network),
                    "response" => Done::Answer(Answer::Response {
                        url: text(args, 4),
                        status: args.get(5).and_then(JsValue::as_number).unwrap_or(200.0) as u16,
                        headers,
                        body: text(args, 8),
                        redirected: args.get(9).is_some_and(JsValue::to_boolean),
                    }),
                    _ => Done::Failed(crate::clip(&text(args, 4))),
                };
                worker.done = Some((id, done));
                Ok(JsValue::undefined())
            }
            _ => Ok(JsValue::undefined()),
        }
    })
}

/// A running service worker.
pub struct Worker {
    rt: Option<ScriptRuntime>,
    parked: Option<State>,
    next: u32,
}

fn swap(with: Option<State>) -> Option<State> {
    STATE.with(|s| std::mem::replace(&mut *s.borrow_mut(), with))
}

impl Worker {
    /// Start the worker at `script` with `source`. `config.service.worker` says which one it is.
    pub fn start(
        script: Url,
        source: &str,
        mut config: Config,
        net: &mut dyn Net,
    ) -> Result<(Self, Report), ScriptError> {
        config.layout = None;
        let page = swap(None);
        let built = ekyuma_dom::parse_html("")
            .map_err(|e| ScriptError::Shim(e.to_string()))
            .and_then(|doc| ScriptRuntime::new(doc, script, config));
        let rt = match built {
            Ok(rt) => rt,
            Err(e) => {
                swap(page);
                return Err(e);
            }
        };
        let mut worker = Self {
            rt: Some(rt),
            parked: swap(page),
            next: 0,
        };
        let report = worker.run(|rt| {
            rt.eval(source);
            rt.pump(net);
            rt.take_report()
        });
        Ok((worker, report))
    }

    /// Run `f` with this worker's state in place of the page's.
    fn run<T>(&mut self, f: impl FnOnce(&mut ScriptRuntime) -> T) -> T {
        let page = swap(self.parked.take());
        let out = f(self.rt.as_mut().expect("a worker has its runtime"));
        self.parked = swap(page);
        out
    }

    /// Call `__ek[name](id, ...args)` and run the worker until it says it is done with it, or has
    /// nothing left that could finish it.
    fn event(
        &mut self,
        name: &str,
        args: Vec<JsValue>,
        client: Option<&str>,
        online: bool,
        linger: u32,
        net: &mut dyn Net,
    ) -> (Option<Done>, Report, u32) {
        self.next += 1;
        let id = self.next;
        self.run(|rt| {
            STATE.with(|s| {
                if let Some(w) = s.borrow_mut().as_mut().and_then(|s| s.worker.as_mut()) {
                    w.client = client.map(str::to_owned);
                    w.done = None;
                }
            });
            let mut report = rt.set_online(online, net);
            let mut all = vec![JsValue::from(f64::from(id))];
            all.extend(args);
            rt.call_api(name, &all);
            let taken = || {
                STATE.with(|s| {
                    let mut b = s.borrow_mut();
                    let w = b.as_mut().and_then(|s| s.worker.as_mut())?;
                    w.done.take_if(|(at, _)| *at == id).map(|(_, d)| d)
                })
            };
            let (mut spent, mut rounds) = (0, 0);
            let (mut waited, mut turns_waiting) = (0, 0);
            let done = loop {
                rt.pump(net);
                if let Some(done) = taken() {
                    break Some(done);
                }
                let Some(due) = rt.next_due() else {
                    break None;
                };
                // A worker whose timer is always due would otherwise take thousands of turns.
                let (used, turns, most_ms, most_turns) = if rt.next_answer().is_some() {
                    (
                        &mut waited,
                        &mut turns_waiting,
                        MAX_NETWORK_WAIT_MS,
                        MAX_NETWORK_ROUNDS,
                    )
                } else {
                    (&mut spent, &mut rounds, MAX_WAIT_MS, MAX_WAIT_ROUNDS)
                };
                *turns += 1;
                if *used >= most_ms || *turns > most_turns {
                    break None;
                }
                // While an answer is on its way a timer that is always due moves in larger steps,
                // so it does not use up the turns before the answer is here.
                let least = rt.next_answer().map_or(1, |a| a.min(100));
                let step = due.max(least).clamp(1, most_ms - *used);
                *used += step;
                report.merge(rt.advance(step, net));
            };
            // Only a worker that waited on the connection makes the page wait: on a good one the
            // page has its answer at once, as before.
            let took = if waited > 0 { waited + spent } else { 0 };
            // What it was still waiting for comes in behind its answer, so a worker that answered
            // from its cache after a timeout still keeps the newer copy.
            let mut turns = 0;
            while let Some(due) = rt.next_answer()
                && waited < MAX_NETWORK_WAIT_MS
                && turns < MAX_NETWORK_ROUNDS
            {
                let step = due.clamp(1, MAX_NETWORK_WAIT_MS - waited);
                report.merge(rt.advance(step, net));
                waited += step;
                turns += 1;
            }
            // A reply a message handler sends after a short wait still arrives.
            let mut after = 0;
            let mut turns = 0;
            while let Some(due) = rt.next_due() {
                let step = due.max(1);
                turns += 1;
                if step > linger - after || turns > MAX_WAIT_ROUNDS {
                    break;
                }
                report.merge(rt.advance(step, net));
                after += step;
            }
            report.merge(rt.take_report());
            (done, report, took)
        })
    }

    fn lifecycle(&mut self, kind: &str, net: &mut dyn Net) -> (Result<(), String>, Report) {
        let (done, report, _) = self.event("swLifecycle", vec![js_str(kind)], None, true, 0, net);
        let out = match done {
            Some(Done::Ok) => Ok(()),
            Some(Done::Failed(why)) => Err(why),
            _ => Err(format!("{kind} never finished")),
        };
        (out, report)
    }

    pub fn install(&mut self, net: &mut dyn Net) -> (Result<(), String>, Report) {
        self.lifecycle("install", net)
    }

    pub fn activate(&mut self, net: &mut dyn Net) -> (Result<(), String>, Report) {
        self.lifecycle("activate", net)
    }

    /// Put one request to the worker's `fetch` handlers. The number is the virtual time it took
    /// to answer.
    pub fn fetch(
        &mut self,
        request: &WorkerRequest,
        client: Option<&str>,
        online: bool,
        net: &mut dyn Net,
    ) -> (Answer, Report, u32) {
        let flat: Vec<JsValue> = request
            .headers
            .iter()
            .flat_map(|(k, v)| [js_str(k), js_str(v)])
            .collect();
        let flat = self.run(|rt| rt.array(flat));
        let args = vec![
            js_str(&request.url),
            js_str(&request.method),
            flat,
            request.body.as_deref().map_or(JsValue::null(), js_str),
            js_str(request.mode),
            js_str(request.destination),
            js_str(request.credentials),
            js_str(request.redirect),
            js_str(request.cache),
        ];
        let (done, report, took) = self.event("swFetch", args, client, online, 0, net);
        let answer = match done {
            Some(Done::Answer(a)) => a,
            Some(Done::Failed(why)) => Answer::Failed(why),
            _ => Answer::Failed("the worker never answered".to_owned()),
        };
        (answer, report, took)
    }

    /// Deliver a page's `postMessage`, with the number of the port it sent along, if any.
    pub fn message(
        &mut self,
        data: &str,
        port: u32,
        client: Option<&str>,
        online: bool,
        net: &mut dyn Net,
    ) -> Report {
        let args = vec![js_str(data), JsValue::from(f64::from(port))];
        self.event("swMessage", args, client, online, LINGER_MS, net)
            .1
    }

    /// The time is now `epoch_ms`: a worker outlives the moment it started.
    pub fn set_clock(&mut self, epoch_ms: i64) {
        if let Some(st) = self.parked.as_mut() {
            st.cfg.epoch_ms = epoch_ms - st.now_ms;
        }
    }

    fn state<T>(&mut self, f: impl FnOnce(&mut WorkerState) -> T) -> Option<T> {
        self.parked.as_mut()?.worker.as_mut().map(f)
    }

    /// What the worker posted to the page since last asked.
    pub fn take_posts(&mut self) -> Vec<(u32, String)> {
        self.state(|w| std::mem::take(&mut w.posts))
            .unwrap_or_default()
    }

    /// Whether the worker asked not to wait, and to take the open page.
    pub fn wants_to_skip_waiting(&mut self) -> bool {
        self.state(|w| w.skip).unwrap_or_default()
    }

    pub fn take_claim(&mut self) -> bool {
        self.state(|w| std::mem::take(&mut w.claim))
            .unwrap_or_default()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let page = swap(self.parked.take());
        // Dropping a runtime clears the state, which is this worker's own here.
        drop(self.rt.take());
        swap(page);
    }
}
