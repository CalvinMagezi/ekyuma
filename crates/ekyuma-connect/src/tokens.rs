//! Tokens a server gives a run, taken out of its recording. The caller's own secrets are known and
//! taken out by name ([`crate::Tape::set_scrub`]). A server's are not, so they are found by where
//! they are written: a cookie, a header or field or parameter that names a token, the shape of a
//! JWT. Each becomes [`PLACEHOLDER`], so a replayed page still has something to send back.

use std::collections::BTreeSet;

/// What a token reads as in a recording.
pub(crate) const PLACEHOLDER: &str = "recorded";

/// The most tokens one run's recording looks for everywhere.
const MAX_LEARNED: usize = 256;

/// Headers whose whole value is a credential.
const HEADERS: &[&str] = &[
    "authorization",
    "x-access-token",
    "x-api-key",
    "x-amz-security-token",
    "x-auth-token",
    "x-csrf-token",
    "x-refresh-token",
    "x-session-token",
    "x-xsrf-token",
];

/// Names of fields and parameters that hold a credential, lower case and without `_` or `-`.
const NAMES: &[&str] = &[
    "accesstoken",
    "apikey",
    "apisecret",
    "authenticitytoken",
    "authtoken",
    "clientsecret",
    "csrfmiddlewaretoken",
    "csrftoken",
    "idtoken",
    "jwt",
    "password",
    "privatekey",
    "refreshtoken",
    "secret",
    "secretaccesskey",
    "secretkey",
    "sessionid",
    "sessiontoken",
    "sig",
    "signature",
    "token",
    "xamzcredential",
    "xamzsecuritytoken",
    "xamzsignature",
    "xgoogsignature",
    "xsrftoken",
];

fn names_a_token(name: &str) -> bool {
    let plain: String = name
        .chars()
        .filter(|c| !matches!(c, '_' | '-'))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    NAMES.contains(&plain.as_str())
}

/// Whether a value looks made by a machine: long, one word, and not a word or a sentence. A short
/// or plain one is left, since replacing it everywhere would damage pages.
fn is_token(value: &str) -> bool {
    value.len() >= 12
        && value
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b"\"'<>{}\\".contains(&b))
        && (value.len() >= 24
            || value.bytes().any(|b| b.is_ascii_digit())
                && value.bytes().any(|b| b.is_ascii_alphabetic()))
}

/// The tokens a recording has come across.
#[derive(Default)]
pub(crate) struct Tokens(BTreeSet<String>);

impl Tokens {
    fn learn(&mut self, value: &str) {
        // A JWT only loses its signature, which `clean` does for every one of them.
        if is_token(value) && !value.starts_with("eyJ") && self.0.len() < MAX_LEARNED {
            self.0.insert(value.to_owned());
        }
    }

    /// Note what one answer, and the address asked for it, call tokens. Headers that are
    /// credentials are blanked here.
    pub(crate) fn note(&mut self, url: &str, headers: &mut [(String, String)], body: &[u8]) {
        self.parameters(url);
        for (name, value) in headers {
            if name.eq_ignore_ascii_case("set-cookie") {
                let pair = value.split(';').next().unwrap_or("");
                let cookie = pair.split_once('=').map_or(pair, |(_, v)| v);
                self.learn(cookie.trim().trim_matches('"'));
            } else if HEADERS.iter().any(|h| name.eq_ignore_ascii_case(h)) {
                self.learn(value.rsplit(' ').next().unwrap_or(""));
                PLACEHOLDER.clone_into(value);
            } else if name.eq_ignore_ascii_case("location") {
                self.parameters(value);
            }
        }
        let text = String::from_utf8_lossy(body);
        self.fields(&text);
        // JSON inside a string of a script or of JSON.
        if text.contains("\\\"") {
            self.fields(&text.replace("\\\"", "\""));
        }
        self.parameters(&text);
        self.inputs(&text);
    }

    /// `name=value` in an address, a form or a link in a page.
    fn parameters(&mut self, text: &str) {
        for (at, _) in text.match_indices('=') {
            let before = &text[..at];
            let name_from = before
                .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                .map_or(0, |i| {
                    i + before[i..].chars().next().map_or(1, char::len_utf8)
                });
            // Only after what starts a parameter, so that an assignment in a script is not one.
            let starts = matches!(
                text[..name_from].chars().next_back(),
                None | Some('?' | '&' | ';' | '#')
            );
            if starts && names_a_token(&text[name_from..at]) {
                let value = &text[at + 1..];
                let end = value
                    .find(|c: char| {
                        c.is_whitespace() || matches!(c, '&' | '#' | '"' | '\'' | '<' | '>' | ';')
                    })
                    .unwrap_or(value.len());
                self.learn(&value[..end]);
            }
        }
    }

