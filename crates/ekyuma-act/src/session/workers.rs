//! The session's service workers: what is registered, which worker controls the page, and the
//! requests put to it. A worker's own requests take the same road as a page's, through the policy
//! door, the cookie jar and the secret rules.

use std::rc::Rc;

use ekyuma_connect::forbidden_header;
use ekyuma_dom::{LoadError, Page, page_from};
use ekyuma_net::{Network, Origin, redact_url};
use ekyuma_script::{
    Answer, CacheHandle, Config, FetchRequest, FetchResponse, Known, PageCall, PageEvent, Report,
    Service, Worker, WorkerId, WorkerRequest,
};
use url::Url;

use super::scripts::{EPOCH_BASE_MS, SessionNet};
use super::{ActError, Resolve, Session, origin_string};

/// Most registrations one run holds.
const MAX_REGISTRATIONS: usize = 8;
/// Most origins that may have something in their caches at once.
const MAX_CACHE_ORIGINS: usize = 8;
/// The most held for the page until it is next told, and the text in it.
const MAX_EVENTS: usize = 200;
const MAX_EVENT_BYTES: usize = 4 * 1024 * 1024;
/// Redirects a worker's answers are followed through.
const MAX_HOPS: u8 = 5;
const MAX_SCRIPT_BYTES: usize = 2 * 1024 * 1024;
/// Most worker log lines held until the session next takes them.
const MAX_CONSOLE: usize = 200;

#[derive(Default)]
pub(super) struct Workers {
    registrations: Vec<Registration>,
    caches: Vec<(String, CacheHandle)>,
    /// What a page has not been told yet, each with the origin it is for.
    events: Vec<(String, PageEvent)>,
    /// What workers logged, kept by the session once secrets are blanked.
    console: Vec<(String, String)>,
    /// The scope of the registration that controls the page.
    controller: Option<String>,
    /// Set while a worker runs: what it asks for goes to the network.
    pub(super) busy: bool,
    /// Set while a worker answers a page's request, which is then the page's and not its own.
    serving: bool,
}

struct Registration {
    origin: String,
    scope: String,
    /// The active worker. `None` only while it is out running.
    active: Option<Running>,
    /// A newer worker that has installed.
    waiting: Option<Running>,
}

impl Registration {
    /// The worker of the latest script.
    fn newest(&self) -> Option<&Running> {
        self.waiting.as_ref().or(self.active.as_ref())
    }
}

struct Running {
    script: String,
    source: String,
    worker: Worker,
}

