use std::collections::HashSet;
use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ekyuma_net::{Door, LinkDown, Network, Origin, Pinned, Refusal, Resolve, redact_url};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection, StreamOwned};
use url::Url;

use crate::cache::{Cache, Found, Key};
use crate::clock::Clock;
use crate::cors::{Asker, Blocked};
use crate::echo;
use crate::http::{self, HttpError};
use crate::ledger::{Answer, Keeping, Ledger, Spent, address_key, asset_name};
use crate::tape::{Exchange, Failure, Tape};
use crate::tls;
use crate::unpack::unpack;

/// The most addresses remembered as a service worker's.
const MAX_REUSED: usize = 5_000;

/// What the engine says about itself. Honest, with where to read about it.
pub const USER_AGENT: &str = concat!(
    "ekyuma/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/CalvinMagezi/ekyuma)"
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    /// A CORS preflight. A page cannot ask for one itself.
    Options,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
            Method::Options => "OPTIONS",
        }
    }
}

#[derive(Clone)]
pub struct Request {
    pub method: Method,
    /// Extra headers (cookies, content type). `Host`, `User-Agent`, `Content-Length`,
    /// `Connection` and `Accept-Encoding` are the connector's and are refused here.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Set when the headers or body carry a login: the only origins they may be sent to. A
    /// redirect elsewhere loses the headers, and is refused if it would take the body along.
    /// Empty for a request that carries none.
    pub only_to: Vec<Origin>,
    /// What the run's HTTP cache may do for it.
    pub cache: CacheUse,
}

/// What the HTTP cache may do for a request.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CacheUse {
    /// Use a fresh copy, or ask whether an old one still holds.
    #[default]
    Default,
    /// Ask the server even when the copy is fresh, as `no-cache` and `reload` do.
    Revalidate,
    /// A page load: ask the server, and keep the answer for that page's own site.
    Document,
    /// Neither read nor keep.
    Skip,
}

/// Header values (cookies, tokens) and the body (form fields, which may hold a secret) are never
/// printed: only their sizes.
impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Request")
            .field("method", &self.method)
            .field(
                "headers",
                &self
                    .headers
                    .iter()
                    .map(|(k, _)| k.as_str())
                    .collect::<Vec<_>>(),
            )
            .field("body_len", &self.body.len())
            .finish()
    }
}

impl Request {
    pub fn get() -> Self {
        Self {
            method: Method::Get,
            headers: Vec::new(),
            body: Vec::new(),
            only_to: Vec::new(),
            cache: CacheUse::Default,
        }
    }
}

#[derive(Clone)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// A response can carry a session cookie in its headers and personal data in its body, so `Debug`
/// shows the status and sizes only.
impl fmt::Debug for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Response")
            .field("status", &self.status)
            .field("headers", &self.headers.len())
            .field("body_len", &self.body.len())
            .finish()
    }
}