    /// `"name": "value"` in JSON.
    fn fields(&mut self, text: &str) {
        for (at, _) in text.match_indices("\":") {
            let Some(from) = text[..at].rfind('"') else {
                continue;
            };
            if !names_a_token(&text[from + 1..at]) {
                continue;
            }
            if let Some(value) = text[at + 2..].trim_start().strip_prefix('"')
                && let Some(end) = value.find('"')
            {
                self.learn(&value[..end].replace("\\/", "/"));
            }
        }
    }

    /// `name="csrf-token" content="…"` in a meta tag, and a hidden input the same way.
    fn inputs(&mut self, text: &str) {
        for (at, _) in text.match_indices("name=\"") {
            let rest = &text[at + 6..];
            let Some((name, rest)) = rest.split_once('"') else {
                continue;
            };
            if !names_a_token(name) {
                continue;
            }
            let tag = rest.split('>').next().unwrap_or("");
            for attribute in ["value=\"", "content=\""] {
                if let Some((_, value)) = tag.split_once(attribute)
                    && let Some((value, _)) = value.split_once('"')
                {
                    self.learn(value);
                }
            }
        }
    }

    /// `data` without the tokens noted so far, and without the signature of any JWT.
    pub(crate) fn clean(&self, data: &[u8]) -> Vec<u8> {
        let mut out = data.to_vec();
        // The longest first, so that one inside another leaves nothing behind.
        let mut tokens: Vec<&String> = self.0.iter().collect();
        tokens.sort_by_key(|t| std::cmp::Reverse(t.len()));
        for token in tokens {
            for spelling in [token.clone(), percent(token), token.replace('/', "\\/")] {
                out = replace(out, spelling.as_bytes(), PLACEHOLDER.as_bytes());
            }
        }
        unsign(out)
    }
}

