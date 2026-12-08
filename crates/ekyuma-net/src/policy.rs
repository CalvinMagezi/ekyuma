use url::{Host, Url};

use crate::addr::classify;
use crate::refusal::Refusal;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scheme {
    Http,
    Https,
}

impl Scheme {
    pub fn default_port(self) -> u16 {
        match self {
            Scheme::Http => 80,
            Scheme::Https => 443,
        }
    }
}

/// Scheme, host and port, with the host in one canonical spelling (lowercase, no trailing dot, IP
/// literals in standard form), so two spellings of one place compare equal.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Origin {
    scheme: Scheme,
    host: String,
    port: u16,
}

impl Origin {
    /// Parse `scheme://host[:port]`. A path, query, fragment or credentials make it invalid: an
    /// allowlist entry names a place, nothing more.
    pub fn parse(s: &str) -> Result<Origin, Refusal> {
        let url = Url::parse(s).map_err(|_| Refusal::BadUrl)?;
        if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
            return Err(Refusal::BadUrl);
        }
        Origin::of(&url)
    }

    pub fn of(url: &Url) -> Result<Origin, Refusal> {
        let scheme = scheme_of(url)?;
        if !url.username().is_empty() || url.password().is_some() {
            return Err(Refusal::Userinfo);
        }
        let host = url.host().ok_or(Refusal::NoHost)?;
        let port = url.port().unwrap_or(scheme.default_port());
        Ok(Origin {
            scheme,
            host: canonical_host(&host),
            port,
        })
    }

    pub fn scheme(&self) -> Scheme {
        self.scheme
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

fn scheme_of(url: &Url) -> Result<Scheme, Refusal> {
    match url.scheme() {
        "http" => Ok(Scheme::Http),
        "https" => Ok(Scheme::Https),
        _ => Err(Refusal::Scheme),
    }
}

fn canonical_host(host: &Host<&str>) -> String {
    match host {
        Host::Domain(d) => d.trim_end_matches('.').to_ascii_lowercase(),
        Host::Ipv4(a) => a.to_string(),
        Host::Ipv6(a) => a.to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Only the listed origins.
    Listed,
    /// Listed origins, plus any public web host on the scheme's default port.
    PublicWeb,
}

#[derive(Debug, Clone)]
struct Allowed {
    origin: Origin,
    /// The owner said this origin may be a private or loopback address (a local dev server).
    private_ok: bool,
}

#[derive(Debug, Clone)]
pub struct Policy {
    scope: Scope,
    allowed: Vec<Allowed>,
    pub max_requests: u32,
    pub max_bytes: u64,
    pub max_millis: u64,
    pub max_redirects: u8,
}

impl Policy {
    fn new(scope: Scope) -> Self {
        Self {
            scope,
            allowed: Vec::new(),
            max_requests: 200,
            max_bytes: 64 * 1024 * 1024,
            max_millis: 60_000,
            max_redirects: 5,
        }
    }

    pub fn listed() -> Self {
        Self::new(Scope::Listed)
    }

    pub fn public_web() -> Self {
        Self::new(Scope::PublicWeb)
    }

    pub fn scope(&self) -> Scope {
        self.scope
    }

    /// Allow an origin whose addresses must be public.
    pub fn allow(mut self, origin: &str) -> Result<Self, Refusal> {
        self.allowed.push(Allowed {
            origin: Origin::parse(origin)?,
            private_ok: false,
        });
        Ok(self)
    }

    /// Allow an origin that may sit on a loopback or private address, such as a dev server. The
    /// link-local range (cloud metadata) stays unreachable whatever is listed.
    pub fn allow_private(mut self, origin: &str) -> Result<Self, Refusal> {
        self.allowed.push(Allowed {
            origin: Origin::parse(origin)?,
            private_ok: true,
        });
        Ok(self)
    }

    /// Check a URL as text. This looks at the name and the scheme, not at where the name points:
    /// [`crate::Door`] does that next, with the address pinned.
    pub fn check_url(&self, raw: &str) -> Result<Target, Refusal> {
        let url = Url::parse(raw).map_err(|_| Refusal::BadUrl)?;
        let origin = Origin::of(&url)?;
        let listed = self.allowed.iter().find(|a| a.origin == origin);
        let private_ok = listed.is_some_and(|a| a.private_ok);

        if listed.is_none() {
            match self.scope {
                Scope::Listed => return Err(Refusal::NotListed(origin.host.clone())),
                Scope::PublicWeb => {
                    if origin.port != origin.scheme.default_port() {
                        return Err(Refusal::Port(origin.port));
                    }
                }
            }
        }

        match url.host() {
            Some(Host::Domain(_)) if !private_ok => {
                let h = origin.host.as_str();
                let single_label = !h.contains('.');
                if h == "localhost" || h.ends_with(".localhost") || single_label {
                    return Err(Refusal::Name(origin.host.clone()));
                }
            }
            Some(Host::Ipv4(a)) => {
                let class = classify(a.into());
                if !private_ok && !class.is_public() || class.never_reachable() {
                    return Err(Refusal::Address {
                        host: origin.host.clone(),
                        class,
                    });
                }
            }
            Some(Host::Ipv6(a)) => {
                let class = classify(a.into());
                if !private_ok && !class.is_public() || class.never_reachable() {
                    return Err(Refusal::Address {
                        host: origin.host.clone(),
                        class,
                    });
                }
            }
            _ => {}
        }

        Ok(Target {
            url,
            origin,
            private_ok,
        })
    }
}

/// A URL that passed the text checks. It is not yet safe to connect: the address has to be
/// checked and pinned, which only [`crate::Door`] does.
#[derive(Debug, Clone)]
pub struct Target {
    pub(crate) url: Url,
    pub(crate) origin: Origin,
    pub(crate) private_ok: bool,
}

impl Target {
    pub fn origin(&self) -> &Origin {
        &self.origin
    }
}
