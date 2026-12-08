//! HTTP/1.1 response reading: the head, then a body that is chunked, sized or ends at close.

use std::io::{self, BufRead, Read};

pub(crate) const MAX_HEAD: usize = 64 * 1024;
const MAX_HEADERS: usize = 100;

pub(crate) struct Head {
    pub status: u16,
    pub headers: Vec<(String, String)>,
}

#[derive(Debug)]
pub(crate) enum HttpError {
    Io(io::Error),
    Bad(&'static str),
}

impl From<io::Error> for HttpError {
    fn from(e: io::Error) -> Self {
        HttpError::Io(e)
    }
}

fn header<'a>(h: &'a [(String, String)], name: &str) -> Option<&'a str> {
    h.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

pub(crate) fn read_head<R: BufRead>(r: &mut R) -> Result<Head, HttpError> {
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let before = buf.len();
        let n = r.read_until(b'\n', &mut buf)?;
        if n == 0 {
            return Err(HttpError::Bad(
                "connection closed before the response head ended",
            ));
        }
        if buf.len() > MAX_HEAD {
            return Err(HttpError::Bad("response head too large"));
        }
        let line = &buf[before..];
        if line == b"\r\n" || line == b"\n" {
            break;
        }
    }
    let mut storage = [httparse::EMPTY_HEADER; MAX_HEADERS];
    let mut resp = httparse::Response::new(&mut storage);
    match resp.parse(&buf) {
        Ok(httparse::Status::Complete(_)) => {}
        Ok(httparse::Status::Partial) => return Err(HttpError::Bad("incomplete response head")),
        Err(_) => return Err(HttpError::Bad("malformed response head")),
    }
    let status = resp.code.ok_or(HttpError::Bad("no status"))?;
    let headers = resp
        .headers
        .iter()
        .map(|h| {
            (
                h.name.to_owned(),
                String::from_utf8_lossy(h.value).trim().to_owned(),
            )
        })
        .collect();
    Ok(Head { status, headers })
}

/// Read the body. Every read goes through `r`, which counts bytes, so a refusal from the budget
/// surfaces as an I/O error from here.
pub(crate) fn read_body<R: BufRead>(
    r: &mut R,
    head: &Head,
    no_body: bool,
) -> Result<Vec<u8>, HttpError> {
    if no_body || head.status == 204 || head.status == 304 || (100..200).contains(&head.status) {
        return Ok(Vec::new());
    }
    if let Some(te) = header(&head.headers, "transfer-encoding") {
        let te = te.to_ascii_lowercase();
        if te.split(',').map(str::trim).next_back() == Some("chunked") {
            return read_chunked(r);
        }
        return Err(HttpError::Bad("unsupported transfer encoding"));
    }
    if let Some(ce) = header(&head.headers, "content-encoding")
        && !ce.eq_ignore_ascii_case("identity")
    {
        return Err(HttpError::Bad(
            "the server compressed a response we did not allow",
        ));
    }
    if let Some(len) = header(&head.headers, "content-length") {
        let len: u64 = len
            .parse()
            .map_err(|_| HttpError::Bad("bad content-length"))?;
        let mut body = Vec::new();
        let got = r.take(len).read_to_end(&mut body)?;
        if (got as u64) < len {
            return Err(HttpError::Bad("body shorter than content-length"));
        }
        return Ok(body);
    }
    let mut body = Vec::new();
    r.read_to_end(&mut body)?;
    Ok(body)
}

fn read_chunked<R: BufRead>(r: &mut R) -> Result<Vec<u8>, HttpError> {
    let mut body = Vec::new();
    loop {
        let mut line = String::new();
        if r.take(1024).read_line(&mut line)? == 0 {
            return Err(HttpError::Bad("chunked body ended early"));
        }
        let size_text = line.trim_end().split(';').next().unwrap_or("").trim();
        let size =
            usize::from_str_radix(size_text, 16).map_err(|_| HttpError::Bad("bad chunk size"))?;
        if size == 0 {
            // Trailers, up to the blank line.
            loop {
                let mut t = String::new();
                if r.take(MAX_HEAD as u64).read_line(&mut t)? == 0 || t.trim_end().is_empty() {
                    return Ok(body);
                }
            }
        }
        let start = body.len();
        let got = r.take(size as u64).read_to_end(&mut body)?;
        if got < size {
            body.truncate(start);
            return Err(HttpError::Bad("chunk shorter than its size"));
        }
        let mut crlf = [0u8; 2];
        r.read_exact(&mut crlf)?;
        if &crlf != b"\r\n" {
            return Err(HttpError::Bad("chunk not followed by a line break"));
        }
    }
}
