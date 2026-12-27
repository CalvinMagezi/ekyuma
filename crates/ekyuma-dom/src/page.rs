use std::fmt;

use ekyuma_connect::{CacheUse, Clock, Connector, CookieStore, FetchError, Request, decode};
use ekyuma_core::{Event, EventLog};
use ekyuma_net::{Door, Resolve, redact_url};
use url::Url;

use crate::dom::Document;
use crate::parse::{ParseError, parse_html};

/// A loaded page: where it ended up, what the server said, and the parsed document.
#[derive(Debug, Clone)]
pub struct Page {
    /// The URL of the last response, after redirects.
    pub url: Url,
    pub status: u16,
    pub content_type: Option<String>,
    pub headers: Vec<(String, String)>,
    pub document: Document,
}

#[derive(Debug)]
pub enum LoadError {
    Fetch(FetchError),
    /// The reply was not a page (an image, a download, JSON). The caller decides what to do with it.
    NotHtml {
        status: u16,
        content_type: String,
    },
    /// The page nests absurdly deep, and is refused rather than parsed.
    Parse(ParseError),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Fetch(e) => write!(f, "{e}"),
            LoadError::NotHtml {
                status,
                content_type,
            } => {
                write!(f, "not html: status {status}, {content_type}")
            }
            LoadError::Parse(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// An answer as it arrived, after redirects and unpacking.
pub struct Reply {
    pub url: Url,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Whether the server asks for this to be saved as a file instead of shown.
    pub fn is_attachment(&self) -> bool {
        self.header("content-disposition").is_some_and(|v| {
            v.split(';')
                .next()
                .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("attachment"))
        })
    }
}

impl From<FetchError> for LoadError {
    fn from(e: FetchError) -> Self {
        LoadError::Fetch(e)
    }
}

/// Whether an answer of this type is loaded as a page.
pub fn is_html(content_type: Option<&str>) -> bool {
    match content_type {
        // No type: a browser looks at the bytes, and so do we, by parsing them.
        None => true,
        Some(ct) => {
            let essence = ct
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            essence == "text/html" || essence == "application/xhtml+xml" || essence.is_empty()
        }
    }
}

/// Fetch a page through the door and parse it. Every request, including each redirect hop, goes
/// to the log with its URL in log-safe form; a refusal is logged too.
pub fn load<R: Resolve>(
    connector: &Connector,
    door: &mut Door<R>,
    url: &str,
    clock: &dyn Clock,
    log: &mut EventLog,
) -> Result<Page, LoadError> {
    load_request(connector, door, url, Request::get(), clock, log, None)
}

/// The general form of [`load`]: any request (a form submission), and a cookie jar.
pub fn load_request<R: Resolve>(
    connector: &Connector,
    door: &mut Door<R>,
    url: &str,
    request: Request,
    clock: &dyn Clock,
    log: &mut EventLog,
    jar: Option<&mut dyn CookieStore>,
) -> Result<Page, LoadError> {
    page_of(load_reply(connector, door, url, request, clock, log, jar)?)
}

/// An answer read as a page, or `NotHtml`.
pub fn page_of(reply: Reply) -> Result<Page, LoadError> {
    let content_type = reply.header("content-type").map(str::to_owned);
    if !is_html(content_type.as_deref()) {
        return Err(LoadError::NotHtml {
            status: reply.status,
            content_type: content_type.unwrap_or_default(),
        });
    }
    let text = decode(&reply.body, content_type.as_deref());
    Ok(Page {
        url: reply.url,
        status: reply.status,
        content_type,
        headers: reply.headers,
        document: parse_html(&text).map_err(LoadError::Parse)?,
    })
}

/// [`load_request`] before the answer is read as a page: what may be saved to a file instead.
pub fn load_reply<R: Resolve>(
    connector: &Connector,
    door: &mut Door<R>,
    url: &str,
    request: Request,
    clock: &dyn Clock,
    log: &mut EventLog,
    jar: Option<&mut dyn CookieStore>,
) -> Result<Reply, LoadError> {
    let shown = Url::parse(url)
        .map(|u| redact_url(&u))
        .unwrap_or_else(|_| "[invalid url]".to_owned());
    log.push(Event::Navigate { url: shown.clone() });

    let mut steps = Vec::new();
    // As in a browser, loading a page asks the server even when a copy is fresh.
    let request = Request {
        cache: CacheUse::Document,
        ..request
    };
    let method = request.method.as_str().to_owned();
    let result = connector.request_with(door, url, request, clock, &mut steps, jar);
    for s in &steps {
        if s.cached {
            log.push(Event::Cached { url: s.url.clone() });
            continue;
        }
        log.push(Event::Request {
            method: s.method.to_owned(),
            url: s.url.clone(),
        });
        log.push(Event::Response {
            url: s.url.clone(),
            status: s.status,
        });
    }
    let (resp, pinned) = match result {
        Ok(ok) => ok,
        Err(e) => {
            let code = match &e {
                FetchError::Refused(r) => Some(r.code()),
                FetchError::Link(d) => Some(d.code()),
                _ => None,
            };
            if let Some(code) = code {
                log.push(Event::Refused {
                    url: shown,
                    code: code.to_owned(),
                });
            } else if let Some(reason) = e.unanswered(&steps) {
                log.push(Event::Failed {
                    method,
                    url: shown,
                    reason,
                });
            }
            return Err(e.into());
        }
    };

    Ok(Reply {
        url: pinned.url().clone(),
        status: resp.status,
        headers: resp.headers,
        body: resp.body,
    })
}

/// A page from a response that did not come over the network: a service worker's.
pub fn page_from(
    url: Url,
    status: u16,
    headers: Vec<(String, String)>,
    body: &str,
) -> Result<Page, LoadError> {
    let content_type = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| v.clone());
    if !is_html(content_type.as_deref()) {
        return Err(LoadError::NotHtml {
            status,
            content_type: content_type.unwrap_or_default(),
        });
    }
    Ok(Page {
        url,
        status,
        content_type,
        headers,
        document: parse_html(body).map_err(LoadError::Parse)?,
    })
}

