//! What each request of a run cost the connection. Each redirect hop is its own request.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write as _;

use ekyuma_net::redact_url;
use flate2::Compression;
use flate2::write::GzEncoder;
use url::Url;

use crate::connector::Response;

/// The most requests remembered. Past it the link still counts their bytes.
const MAX_ENTRIES: usize = 5_000;
/// The largest answer tried with gzip to see what compressing it would save.
const MAX_WEIGHED: usize = 4 * 1024 * 1024;

/// One request that left the machine. The address is in its log-safe form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spent {
    pub url: String,
    /// Bytes sent and received over the connection.
    pub bytes: u64,
    /// As `url`, but a built script's or stylesheet's name is kept, hash and all.
    pub name: String,
    /// The same for the same method and whole address, so a repeat can be told without it.
    pub key: u64,
    /// 0 when no answer came.
    pub status: u16,
    /// The key of the address a redirect led to.
    pub leads_to: Option<u64>,
    pub get: bool,
    /// The answer's type, without its parameters, in small letters.
    pub content_type: String,
    /// The body's size once unpacked.
    pub unpacked: u64,
    pub compressed: bool,
    /// What the body would be under gzip. Only worked out for text sent as it is, while the
    /// connector is weighing.
    pub gzipped: Option<u64>,
    pub keeping: Keeping,
    /// Asked for by a service worker on its own, beside what the page needed.
    pub background: bool,
    /// How long it took on this machine. `None` in a replay, which asks nobody.
    pub ms: Option<u64>,
}

/// What a browser may do with the answer on the next visit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Keeping {
    /// Use it again without asking.
    Kept,
    /// Keep it, and ask whether it still holds.
    Asks,
    /// Fetch it all again.
    #[default]
    Nothing,
}

/// An address as [`Spent::key`] knows it. The fragment is never sent, so it does not count.
pub fn address_key(get: bool, url: &str) -> u64 {
    let url = url.split('#').next().unwrap_or(url);
    let mut hasher = DefaultHasher::new();
    (get, url).hash(&mut hasher);
    hasher.finish()
}

/// The log-safe address, keeping the file name of a built script, stylesheet or font: it is what
/// someone has to find in the build, and a content hash in it reads as a token.
pub(crate) fn asset_name(url: &Url) -> String {
    let shown = redact_url(url);
    let Some(file) = url.path_segments().and_then(|mut s| s.next_back()) else {
        return shown;
    };
    let built = [".js", ".mjs", ".css", ".woff", ".woff2"]
        .iter()
        .any(|end| file.to_ascii_lowercase().ends_with(end));
    // A build writes a word, then its hash. A secret with a suffix put on it has no word, and
    // stays hidden.
    let stem = file.rsplit_once('.').map_or("", |(stem, _)| stem);
    let named = stem.split_once('.').is_some_and(|(word, rest)| {
        (1..=30).contains(&word.len())
            && word
                .bytes()
                .all(|b| b.is_ascii_alphabetic() || b == b'_' || b == b'~')
            && rest.split('.').all(|part| part.len() <= 24)
    });
    let plain = named
        && file.len() <= 80
        && file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'~'));
    let (path, query) = match shown.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (shown.as_str(), None),
    };
    match path.rsplit_once('/') {
        Some((dir, ":token")) if built && plain => match query {
            Some(query) => format!("{dir}/{file}?{query}"),
            None => format!("{dir}/{file}"),
        },
        _ => shown,
    }
}

/// What an answer says about itself, for the ledger.
pub(crate) struct Answer {
    pub status: u16,
    pub content_type: String,
    pub unpacked: u64,
    pub compressed: bool,
    pub gzipped: Option<u64>,
    pub keeping: Keeping,
}

impl Answer {
    pub(crate) fn of(response: &Response, weighing: bool) -> Self {
        let content_type = response
            .header("content-type")
            .and_then(|v| v.split(';').next())
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let compressed = response
            .header("content-encoding")
            .is_some_and(|v| !v.trim().is_empty() && !v.trim().eq_ignore_ascii_case("identity"));
        let text = content_type.starts_with("text/")
            || ["javascript", "json", "xml", "svg"]
                .iter()
                .any(|k| content_type.contains(k));
        let body = &response.body;
        let gzipped = (weighing && text && !compressed && body.len() <= MAX_WEIGHED)
            .then(|| gzipped_len(body))
            .flatten();
        Self {
            status: response.status,
            content_type,
            unpacked: body.len() as u64,
            compressed,
            gzipped,
            keeping: keeping(response),
        }
    }
}