/// Caches and workers are only for `https` and for this computer.
fn secure(url: &Url) -> bool {
    url.scheme() == "https"
        || (url.scheme() == "http"
            && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")))
}

fn origin_of(url: &Url) -> Option<String> {
    Origin::of(url).ok().map(|o| origin_string(&o))
}

/// Where a redirecting answer points.
fn redirect_to(status: u16, headers: &[(String, String)], from: &Url) -> Option<Url> {
    if !matches!(status, 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    let (_, to) = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("location"))?;
    from.join(to).ok()
}

/// The next address of a redirected navigation, which keeps the fragment unless it names its own.
fn onward(from: &Url, mut next: Url) -> Url {
    if next.fragment().is_none() {
        next.set_fragment(from.fragment());
    }
    next
}

fn size_of(event: &PageEvent) -> usize {
    match event {
        PageEvent::Message(data) | PageEvent::Port { data, .. } => data.len(),
        _ => 0,
    }
}

fn without_fragment(url: &Url) -> String {
    let mut u = url.clone();
    u.set_fragment(None);
    u.into()
}

impl Workers {
    fn caches_of(&mut self, origin: &str) -> Option<CacheHandle> {
        if let Some((_, c)) = self.caches.iter().find(|(o, _)| o == origin) {
            return Some(c.clone());
        }
        // An origin that only looked, and holds nothing, gives up its place.
        if self.caches.len() >= MAX_CACHE_ORIGINS {
            self.caches
                .retain(|(_, c)| Rc::strong_count(c) > 1 || !c.borrow().is_empty());
        }
        if self.caches.len() >= MAX_CACHE_ORIGINS {
            return None;
        }
        let handle = CacheHandle::default();
        self.caches.push((origin.to_owned(), handle.clone()));
        Some(handle)
    }

    /// What a page at `url` is told.
    pub(super) fn service(&mut self, url: &Url) -> Service {
        let Some(origin) = origin_of(url).filter(|_| secure(url)) else {
            return Service::default();
        };
        Service {
            known: self
                .registrations
                .iter()
                .filter(|r| r.origin == origin)
                .filter_map(|r| {
                    Some(Known {
                        script: r.active.as_ref()?.script.clone(),
                        scope: r.scope.clone(),
                        waiting: r.waiting.is_some(),
                    })
                })
                .collect(),
            controller: self.controller.clone(),
            caches: self.caches_of(&origin),
            worker: None,
        }
    }

    /// The registration whose scope holds `url`, the longest if several do.
    fn matching(&self, url: &Url) -> Option<String> {
        let origin = origin_of(url)?;
        let at = without_fragment(url);
        self.registrations
            .iter()
            .filter(|r| r.origin == origin && at.starts_with(&r.scope))
            .max_by_key(|r| r.scope.len())
            .map(|r| r.scope.clone())
    }

    fn at(&mut self, scope: &str) -> Option<&mut Registration> {
        self.registrations.iter_mut().find(|r| r.scope == scope)
    }

    /// A page at `url` is now the one shown: which registration controls it. What was waiting to
    /// be told to a page of another origin is dropped.
    pub(super) fn control(&mut self, url: &Url) {
        self.controller = self.matching(url);
        let origin = origin_of(url);
        self.events.retain(|(o, _)| Some(o) == origin.as_ref());
    }

    /// Forget what was to be told: the page it was for is gone, or never came.
    fn forget_events(&mut self) {
        self.events.clear();
    }

    fn tell(&mut self, scope: &str, event: PageEvent) {
        let held: usize = self.events.iter().map(|(_, e)| size_of(e)).sum();
        if self.events.len() >= MAX_EVENTS || held + size_of(&event) > MAX_EVENT_BYTES {
            return;
        }
        if let Some(origin) = Url::parse(scope).ok().and_then(|u| origin_of(&u)) {
            self.events.push((origin, event));
        }
    }

    /// What the page of `url` has not heard. What is for another origin is not its to hear.
    pub(super) fn take_events(&mut self, url: &Url) -> Vec<PageEvent> {
        let origin = origin_of(url);
        std::mem::take(&mut self.events)
            .into_iter()
            .filter(|(o, _)| Some(o) == origin.as_ref())
            .map(|(_, e)| e)
            .collect()
    }

    pub(super) fn take_console(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.console)
    }

    pub(super) fn say(&mut self, level: &str, text: String) {
        if self.console.len() < MAX_CONSOLE {
            self.console.push((level.to_owned(), text));
        }
    }

    fn note(&mut self, report: Report) {
        for (level, text) in report.console {
            self.say(&level, format!("service worker: {text}"));
        }
        for e in report.errors {
            self.say("error", format!("service worker: {e}"));
        }
        for u in report.unsupported {
            self.say("unsupported", format!("service worker: {u}"));
        }
    }
}

