//! What a page's script may send to another origin and read back from it: the Fetch standard's CORS
//! protocol. A browser holds pages to this for its user. Here it keeps a page on one site from
//! reading what the lane's cookies would fetch from another.
//!
//! An [`Asker`] belongs to one request. The connector consults it before and after every hop,
//! redirects included.

use ekyuma_net::{Origin, Scheme};
use url::Url;

use crate::connector::{Method, Request, Response};

/// `Request.mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Another origin may be asked, and read only if it says so.
    Cors,
    /// Another origin may be asked, and nothing of the answer is for the page.
    NoCors,
    /// Another origin is not asked at all.
    SameOrigin,
    /// A page load passed on by a service worker: own origin only, and a redirect is handed back
    /// rather than followed, so what it leads to is loaded under its own address.
    Navigate,
}

/// `Request.credentials`: when the lane's cookies go along and are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Credentials {
    Omit,
    SameOrigin,
    Include,
}

/// How much of the answer the asker may see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tainting {
    /// Its own origin: everything but cookies.
    Basic,
    /// Another origin that allowed it: the body, and the headers it names.
    Cors,
    /// Another origin, asked in `no-cors` mode: nothing.
    Opaque,
}

/// Why a request was stopped. The page sees a failed fetch; the agent reads this.
pub type Blocked = &'static str;

/// Response headers another origin's answer shows without naming them.
const SAFE_RESPONSE: &[&str] = &[
    "cache-control",
    "content-language",
    "content-length",
    "content-type",
    "expires",
    "last-modified",
    "pragma",
];

/// Request headers a page's script cannot set.
pub fn forbidden_header(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "accept-charset",
        "accept-encoding",
        "access-control-request-headers",
        "access-control-request-method",
        "connection",
        "content-length",
        "cookie",
        "cookie2",
        "date",
        "dnt",
        "expect",
        "host",
        "keep-alive",
        "origin",
        "referer",
        "set-cookie",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
        "user-agent",
        "via",
    ];
    let name = name.to_ascii_lowercase();
    NAMES.contains(&name.as_str()) || name.starts_with("proxy-") || name.starts_with("sec-")
}

/// One page's request, as far as origins are concerned.
pub struct Asker {
    own: Origin,
    mode: Mode,
    credentials: Credentials,
    tainting: Tainting,
    /// Set once a redirect has passed from one foreign origin to another: the request then speaks
    /// for no origin in particular.
    anonymous: bool,
    at: Option<Origin>,
    /// Whether a redirect is handed back instead of taken.
    holds: bool,
}

impl Asker {
    pub fn new(own: Origin, mode: Mode, credentials: Credentials) -> Self {
        Self {
            own,
            mode,
            credentials,
            tainting: Tainting::Basic,
            anonymous: false,
            at: None,
            holds: mode == Mode::Navigate,
        }
    }

    /// Hand a redirect back instead of following it (`redirect: 'manual'` or `'error'`).
    pub fn holding_redirects(mut self) -> Self {
        self.holds = true;
        self
    }

    pub(crate) fn holds_redirects(&self) -> bool {
        self.holds
    }

    pub fn tainting(&self) -> Tainting {
        self.tainting
    }

    fn origin_header(&self) -> String {
        if self.anonymous {
            "null".to_owned()
        } else {
            serialize(&self.own)
        }
    }

    pub(crate) fn with_credentials(&self) -> bool {
        match self.credentials {
            Credentials::Omit => false,
            Credentials::Include => true,
            Credentials::SameOrigin => self.tainting == Tainting::Basic,
        }
    }