fn gzipped_len(body: &[u8]) -> Option<u64> {
    let mut out = GzEncoder::new(Vec::new(), Compression::new(6));
    out.write_all(body).ok()?;
    Some(out.finish().ok()?.len() as u64)
}

fn keeping(response: &Response) -> Keeping {
    let directives: Vec<String> = response
        .header_all("cache-control")
        .flat_map(|v| v.split(','))
        .map(|d| d.trim().to_ascii_lowercase())
        .collect();
    let has = |d: &str| directives.iter().any(|x| x == d);
    if has("no-store") {
        return Keeping::Nothing;
    }
    let max_age = directives
        .iter()
        .find_map(|d| d.strip_prefix("max-age="))
        .and_then(|v| v.parse::<u64>().ok());
    let lasts = max_age.map_or_else(|| response.header("expires").is_some(), |age| age > 0);
    if lasts && !has("no-cache") {
        Keeping::Kept
    } else if response.header("etag").is_some() || response.header("last-modified").is_some() {
        Keeping::Asks
    } else {
        Keeping::Nothing
    }
}

#[derive(Debug, Default)]
pub(crate) struct Ledger(Vec<Spent>);

impl Ledger {
    pub(crate) fn note(&mut self, spent: Spent) {
        if self.0.len() < MAX_ENTRIES {
            self.0.push(spent);
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) fn since(&self, from: usize) -> Vec<Spent> {
        self.0.get(from..).unwrap_or_default().to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(headers: &[(&str, &str)], body: &str) -> Response {
        Response {
            status: 200,
            headers: headers
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            body: body.as_bytes().to_vec(),
        }
    }

    #[test]
    fn a_built_files_name_is_kept_and_nothing_else_that_reads_as_a_token() {
        let name = |u: &str| asset_name(&Url::parse(u).unwrap());
        let built = "https://example.com/assets/main.3f9a8c21b4d5e6f70a1b.js";
        assert_eq!(name(built), built);
        assert_eq!(
            name("https://example.com/reset/a8f3k2m9x7q1w5e8r2t6y0u3"),
            "https://example.com/reset/:token"
        );
        // A secret with a suffix put on it has no word before it.
        assert_eq!(
            name("https://example.com/embed/a8f3k2m9x7q1w5e8r2t6y0u3.js"),
            "https://example.com/embed/:token"
        );
        // A token higher up the path stays hidden.
        assert_eq!(
            name("https://example.com/s/a8f3k2m9x7q1w5e8r2t6y0u3/app.js?v=1"),
            "https://example.com/s/:token/app.js?[query]"
        );
    }

    #[test]
    fn what_a_browser_would_keep_is_read_from_the_headers() {
        let of = |h: &[(&str, &str)]| keeping(&answer(h, ""));
        assert_eq!(of(&[("Cache-Control", "max-age=600")]), Keeping::Kept);
        assert_eq!(
            of(&[("Cache-Control", "max-age=0"), ("ETag", "\"a\"")]),
            Keeping::Asks
        );
        assert_eq!(of(&[("Last-Modified", "x")]), Keeping::Asks);
        assert_eq!(
            of(&[("Cache-Control", "no-store"), ("ETag", "\"a\"")]),
            Keeping::Nothing
        );
        assert_eq!(of(&[]), Keeping::Nothing);
    }

    #[test]
    fn only_text_sent_as_it_is_is_tried_with_gzip_and_only_when_weighing() {
        let plain = answer(
            &[("Content-Type", "text/javascript; charset=utf-8")],
            &"a".repeat(4_000),
        );
        let weighed = Answer::of(&plain, true);
        assert_eq!(weighed.content_type, "text/javascript");
        assert!(
            weighed.gzipped.is_some_and(|n| n < 200),
            "{:?}",
            weighed.gzipped
        );
        assert_eq!(Answer::of(&plain, false).gzipped, None);
        let packed = answer(
            &[("Content-Type", "text/css"), ("Content-Encoding", "gzip")],
            "a",
        );
        assert_eq!(Answer::of(&packed, true).gzipped, None);
        let picture = answer(&[("Content-Type", "image/png")], "a");
        assert_eq!(Answer::of(&picture, true).gzipped, None);
    }
}