/// `text` as it is written in a parameter.
fn percent(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn replace(data: Vec<u8>, from: &[u8], to: &[u8]) -> Vec<u8> {
    let Some(&first) = from.first() else {
        return data;
    };
    let mut out = Vec::new();
    let mut done = 0;
    let mut at = 0;
    while let Some(step) = data[at..].iter().position(|b| *b == first) {
        at += step;
        if data[at..].starts_with(from) {
            out.extend_from_slice(&data[done..at]);
            out.extend_from_slice(to);
            at += from.len();
            done = at;
        } else {
            at += 1;
        }
    }
    if done == 0 {
        return data;
    }
    out.extend_from_slice(&data[done..]);
    out
}

fn base64url(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

/// Every JWT with its signature replaced: what it says can still be read, as a page may, but it no
/// longer signs anyone in.
fn unsign(data: Vec<u8>) -> Vec<u8> {
    let run = |from: usize| from + data[from..].iter().take_while(|b| base64url(**b)).count();
    let mut out = Vec::new();
    let mut done = 0;
    let mut at = 0;
    while at + 3 <= data.len() {
        if !data[at..].starts_with(b"eyJ") {
            at += 1;
            continue;
        }
        let head = run(at);
        if !data[head..].starts_with(b".eyJ") {
            at = head;
            continue;
        }
        let claims = run(head + 1);
        if data.get(claims) != Some(&b'.') {
            at = claims;
            continue;
        }
        let end = run(claims + 1);
        if end > claims + 1 {
            out.extend_from_slice(&data[done..=claims]);
            out.extend_from_slice(PLACEHOLDER.as_bytes());
            done = end;
        }
        at = end;
    }
    if done == 0 {
        return data;
    }
    out.extend_from_slice(&data[done..]);
    out
}

/// An address with the values of parameters that name a token replaced. It does not depend on what
/// a run has seen, so a recording and a replay say the same.
pub(crate) fn clean_url(url: &str) -> String {
    let Some(from) = url.find(['?', '#']) else {
        return url.to_owned();
    };
    let mut out = url[..from].to_owned();
    for piece in url[from..].split_inclusive(['?', '&', '#']) {
        let (pair, end) = match piece.char_indices().next_back() {
            Some((i, '?' | '&' | '#')) => piece.split_at(i),
            _ => (piece, ""),
        };
        match pair.split_once('=') {
            Some((name, value)) if names_a_token(name) && is_token(value) => {
                out.push_str(name);
                out.push('=');
                out.push_str(PLACEHOLDER);
            }
            _ => out.push_str(pair),
        }
        out.push_str(end);
    }
    out
}

/// Whether `asked` is the recorded address, where a part the recording replaced may be a token the
/// replay has in full, as in a link the caller opens.
pub(crate) fn same_address(recorded: &str, asked: &str) -> bool {
    let parts = |url| str::split_inclusive(url, ['/', '?', '&', '=', '#']);
    let bare = |part: &str| part.trim_end_matches(['/', '?', '&', '=', '#']).len();
    parts(recorded).count() == parts(asked).count()
        && parts(recorded).zip(parts(asked)).all(|(r, a)| {
            r == a
                || r[..bare(r)] == *PLACEHOLDER
                    && is_token(&a[..bare(a)])
                    && r[bare(r)..] == a[bare(a)..]
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cleaned(body: &str) -> String {
        let mut tokens = Tokens::default();
        tokens.note("https://a.example.com/", &mut [], body.as_bytes());
        String::from_utf8(tokens.clean(body.as_bytes())).unwrap()
    }

    #[test]
    fn a_token_is_found_by_its_name_and_replaced_everywhere() {
        for body in [
            r#"{"access_token":"tok-9f8e7d6c5b4a","again":"tok-9f8e7d6c5b4a"}"#,
            r#"{"data":"{\"refreshToken\":\"tok-9f8e7d6c5b4a\"}"}"#,
            r#"<meta name="csrf-token" content="tok-9f8e7d6c5b4a">"#,
            r#"<input type=hidden name="authenticity_token" value="tok-9f8e7d6c5b4a">"#,
            r#"<a href="/f?x=1&amp;X-Amz-Signature=tok-9f8e7d6c5b4a">file</a>"#,
            "access_token=tok-9f8e7d6c5b4a&expires_in=60",
        ] {
            let out = cleaned(body);
            assert!(!out.contains("9f8e7d6c"), "{out}");
            assert!(out.contains(PLACEHOLDER), "{out}");
        }
    }

    #[test]
    fn words_and_short_values_are_left() {
        for body in [
            r#"{"password":"Choose a password","token":"next","secret":"false"}"#,
            r#"{"name":"tok-9f8e7d6c5b4a","tokens":"tok-9f8e7d6c5b4a"}"#,
            "var token=getTokenFromStorage2();",
            r#"<input name="password" placeholder="Password">"#,
            r#"{"id_token":"eyJhbGciOiJub25lIn0.eyJzdWIiOiJzYW0ifQ."}"#,
        ] {
            assert_eq!(cleaned(body), body);
        }
    }

    #[test]
    fn a_jwt_keeps_what_it_says_and_loses_its_signature() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJzYW0ifQ.c2lnbmF0dXJlLWJ5dGVz";
        let unsigned = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJzYW0ifQ.recorded";
        assert_eq!(cleaned(&format!("x {jwt} y")), format!("x {unsigned} y"));
        assert_eq!(cleaned(unsigned), unsigned);
        assert_eq!(cleaned("eyJ.not-one"), "eyJ.not-one");
    }

    #[test]
    fn credential_headers_and_cookie_values_are_taken_out() {
        let mut headers = vec![
            (
                "Authorization".to_owned(),
                "Bearer tok-9f8e7d6c5b4a".to_owned(),
            ),
            (
                "Set-Cookie".to_owned(),
                "sid=sess-1a2b3c4d5e6f; HttpOnly".to_owned(),
            ),
            ("Set-Cookie".to_owned(), "theme=dark".to_owned()),
        ];
        let body = "tok-9f8e7d6c5b4a sess-1a2b3c4d5e6f dark";
        let mut tokens = Tokens::default();
        tokens.note("https://a.example.com/", &mut headers, body.as_bytes());
        assert_eq!(headers[0].1, PLACEHOLDER);
        assert_eq!(tokens.clean(body.as_bytes()), b"recorded recorded dark");
    }

    #[test]
    fn addresses_compare_with_the_token_left_out() {
        let url =
            "https://a.example.com/cb?state=1&access_token=tok-9f8e7d6c5b4a#id_token=abc123def456";
        let clean = "https://a.example.com/cb?state=1&access_token=recorded#id_token=recorded";
        assert_eq!(clean_url(url), clean);
        assert_eq!(clean_url(clean), clean);
        assert!(same_address(
            "https://a.example.com/verify/recorded?x=1",
            "https://a.example.com/verify/tok-9f8e7d6c5b4a?x=1"
        ));
        assert!(!same_address(
            "https://a.example.com/verify/recorded",
            "https://a.example.com/verify/help"
        ));
    }
}