impl<R: Resolve> SessionNet<'_, R> {
    fn online(&self) -> bool {
        self.door.link().network() != Network::Offline
    }

    /// Run a worker. While it does, what is asked for goes to the network and not back to it,
    /// and is asked in the worker's own name: its origin, and no other page's, is what a secret
    /// or an `Origin` header is judged by.
    fn in_worker<T>(&mut self, script: &Url, f: impl FnOnce(&mut Self) -> T) -> T {
        let page = std::mem::replace(&mut self.page_url, script.clone());
        self.workers.busy = true;
        let was = self.connector.set_background(!self.workers.serving);
        let out = f(self);
        self.connector.set_background(was);
        self.workers.busy = false;
        self.page_url = page;
        out
    }

    fn now_ms(&self) -> i64 {
        EPOCH_BASE_MS + self.clock.page_ms() as i64
    }

    /// Take what a worker said while it ran. Returns whether it took the page over just now.
    fn heard(&mut self, scope: &str, running: &mut Running) -> bool {
        for (port, data) in running.worker.take_posts() {
            let event = if port == 0 {
                PageEvent::Message(data)
            } else {
                PageEvent::Port { port, data }
            };
            self.workers.tell(scope, event);
        }
        // Claiming a page it already holds says nothing new.
        let claimed = running.worker.take_claim()
            && self.page_url.as_str().starts_with(scope)
            && self.workers.controller.as_deref() != Some(scope);
        if claimed {
            self.workers.controller = Some(scope.to_owned());
            let event = PageEvent::Controller(Some((running.script.clone(), scope.to_owned())));
            self.workers.tell(scope, event);
        }
        claimed
    }

    /// `navigator.serviceWorker.register`. As in a browser, a script already registered is not
    /// fetched again, so an app that registers on every load works with no connection.
    pub(super) fn register(&mut self, script: &str, scope: &str) -> Result<(), String> {
        let origin = origin_of(&self.page_url);
        let known = self.workers.at(scope).is_some_and(|r| {
            Some(&r.origin) == origin.as_ref() && r.newest().is_some_and(|w| w.script == script)
        });
        if known {
            return Ok(());
        }
        self.install(script, scope)
    }

    /// Fetch the script of `scope` again and install it if it changed.
    pub(super) fn update(&mut self, scope: &str) -> Result<(), String> {
        let origin = origin_of(&self.page_url);
        let script = self
            .workers
            .at(scope)
            .filter(|r| Some(&r.origin) == origin.as_ref())
            .and_then(|r| r.newest().map(|w| w.script.clone()))
            .ok_or("there is no such registration")?;
        self.install(&script, scope)
    }

    /// The page is not trusted to have checked anything.
    fn install(&mut self, script: &str, scope: &str) -> Result<(), String> {
        let script_url = Url::parse(script).map_err(|_| "a bad address".to_owned())?;
        let scope_url = Url::parse(scope).map_err(|_| "a bad address".to_owned())?;
        if !secure(&self.page_url) {
            return Err("service workers need https".to_owned());
        }
        let origin = origin_of(&self.page_url).ok_or("the page has no origin")?;
        if origin_of(&script_url).as_ref() != Some(&origin)
            || origin_of(&scope_url).as_ref() != Some(&origin)
        {
            return Err("a worker and its scope must be of the page's own origin".to_owned());
        }
        let was = self.connector.set_background(true);
        let response = self.network_fetch(FetchRequest {
            destination: "script",
            mode: "same-origin",
            credentials: "same-origin",
            redirect: "error",
            cache: "no-cache",
            method: "GET".to_owned(),
            url: script.to_owned(),
            headers: vec![("Service-Worker".to_owned(), "script".to_owned())],
            body: None,
            form: None,
        });
        self.connector.set_background(was);
        let response =
            response.map_err(|e| format!("the worker script could not be loaded: {e}"))?;
        if response.status != 200 {
            return Err(format!(
                "the worker script could not be loaded: status {}",
                response.status
            ));
        }
        if response.url != script {
            return Err("the worker script was redirected".to_owned());
        }
        let javascript = response.headers.iter().any(|(k, v)| {
            k.eq_ignore_ascii_case("content-type") && v.to_ascii_lowercase().contains("script")
        });
        if !javascript {
            return Err("the worker script was not served as JavaScript".to_owned());
        }
        // A script's scope is its own folder, unless its server allows a wider one.
        let path = script_url.path();
        let allowed = response
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("service-worker-allowed"))
            .and_then(|(_, v)| script_url.join(v).ok())
            .filter(|u| u.origin() == script_url.origin())
            .map_or_else(
                || path[..=path.rfind('/').unwrap_or(0)].to_owned(),
                |u| u.path().to_owned(),
            );
        if !scope_url.path().starts_with(&allowed) {
            return Err("SecurityError: the scope is above the worker script".to_owned());
        }
        if response.body.len() > MAX_SCRIPT_BYTES {
            return Err("the worker script is larger than 2 MB".to_owned());
        }
        if let Some(reg) = self.workers.at(scope) {
            if reg.origin != origin {
                return Err("another origin has that scope".to_owned());
            }
            if reg
                .newest()
                .is_some_and(|w| w.script == script && w.source == response.body)
            {
                return Ok(());
            }
        } else if self.workers.registrations.len() >= MAX_REGISTRATIONS {
            return Err("too many service workers".to_owned());
        }

        let config = Config {
            epoch_ms: self.now_ms(),
            time_zone: self.time_zone.to_owned(),
            user_agent: "Ekyuma".to_owned(),
            online: self.online(),
            service: Service {
                caches: self.workers.caches_of(&origin),
                worker: Some(WorkerId {
                    script: script.to_owned(),
                    scope: scope.to_owned(),
                }),
                ..Service::default()
            },
            ..Config::default()
        };
        let name = script_url.clone();
        let started = self.in_worker(&name, |net| {
            let (mut worker, report) = Worker::start(script_url, &response.body, config, net)
                .map_err(|e| e.to_string())?;
            let threw = report.errors.first().cloned();
            net.workers.note(report);
            if let Some(why) = threw {
                return Err(format!("the worker script threw: {why}"));
            }
            let (installed, report) = worker.install(net);
            net.workers.note(report);
            Ok::<_, String>(installed.map(|()| worker))
        })?;
        // As in a browser, a failed install does not refuse the registration: the worker is
        // dropped, and the one before it stays.
        let worker = match started {
            Ok(worker) => worker,
            Err(why) => {
                self.workers.say(
                    "error",
                    format!("service worker: the worker failed to install: {why}"),
                );
                return Ok(());
            }
        };
        let mut running = Running {
            script: script.to_owned(),
            source: response.body,
            worker,
        };
        self.heard(scope, &mut running);
        let skip = running.worker.wants_to_skip_waiting();
        let first = match self.workers.at(scope) {
            Some(reg) => {
                reg.waiting = Some(running);
                reg.active.is_none()
            }
            None => {
                self.workers.registrations.push(Registration {
                    origin,
                    scope: scope.to_owned(),
                    active: None,
                    waiting: Some(running),
                });
                true
            }
        };
        if !first {
            let event = PageEvent::Waiting {
                script: script.to_owned(),
                scope: scope.to_owned(),
            };
            self.workers.tell(scope, event);
        }
        if first || skip {
            self.activate(scope);
        }
        Ok(())
    }

    pub(super) fn unregister(&mut self, scope: &str) {
        let origin = origin_of(&self.page_url);
        self.workers
            .registrations
            .retain(|r| r.scope != scope || Some(&r.origin) != origin.as_ref());
    }

    /// The waiting worker of `scope` takes over.
    fn activate(&mut self, scope: &str) {
        let Some(mut running) = self.workers.at(scope).and_then(|r| r.waiting.take()) else {
            return;
        };
        let Ok(name) = Url::parse(&running.script) else {
            return;
        };
        running.worker.set_clock(self.now_ms());
        let (activated, report) = self.in_worker(&name, |net| running.worker.activate(net));
        self.workers.note(report);
        // A worker that fails to activate is still the active one, as in a browser.
        if let Err(why) = activated {
            self.workers
                .say("error", format!("service worker: activate failed: {why}"));
        }
        let event = PageEvent::Activated {
            script: running.script.clone(),
            scope: scope.to_owned(),
        };
        self.workers.tell(scope, event);
        let held = self.workers.controller.as_deref() == Some(scope);
        let claimed = self.heard(scope, &mut running);
        // A page the old worker controlled is the new one's now.
        if held && !claimed {
            let event = PageEvent::Controller(Some((running.script.clone(), scope.to_owned())));
            self.workers.tell(scope, event);
        }
        if let Some(reg) = self.workers.at(scope) {
            reg.active = Some(running);
        }
    }

    /// `postMessage` from the page.
    pub(super) fn post(&mut self, scope: &str, waiting: bool, port: u32, data: &str) {
        let origin = origin_of(&self.page_url);
        let Some(reg) = self
            .workers
            .at(scope)
            .filter(|r| Some(&r.origin) == origin.as_ref())
        else {
            return;
        };
        let slot = if waiting {
            &mut reg.waiting
        } else {
            &mut reg.active
        };
        let Some(mut running) = slot.take() else {
            return;
        };
        if let Ok(name) = Url::parse(&running.script) {
            let client = self.page_url.to_string();
            let online = self.online();
            running.worker.set_clock(self.now_ms());
            let report = self.in_worker(&name, |net| {
                running
                    .worker
                    .message(data, port, Some(&client), online, net)
            });
            self.workers.note(report);
        }
        self.heard(scope, &mut running);
        let skip = running.worker.wants_to_skip_waiting();
        if let Some(reg) = self.workers.at(scope) {
            if waiting {
                reg.waiting = Some(running);
            } else {
                reg.active = Some(running);
            }
        }
        if waiting && skip {
            self.activate(scope);
        }
    }

    /// Put a request to the worker of `scope`, for a page at `asker`. `None` when no worker of
    /// the asker's own origin is there to take it.
    fn ask(
        &mut self,
        scope: &str,
        request: &WorkerRequest,
        client: Option<&str>,
        asker: &Url,
    ) -> Option<(Answer, u32)> {
        if self.workers.busy {
            return None;
        }
        let origin = origin_of(asker)?;
        let reg = self.workers.at(scope).filter(|r| r.origin == origin)?;
        let mut running = reg.active.take()?;
        let answer = Url::parse(&running.script).ok().map(|name| {
            let online = self.online();
            running.worker.set_clock(self.now_ms());
            let (answer, report, took) = self.in_worker(&name, |net| {
                running.worker.fetch(request, client, online, net)
            });
            self.workers.note(report);
            (answer, took)
        });
        self.heard(scope, &mut running);
        if let Some(reg) = self.workers.at(scope) {
            reg.active = Some(running);
        }
        let shown = Url::parse(&request.url)
            .map(|u| redact_url(&u))
            .unwrap_or_default();
        match &answer.as_ref()?.0 {
            Answer::Network => {}
            Answer::Response { status, .. } => self.workers.say(
                "worker",
                format!("the service worker answered {status} {shown}"),
            ),
            Answer::Failed(why) => self
                .workers
                .say("error", format!("the service worker failed {shown}: {why}")),
        }
        answer
    }

    /// A page's request, if its worker takes it.
    pub(super) fn intercept(
        &mut self,
        req: &FetchRequest,
        took: &mut u32,
    ) -> Option<Result<FetchResponse, String>> {
        let scope = self.workers.controller.clone()?;
        let mut url = Url::parse(&req.url).ok()?;
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let page = self.page_url.clone();
        let client = page.to_string();
        let mut req = req.clone();
        for hop in 0..MAX_HOPS {
            let mut headers: Vec<(String, String)> = req
                .headers
                .iter()
                .filter(|(k, _)| !forbidden_header(k))
                .cloned()
                .collect();
            if !headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("accept"))
            {
                headers.push(("accept".to_owned(), "*/*".to_owned()));
            }
            let request = WorkerRequest {
                url: without_fragment(&url),
                method: req.method.clone(),
                headers,
                body: req.body.clone(),
                mode: req.mode,
                credentials: req.credentials,
                redirect: req.redirect,
                destination: req.destination,
                cache: req.cache,
            };
            self.workers.serving = true;
            let asked = self.ask(&scope, &request, Some(&client), &page);
            self.workers.serving = false;
            let answer = asked.map(|(a, ms)| {
                *took = took.saturating_add(ms);
                a
            });
            let (status, headers, body, from, redirected) = match answer {
                // A redirect the worker gave that leads where it has nothing to say.
                None | Some(Answer::Network) if hop > 0 => {
                    return Some(self.timed_fetch(req, took).map(|mut r| {
                        r.redirected = true;
                        r
                    }));
                }
                None | Some(Answer::Network) => return None,
                Some(Answer::Failed(why)) => {
                    return Some(Err(format!("the service worker failed the request: {why}")));
                }
                Some(Answer::Response {
                    url,
                    status,
                    headers,
                    body,
                    redirected,
                }) => (status, headers, body, url, redirected),
            };
            if status == 0 {
                // What the worker could not read it cannot hand on, so the engine asks itself,
                // for the kinds of request a browser would use such an answer for.
                return Some(if req.mode == "no-cors" {
                    self.timed_fetch(req, took)
                } else {
                    Err("the service worker answered with an opaque response".to_owned())
                });
            }
            let Some(next) = redirect_to(status, &headers, &url) else {
                return Some(Ok(FetchResponse {
                    kind: "basic",
                    status,
                    headers,
                    body,
                    url: if from.is_empty() { request.url } else { from },
                    redirected: redirected || hop > 0,
                }));
            };
            // The page asked not to be taken there.
            match req.redirect {
                "manual" => return Some(Ok(FetchResponse::held_redirect(req.url.clone()))),
                "error" => return Some(Err("Failed to fetch".to_owned())),
                _ => {}
            }
            if status == 303 || (matches!(status, 301 | 302) && req.method == "POST") {
                req.method = "GET".to_owned();
                req.body = None;
            }
            url = next;
            req.url = url.to_string();
        }
        Some(Err(
            "the service worker redirected too many times".to_owned()
        ))
    }

    /// A page at `url` is about to be loaded: the registration that would hold it. A waiting
    /// worker takes over first if no page it would replace is open.
    fn arriving(&mut self, url: &Url) -> Option<String> {
        let scope = self.workers.matching(url)?;
        if self.workers.controller.as_ref() != Some(&scope) {
            self.activate(&scope);
        }
        Some(scope)
    }
}

