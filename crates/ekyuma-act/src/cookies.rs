use std::fmt;

use std::collections::HashMap;

use ekyuma_connect::{CookieStore, Method};
use ekyuma_net::Origin;
use url::{Host, Url};

use crate::session::EPOCH_BASE_MS;

const MAX_COOKIES: usize = 3000;
/// Per registrable domain, so that a site with many host names is still one share of the jar.
const MAX_PER_SITE: usize = 150;
const MAX_BYTES: usize = 4096;
/// How long a cookie that names no `SameSite` still goes with another site's form post, as in
/// Chromium: a sign-in that comes back from another site's page works.
const FRESH_MS: u64 = 2 * 60 * 1000;

/// What a cookie says about requests that start on another site.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SameSite {
    Strict,
    Lax,
    None,
    /// Not said, which browsers take as `Lax`, with [`FRESH_MS`] of leeway.
    Unset,
}

/// Who is behind a request, which is what `SameSite` goes by.
#[derive(Clone)]
pub(crate) struct Asking {
    who: Who,
    /// Whether it loads a page, as opposed to a part of one.
    load: bool,
}

#[derive(Clone)]
enum Who {
    /// The agent itself, as a person does from the address bar.
    Agent,
    /// A page or worker.
    Page(Origin),
    /// Nobody it can be traced to, which counts as another site.
    Unknown,
}

impl Asking {
    /// A page load asked for by the page at `from`, or by the agent when `None`.
    pub(crate) fn page_load(from: Option<Origin>) -> Self {
        Self {
            who: from.map_or(Who::Agent, Who::Page),
            load: true,
        }
    }

    /// A page load that a worker asks for again after the fact, so who began it is not known.
    pub(crate) fn late_load() -> Self {
        Self {
            who: Who::Unknown,
            load: true,
        }
    }

    pub(crate) fn part(from: Origin) -> Self {
        Self {
            who: Who::Page(from),
            load: false,
        }
    }

    /// Whether `url` belongs to the same site as whoever asks: the scheme and the registrable
    /// domain, so `app.example.com` and `api.example.com` are one, and two names under a shared
    /// suffix such as `github.io` are not.
    fn same_site(&self, url: &Url) -> bool {
        let from = match &self.who {
            Who::Agent => return true,
            Who::Unknown => return false,
            Who::Page(from) => from,
        };
        let Ok(to) = Origin::of(url) else {
            return false;
        };
        from.scheme() == to.scheme() && registrable(from.host()) == registrable(to.host())
    }
}

/// The registrable domain of a host, or the host itself where there is none (an address,
/// `localhost`, a bare suffix).
fn registrable(host: &str) -> &str {
    let address = host.trim_matches(['[', ']']).parse::<std::net::IpAddr>();
    if address.is_ok() {
        return host;
    }
    psl::domain_str(host).unwrap_or(host)
}

/// The jar as one request sees it.
pub(crate) struct Lane<'a> {
    jar: &'a mut CookieJar,
    asking: Asking,
}

impl<'a> Lane<'a> {
    pub(crate) fn new(jar: &'a mut CookieJar, asking: Asking) -> Self {
        Self { jar, asking }
    }
}

impl CookieStore for Lane<'_> {
    fn cookie_header(&self, url: &Url, method: Method, now_ms: u64) -> Option<String> {
        self.jar.header(url, method, &self.asking, now_ms)
    }

    fn store(&mut self, url: &Url, set_cookie: &[&str], now_ms: u64) {
        self.jar.keep(url, set_cookie, &self.asking, now_ms);
    }
}

#[derive(Clone)]
struct Cookie {
    name: String,
    value: String,
    /// The host it was set by, or the Domain it asked for.
    domain: String,
    host_only: bool,
    path: String,
    secure: bool,
    expires_ms: Option<u64>,
    same_site: SameSite,
    set_ms: u64,
    /// Sent with requests and never shown to a page.
    http_only: bool,
}

impl Cookie {
    /// Whether the two take each other's place in the jar.
    fn is(&self, other: &Cookie) -> bool {
        self.name == other.name
            && self.domain == other.domain
            && self.path == other.path
            && self.host_only == other.host_only
    }
}

trait Joined {
    /// `name=value; ...`, longer paths first; equal paths keep the order they were set in.
    fn joined(self) -> String;
}