    /// Get `hop`, about to go to `url`, into the shape this asker may send.
    pub(crate) fn before(&mut self, url: &Url, hop: &mut Request) -> Result<(), Blocked> {
        let to = Origin::of(url).map_err(|_| "an address with no origin")?;
        let moved = self.at.as_ref().is_some_and(|at| *at != to);
        if moved {
            if self.at.as_ref() != Some(&self.own) {
                self.anonymous = true;
            }
            hop.headers
                .retain(|(k, _)| !k.eq_ignore_ascii_case("authorization"));
        }
        self.at = Some(to.clone());
        let foreign = to != self.own;
        if foreign && self.tainting == Tainting::Basic {
            self.tainting = match self.mode {
                Mode::Cors => Tainting::Cors,
                Mode::NoCors => Tainting::Opaque,
                Mode::SameOrigin | Mode::Navigate => {
                    return Err("this request may only go to the page's own origin");
                }
            };
        }
        if self.mode == Mode::NoCors {
            if !matches!(hop.method, Method::Get | Method::Post) {
                return Err("a no-cors request is a GET or a POST");
            }
            hop.headers.retain(|(k, v)| {
                k.eq_ignore_ascii_case("referer")
                    || (!k.eq_ignore_ascii_case("range") && safelisted(k, v))
            });
        }
        if foreign {
            // Another origin is told where the request came from, not which page.
            let downgrade = self.own.scheme() == Scheme::Https && to.scheme() == Scheme::Http;
            hop.headers
                .retain(|(k, _)| !(downgrade && k.eq_ignore_ascii_case("referer")));
            for (k, v) in &mut hop.headers {
                if k.eq_ignore_ascii_case("referer") {
                    *v = format!("{}/", serialize(&self.own));
                }
            }
        }
        hop.headers
            .retain(|(k, _)| !k.eq_ignore_ascii_case("origin"));
        if (self.mode == Mode::Cors && self.tainting == Tainting::Cors) || hop.method != Method::Get
        {
            hop.headers.push(("Origin".into(), self.origin_header()));
        }
        Ok(())
    }

    /// The `OPTIONS` request that asks first, when this one is more than a form could send.
    pub(crate) fn preflight(&self, hop: &Request) -> Option<Request> {
        if self.tainting != Tainting::Cors {
            return None;
        }
        let unsafe_names = unsafe_headers(hop);
        if matches!(hop.method, Method::Get | Method::Post) && unsafe_names.is_empty() {
            return None;
        }
        let mut ask = Request::get();
        ask.method = Method::Options;
        ask.headers = hop
            .headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("origin") || k.eq_ignore_ascii_case("referer"))
            .cloned()
            .collect();
        ask.headers.push((
            "Access-Control-Request-Method".into(),
            hop.method.as_str().to_owned(),
        ));
        if !unsafe_names.is_empty() {
            ask.headers.push((
                "Access-Control-Request-Headers".into(),
                unsafe_names.join(","),
            ));
        }
        Some(ask)
    }

    /// Whether the answer to the preflight lets `hop` be sent.
    pub(crate) fn check_preflight(&self, answer: &Response, hop: &Request) -> Result<(), Blocked> {
        if !(200..300).contains(&answer.status) {
            return Err("CORS: the preflight was not answered with a success");
        }
        self.check(answer)?;
        let wild = self.credentials != Credentials::Include;
        let methods = listed(answer, "access-control-allow-methods");
        let method = hop.method.as_str();
        if !matches!(hop.method, Method::Get | Method::Post)
            && !methods.iter().any(|m| m == method || (wild && m == "*"))
        {
            return Err("CORS: the server does not allow this method");
        }
        let headers = listed(answer, "access-control-allow-headers");
        let any = wild && headers.iter().any(|h| h == "*");
        let allowed = |name: &String| {
            headers.iter().any(|h| h.eq_ignore_ascii_case(name)) || (any && name != "authorization")
        };
        if !unsafe_headers(hop).iter().all(allowed) {
            return Err("CORS: the server does not allow one of the request's headers");
        }
        Ok(())
    }

    /// Whether an answer, a redirect included, may be read at all.
    pub(crate) fn check(&self, answer: &Response) -> Result<(), Blocked> {
        if self.tainting != Tainting::Cors {
            return Ok(());
        }
        let mut allowed = answer.header_all("access-control-allow-origin");
        let (Some(allowed), None) = (allowed.next(), allowed.next()) else {
            return Err("CORS: the server does not say which origin may read this");
        };
        let include = self.credentials == Credentials::Include;
        if !(allowed.trim() == self.origin_header() || (allowed.trim() == "*" && !include)) {
            return Err("CORS: the server does not allow this origin to read this");
        }
        if include
            && answer
                .header("access-control-allow-credentials")
                .map(str::trim)
                != Some("true")
        {
            return Err("CORS: the server does not allow a request with cookies");
        }
        Ok(())
    }

    /// Take out of the answer the headers the page is not to see. Cookies are the jar's alone.
    pub(crate) fn expose(&self, answer: &mut Response) {
        answer.headers.retain(|(k, _)| {
            !k.eq_ignore_ascii_case("set-cookie") && !k.eq_ignore_ascii_case("set-cookie2")
        });
        if self.tainting != Tainting::Cors {
            return;
        }
        let named = listed(answer, "access-control-expose-headers");
        let all = self.credentials != Credentials::Include && named.iter().any(|n| n == "*");
        answer.headers.retain(|(k, _)| {
            all || SAFE_RESPONSE.iter().any(|s| k.eq_ignore_ascii_case(s))
                || named.iter().any(|n| k.eq_ignore_ascii_case(n))
        });
    }
}