/// Why a text subresource did not arrive.
#[derive(Debug)]
pub enum TextError {
    Fetch(FetchError),
    Status(u16),
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TextError::Fetch(e) => write!(f, "{e}"),
            TextError::Status(s) => write!(f, "status {s}"),
        }
    }
}

impl std::error::Error for TextError {}

/// Fetch a subresource through the door. Logged like a page, with the same redaction; a refusal is
/// logged too. A reply that is not a success is an error. Returns the body and its content type.
pub fn fetch_bytes<R: Resolve>(
    connector: &Connector,
    door: &mut Door<R>,
    url: &str,
    clock: &dyn Clock,
    log: &mut EventLog,
    jar: Option<&mut dyn CookieStore>,
) -> Result<(Vec<u8>, Option<String>), TextError> {
    let shown = Url::parse(url)
        .map(|u| redact_url(&u))
        .unwrap_or_else(|_| "[invalid url]".to_owned());
    let mut steps = Vec::new();
    let method = "GET".to_owned();
    let result = connector.request_with(door, url, Request::get(), clock, &mut steps, jar);
    for s in &steps {
        if s.cached {
            log.push(Event::Cached { url: s.url.clone() });
            continue;
        }
        log.push(Event::Request {
            method: s.method.to_owned(),
            url: s.url.clone(),
        });
        log.push(Event::Response {
            url: s.url.clone(),
            status: s.status,
        });
    }
    let (resp, _) = match result {
        Ok(ok) => ok,
        Err(e) => {
            let code = match &e {
                FetchError::Refused(r) => Some(r.code()),
                FetchError::Link(d) => Some(d.code()),
                _ => None,
            };
            if let Some(code) = code {
                log.push(Event::Refused {
                    url: shown,
                    code: code.to_owned(),
                });
            } else if let Some(reason) = e.unanswered(&steps) {
                log.push(Event::Failed {
                    method,
                    url: shown,
                    reason,
                });
            }
            return Err(TextError::Fetch(e));
        }
    };
    if !(200..300).contains(&resp.status) {
        return Err(TextError::Status(resp.status));
    }
    let ct = resp.header("content-type").map(str::to_owned);
    Ok((resp.body, ct))
}

/// Fetch a text subresource (a script) through the door, decoded as the response says.
pub fn fetch_text<R: Resolve>(
    connector: &Connector,
    door: &mut Door<R>,
    url: &str,
    clock: &dyn Clock,
    log: &mut EventLog,
    jar: Option<&mut dyn CookieStore>,
) -> Result<String, TextError> {
    let (body, ct) = fetch_bytes(connector, door, url, clock, log, jar)?;
    Ok(decode(&body, ct.as_deref()))
}