/// How a navigation goes on: with what its service worker gave, or to the network.
pub(super) enum Served {
    Page(Result<Page, ActError>),
    /// Ask the server for this address: the one asked for, or where the worker redirected.
    Network(String),
}

impl<R: Resolve> Session<R> {
    /// After a page has loaded under a worker, look for a newer one, as a browser does. With no
    /// connection this fails quietly and the old one stays.
    pub(super) fn look_for_newer_worker(&mut self) -> Result<(), ActError> {
        let Some(scope) = self.workers.controller.clone() else {
            return Ok(());
        };
        let report = self.with_runtime(|rt, net| {
            let _ = net.worker_call(PageCall::Update { scope });
            rt.catch_up(net)
        });
        self.log_workers();
        if let Some(report) = report {
            self.after_scripts(report)?;
        }
        Ok(())
    }

    /// Load `url` from its service worker, if one controls it and answers. `get` is whether the
    /// navigation is a plain one: a form's body holds what was typed, secrets included, and is
    /// sent only to the server.
    pub(super) fn served_by_worker(&mut self, url: &str, get: bool) -> Served {
        let network = |url: &str| Served::Network(url.to_owned());
        if !self.scripts_enabled || !get {
            return network(url);
        }
        let Ok(mut at) = Url::parse(url) else {
            return network(url);
        };
        for _ in 0..MAX_HOPS {
            self.workers.forget_events();
            let answer = {
                let mut net = self.net();
                match net.arriving(&at).filter(|_| secure(&at)) {
                    Some(scope) => net.ask(
                        &scope,
                        &WorkerRequest {
                            url: without_fragment(&at),
                            method: "GET".to_owned(),
                            headers: vec![(
                                "accept".to_owned(),
                                "text/html,application/xhtml+xml,*/*;q=0.8".to_owned(),
                            )],
                            body: None,
                            mode: "navigate",
                            credentials: "include",
                            redirect: "manual",
                            destination: "document",
                            cache: "default",
                        },
                        None,
                        &at,
                    ),
                    None => None,
                }
            };
            let answer = answer.map(|(a, _)| a);
            self.log_workers();
            let (status, headers, body, from, redirected) = match answer {
                None | Some(Answer::Network | Answer::Response { status: 0, .. }) => {
                    return Served::Network(at.into());
                }
                Some(Answer::Failed(_)) => {
                    self.workers.forget_events();
                    return Served::Page(Err(ActError::Worker));
                }
                Some(Answer::Response {
                    status,
                    headers,
                    url,
                    body,
                    redirected,
                }) => (status, headers, body, url, redirected),
            };
            // What a redirect led to belongs to the address it came from, never to the one asked
            // for, so the navigation goes there instead. A browser refuses such an answer.
            if redirected {
                match Url::parse(&from) {
                    Ok(next) if without_fragment(&next) != without_fragment(&at) => {
                        at = onward(&at, next);
                        continue;
                    }
                    Ok(_) => {}
                    Err(_) => return Served::Network(at.into()),
                }
            }
            let shown = redact_url(&at);
            self.log
                .push(ekyuma_core::Event::Navigate { url: shown.clone() });
            self.log
                .push(ekyuma_core::Event::Response { url: shown, status });
            match redirect_to(status, &headers, &at) {
                Some(next) => at = onward(&at, next),
                None => {
                    return Served::Page(
                        page_from(at, status, headers, &body)
                            .map_err(|e: LoadError| ActError::Load(e)),
                    );
                }
            }
        }
        self.workers.forget_events();
        Served::Page(Err(ActError::Worker))
    }

