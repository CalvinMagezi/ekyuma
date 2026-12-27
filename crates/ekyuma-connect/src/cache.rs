//! The HTTP cache of one run: what a server said may be used again, so that a run spends the data a
//! browser would. It is kept in memory, for one top-level site at a time, and ends with the run.
//!
//! Only a server's own words make a copy fresh (`Cache-Control: max-age`), and only for longer than
//! a run lasts. Anything else with an `ETag` or `Last-Modified` is asked about again, which costs the
//! headers only. No clock is read, so a recorded run and its replay ask for the same things.

use std::collections::VecDeque;

use crate::connector::{CacheUse, Method, Request, Response};

/// The largest answer kept, and the most kept in all.
const MAX_ENTRY: usize = 4 * 1024 * 1024;
const MAX_ALL: usize = 32 * 1024 * 1024;
const MAX_ENTRIES: usize = 500;
/// The shortest lifetime, in seconds, taken to outlast a run.
const OUTLASTS_A_RUN: u64 = 600;

/// What tells one answer from another: whose page asked, the address, the `Origin` it was asked
/// with and whether cookies went along.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Key {
    pub site: String,
    pub url: String,
    origin: Option<String>,
    cookies: bool,
}

impl Key {
    pub(crate) fn new(site: &str, url: &str, req: &Request) -> Self {
        Self {
            site: site.to_owned(),
            url: url.to_owned(),
            origin: sent(req, "origin").map(str::to_owned),
            cookies: sent(req, "cookie").is_some(),
        }
    }
}

struct Entry {
    key: Key,
    response: Response,
    /// The request headers the answer depends on (`Vary`), as they were sent.
    vary: Vec<(String, Option<String>)>,
    fresh: bool,
}

#[derive(Default)]
pub(crate) struct Cache {
    entries: VecDeque<Entry>,
    size: usize,
}

/// What the cache has for a request.
pub(crate) enum Found {
    /// Use this, and ask nobody.
    Fresh(Response),
    /// Ask with these headers, and the server may say the copy still holds.
    Stale(Vec<(String, String)>),
    Nothing,
}

fn sent<'a>(req: &'a Request, name: &str) -> Option<&'a str> {
    req.headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// Whether the cache has any part in a request. One that carries a login, or that the page made
/// conditional itself, goes straight to the server.
fn takes_part(req: &Request) -> bool {
    req.method == Method::Get
        && req.cache != CacheUse::Skip
        && req.only_to.is_empty()
        && !req.headers.iter().any(|(k, _)| {
            let k = k.to_ascii_lowercase();
            k == "authorization"
                || k == "range"
                || k == "cache-control"
                || k == "pragma"
                || k.starts_with("if-")
        })
}

/// The words of `Cache-Control`, lower case.
fn directives(response: &Response) -> Vec<String> {
    response
        .header_all("cache-control")
        .flat_map(|v| v.split(','))
        .map(|d| d.trim().to_ascii_lowercase())
        .collect()
}

fn fresh(response: &Response) -> bool {
    let directives = directives(response);
    if directives.iter().any(|d| d == "no-cache") {
        return false;
    }
    let max_age = directives
        .iter()
        .find_map(|d| d.strip_prefix("max-age="))
        .and_then(|v| v.trim_matches('"').parse::<u64>().ok())
        .unwrap_or(0);
    let age = response
        .header("age")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(0);
    max_age.saturating_sub(age) >= OUTLASTS_A_RUN
}

fn validators(response: &Response) -> Vec<(String, String)> {
    [
        ("etag", "If-None-Match"),
        ("last-modified", "If-Modified-Since"),
    ]
    .iter()
    .filter_map(|(have, ask)| {
        let value = response.header(have)?;
        Some(((*ask).to_owned(), value.to_owned()))
    })
    .collect()
}

fn size(e: &Entry) -> usize {
    e.response.body.len()
        + e.response
            .headers
            .iter()
            .map(|(k, v)| k.len() + v.len())
            .sum::<usize>()
}

impl Cache {
    fn at(&self, key: &Key, req: &Request) -> Option<usize> {
        self.entries
            .iter()
            .position(|e| e.key == *key && e.vary.iter().all(|(k, v)| sent(req, k) == v.as_deref()))
    }

