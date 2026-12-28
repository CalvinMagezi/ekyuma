use url::Url;

/// A form of a URL that is safe to write to a log, a trace or a recording that a reviewing agent
/// reads. The query is replaced by a marker, the fragment is dropped, and a path segment that looks
/// like a token (a reset link, a share id) becomes `:token`.
///
/// This is a heuristic for the path: a short or word-like secret in a path is not caught. The query,
/// where tokens usually travel, is never kept.
pub fn redact_url(url: &Url) -> String {
    let mut out = format!("{}://", url.scheme());
    if let Some(h) = url.host_str() {
        out.push_str(h);
    }
    if let Some(p) = url.port() {
        out.push(':');
        out.push_str(&p.to_string());
    }
    let path: Vec<&str> = url
        .path()
        .split('/')
        .map(|seg| if looks_like_token(seg) { ":token" } else { seg })
        .collect();
    out.push_str(&path.join("/"));
    if url.query().is_some() {
        out.push_str("?[query]");
    }
    out
}

/// `text` with every place in a script, `address:line:column` as a stack names it, made log safe:
/// a module is known by its whole address, and a page's by its own. The query, the fragment and
/// token-like path segments go. An address that names no line is left as the page wrote it.
pub fn redact_places(text: &str) -> String {
    if !text.contains("://") {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = ["http://", "https://"]
        .iter()
        .filter_map(|scheme| rest.find(scheme))
        .min()
    {
        out.push_str(&rest[..at]);
        let run = &rest[at..];
        let run = &run[..run.find(char::is_whitespace).unwrap_or(run.len())];
        out.push_str(&redact_place(run));
        rest = &rest[at + run.len()..];
    }
    out.push_str(rest);
    out
}

fn redact_place(run: &str) -> String {
    let number = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let place = run.rmatch_indices(':').map(|(i, _)| i).find(|&i| {
        let line = number(&run[i + 1..]);
        let after = &run[i + 1 + line..];
        line > 0 && after.starts_with(':') && number(&after[1..]) > 0
    });
    let Some(place) = place else {
        return run.to_owned();
    };
    let Ok(url) = Url::parse(&run[..place]) else {
        return format!("[address]{}", &run[place..]);
    };
    let mut shown = redact_url(&url);
    if let Some(query) = shown.find("?[query]") {
        shown.truncate(query);
    }
    shown + &run[place..]
}

/// Query parameter names whose values are shown as `[redacted]` even in a display URL.
const SENSITIVE: &[&str] = &[
    "token",
    "key",
    "secret",
    "session",
    "sess",
    "auth",
    "password",
    "passwd",
    "pwd",
    "code",
    "sig",
    "signature",
    "credential",
    "jwt",
    "otp",
    "csrf",
    "nonce",
    "apikey",
    "api_key",
];

/// Whether a parameter's name says its value is a credential.
pub fn sensitive_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    SENSITIVE.iter().any(|s| n.contains(s))
}

/// A URL for an agent to read: path and query kept, so it can tell `?page=2` from `?page=3`, but
/// token-like path segments are masked and the value of any query parameter that sounds like a
/// credential is replaced. The fragment is dropped. Acting on a link goes through its reference, not
/// through this text, so masking costs nothing.
pub fn display_url(url: &Url) -> String {
    let mut out = redact_url(url);
    if let Some(i) = out.find("?[query]") {
        out.truncate(i);
    }
    if url.query().is_some() {
        let pairs: Vec<String> = url
            .query_pairs()
            .map(|(k, v)| {
                if sensitive_name(&k) || looks_like_token(&v) {
                    format!("{k}=[redacted]")
                } else {
                    format!("{k}={v}")
                }
            })
            .collect();
        out.push('?');
        out.push_str(&pairs.join("&"));
    }
    out
}

/// Whether a piece of an address or of a page reads as a key or an id a server made.
pub fn looks_like_token(seg: &str) -> bool {
    if is_uuid(seg) {
        return true;
    }
    // A slug has hyphens between words. A token is one run of characters.
    if seg.len() < 20
        || !seg.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || b == b'_'
                || b == b'.'
                || b == b'~'
                || b == b'%'
                || b == b'='
        })
    {
        return false;
    }
    let digits = seg.bytes().filter(u8::is_ascii_digit).count();
    let letters = seg.bytes().filter(u8::is_ascii_alphabetic).count();
    (digits > 0 && letters > 0) || seg.len() >= 32
}

fn is_uuid(seg: &str) -> bool {
    let parts: Vec<&str> = seg.split('-').collect();
    parts.len() == 5
        && [8, 4, 4, 4, 12]
            .iter()
            .zip(&parts)
            .all(|(n, p)| p.len() == *n && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_in_a_stack_lose_what_an_address_can_hide() {
        let part = "a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6"; // gitleaks:allow (made up)
        let stack = format!(
            "at f (http://example.test/reset/{part}:1:9) / at g (http://example.test/cb(1).js?code=QQ#t=FF#inline-module-3:12:35)"
        );
        assert_eq!(
            redact_places(&stack),
            "at f (http://example.test/reset/:token:1:9) / at g (http://example.test/cb(1).js:12:35)"
        );
        let said = "see http://example.test:8080/a?page=2";
        assert_eq!(redact_places(said), said);
    }

    fn r(s: &str) -> String {
        redact_url(&Url::parse(s).unwrap())
    }

    #[test]
    fn display_url_keeps_ordinary_query_and_masks_credentials() {
        let u = Url::parse("https://example.com/list?page=2&sort=name&access_token=abc&x=a1b2c3d4e5f6a7b8c9d0e1f2#top").unwrap();
        assert_eq!(
            display_url(&u),
            "https://example.com/list?page=2&sort=name&access_token=[redacted]&x=[redacted]"
        );
    }

    #[test]
    fn query_and_fragment_never_survive() {
        assert_eq!(
            r("https://example.com/a?token=SECRET#frag"),
            "https://example.com/a?[query]"
        );
        assert_eq!(r("https://example.com/a#frag"), "https://example.com/a");
    }

    #[test]
    fn ports_are_kept_and_credentials_cannot_exist() {
        assert_eq!(r("http://127.0.0.1:3000/x"), "http://127.0.0.1:3000/x");
    }

    #[test]
    fn token_like_path_segments_are_masked() {
        assert_eq!(
            r("https://example.com/reset/a1b2c3d4e5f6a7b8c9d0e1f2/confirm"),
            "https://example.com/reset/:token/confirm"
        );
        assert_eq!(
            r("https://example.com/s/abcdefghijklmnopqrstuvwxyzabcdef"),
            "https://example.com/s/:token"
        );
    }

    #[test]
    fn uuids_are_masked() {
        assert_eq!(
            r("https://example.com/i/123e4567-e89b-12d3-a456-426614174000"),
            "https://example.com/i/:token"
        );
    }

    #[test]
    fn ordinary_paths_are_left_alone() {
        assert_eq!(
            r("https://example.com/docs/getting-started/install"),
            "https://example.com/docs/getting-started/install"
        );
        assert_eq!(
            r("https://example.com/a-long-but-ordinary-article-title"),
            "https://example.com/a-long-but-ordinary-article-title"
        );
    }
}