    /// A stylesheet or other file of the page's from its worker, if it takes the request. Only text
    /// comes through a worker whole, so anything else is left to the network.
    #[cfg(feature = "screenshot")]
    pub(super) fn worker_resource(&mut self, url: &str) -> Option<Option<Vec<u8>>> {
        let url = Url::parse(url).ok()?;
        if !self.scripts_enabled || !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let extension = url.path().rsplit('.').next().unwrap_or_default();
        let (destination, accept) = match extension.to_ascii_lowercase().as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "svg" | "ico" => {
                ("image", "image/*,*/*;q=0.8")
            }
            "woff" | "woff2" | "ttf" | "otf" => ("font", "*/*"),
            _ => ("style", "text/css,*/*;q=0.1"),
        };
        let answer = {
            let mut net = self.net();
            let scope = net.workers.controller.clone()?;
            let page = net.page_url.clone();
            let client = page.to_string();
            net.ask(
                &scope,
                &WorkerRequest {
                    url: without_fragment(&url),
                    method: "GET".to_owned(),
                    headers: vec![("accept".to_owned(), accept.to_owned())],
                    body: None,
                    mode: "no-cors",
                    credentials: "include",
                    redirect: "follow",
                    destination,
                    cache: "default",
                },
                Some(&client),
                &page,
            )
        };
        self.log_workers();
        match answer?.0 {
            Answer::Network | Answer::Response { status: 0, .. } => None,
            Answer::Failed(_) => Some(None),
            Answer::Response {
                status,
                headers,
                body,
                ..
            } => {
                let text = headers.iter().any(|(k, v)| {
                    let v = v.to_ascii_lowercase();
                    k.eq_ignore_ascii_case("content-type")
                        && (v.starts_with("text/") || v.contains("svg"))
                });
                if !(200..300).contains(&status) {
                    Some(None)
                } else {
                    text.then(|| Some(body.into_bytes()))
                }
            }
        }
    }

    pub(super) fn log_workers(&mut self) {
        for (level, text) in self.workers.take_console() {
            self.console(&level, &text);
        }
    }
}
