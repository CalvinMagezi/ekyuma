use std::fmt;

use ekyuma_connect::CookieStore;
#[cfg(feature = "screenshot")]
use ekyuma_net::Origin;
use url::{Host, Url};

const MAX_COOKIES: usize = 300;
const MAX_PER_HOST: usize = 50;
const MAX_BYTES: usize = 4096;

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
    fn cookie_header(&self, url: &Url, now_ms: u64) -> Option<String> {
        self.own(url)
            .then(|| self.jar.cookie_header(url, now_ms))
            .flatten()
    }

    fn store(&mut self, url: &Url, set_cookie: &[&str], now_ms: u64) {
        if self.own(url) {
            self.jar.store(url, set_cookie, now_ms);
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
    };
    let mut delete = false;
    let mut had_domain = false;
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
                    || (!d.contains('.') && d != host)
                {
                    return None;
                }
                c.domain = d;
                c.host_only = false;
                had_domain = true;
            }
            "path" if v.starts_with('/') => c.path = v.to_owned(),
            "secure" => c.secure = true,
            "max-age" => {
                if let Ok(secs) = v.parse::<i64>() {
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

impl CookieStore for CookieJar {
    fn cookie_header(&self, url: &Url, now_ms: u64) -> Option<String> {
        let host = host_of(url)?;
        let https = url.scheme() == "https";
        let mut hits: Vec<&Cookie> = self
            .cookies
            .iter()
            .filter(|c| c.expires_ms.is_none_or(|e| e > now_ms))
            .filter(|c| {
                if c.host_only {
                    c.domain == host
                } else {
                    domain_match(&host, &c.domain)
                }
            })
            .filter(|c| path_match(url.path(), &c.path))
            .filter(|c| !c.secure || https)
            .collect();
        if hits.is_empty() {
            return None;
        }
        // Longer paths first; equal paths keep the order they were set in.
        hits.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        Some(
            hits.iter()
                .map(|c| format!("{}={}", c.name, c.value))
                .collect::<Vec<_>>()
                .join("; "),
        )
    }

    fn store(&mut self, url: &Url, set_cookie: &[&str], now_ms: u64) {
        for h in set_cookie {
            let Some((c, delete)) = parse(url, h, now_ms) else {
                continue;
            };
            self.cookies.retain(|o| {
                !(o.name == c.name
                    && o.domain == c.domain
                    && o.path == c.path
                    && o.host_only == c.host_only)
            });
            if delete {
                continue;
            }
            let on_host = self.cookies.iter().filter(|o| o.domain == c.domain).count();
            if on_host >= MAX_PER_HOST
                && let Some(i) = self.cookies.iter().position(|o| o.domain == c.domain)
            {
                self.cookies.remove(i);
            }
            if self.cookies.len() >= MAX_COOKIES {
                self.cookies.remove(0);
            }
            self.cookies.push(c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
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
    fn debug_never_shows_values() {
        let mut j = CookieJar::new();
        j.store(&u("https://a.example.com/"), &["sid=CANARYVALUE"], 0);
        assert!(!format!("{j:?}").contains("CANARY"));
    }
}
