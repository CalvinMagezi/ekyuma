use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use ekyuma_core::{Secret, scrub_all};
use url::{Host, Url};

use crate::addr::classify;
use crate::budget::Budget;
use crate::link::Link;
use crate::policy::{Origin, Policy, Scheme, Target};
use crate::refusal::Refusal;
use crate::resolve::Resolve;

/// A request the door approved. The connector must dial [`Pinned::addr`] and no other address, and
/// send the URL's host as the `Host` header and the TLS name. Only the door can make one.
#[derive(Debug, Clone)]
pub struct Pinned {
    url: Url,
    origin: Origin,
    addr: SocketAddr,
    answers: Vec<IpAddr>,
}

impl Pinned {
    pub fn url(&self) -> &Url {
        &self.url
    }

    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    /// The one address to connect to, chosen from answers that all passed the check.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Every address the name answered with. All of them passed.
    pub fn answers(&self) -> &[IpAddr] {
        &self.answers
    }
}

/// Policy, a resolver and a budget. Every fetch and every redirect hop goes through it.
pub struct Door<R: Resolve> {
    policy: Policy,
    resolver: R,
    budget: Budget,
    link: Link,
    hops: u8,
    /// Secrets that have left for a server, to be taken out of whatever any server says next.
    sent: Vec<Arc<Secret>>,
}

impl<R: Resolve> Door<R> {
    pub fn new(policy: Policy, resolver: R, now_ms: u64) -> Self {
        let budget = Budget::new(
            policy.max_requests,
            policy.max_bytes,
            policy.max_millis,
            now_ms,
        );
        Self {
            policy,
            resolver,
            budget,
            link: Link::default(),
            hops: 0,
            sent: Vec::new(),
        }
    }

    /// `secret` is about to be sent to a server. A server can say it back, at once or later, and a
    /// page's scripts can ask it to, so from now on every answer is cleaned of it before anything
    /// else reads it. A value that does not [stand out](Secret::stands_out) is left alone.
    pub fn hide_from_answers(&mut self, secret: Arc<Secret>) {
        if secret.stands_out() && !self.sent.iter().any(|s| Arc::ptr_eq(s, &secret)) {
            self.sent.push(secret);
        }
    }

    /// `data` from a server with every secret sent so far replaced by its label, or `None` when it
    /// holds none.
    pub fn clean(&self, data: &[u8]) -> Option<Vec<u8>> {
        if self.sent.is_empty() {
            return None;
        }
        let secrets: Vec<&Secret> = self.sent.iter().map(Arc::as_ref).collect();
        let cleaned = scrub_all(&secrets, data);
        (cleaned != data).then_some(cleaned)
    }

    /// Whether any secret has been sent.
    pub fn has_sent_secrets(&self) -> bool {
        !self.sent.is_empty()
    }

    /// Whether a header's name holds a secret that was sent.
    pub fn names_secret(&self, name: &str) -> bool {
        self.sent.iter().any(|s| s.is_in_any_case(name))
    }

    /// Whether `text` holds the label an answer got in place of a secret.
    pub fn holds_label(&self, text: &str) -> bool {
        self.sent.iter().any(|s| text.contains(&s.redacted()))
    }

    /// The same for an address a server led to. One that cannot be written again without the secret
    /// loses its query and fragment.
    pub fn clean_address(&self, mut pinned: Pinned) -> Pinned {
        let Some(cleaned) = self.clean(pinned.url.as_str().as_bytes()) else {
            return pinned;
        };
        let again = String::from_utf8(cleaned)
            .ok()
            .and_then(|text| Url::parse(&text).ok())
            .filter(|url| url.origin() == pinned.url.origin());
        match again {
            Some(url) => pinned.url = url,
            None => {
                pinned.url.set_path("/");
                pinned.url.set_query(None);
                pinned.url.set_fragment(None);
            }
        }
        pinned
    }

    pub fn budget(&self) -> &Budget {
        &self.budget
    }