    pub(crate) fn look(&self, key: &Key, req: &Request) -> Found {
        if !takes_part(req) {
            return Found::Nothing;
        }
        let Some(e) = self.at(key, req).and_then(|i| self.entries.get(i)) else {
            return Found::Nothing;
        };
        if req.cache == CacheUse::Default && e.fresh {
            return Found::Fresh(e.response.clone());
        }
        let validators = validators(&e.response);
        if validators.is_empty() {
            Found::Nothing
        } else {
            Found::Stale(validators)
        }
    }

    /// What the server answered `req` with. Keeps what may be kept, and hands back the answer the
    /// caller should see: the kept one when the server said it still holds.
    pub(crate) fn answered(&mut self, key: Key, req: &Request, response: Response) -> Response {
        if req.method != Method::Get {
            // What changed something makes the copies of that address old.
            if req.method != Method::Options && response.status < 400 {
                self.forget(&key.url);
            }
            return response;
        }
        if !takes_part(req) {
            return response;
        }
        let held = self.at(&key, req).and_then(|i| self.entries.remove(i));
        if let Some(e) = &held {
            self.size -= size(e);
        }
        if response.status == 304
            && let Some(mut e) = held
        {
            // What the 304 says now replaces what was said before, save what describes the body.
            let replaces = |name: &str| {
                ![
                    "content-length",
                    "content-encoding",
                    "content-type",
                    "content-range",
                    "transfer-encoding",
                    "connection",
                    "set-cookie",
                ]
                .iter()
                .any(|h| name.eq_ignore_ascii_case(h))
            };
            e.response.headers.retain(|(k, _)| {
                !replaces(k)
                    || !response
                        .headers
                        .iter()
                        .any(|(new, _)| new.eq_ignore_ascii_case(k))
            });
            e.response.headers.extend(
                response
                    .headers
                    .iter()
                    .filter(|(k, _)| replaces(k))
                    .cloned(),
            );
            e.fresh = fresh(&e.response);
            let mut out = e.response.clone();
            // Cookies sent with the 304 are for the jar now, and are not kept.
            out.headers.extend(
                response
                    .headers
                    .iter()
                    .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
                    .cloned(),
            );
            if !directives(&e.response).iter().any(|d| d == "no-store") {
                self.keep(e);
            }
            return out;
        }
        self.store(key, req, &response);
        response
    }

    fn store(&mut self, key: Key, req: &Request, response: &Response) {
        if response.status != 200 || directives(response).iter().any(|d| d == "no-store") {
            return;
        }
        let fresh = fresh(response);
        if !fresh && validators(response).is_empty() {
            return;
        }
        let names: Vec<String> = response
            .header_all("vary")
            .flat_map(|v| v.split(','))
            .map(|n| n.trim().to_ascii_lowercase())
            .filter(|n| !n.is_empty() && n != "accept-encoding")
            .collect();
        if names.iter().any(|n| n == "*") {
            return;
        }
        let vary = names
            .into_iter()
            .map(|n| {
                let value = sent(req, &n).map(str::to_owned);
                (n, value)
            })
            .collect();
        let mut response = response.clone();
        response
            .headers
            .retain(|(k, _)| !k.eq_ignore_ascii_case("set-cookie"));
        self.keep(Entry {
            key,
            response,
            vary,
            fresh,
        });
    }

    fn keep(&mut self, entry: Entry) {
        if size(&entry) > MAX_ENTRY {
            return;
        }
        self.size += size(&entry);
        self.entries.push_back(entry);
        while self.size > MAX_ALL || self.entries.len() > MAX_ENTRIES {
            let Some(old) = self.entries.pop_front() else {
                break;
            };
            self.size -= size(&old);
        }
    }