impl Joined for Vec<&Cookie> {
    fn joined(mut self) -> String {
        self.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        let pairs: Vec<String> = self
            .iter()
            .map(|c| format!("{}={}", c.name, c.value))
            .collect();
        pairs.join("; ")
    }
}

/// One lane's cookies. Never shared between lanes, never printed.
#[derive(Default)]
pub struct CookieJar {
    cookies: Vec<Cookie>,
}

impl CookieJar {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.cookies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cookies.is_empty()
    }

    /// Names only, for a test or a log line. Values are not reachable from here.
    pub fn names(&self) -> Vec<String> {
        self.cookies.iter().map(|c| c.name.clone()).collect()
    }
}

impl fmt::Debug for CookieJar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CookieJar({} cookies)", self.cookies.len())
    }
}

/// A jar that gives and keeps cookies for one origin only.
#[cfg(feature = "screenshot")]
pub(crate) struct OwnCookies<'a> {
    jar: &'a mut CookieJar,
    origin: Origin,
}

#[cfg(feature = "screenshot")]
impl<'a> OwnCookies<'a> {
    pub(crate) fn new(jar: &'a mut CookieJar, origin: Origin) -> Self {
        Self { jar, origin }
    }

    fn own(&self, url: &Url) -> bool {
        Origin::of(url).is_ok_and(|o| o == self.origin)
    }
}

#[cfg(feature = "screenshot")]
impl CookieStore for OwnCookies<'_> {
    fn cookie_header(&self, url: &Url, method: Method, now_ms: u64) -> Option<String> {
        let asking = Asking::part(self.origin.clone());
        self.own(url)
            .then(|| self.jar.header(url, method, &asking, now_ms))
            .flatten()
    }

    fn store(&mut self, url: &Url, set_cookie: &[&str], now_ms: u64) {
        if self.own(url) {
            let asking = Asking::part(self.origin.clone());
            self.jar.keep(url, set_cookie, &asking, now_ms);
        }
    }
}

fn host_of(url: &Url) -> Option<String> {
    match url.host()? {
        Host::Domain(d) => Some(d.trim_end_matches('.').to_ascii_lowercase()),
        Host::Ipv4(a) => Some(a.to_string()),
        Host::Ipv6(a) => Some(a.to_string()),
    }
}

fn is_ip(url: &Url) -> bool {
    matches!(url.host(), Some(Host::Ipv4(_) | Host::Ipv6(_)))
}

