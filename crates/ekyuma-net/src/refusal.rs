use std::fmt;

use crate::addr::AddrClass;

/// Why the door said no. Messages name a host or a kind, never the full URL: a query string can
/// carry a token, and refusals end up in logs and in front of models.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    BadUrl,
    Scheme,
    Userinfo,
    NoHost,
    Port(u16),
    NotListed(String),
    /// A name that cannot be a public internet host (`localhost`, a single label).
    Name(String),
    Address {
        host: String,
        class: AddrClass,
    },
    Unresolvable(String),
    RequestBudget,
    ByteBudget,
    TimeBudget,
    RedirectLimit,
    BadRedirect,
    Downgrade,
}

impl Refusal {
    /// A stable short code, safe to match on and to log.
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::BadUrl => "bad_url",
            Refusal::Scheme => "scheme",
            Refusal::Userinfo => "userinfo",
            Refusal::NoHost => "no_host",
            Refusal::Port(_) => "port",
            Refusal::NotListed(_) => "not_listed",
            Refusal::Name(_) => "name",
            Refusal::Address { .. } => "address",
            Refusal::Unresolvable(_) => "unresolvable",
            Refusal::RequestBudget => "request_budget",
            Refusal::ByteBudget => "byte_budget",
            Refusal::TimeBudget => "time_budget",
            Refusal::RedirectLimit => "redirect_limit",
            Refusal::BadRedirect => "bad_redirect",
            Refusal::Downgrade => "downgrade",
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = self.code();
        match self {
            Refusal::Port(p) => write!(f, "{code}: port {p} is not allowed here"),
            Refusal::NotListed(o) | Refusal::Name(o) | Refusal::Unresolvable(o) => {
                write!(f, "{code}: {o}")
            }
            Refusal::Address { host, class } => write!(f, "{code}: {host} is {class:?}"),
            _ => f.write_str(code),
        }
    }
}

impl std::error::Error for Refusal {}