    fn forget(&mut self, url: &str) {
        let mut gone = 0;
        self.entries.retain(|e| {
            let keep = e.key.url != url;
            if !keep {
                gone += size(e);
            }
            keep
        });
        self.size -= gone;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(status: u16, headers: &[(&str, &str)], body: &str) -> Response {
        Response {
            status,
            headers: headers
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            body: body.as_bytes().to_vec(),
        }
    }

    fn get(headers: &[(&str, &str)]) -> Request {
        let mut r = Request::get();
        r.headers = headers
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        r
    }

    fn key(req: &Request) -> Key {
        Key::new("https://a.example.com", "https://a.example.com/x", req)
    }

    fn holds(cache: &Cache, req: &Request) -> &'static str {
        match cache.look(&key(req), req) {
            Found::Fresh(_) => "fresh",
            Found::Stale(_) => "stale",
            Found::Nothing => "nothing",
        }
    }

    fn after(headers: &[(&str, &str)]) -> Cache {
        let mut cache = Cache::default();
        let req = get(&[]);
        cache.answered(key(&req), &req, answer(200, headers, "body"));
        cache
    }

    const AN_HOUR: (&str, &str) = ("Cache-Control", "max-age=3600");

    #[test]
    fn a_server_says_what_outlasts_a_run() {
        for (headers, want) in [
            (&[AN_HOUR][..], "fresh"),
            (&[("Cache-Control", "public, max-age=600")], "fresh"),
            (&[("Cache-Control", "max-age=60")], "nothing"),
            (
                &[("Cache-Control", "max-age=60"), ("ETag", "\"1\"")],
                "stale",
            ),
            (
                &[
                    ("Cache-Control", "max-age=600"),
                    ("Age", "1"),
                    ("ETag", "\"1\""),
                ],
                "stale",
            ),
            (&[("Cache-Control", "no-store, max-age=3600")], "nothing"),
            (&[("Cache-Control", "no-cache"), ("ETag", "\"1\"")], "stale"),
            (
                &[("Last-Modified", "Mon, 01 Jun 2026 00:00:00 GMT")],
                "stale",
            ),
            (&[("Vary", "*"), AN_HOUR], "nothing"),
            (&[], "nothing"),
        ] {
            assert_eq!(holds(&after(headers), &get(&[])), want, "{headers:?}");
        }
    }

    #[test]
    fn a_copy_is_only_for_a_request_like_the_one_it_answered() {
        let cache = after(&[AN_HOUR, ("Vary", "X-Lang")]);
        assert_eq!(holds(&cache, &get(&[])), "fresh");
        for headers in [
            &[("x-lang", "lg")][..],
            &[("Origin", "https://b.example.com")],
            &[("Cookie", "sid=1")],
            &[("Authorization", "Bearer x")],
            &[("Range", "bytes=0-1")],
        ] {
            assert_eq!(holds(&cache, &get(headers)), "nothing", "{headers:?}");
        }
        let other = Key::new(
            "https://b.example.com",
            "https://a.example.com/x",
            &get(&[]),
        );
        assert!(matches!(cache.look(&other, &get(&[])), Found::Nothing));
    }

    #[test]
    fn a_304_keeps_the_body_and_takes_the_new_headers() {
        let mut cache = after(&[("ETag", "\"1\""), ("Access-Control-Allow-Origin", "*")]);
        let req = get(&[]);
        let said = answer(
            304,
            &[
                AN_HOUR,
                ("Access-Control-Allow-Origin", "https://c.example.com"),
                ("Set-Cookie", "a=1"),
            ],
            "",
        );
        let out = cache.answered(key(&req), &req, said);
        assert_eq!((out.status, out.body.as_slice()), (200, &b"body"[..]));
        assert_eq!(
            out.header("access-control-allow-origin"),
            Some("https://c.example.com")
        );
        assert_eq!(out.header("set-cookie"), Some("a=1"));
        assert_eq!(holds(&cache, &req), "fresh");
        cache.answered(
            key(&req),
            &req,
            answer(304, &[("Cache-Control", "no-store")], ""),
        );
        assert_eq!(holds(&cache, &req), "nothing");
    }

    #[test]
    fn a_post_drops_the_copy_of_its_address() {
        let mut cache = after(&[AN_HOUR]);
        let mut post = get(&[]);
        post.method = Method::Post;
        cache.answered(key(&post), &post, answer(201, &[], ""));
        assert_eq!(holds(&cache, &get(&[])), "nothing");
    }
}