fn domain_match(host: &str, domain: &str) -> bool {
    host == domain
        || (host.len() > domain.len()
            && host.ends_with(domain)
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
}

fn default_path(url: &Url) -> String {
    let p = url.path();
    match p.rfind('/') {
        Some(0) | None => "/".to_owned(),
        Some(i) => p[..i].to_owned(),
    }
}

fn path_match(request: &str, cookie: &str) -> bool {
    request == cookie
        || (request.starts_with(cookie)
            && (cookie.ends_with('/') || request.as_bytes().get(cookie.len()) == Some(&b'/')))
}

fn parse(url: &Url, header: &str, now_ms: u64) -> Option<(Cookie, bool)> {
    if header.len() > MAX_BYTES {
        return None;
    }
    let mut parts = header.split(';');
    let (name, value) = parts.next()?.split_once('=')?;
    let (name, value) = (name.trim(), value.trim());
    if name.is_empty()
        || name.bytes().any(|b| b.is_ascii_control())
        || value.bytes().any(|b| b.is_ascii_control())
    {
        return None;
    }
    let host = host_of(url)?;
    let https = url.scheme() == "https";
    let mut c = Cookie {
        name: name.to_owned(),
        value: value.to_owned(),
        domain: host.clone(),
        host_only: true,
        path: default_path(url),
        secure: false,
        expires_ms: None,
        same_site: SameSite::Unset,
        set_ms: now_ms,
        http_only: false,
    };
    let mut delete = false;
    let mut had_domain = false;
    let mut max_age = false;
    let mut expires = None;
    for attr in parts {
        let (k, v) = attr
            .split_once('=')
            .map_or((attr.trim(), ""), |(k, v)| (k.trim(), v.trim()));
        match k.to_ascii_lowercase().as_str() {
            "domain" => {
                let d = v.trim_start_matches('.').to_ascii_lowercase();
                // A cookie may widen to a parent domain of its own host, never to a public suffix
                // we can recognise by having no dot, and never for an IP address.
                if d.is_empty()
                    || is_ip(url) && d != host
                    || !domain_match(&host, &d)
                    || (d != host && (!d.contains('.') || psl::suffix_str(&d) == Some(d.as_str())))
                {
                    return None;
                }
                // A host that is itself a shared suffix keeps the cookie to itself.
                c.host_only = psl::suffix_str(&d) == Some(d.as_str());
                c.domain = d;
                had_domain = true;
            }
            "path" if v.starts_with('/') => c.path = v.to_owned(),
            "secure" => c.secure = true,
            "httponly" => c.http_only = true,
            "expires" => expires = crate::cookie_date::parse(v).or(expires),
            // The last one counts, and a word it does not know counts as none given.
            "samesite" => {
                c.same_site = match v.to_ascii_lowercase().as_str() {
                    "strict" => SameSite::Strict,
                    "lax" => SameSite::Lax,
                    "none" => SameSite::None,
                    _ => SameSite::Unset,
                };
            }
            "max-age" => {
                if let Ok(secs) = v.parse::<i64>() {
                    max_age = true;
                    if secs <= 0 {
                        delete = true;
                    } else {
                        c.expires_ms =
                            Some(now_ms.saturating_add((secs as u64).saturating_mul(1000)));
                    }
                }
            }
            _ => {}
        }
    }
    // `Max-Age` wins over `Expires`, whichever was written first.
    if !max_age && let Some(at) = expires {
        let at = u64::try_from(at.saturating_sub(EPOCH_BASE_MS)).unwrap_or(0);
        if at <= now_ms {
            delete = true;
        } else {
            c.expires_ms = Some(at);
        }
    }
    // `None` is only taken from a cookie that is also `Secure`.
    if c.same_site == SameSite::None && !c.secure {
        return None;
    }
    if c.secure && !https {
        return None;
    }
    if name.starts_with("__Secure-") && !(c.secure && https) {
        return None;
    }
    if name.starts_with("__Host-") && !(c.secure && https && !had_domain && c.path == "/") {
        return None;
    }
    Some((c, delete))
}

impl CookieJar {
    fn header(&self, url: &Url, method: Method, asking: &Asking, now_ms: u64) -> Option<String> {
        let same_site = asking.same_site(url);
        let reaches = |c: &Cookie| {
            let safe = asking.load && method == Method::Get;
            match c.same_site {
                _ if same_site => true,
                SameSite::None => true,
                SameSite::Strict => false,
                SameSite::Lax => safe,
                SameSite::Unset => {
                    safe || (asking.load && now_ms.saturating_sub(c.set_ms) < FRESH_MS)
                }
            }
        };
        let hits: Vec<&Cookie> = self.matching(url, now_ms).filter(|c| reaches(c)).collect();
        (!hits.is_empty()).then(|| hits.joined())
    }

    /// Those that belong to `url`, whoever asks.
    fn matching<'a>(&'a self, url: &'a Url, now_ms: u64) -> impl Iterator<Item = &'a Cookie> {
        let host = host_of(url);
        let https = url.scheme() == "https";
        self.cookies
            .iter()
            .filter(move |c| c.expires_ms.is_none_or(|e| e > now_ms))
            .filter(move |c| {
                host.as_deref().is_some_and(|host| {
                    if c.host_only {
                        c.domain == host
                    } else {
                        domain_match(host, &c.domain)
                    }
                })
            })
            .filter(move |c| path_match(url.path(), &c.path))
            .filter(move |c| !c.secure || https)
    }

    fn keep(&mut self, url: &Url, set_cookie: &[&str], asking: &Asking, now_ms: u64) {
        // Another site's answer to a part of a page sets, or takes away, only what it may get back.
        let whole = asking.load || asking.same_site(url);
        self.cookies
            .retain(|o| o.expires_ms.is_none_or(|e| e > now_ms));
        for h in set_cookie {
            let Some((c, delete)) = parse(url, h, now_ms) else {
                continue;
            };
            if !whole && c.same_site != SameSite::None {
                continue;
            }
            self.put(url, c, delete);
        }
    }

    fn put(&mut self, url: &Url, mut c: Cookie, delete: bool) {
        // An unencrypted answer can be anyone on the way. It does not replace, delete or shadow
        // a cookie that was set over HTTPS with `Secure`.
        let shadows = |o: &Cookie| {
            o.secure
                && o.name == c.name
                && (domain_match(&c.domain, &o.domain) || domain_match(&o.domain, &c.domain))
                && path_match(&c.path, &o.path)
        };
        if url.scheme() != "https" && self.cookies.iter().any(shadows) {
            return;
        }
        // Set again with the same value, a cookie is as old as it was.
        if let Some(old) = self.cookies.iter().find(|o| o.is(&c) && o.value == c.value) {
            c.set_ms = old.set_ms;
        }
        self.cookies.retain(|o| !o.is(&c));
        if !delete && self.make_room(&c) {
            self.cookies.push(c);
        }
    }

    /// `document.cookie`: what a page at `url` may read, which leaves out every `HttpOnly` cookie.
    pub(crate) fn page_string(&self, url: &Url, now_ms: u64) -> String {
        self.matching(url, now_ms)
            .filter(|c| !c.http_only)
            .collect::<Vec<_>>()
            .joined()
    }

    /// A write to `document.cookie`. A page can neither make an `HttpOnly` cookie nor touch one,
    /// and a page on `http:` cannot make a `Secure` one.
    pub(crate) fn keep_from_page(&mut self, url: &Url, line: &str, now_ms: u64) {
        if !matches!(url.scheme(), "http" | "https") {
            return;
        }
        let Some((c, delete)) = parse(url, line, now_ms) else {
            return;
        };
        if c.http_only
            || (c.secure && url.scheme() != "https")
            || self.cookies.iter().any(|o| o.http_only && o.is(&c))
        {
            return;
        }
        self.put(url, c, delete);
    }

    /// Drop the oldest of `new`'s own site when it has its share, and when the jar is full the
    /// oldest of whichever site holds the most, so that one site cannot push the others out.
    /// Drop the oldest cookie of a full site or jar, one without `Secure` for choice: many junk
    /// cookies sent over plain HTTP must not push out a `Secure` one and take its name. Returns
    /// whether there is room for `new`.
    fn make_room(&mut self, new: &Cookie) -> bool {
        let site = registrable(&new.domain);
        let mine = |o: &Cookie| registrable(&o.domain) == site;
        if self.cookies.iter().filter(|o| mine(o)).count() >= MAX_PER_SITE {
            let weakest = self
                .cookies
                .iter()
                .position(|o| mine(o) && !o.secure)
                .or_else(|| new.secure.then(|| self.cookies.iter().position(mine))?);
            let Some(i) = weakest else {
                return false;
            };
            self.cookies.remove(i);
        }
        if self.cookies.len() < MAX_COOKIES {
            return true;
        }
        let mut held: HashMap<&str, usize> = HashMap::new();
        for o in &self.cookies {
            *held.entry(registrable(&o.domain)).or_default() += 1;
        }
        let most = held.values().copied().max().unwrap_or(0);
        let biggest = |o: &Cookie| held[registrable(&o.domain)] == most;
        if let Some(i) = self
            .cookies
            .iter()
            .position(|o| biggest(o) && !o.secure)
            .or_else(|| self.cookies.iter().position(biggest))
        {
            self.cookies.remove(i);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    impl CookieJar {
        fn store(&mut self, url: &Url, set_cookie: &[&str], now_ms: u64) {
            self.keep(url, set_cookie, &Asking::page_load(None), now_ms);
        }

        fn cookie_header(&self, url: &Url, now_ms: u64) -> Option<String> {
            self.header(url, Method::Get, &Asking::page_load(None), now_ms)
        }
    }

    #[test]
    fn plain_http_cannot_replace_delete_or_shadow_a_secure_cookie() {
        let mut j = CookieJar::new();
        let safe = u("https://a.example.com/");
        j.store(&safe, &["sid=real; Secure; Path=/"], 0);
        for header in [
            "sid=theirs; Path=/",
            "sid=; Max-Age=0; Path=/",
            "sid=theirs; Path=/app",
            "sid=theirs; Domain=example.com; Path=/",
        ] {
            j.store(&u("http://a.example.com/app/x"), &[header], 0);
            assert_eq!(
                j.cookie_header(&u("https://a.example.com/app/x"), 0)
                    .as_deref(),
                Some("sid=real"),
                "{header}"
            );
        }
        // Another name is its own cookie, and HTTPS may change its own.
        j.store(&u("http://a.example.com/"), &["theme=dark"], 0);
        j.store(&safe, &["sid=; Max-Age=0; Path=/"], 0);
        assert_eq!(j.cookie_header(&safe, 0).as_deref(), Some("theme=dark"));
    }

    #[test]
    fn junk_over_http_does_not_push_a_secure_cookie_out() {
        let mut j = CookieJar::new();
        let safe = u("https://a.example.com/");
        j.store(&safe, &["sid=real; Secure; Path=/"], 0);
        let junk: Vec<String> = (0..MAX_PER_SITE + 10).map(|i| format!("j{i}=1")).collect();
        let junk: Vec<&str> = junk.iter().map(String::as_str).collect();
        j.store(&u("http://a.example.com/"), &junk, 0);
        j.store(&u("http://a.example.com/"), &["sid=theirs; Path=/"], 0);
        assert!(j.cookie_header(&safe, 0).unwrap().contains("sid=real"));
        assert_eq!(j.len(), MAX_PER_SITE);
    }

    #[test]
    fn a_secure_cookie_that_has_run_out_holds_nothing() {
        let mut j = CookieJar::new();
        j.store(
            &u("https://a.example.com/"),
            &["sid=old; Secure; Max-Age=1; Path=/"],
            0,
        );
        let http = u("http://a.example.com/");
        j.store(&http, &["sid=new; Path=/"], 5_000);
        assert_eq!(j.cookie_header(&http, 5_000).as_deref(), Some("sid=new"));
    }

    #[test]
    fn host_only_cookies_stay_on_their_host() {
        let mut j = CookieJar::new();
        j.store(&u("https://a.example.com/x"), &["s=1"], 0);
        assert_eq!(
            j.cookie_header(&u("https://a.example.com/y"), 0).as_deref(),
            Some("s=1")
        );
        assert_eq!(j.cookie_header(&u("https://b.example.com/"), 0), None);
        assert_eq!(j.cookie_header(&u("https://example.com/"), 0), None);
        assert_eq!(j.cookie_header(&u("https://sub.a.example.com/"), 0), None);
    }

    #[test]
    fn a_domain_cookie_reaches_subdomains_but_not_siblings_of_the_setter() {
        let mut j = CookieJar::new();
        j.store(
            &u("https://a.example.com/"),
            &["d=1; Domain=example.com"],
            0,
        );
        assert!(j.cookie_header(&u("https://b.example.com/"), 0).is_some());
        assert!(j.cookie_header(&u("https://example.com/"), 0).is_some());
        assert!(j.cookie_header(&u("https://other.com/"), 0).is_none());
        assert!(j.cookie_header(&u("https://notexample.com/"), 0).is_none());
    }

    #[test]
    fn a_host_cannot_set_a_cookie_for_someone_else_or_a_bare_suffix() {
        let mut j = CookieJar::new();
        j.store(
            &u("https://a.example.com/"),
            &[
                "x=1; Domain=other.com",
                "y=1; Domain=com",
                "z=1; Domain=b.example.com",
            ],
            0,
        );
        assert!(j.is_empty());
        j.store(&u("http://127.0.0.1/"), &["ip=1; Domain=0.0.1"], 0);
        assert!(j.is_empty());
    }

    #[test]
    fn secure_cookies_need_https_both_ways() {
        let mut j = CookieJar::new();
        j.store(&u("http://a.example.com/"), &["s=1; Secure"], 0);
        assert!(j.is_empty());
        j.store(&u("https://a.example.com/"), &["s=1; Secure"], 0);
        assert!(j.cookie_header(&u("http://a.example.com/"), 0).is_none());
        assert!(j.cookie_header(&u("https://a.example.com/"), 0).is_some());
    }

    #[test]
    fn prefixes_are_enforced() {
        let mut j = CookieJar::new();
        j.store(
            &u("https://a.example.com/"),
            &[
                "__Host-a=1; Secure; Domain=example.com; Path=/",
                "__Host-b=1; Secure; Path=/x",
                "__Secure-c=1",
            ],
            0,
        );
        assert!(j.is_empty());
        j.store(
            &u("https://a.example.com/"),
            &["__Host-ok=1; Secure; Path=/"],
            0,
        );
        assert_eq!(j.len(), 1);
    }

    #[test]
    fn paths_and_ordering() {
        let mut j = CookieJar::new();
        j.store(
            &u("https://a.example.com/app/page"),
            &["a=1; Path=/", "b=2; Path=/app", "c=3; Path=/other"],
            0,
        );
        assert_eq!(
            j.cookie_header(&u("https://a.example.com/app/x"), 0)
                .as_deref(),
            Some("b=2; a=1")
        );
        assert_eq!(
            j.cookie_header(&u("https://a.example.com/application"), 0)
                .as_deref(),
            Some("a=1")
        );
    }

    #[test]
    fn max_age_expires_and_zero_deletes() {
        let mut j = CookieJar::new();
        j.store(&u("https://a.example.com/"), &["a=1; Max-Age=10"], 1_000);
        assert!(
            j.cookie_header(&u("https://a.example.com/"), 10_999)
                .is_some()
        );
        assert!(
            j.cookie_header(&u("https://a.example.com/"), 11_000)
                .is_none()
        );
        j.store(&u("https://a.example.com/"), &["k=1"], 0);
        j.store(&u("https://a.example.com/"), &["k=; Max-Age=0"], 0);
        let header = j
            .cookie_header(&u("https://a.example.com/"), 0)
            .unwrap_or_default();
        assert!(!header.contains("k="), "{header}");
    }

    #[test]
    fn a_newer_cookie_replaces_the_older_one() {
        let mut j = CookieJar::new();
        j.store(&u("https://a.example.com/"), &["a=1"], 0);
        j.store(&u("https://a.example.com/"), &["a=2"], 0);
        assert_eq!(
            j.cookie_header(&u("https://a.example.com/"), 0).as_deref(),
            Some("a=2")
        );
    }

    #[test]
    fn a_page_reads_and_writes_only_what_is_not_http_only() {
        let mut j = CookieJar::new();
        let at = u("https://a.example.com/app/x");
        j.store(&at, &["sid=CANARY; HttpOnly; Path=/", "seen=1; Path=/"], 0);
        assert_eq!(j.page_string(&at, 0), "seen=1");
        j.keep_from_page(&at, "sid=mine; Path=/", 0);
        j.keep_from_page(&at, "sid=; Max-Age=0; Path=/", 0);
        j.keep_from_page(&at, "new=1; HttpOnly", 0);
        j.keep_from_page(&at, "theme=dark; Path=/", 0);
        assert_eq!(j.page_string(&at, 0), "seen=1; theme=dark");
        assert_eq!(
            j.cookie_header(&at, 0).as_deref(),
            Some("sid=CANARY; seen=1; theme=dark")
        );
        j.keep_from_page(
            &at,
            "theme=; Expires=Thu, 01 Jan 1970 00:00:00 GMT; Path=/",
            0,
        );
        assert_eq!(j.page_string(&at, 0), "seen=1");
        j.keep_from_page(&at, "long=1; Expires=Fri, 01 Jan 2100 00:00:00 GMT", 0);
        assert_eq!(j.page_string(&at, 1), "long=1; seen=1");
    }

    #[test]
    fn debug_never_shows_values() {
        let mut j = CookieJar::new();
        j.store(&u("https://a.example.com/"), &["sid=CANARYVALUE"], 0);
        assert!(!format!("{j:?}").contains("CANARY"));
    }

    fn from(origin: &str, load: bool) -> Asking {
        Asking {
            who: Who::Page(Origin::parse(origin).unwrap()),
            load,
        }
    }

    #[test]
    fn same_site_says_which_cookies_go_with_another_sites_request() {
        let mut j = CookieJar::new();
        let bank = u("https://bank.example.com/");
        j.store(
            &bank,
            &[
                "strict=1; SameSite=Strict",
                "lax=1; SameSite=Lax",
                "open=1; SameSite=None; Secure",
                "unset=1",
            ],
            0,
        );
        let sent = |asking: &Asking, method, now| j.header(&bank, method, asking, now);
        let all = "strict=1; lax=1; open=1; unset=1";
        for same in [
            Asking::page_load(None),
            from("https://example.com", false),
            from("https://other.example.com", false),
        ] {
            assert_eq!(sent(&same, Method::Post, FRESH_MS).as_deref(), Some(all));
        }
        let elsewhere = from("https://elsewhere.test", false);
        assert_eq!(sent(&elsewhere, Method::Get, 0).as_deref(), Some("open=1"));
        let link = from("https://elsewhere.test", true);
        assert_eq!(
            sent(&link, Method::Get, FRESH_MS).as_deref(),
            Some("lax=1; open=1; unset=1")
        );
        assert_eq!(
            sent(&link, Method::Post, FRESH_MS - 1).as_deref(),
            Some("open=1; unset=1")
        );
        assert_eq!(
            sent(&link, Method::Post, FRESH_MS).as_deref(),
            Some("open=1")
        );
        // The scheme is part of the site.
        let plain = from("http://example.com", false);
        assert_eq!(sent(&plain, Method::Get, 0).as_deref(), Some("open=1"));
    }

    #[test]
    fn another_sites_part_of_a_page_sets_only_what_it_may_get_back() {
        let mut j = CookieJar::new();
        let bank = u("https://bank.example/");
        j.keep(&bank, &["s=mine"], &Asking::page_load(None), 0);
        let elsewhere = from("https://elsewhere.test", false);
        j.keep(
            &bank,
            &[
                "s=theirs",
                "t=1; SameSite=Lax",
                "n=1; SameSite=None; Secure",
            ],
            &elsewhere,
            0,
        );
        j.keep(
            &bank,
            &["s=; Max-Age=0", "x=1; SameSite=None"],
            &elsewhere,
            0,
        );
        assert_eq!(j.cookie_header(&bank, 0).as_deref(), Some("s=mine; n=1"));
    }

    #[test]
    fn two_names_under_a_shared_suffix_are_two_sites() {
        let mut j = CookieJar::new();
        let mine = u("https://mine.github.io/");
        j.store(&mine, &["s=1", "wide=1; Domain=github.io"], 0);
        assert_eq!(j.cookie_header(&mine, 0).as_deref(), Some("s=1"));
        let other = from("https://theirs.github.io", false);
        assert_eq!(j.header(&mine, Method::Get, &other, 0), None);
        j.store(&u("https://a.example.co.uk/"), &["d=1; Domain=co.uk"], 0);
        assert_eq!(j.cookie_header(&u("https://b.co.uk/"), 0), None);
        let neighbour = from("https://other.co.uk", false);
        assert!(!neighbour.same_site(&u("https://example.co.uk/")));
        assert!(!from("http://127.0.0.1", false).same_site(&u("http://10.0.0.1/")));
    }

    #[test]
    fn one_site_cannot_push_another_out_of_the_jar() {
        let mut j = CookieJar::new();
        let bank = u("https://bank.example/");
        j.store(&bank, &["s=1"], 0);
        for site in 0..30 {
            for host in 0..3 {
                let url = u(&format!("https://h{host}.evil{site}.test/"));
                for n in 0..60 {
                    j.store(&url, &[&format!("c{n}=1")], 0);
                }
            }
        }
        assert!(j.cookies.len() <= MAX_COOKIES);
        assert_eq!(j.cookie_header(&bank, 0).as_deref(), Some("s=1"));
    }

    #[test]
    fn a_host_that_is_a_shared_suffix_keeps_its_cookie() {
        let mut j = CookieJar::new();
        let top = u("https://github.io/");
        j.store(&top, &["s=1; Domain=github.io"], 0);
        assert_eq!(j.cookie_header(&top, 0).as_deref(), Some("s=1"));
        assert_eq!(j.cookie_header(&u("https://mine.github.io/"), 0), None);
    }

    #[test]
    fn setting_the_same_value_again_does_not_make_a_cookie_new() {
        let mut j = CookieJar::new();
        let bank = u("https://bank.example/");
        let post = from("https://elsewhere.test", true);
        j.store(&bank, &["unset=1"], 0);
        j.store(&bank, &["unset=1"], FRESH_MS);
        assert_eq!(j.header(&bank, Method::Post, &post, FRESH_MS), None);
        j.store(&bank, &["unset=2"], FRESH_MS);
        assert!(j.header(&bank, Method::Post, &post, FRESH_MS).is_some());
    }
}