/// Where cookies live. The connector asks for the `Cookie` header before each request, including
/// each redirect hop, and hands over every `Set-Cookie` it gets back, so a login that sets a cookie
/// on a redirect works. The jar belongs to one lane; nothing here is shared.
pub trait CookieStore {
    /// `method` is the one this hop uses: which cookies go can depend on it.
    fn cookie_header(&self, url: &Url, method: Method, now_ms: u64) -> Option<String>;
    fn store(&mut self, url: &Url, set_cookie: &[&str], now_ms: u64);
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// All values of a header, in order (`Set-Cookie` repeats).
    pub fn header_all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers
            .iter()
            .filter(move |(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// One request the connector made, with the URL in its log-safe form (`ekyuma_net::redact_url`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub method: &'static str,
    pub url: String,
    pub status: u16,
    /// The run's cache answered: no server was asked.
    pub cached: bool,
}

/// Why a fetch failed. Text never carries the URL, a header value or any of the body.
#[derive(Debug)]
pub enum FetchError {
    /// The door said no, at the start or at a redirect, or the byte or time budget ran out.
    Refused(Refusal),
    Connect(io::ErrorKind),
    Tls(String),
    Io(io::ErrorKind),
    /// The server's reply was not valid HTTP, or used something we did not allow.
    Protocol(&'static str),
    /// The origin rules for a page's request stopped it (see [`Asker`]).
    Cors(Blocked),
    /// A header or the method was unusable (a line break in a value, a reserved name).
    BadRequest(&'static str),
    /// The connection the run is tested over never took the request to the server.
    Link(LinkDown),
    /// What a recorded run was told, played back.
    Recorded(String),
}

impl FetchError {
    /// Why a request that was let through got no answer, for the log. `None` for one that was
    /// refused or held back, which the log records as that.
    pub fn unanswered(&self, steps: &[Step]) -> Option<String> {
        let moved = steps.iter().any(|s| (300..400).contains(&s.status));
        matches!(
            self,
            FetchError::Connect(_)
                | FetchError::Tls(_)
                | FetchError::Io(_)
                | FetchError::Protocol(_)
                | FetchError::BadRequest(_)
        )
        .then(|| match moved {
            // The address that failed is not the one asked for, which did answer.
            true => format!("after a redirect: {self}"),
            false => self.to_string(),
        })
    }
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FetchError::Refused(r) => write!(f, "refused: {r}"),
            FetchError::Connect(k) => write!(f, "connect: {k}"),
            FetchError::Tls(m) => write!(f, "tls: {m}"),
            FetchError::Io(k) => write!(f, "io: {k}"),
            FetchError::Protocol(m) => write!(f, "protocol: {m}"),
            FetchError::Cors(m) => f.write_str(m),
            FetchError::BadRequest(m) => write!(f, "bad request: {m}"),
            FetchError::Link(LinkDown::Offline) => f.write_str("the run is offline"),
            FetchError::Link(LinkDown::Dropped) => f.write_str("the connection dropped"),
            FetchError::Link(LinkDown::Lost) => {
                f.write_str("the connection dropped after the request was sent")
            }
            FetchError::Recorded(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for FetchError {}

impl FetchError {
    /// A recorded failure as the run is told it again. A budget's refusal stays one, so that it
    /// is reported and logged as it was.
    pub(crate) fn played(why: String) -> Self {
        let budgets = [
            Refusal::RequestBudget,
            Refusal::ByteBudget,
            Refusal::TimeBudget,
        ];
        match budgets.into_iter().find(|r| why == format!("refused: {r}")) {
            Some(refusal) => FetchError::Refused(refusal),
            None => FetchError::Recorded(why),
        }
    }
}

impl From<LinkDown> for FetchError {
    fn from(d: LinkDown) -> Self {
        FetchError::Link(d)
    }
}

impl From<Refusal> for FetchError {
    fn from(r: Refusal) -> Self {
        FetchError::Refused(r)
    }
}

pub(crate) trait Conn: Read + Write {}
impl<T: Read + Write> Conn for T {}

/// Counts every byte the server sends against the door's budget as it arrives.
pub(crate) struct Metered<'a, R: Resolve> {
    pub(crate) inner: Box<dyn Conn>,
    pub(crate) door: &'a mut Door<R>,
    pub(crate) clock: &'a dyn Clock,
    pub(crate) refusal: Option<Refusal>,
}

impl<R: Resolve> Read for Metered<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if let Err(r) = self.door.add_bytes(n as u64, self.clock.now_ms()) {
            self.refusal = Some(r);
            return Err(io::Error::other("budget"));
        }
        Ok(n)
    }
}

pub struct Connector {
    tls: Arc<ClientConfig>,
    tape: Option<Arc<Mutex<Tape>>>,
    cache: Mutex<Cache>,
    ledger: Mutex<Ledger>,
    /// Set while a page is being measured, which works out more about each answer.
    weighing: AtomicBool,
    /// Set while a service worker asks for something of its own.
    background: AtomicBool,
    /// What one asked for and the cache answered, so it left no line in the ledger.
    reused: Mutex<HashSet<u64>>,
    /// The origin of the page that is asking, which its cached copies are kept for.
    site: Mutex<String>,
}

impl Connector {
    pub fn new() -> Result<Self, FetchError> {
        Self::with_extra_roots(&[])
    }

    /// Trust one more certificate authority, for an owner's staging server behind their own CA. The
    /// public roots stay.
    pub fn with_extra_roots(extra: &[CertificateDer<'static>]) -> Result<Self, FetchError> {
        Ok(Self {
            tls: tls::config(extra).map_err(FetchError::Tls)?,
            tape: None,
            cache: Mutex::default(),
            ledger: Mutex::default(),
            weighing: AtomicBool::new(false),
            background: AtomicBool::new(false),
            reused: Mutex::default(),
            site: Mutex::default(),
        })
    }

    /// Record what this connector is answered, or answer from a recording. The caller keeps the
    /// handle, to take what was recorded.
    pub fn with_tape(mut self, tape: Arc<Mutex<Tape>>) -> Self {
        self.tape = Some(tape);
        self
    }

    pub(crate) fn tape_handle(&self) -> Option<Arc<Mutex<Tape>>> {
        self.tape.clone()
    }

    pub(crate) fn tape(&self) -> Option<MutexGuard<'_, Tape>> {
        let tape = self.tape.as_ref()?;
        Some(tape.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Say whose page the next requests are for: one site's cached copies are not another's.
    pub fn set_site(&self, site: &str) {
        let mut held = self.site.lock().unwrap_or_else(PoisonError::into_inner);
        if *held != site {
            site.clone_into(&mut held);
        }
    }

    /// Every request that left the machine so far, and what it cost.
    pub fn spent(&self) -> Vec<Spent> {
        self.ledger().since(0)
    }

    /// The requests made after the first `from`, as [`Connector::spent_len`] counted them.
    pub fn spent_since(&self, from: usize) -> Vec<Spent> {
        self.ledger().since(from)
    }

    pub fn spent_len(&self) -> usize {
        self.ledger().len()
    }

    /// While on, text sent uncompressed is also tried with gzip, to say what that would save.
    pub fn set_weighing(&self, on: bool) {
        self.weighing.store(on, Ordering::Relaxed);
    }

    /// Say that the requests that follow are a service worker's own, or no longer are. Returns
    /// what was said before.
    pub fn set_background(&self, on: bool) -> bool {
        self.background.swap(on, Ordering::Relaxed)
    }

    /// Whether a service worker asked for the address [`Spent::key`] names and got the run's copy.
    pub fn reused_in_background(&self, key: u64) -> bool {
        self.reused().contains(&key)
    }

    fn reused(&self) -> MutexGuard<'_, HashSet<u64>> {
        self.reused.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Drop every cached copy, so that what comes next is fetched as on a first visit.
    pub fn forget_cache(&self) {
        *self.cache() = Cache::default();
        self.reused().clear();
    }

    fn ledger(&self) -> MutexGuard<'_, Ledger> {
        self.ledger.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn cache(&self) -> MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One hop: from the run's cache when its copy is fresh, and otherwise from the server. The
    /// flag says nobody was asked.
    fn exchange<R: Resolve>(
        &self,
        door: &mut Door<R>,
        pinned: &Pinned,
        req: &Request,
        clock: &dyn Clock,
    ) -> Result<(Response, bool), FetchError> {
        let site = if req.cache == CacheUse::Document {
            pinned.url().origin().ascii_serialization()
        } else {
            self.site
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        };
        let key = Key::new(&site, pinned.url().as_str(), req);
        let found = self.cache().look(&key, req);
        let response = match found {
            Found::Fresh(response) => {
                if self.background.load(Ordering::Relaxed) {
                    let get = req.method == Method::Get;
                    let mut reused = self.reused();
                    if reused.len() < MAX_REUSED {
                        reused.insert(address_key(get, pinned.url().as_str()));
                    }
                }
                return Ok((response, true));
            }
            Found::Stale(validators) => {
                let mut asking = req.clone();
                asking.headers.extend(validators);
                self.send(door, pinned, &asking, clock)?
            }
            Found::Nothing => self.send(door, pinned, req, clock)?,
        };
        Ok((self.cache().answered(key, req, response), false))
    }

    /// Fetch a URL, following redirects one hop at a time, each hop checked by the door again.
    /// Returns the last response and the address-pinned URL it came from.
    pub fn get<R: Resolve>(
        &self,
        door: &mut Door<R>,
        url: &str,
        clock: &dyn Clock,
    ) -> Result<(Response, Pinned), FetchError> {
        self.request(door, url, Request::get(), clock)
    }

    pub fn request<R: Resolve>(
        &self,
        door: &mut Door<R>,
        url: &str,
        req: Request,
        clock: &dyn Clock,
    ) -> Result<(Response, Pinned), FetchError> {
        let mut steps = Vec::new();
        self.request_traced(door, url, req, clock, &mut steps)
    }

    /// Like [`Connector::request`], and records every request made (the first and each redirect hop)
    /// into `steps`, so a caller can write them to the event log even when a later hop fails.
    pub fn request_traced<R: Resolve>(
        &self,
        door: &mut Door<R>,
        url: &str,
        req: Request,
        clock: &dyn Clock,
        steps: &mut Vec<Step>,
    ) -> Result<(Response, Pinned), FetchError> {
        self.request_with(door, url, req, clock, steps, None)
    }

    /// The general form: traced, and with a cookie jar when one is given.
    pub fn request_with<R: Resolve>(
        &self,
        door: &mut Door<R>,
        url: &str,
        req: Request,
        clock: &dyn Clock,
        steps: &mut Vec<Step>,
        jar: Option<&mut dyn CookieStore>,
    ) -> Result<(Response, Pinned), FetchError> {
        self.answered(door, url, req, clock, steps, jar, None)
    }

    /// A request a page's script made: held to `asker`'s origin rules at every hop, and answered
    /// with only the headers the script may see. When [`Asker::tainting`] is opaque afterwards, the
    /// caller must show the page nothing of the answer.
    #[allow(clippy::too_many_arguments)]
    pub fn request_for_page<R: Resolve>(
        &self,
        door: &mut Door<R>,
        url: &str,
        req: Request,
        asker: &mut Asker,
        clock: &dyn Clock,
        steps: &mut Vec<Step>,
        jar: Option<&mut dyn CookieStore>,
    ) -> Result<(Response, Pinned), FetchError> {
        let (mut resp, pinned) = self.answered(door, url, req, clock, steps, jar, Some(asker))?;
        asker.expose(&mut resp);
        Ok((resp, pinned))
    }

    /// The one way an answer leaves the connector: with no secret that was sent in it.
    #[allow(clippy::too_many_arguments)]
    fn answered<R: Resolve>(
        &self,
        door: &mut Door<R>,
        url: &str,
        req: Request,
        clock: &dyn Clock,
        steps: &mut Vec<Step>,
        jar: Option<&mut dyn CookieStore>,
        asker: Option<&mut Asker>,
    ) -> Result<(Response, Pinned), FetchError> {
        let (mut resp, pinned) = self.follow(door, url, req, clock, steps, jar, asker)?;
        echo::response(door, &mut resp);
        Ok((resp, door.clean_address(pinned)))
    }

    #[allow(clippy::too_many_arguments)]
    fn follow<R: Resolve>(
        &self,
        door: &mut Door<R>,
        url: &str,
        mut req: Request,
        clock: &dyn Clock,
        steps: &mut Vec<Step>,
        mut jar: Option<&mut dyn CookieStore>,
        mut asker: Option<&mut Asker>,
    ) -> Result<(Response, Pinned), FetchError> {
        check_request(&req)?;
        // Offline, not even the name is looked up.
        if door.link().network() == Network::Offline {
            return Err(FetchError::Link(LinkDown::Offline));
        }
        let mut pinned = door.open(url, clock.now_ms())?;
        loop {
            let mut hop = req.clone();
            if let Some(a) = asker.as_deref_mut() {
                a.before(pinned.url(), &mut hop).map_err(FetchError::Cors)?;
                // What one hop may no longer carry, no later one does.
                req.headers.retain(|(k, _)| {
                    !k.eq_ignore_ascii_case("authorization")
                        || hop.headers.iter().any(|(h, _)| h == k)
                });
                if let Some(ask) = a.preflight(&hop) {
                    door.count_request(clock.now_ms())?;
                    let answer = self.send(door, &pinned, &ask, clock)?;
                    steps.push(Step {
                        cached: false,
                        method: ask.method.as_str(),
                        url: redact_url(pinned.url()),
                        status: answer.status,
                    });
                    a.check_preflight(&answer, &hop).map_err(FetchError::Cors)?;
                }
            }
            let cookies = asker.as_deref().is_none_or(Asker::with_credentials);
            if cookies
                && let Some(j) = jar.as_deref()
                && !hop
                    .headers
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("cookie"))
                && let Some(h) = j.cookie_header(pinned.url(), hop.method, clock.page_ms())
            {
                hop.headers.push(("Cookie".into(), h));
            }
            let (resp, cached) = self.exchange(door, &pinned, &hop, clock)?;
            if cookies && let Some(j) = jar.as_deref_mut() {
                let set: Vec<&str> = resp.header_all("set-cookie").collect();
                if !set.is_empty() {
                    j.store(pinned.url(), &set, clock.page_ms());
                }
            }
            steps.push(Step {
                cached,
                method: req.method.as_str(),
                url: redact_url(pinned.url()),
                status: resp.status,
            });
            if let Some(a) = asker.as_deref() {
                a.check(&resp).map_err(FetchError::Cors)?;
                if a.holds_redirects() {
                    return Ok((resp, pinned));
                }
            }
            let Some(location) = redirect_target(&resp) else {
                return Ok((resp, pinned));
            };
            // An address turns backslashes into slashes, and then the value in it matches
            // nothing: it would be shown and written down as it is.
            if location.contains('\\') && door.clean(location.as_bytes()).is_some() {
                return Err(FetchError::Protocol(
                    "a redirect wrote a password into its address",
                ));
            }
            let left = pinned.url().clone();
            pinned = door.redirect(&pinned, &location, clock.now_ms())?;
            // A page's own fetch has these worked out by its `Asker`. A navigation does not.
            if asker.is_none() {
                redirected_headers(&mut req.headers, &left, pinned.url());
            }
            // 301, 302 and 303 turn a POST into a GET and drop the body; 307 and 308 keep both.
            let turns_to_get = match resp.status {
                301 | 302 => req.method == Method::Post,
                303 => req.method != Method::Get,
                _ => false,
            };
            if turns_to_get {
                req.method = Method::Get;
                req.body.clear();
                // A browser sends no `Origin` when a form's answer sends a navigation on.
                let navigation = asker.is_none();
                req.headers.retain(|(k, _)| {
                    !(k.eq_ignore_ascii_case("content-type")
                        || navigation && k.eq_ignore_ascii_case("origin"))
                });
            }
            if !req.only_to.is_empty()
                && !Origin::of(pinned.url()).is_ok_and(|o| req.only_to.contains(&o))
            {
                if !req.body.is_empty() {
                    return Err(FetchError::Protocol(
                        "a redirect would have sent a login or a file to another origin",
                    ));
                }
                req.headers.clear();
            }
        }
    }

    /// Connect to the one address the door pinned, with TLS when the URL is https. Returns the TCP
    /// stream too, so a caller that keeps the connection (a WebSocket) can change its read timeout.
    pub(crate) fn dial(
        &self,
        pinned: &Pinned,
        timeout: Duration,
    ) -> Result<(TcpStream, Box<dyn Conn>), FetchError> {
        // Every socket is opened here, so a played run cannot reach the network by any road.
        if self.tape().is_some_and(|t| t.playing()) {
            return Err(FetchError::Protocol("a replayed run opens no connection"));
        }
        let tcp = TcpStream::connect_timeout(&pinned.addr(), timeout)
            .map_err(|e| FetchError::Connect(e.kind()))?;
        tcp.set_read_timeout(Some(timeout)).ok();
        tcp.set_write_timeout(Some(timeout)).ok();
        let _ = tcp.set_nodelay(true);
        let control = tcp.try_clone().map_err(|e| FetchError::Connect(e.kind()))?;
        let url = pinned.url();
        let stream: Box<dyn Conn> = if url.scheme() == "https" {
            let host = url.host_str().ok_or(FetchError::Protocol("no host"))?;
            let name = ServerName::try_from(host.trim_matches(['[', ']']).to_owned())
                .map_err(|_| FetchError::Tls("bad server name".into()))?;
            let conn = ClientConnection::new(self.tls.clone(), name)
                .map_err(|e| FetchError::Tls(e.to_string()))?;
            Box::new(StreamOwned::new(conn, tcp))
        } else {
            Box::new(tcp)
        };
        Ok((control, stream))
    }

    /// Send one request, and note what it cost if anything left, however it ends.
    fn send<R: Resolve>(
        &self,
        door: &mut Door<R>,
        pinned: &Pinned,
        req: &Request,
        clock: &dyn Clock,
    ) -> Result<Response, FetchError> {
        let before = door.link().bytes();
        let sent_before = door.link().sent_bytes();
        let playing = self.tape().is_some_and(|t| t.playing());
        let started = clock.now_ms();
        let result = self.wire(door, pinned, req, clock);
        if door.link().sent_bytes() > sent_before {
            let get = req.method == Method::Get;
            let weighing = self.weighing.load(Ordering::Relaxed);
            let answer = result.as_ref().ok().map(|r| Answer::of(r, weighing));
            let answer = answer.unwrap_or_else(|| Answer {
                status: 0,
                content_type: String::new(),
                unpacked: 0,
                compressed: false,
                gzipped: None,
                keeping: Keeping::Nothing,
            });
            self.ledger().note(Spent {
                url: redact_url(pinned.url()),
                bytes: door.link().bytes().saturating_sub(before),
                name: asset_name(pinned.url()),
                key: address_key(get, pinned.url().as_str()),
                get,
                status: answer.status,
                leads_to: result.as_ref().ok().and_then(|r| {
                    let to = pinned.url().join(&redirect_target(r)?).ok()?;
                    Some(address_key(true, to.as_str()))
                }),
                content_type: answer.content_type,
                unpacked: answer.unpacked,
                compressed: answer.compressed,
                gzipped: answer.gzipped,
                keeping: answer.keeping,
                background: self.background.load(Ordering::Relaxed),
                ms: (!playing).then(|| clock.now_ms().saturating_sub(started)),
            });
        }
        result
    }

    fn wire<R: Resolve>(
        &self,
        door: &mut Door<R>,
        pinned: &Pinned,
        req: &Request,
        clock: &dyn Clock,
    ) -> Result<Response, FetchError> {
        let now = clock.now_ms();
        let left = door.budget().remaining_ms(now);
        if left == 0 {
            return Err(Refusal::TimeBudget.into());
        }
        let timeout = Duration::from_millis(left);
        door.link_mut().begin()?;
        // A preflight's answer is not lost: the request it asks leave for would not be sent at all.
        let lose = req.method != Method::Options && door.link_mut().loses_answer();
        let url = pinned.url();
        if let Some(mut tape) = self.tape().filter(|t| t.playing()) {
            // Counted as sent and received, so budgets and a login's tries go as they did.
            let request = build_request(url, req)?;
            let e = tape
                .answer(req.method.as_str(), url.as_str())
                .ok_or(FetchError::Protocol("the recording has no answer to this"))?;
            if e.failed.as_ref().is_none_or(|f| f.sent) {
                door.link_mut().sent(request.len() as u64);
            }
            door.add_bytes(e.wire, clock.now_ms())?;
            door.add_unpacked(e.unpacked)?;
            if let Some(failed) = e.failed {
                return Err(FetchError::played(failed.why));
            }
            // Paid for and recorded as it was, then kept from the page.
            if lose {
                return Err(FetchError::Link(LinkDown::Lost));
            }
            return Ok(Response {
                status: e.status,
                headers: e.headers,
                body: e.body,
            });
        }
        let sent_before = door.link().sent_bytes();
        let mut wire = 0;
        let room_before = door.budget().unpacked_room();
        let result = self.send_live(door, pinned, req, clock, timeout, &mut wire);
        if let Some(mut tape) = self.tape() {
            let mut exchange = Exchange {
                method: req.method.as_str().to_owned(),
                url: url.to_string(),
                status: 0,
                headers: Vec::new(),
                body: Vec::new(),
                wire,
                unpacked: 0,
                failed: None,
            };
            match &result {
                Ok((resp, unpacked)) => {
                    // What is written down is what the run was told: cleaned, names and all.
                    let mut told = resp.clone();
                    echo::response(door, &mut told);
                    exchange.status = resp.status;
                    exchange.headers = told.headers;
                    exchange.body = told.body;
                    exchange.unpacked = *unpacked;
                }
                Err(why) => {
                    // What an answer that was refused had unpacked to counted all the same.
                    exchange.unpacked = room_before - door.budget().unpacked_room();
                    exchange.failed = Some(Failure {
                        why: why.to_string(),
                        sent: door.link().sent_bytes() > sent_before,
                    });
                }
            }
            tape.keep(exchange);
        }
        // The server answered, so it has the request. Nothing of the answer gets through, but it
        // is counted and recorded, so that a replay spends the same.
        if lose && result.is_ok() {
            return Err(FetchError::Link(LinkDown::Lost));
        }
        result.map(|(resp, _)| resp)
    }

    /// Send `req` to the server. Returns the answer and what it unpacked to, and leaves in `wire`
    /// what arrived, whether or not it came to an answer.
    fn send_live<R: Resolve>(
        &self,
        door: &mut Door<R>,
        pinned: &Pinned,
        req: &Request,
        clock: &dyn Clock,
        timeout: Duration,
        wire: &mut u64,
    ) -> Result<(Response, u64), FetchError> {
        let (_tcp, mut stream) = self.dial(pinned, timeout)?;

        let request = build_request(pinned.url(), req)?;
        stream
            .write_all(&request)
            .and_then(|_| stream.flush())
            .map_err(|e| map_io(e, None))?;
        door.link_mut().sent(request.len() as u64);
        let before = door.link().bytes();

        let mut reader = BufReader::new(Metered {
            inner: stream,
            door,
            clock,
            refusal: None,
        });
        let result = read_response(&mut reader, req.method);
        let refusal = reader.get_mut().refusal.take();
        let door = reader.into_inner().door;
        *wire = door.link().bytes().saturating_sub(before);
        match result {
            Ok(mut resp) => {
                let unpacked = unpack(door, &mut resp)?;
                Ok((resp, unpacked))
            }
            Err(e) => Err(match (refusal, e) {
                (Some(r), _) => FetchError::Refused(r),
                (None, HttpError::Io(e)) => map_io(e, None),
                (None, HttpError::Bad(m)) => FetchError::Protocol(m),
            }),
        }
    }
}

/// What a redirect of a navigation does to the headers that say where it came from. A browser
/// works them out again at each hop: another origin is told no more than the origin, so that a
/// token in a page's address does not follow a redirect off the site, and a form sent on by a third
/// party says `Origin: null`.
fn redirected_headers(headers: &mut [(String, String)], left: &Url, to: &Url) {
    for (name, value) in headers {
        let Ok(said) = Url::parse(value) else {
            continue;
        };
        if name.eq_ignore_ascii_case("referer") && said.origin() != to.origin() {
            *value = format!("{}/", said.origin().ascii_serialization());
        } else if name.eq_ignore_ascii_case("origin")
            && left.origin() != to.origin()
            && left.origin() != said.origin()
        {
            "null".clone_into(value);
        }
    }
}

fn read_response<B: BufRead>(r: &mut B, method: Method) -> Result<Response, HttpError> {
    let _ = method; // no HEAD: every method we send has a body to read
    let head = http::read_head(r)?;
    let body = http::read_body(r, &head, false)?;
    Ok(Response {
        status: head.status,
        headers: head.headers,
        body,
    })
}

pub(crate) fn map_io(e: io::Error, _ctx: Option<()>) -> FetchError {
    // A rustls failure arrives wrapped in an io::Error of kind InvalidData.
    if let Some(inner) = e.get_ref()
        && let Some(tls) = inner.downcast_ref::<rustls::Error>()
    {
        return FetchError::Tls(tls.to_string());
    }
    FetchError::Io(e.kind())
}

fn redirect_target(resp: &Response) -> Option<String> {
    if matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
        resp.header("location").map(str::to_owned)
    } else {
        None
    }
}

const RESERVED: &[&str] = &[
    "host",
    "user-agent",
    "content-length",
    "connection",
    "accept-encoding",
    "transfer-encoding",
];

fn check_request(req: &Request) -> Result<(), FetchError> {
    for (k, v) in &req.headers {
        let bad_name = k.is_empty()
            || !k
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
        if bad_name {
            return Err(FetchError::BadRequest("header name"));
        }
        if v.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
            return Err(FetchError::BadRequest("line break in a header value"));
        }
        if RESERVED.iter().any(|r| k.eq_ignore_ascii_case(r)) {
            return Err(FetchError::BadRequest("reserved header"));
        }
    }
    if req.method == Method::Get && !req.body.is_empty() {
        return Err(FetchError::BadRequest("a GET has no body"));
    }
    Ok(())
}

pub(crate) fn build_request(url: &Url, req: &Request) -> Result<Vec<u8>, FetchError> {
    let host = url.host_str().ok_or(FetchError::Protocol("no host"))?;
    let default = if url.scheme() == "https" { 443 } else { 80 };
    let host_header = match url.port() {
        Some(p) if p != default => format!("{host}:{p}"),
        _ => host.to_owned(),
    };
    let mut target = url.path().to_owned();
    if let Some(q) = url.query() {
        target.push('?');
        target.push_str(q);
    }
    let mut out = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {}\r\nAccept: */*\r\nAccept-Encoding: {}\r\nConnection: close\r\n",
        req.method.as_str(),
        target,
        host_header,
        USER_AGENT,
        // A part of a compressed file cannot be unpacked, so a part is asked for as it is.
        if req
            .headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("range"))
        {
            "identity"
        } else {
            "gzip"
        }
    );
    for (k, v) in &req.headers {
        out.push_str(k);
        out.push_str(": ");
        out.push_str(v);
        out.push_str("\r\n");
    }
    if !matches!(req.method, Method::Get | Method::Options) {
        out.push_str(&format!("Content-Length: {}\r\n", req.body.len()));
    }
    out.push_str("\r\n");
    let mut bytes = out.into_bytes();
    bytes.extend_from_slice(&req.body);
    Ok(bytes)
}
