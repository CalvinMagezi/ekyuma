//! The session's service workers: what is registered, which worker controls the page, and the
//! requests put to it. A worker's own requests take the same road as a page's, through the policy
//! door, the cookie jar and the secret rules.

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
/// Most origins with caches in one run.
const MAX_CACHE_ORIGINS: usize = 8;
const MAX_SCRIPT_BYTES: usize = 2 * 1024 * 1024;
/// Most worker log lines held until the session next takes them.
const MAX_CONSOLE: usize = 200;

#[derive(Default)]
pub(super) struct Workers {
    registrations: Vec<Registration>,
    caches: Vec<(String, CacheHandle)>,
    /// What the page has not been told yet.
    events: Vec<PageEvent>,
    /// What workers logged, kept by the session once secrets are blanked.
    console: Vec<(String, String)>,
    /// The scope of the registration that controls the page.
    controller: Option<String>,
    /// Set while a worker runs: what it asks for goes to the network.
    pub(super) busy: bool,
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

    /// A page at `url` is now shown: which registration controls it.
    pub(super) fn control(&mut self, url: &Url) {
        self.controller = self.matching(url);
    }

    pub(super) fn take_events(&mut self) -> Vec<PageEvent> {
        std::mem::take(&mut self.events)
    }

    pub(super) fn take_console(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.console)
    }

    fn say(&mut self, level: &str, text: String) {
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

    /// Run a worker: while it does, what is asked for goes to the network and not back to it.
    fn in_worker<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        self.workers.busy = true;
        let out = f(self);
        self.workers.busy = false;
        out
    }

    /// Take what a worker said while it ran.
    fn heard(&mut self, scope: &str, running: &mut Running) {
        for data in running.worker.take_posts() {
            self.workers.events.push(PageEvent::Message(data));
        }
        if running.worker.take_claim() && self.page_url.as_str().starts_with(scope) {
            self.workers.controller = Some(scope.to_owned());
            self.workers.events.push(PageEvent::Controller(Some((
                running.script.clone(),
                scope.to_owned(),
            ))));
        }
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
        let path = script_url.path();
        let directory = &path[..=path.rfind('/').unwrap_or(0)];
        if !scope_url.path().starts_with(directory) {
            return Err("the scope is above the worker script".to_owned());
        }

        let response = self
            .network_fetch(FetchRequest {
                method: "GET".to_owned(),
                url: script.to_owned(),
                headers: vec![("Service-Worker".to_owned(), "script".to_owned())],
                body: None,
            })
            .map_err(|e| format!("the worker script could not be loaded: {e}"))?;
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
            epoch_ms: EPOCH_BASE_MS + self.clock.now_ms() as i64,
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
        let worker = self.in_worker(|net| {
            let (mut worker, report) = Worker::start(script_url, &response.body, config, net)
                .map_err(|e| e.to_string())?;
            let threw = report.errors.first().cloned();
            net.workers.note(report);
            if let Some(why) = threw {
                return Err(format!("the worker script threw: {why}"));
            }
            let (installed, report) = worker.install(net);
            net.workers.note(report);
            installed.map_err(|why| format!("the worker failed to install: {why}"))?;
            Ok::<_, String>(worker)
        })?;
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
        if first || skip {
            self.activate(scope);
        } else {
            self.workers.events.push(PageEvent::Waiting {
                script: script.to_owned(),
                scope: scope.to_owned(),
            });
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
        let (activated, report) = self.in_worker(|net| running.worker.activate(net));
        self.workers.note(report);
        // A worker that fails to activate is still the active one, as in a browser.
        if let Err(why) = activated {
            self.workers
                .say("error", format!("service worker: activate failed: {why}"));
        }
        self.workers.events.push(PageEvent::Activated {
            script: running.script.clone(),
            scope: scope.to_owned(),
        });
        let held = self.workers.controller.as_deref() == Some(scope);
        self.heard(scope, &mut running);
        // A page the old worker controlled is the new one's now.
        if held {
            self.workers.events.push(PageEvent::Controller(Some((
                running.script.clone(),
                scope.to_owned(),
            ))));
        }
        if let Some(reg) = self.workers.at(scope) {
            reg.active = Some(running);
        }
    }

    /// `postMessage` from the page.
    pub(super) fn post(&mut self, scope: &str, waiting: bool, data: &str) {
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
        let client = self.page_url.to_string();
        let online = self.online();
        let report = self.in_worker(|net| running.worker.message(data, Some(&client), online, net));
        self.workers.note(report);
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

    /// Put a request of the controlled page to its worker. `None` when no worker is in the way.
    fn ask(&mut self, request: &WorkerRequest, client: Option<&str>) -> Option<Answer> {
        if self.workers.busy {
            return None;
        }
        let scope = self.workers.controller.clone()?;
        let mut running = self.workers.at(&scope)?.active.take()?;
        let online = self.online();
        let (answer, report) =
            self.in_worker(|net| running.worker.fetch(request, client, online, net));
        self.workers.note(report);
        self.heard(&scope, &mut running);
        if let Some(reg) = self.workers.at(&scope) {
            reg.active = Some(running);
        }
        let shown = Url::parse(&request.url)
            .map(|u| redact_url(&u))
            .unwrap_or_default();
        match &answer {
            Answer::Network => {}
            Answer::Response { status, .. } => self.workers.say(
                "worker",
                format!("the service worker answered {status} {shown}"),
            ),
            Answer::Failed(why) => self
                .workers
                .say("error", format!("the service worker failed {shown}: {why}")),
        }
        Some(answer)
    }

    /// A page's request, if its worker takes it.
    pub(super) fn intercept(
        &mut self,
        req: &FetchRequest,
    ) -> Option<Result<FetchResponse, String>> {
        let url = Url::parse(&req.url).ok()?;
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let request = WorkerRequest {
            url: without_fragment(&url),
            method: req.method.clone(),
            headers: req
                .headers
                .iter()
                .filter(|(k, _)| {
                    !k.eq_ignore_ascii_case("cookie") && !k.eq_ignore_ascii_case("host")
                })
                .cloned()
                .collect(),
            body: req.body.clone(),
            mode: "cors",
            destination: "",
        };
        let client = self.page_url.to_string();
        match self.ask(&request, Some(&client))? {
            Answer::Network => None,
            Answer::Response {
                url,
                status,
                headers,
                body,
            } => Some(Ok(FetchResponse {
                status,
                headers,
                body,
                url: if url.is_empty() { request.url } else { url },
            })),
            Answer::Failed(why) => {
                Some(Err(format!("the service worker failed the request: {why}")))
            }
        }
    }

    /// A page at `url` is about to be loaded. A waiting worker takes over if no page it would
    /// replace is open, and the new page is put under the registration that holds it.
    fn arriving(&mut self, url: &Url) {
        let scope = self.workers.matching(url);
        if let Some(scope) = &scope
            && self.workers.controller.as_ref() != Some(scope)
        {
            self.activate(scope);
        }
        self.workers.controller = scope;
    }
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
    pub(super) fn served_by_worker(
        &mut self,
        url: &str,
        get: bool,
    ) -> Option<Result<Page, ActError>> {
        if !self.scripts_enabled {
            return None;
        }
        let url = Url::parse(url).ok()?;
        let answer = {
            let mut net = self.net();
            // The worker is asked in its own name: there is no page yet.
            net.page_url = url.clone();
            net.arriving(&url);
            if !get || !secure(&url) {
                None
            } else {
                net.ask(
                    &WorkerRequest {
                        url: without_fragment(&url),
                        method: "GET".to_owned(),
                        headers: vec![(
                            "Accept".to_owned(),
                            "text/html,application/xhtml+xml,*/*;q=0.8".to_owned(),
                        )],
                        body: None,
                        mode: "navigate",
                        destination: "document",
                    },
                    None,
                )
            }
        };
        self.log_workers();
        match answer? {
            Answer::Network => None,
            Answer::Failed(why) => Some(Err(ActError::Worker(self.scrub(&why)))),
            Answer::Response {
                status,
                headers,
                body,
                ..
            } => {
                let shown = redact_url(&url);
                self.log
                    .push(ekyuma_core::Event::Navigate { url: shown.clone() });
                self.log
                    .push(ekyuma_core::Event::Response { url: shown, status });
                Some(
                    page_from(url, status, headers, &body)
                        .map_err(|e: LoadError| ActError::Load(e)),
                )
            }
        }
    }

    /// A stylesheet or other file of the page's from its worker, if it takes the request. Only text
    /// comes through a worker whole, so anything else is left to the network.
    #[cfg(feature = "screenshot")]
    pub(super) fn worker_resource(&mut self, url: &str) -> Option<Option<Vec<u8>>> {
        let url = Url::parse(url).ok()?;
        if !self.scripts_enabled || !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let answer = {
            let mut net = self.net();
            let client = net.page_url.to_string();
            net.ask(
                &WorkerRequest {
                    url: without_fragment(&url),
                    method: "GET".to_owned(),
                    headers: vec![("Accept".to_owned(), "text/css,*/*;q=0.1".to_owned())],
                    body: None,
                    mode: "no-cors",
                    destination: "style",
                },
                Some(&client),
            )
        };
        self.log_workers();
        match answer? {
            Answer::Network => None,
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