    /// The connection the run is tested over, and what has gone over it.
    pub fn link(&self) -> &Link {
        &self.link
    }

    /// For sharing the allowance with a branch of the run. See [`Budget::take`].
    pub fn budget_mut(&mut self) -> &mut Budget {
        &mut self.budget
    }

    pub fn link_mut(&mut self) -> &mut Link {
        &mut self.link
    }

    pub fn resolver_mut(&mut self) -> &mut R {
        &mut self.resolver
    }

    /// Start a fetch of a URL the agent or a page named. Resets the redirect count.
    pub fn open(&mut self, raw: &str, now_ms: u64) -> Result<Pinned, Refusal> {
        self.hops = 0;
        self.approve(raw, now_ms)
    }

    /// Follow a redirect. `location` is the header value, resolved against the URL it came from,
    /// then checked from the start: a redirect gets no trust from where it began.
    pub fn redirect(
        &mut self,
        from: &Pinned,
        location: &str,
        now_ms: u64,
    ) -> Result<Pinned, Refusal> {
        if self.hops >= self.policy.max_redirects {
            return Err(Refusal::RedirectLimit);
        }
        let next = from.url.join(location).map_err(|_| Refusal::BadRedirect)?;
        let downgrade = scheme_is(&from.url, Scheme::Https) && scheme_is(&next, Scheme::Http);
        if downgrade {
            return Err(Refusal::Downgrade);
        }
        let pinned = self.approve(next.as_str(), now_ms)?;
        self.hops += 1;
        Ok(pinned)
    }

    /// Count one more request to a place already approved, such as a CORS preflight.
    pub fn count_request(&mut self, now_ms: u64) -> Result<(), Refusal> {
        self.budget.begin_request(now_ms)
    }

    /// Count response bytes as they arrive.
    pub fn add_bytes(&mut self, n: u64, now_ms: u64) -> Result<(), Refusal> {
        self.link.received(n);
        self.budget.add_bytes(n, now_ms)
    }

    /// Count what a compressed body unpacked to. It costs the connection nothing.
    pub fn add_unpacked(&mut self, n: u64) -> Result<(), Refusal> {
        self.budget.add_unpacked(n)
    }

    fn approve(&mut self, raw: &str, now_ms: u64) -> Result<Pinned, Refusal> {
        let target = self.policy.check_url(raw)?;
        let pinned = self.pin(target)?;
        self.budget.begin_request(now_ms)?;
        Ok(pinned)
    }

    fn pin(&self, target: Target) -> Result<Pinned, Refusal> {
        let port = target.origin.port();
        let host = target.origin.host().to_owned();
        let mut answers: Vec<IpAddr> = match target.url.host() {
            Some(Host::Ipv4(a)) => vec![a.into()],
            Some(Host::Ipv6(a)) => vec![a.into()],
            _ => self
                .resolver
                .resolve(&host, port)
                .map_err(|_| Refusal::Unresolvable(host.clone()))?,
        };
        let mut seen = Vec::with_capacity(answers.len());
        answers.retain(|ip| {
            let fresh = !seen.contains(ip);
            seen.push(*ip);
            fresh
        });
        if answers.is_empty() {
            return Err(Refusal::Unresolvable(host));
        }
        // Every answer must pass, not just the one we will use: a name that answers with one
        // public and one internal address is how rebinding tricks start.
        for ip in &answers {
            let class = classify(*ip);
            if class.never_reachable() || (!target.private_ok && !class.is_public()) {
                return Err(Refusal::Address { host, class });
            }
        }
        let addr = SocketAddr::new(answers[0], port);
        Ok(Pinned {
            url: target.url,
            origin: target.origin,
            addr,
            answers,
        })
    }
}

fn scheme_is(url: &Url, scheme: Scheme) -> bool {
    matches!(
        (url.scheme(), scheme),
        ("https", Scheme::Https) | ("http", Scheme::Http)
    )
}