/// `scheme://host[:port]`, as an `Origin` header says it.
fn serialize(o: &Origin) -> String {
    let scheme = match o.scheme() {
        Scheme::Http => "http",
        Scheme::Https => "https",
    };
    if o.port() == o.scheme().default_port() {
        format!("{scheme}://{}", o.host())
    } else {
        format!("{scheme}://{}:{}", o.host(), o.port())
    }
}

/// The comma separated values of every header of one name.
fn listed(answer: &Response, name: &str) -> Vec<String> {
    answer
        .header_all(name)
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The names, lowercase and sorted, of the headers that need the server's leave.
fn unsafe_headers(hop: &Request) -> Vec<String> {
    let page = || {
        hop.headers.iter().filter(|(k, _)| {
            !["origin", "referer", "cookie"]
                .iter()
                .any(|n| k.eq_ignore_ascii_case(n))
        })
    };
    // Too much of even the harmless ones needs leave too.
    let large = page()
        .filter(|(k, v)| safelisted(k, v))
        .map(|(_, v)| v.len())
        .sum::<usize>()
        > 1024;
    let mut names: Vec<String> = page()
        .filter(|(k, v)| large || !safelisted(k, v))
        .map(|(k, _)| k.to_ascii_lowercase())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Whether a header is one an HTML form or a plain link could have sent.
fn safelisted(name: &str, value: &str) -> bool {
    if value.len() > 128 {
        return false;
    }
    let harmless = !value
        .bytes()
        .any(|b| (b < 0x20 && b != b'\t') || b == 0x7f || b"\"():<>?@[\\]{}".contains(&b));
    match name.to_ascii_lowercase().as_str() {
        "accept" => harmless,
        "accept-language" | "content-language" => value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" *,-.;=".contains(&b)),
        "content-type" => {
            let essence = value.split(';').next().unwrap_or_default().trim();
            harmless
                && [
                    "application/x-www-form-urlencoded",
                    "multipart/form-data",
                    "text/plain",
                ]
                .iter()
                .any(|t| essence.eq_ignore_ascii_case(t))
        }
        "range" => simple_range(value),
        _ => false,
    }
}

/// One `bytes=N-` or `bytes=N-M`, which a browser sends without asking first.
fn simple_range(value: &str) -> bool {
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    value
        .strip_prefix("bytes=")
        .and_then(|r| r.split_once('-'))
        .is_some_and(|(from, to)| !from.is_empty() && digits(from) && digits(to))
}
