//! The parts of an address, as `URL`, links and `location` show them to a page.

use url::{Url, quirks};

/// href, origin, protocol, host, hostname, port, pathname, search, hash, username, password.
pub(crate) type Parts = [String; 11];

fn parts(url: &Url) -> Parts {
    [
        url.as_str().to_owned(),
        url.origin().ascii_serialization(),
        quirks::protocol(url).to_owned(),
        quirks::host(url).to_owned(),
        quirks::hostname(url).to_owned(),
        quirks::port(url).to_owned(),
        quirks::pathname(url).to_owned(),
        quirks::search(url).to_owned(),
        quirks::hash(url).to_owned(),
        quirks::username(url).to_owned(),
        quirks::password(url).to_owned(),
    ]
}

/// Parse `raw`, against `base` when there is one.
pub(crate) fn parse(raw: &str, base: Option<&str>) -> Option<Parts> {
    let url = match base {
        Some(base) => Url::parse(base).and_then(|base| base.join(raw)),
        None => Url::parse(raw),
    };
    url.ok().map(|u| parts(&u))
}

/// Write one part of `href`. A value the part cannot take changes nothing, as in a browser,
/// except for `href` itself, which has to be a whole address.
pub(crate) fn set(href: &str, part: &str, value: &str) -> Option<Parts> {
    let mut url = Url::parse(href).ok()?;
    match part {
        "href" => quirks::set_href(&mut url, value).ok()?,
        "protocol" => drop(quirks::set_protocol(&mut url, value)),
        "username" => drop(quirks::set_username(&mut url, value)),
        "password" => drop(quirks::set_password(&mut url, value)),
        "host" => drop(quirks::set_host(&mut url, value)),
        "hostname" => drop(quirks::set_hostname(&mut url, value)),
        "port" => drop(quirks::set_port(&mut url, value)),
        "pathname" => quirks::set_pathname(&mut url, value),
        "search" => quirks::set_search(&mut url, value),
        "hash" => quirks::set_hash(&mut url, value),
        _ => {}
    }
    Some(parts(&url))
}
