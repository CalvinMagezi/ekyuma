//! Attaching a lane's files to a form and encoding them as a browser does (`multipart/form-data`).

use std::collections::HashSet;

use ekyuma_dom::NodeId;
use ekyuma_net::{Origin, Resolve};
use ekyuma_script::FormPart;

use super::scripts::{SessionNet, Written};
use super::{ActError, Carried, Session};
use crate::upload::{MAX_UPLOAD_BYTES, Upload, UploadError};

impl<R: Resolve> Session<R> {
    /// Give the lane a file it may upload.
    pub fn add_upload(&mut self, upload: Upload) -> Result<(), UploadError> {
        if self.uploads.contains_key(upload.label()) {
            return Err(UploadError::Duplicate);
        }
        let held: usize = self.uploads.values().map(Upload::len).sum();
        if upload.len() > MAX_UPLOAD_BYTES.saturating_sub(held) {
            return Err(UploadError::TooLarge);
        }
        self.uploads.insert(upload.label().to_owned(), upload);
        Ok(())
    }

    /// Put files into a file box, in place of what was there. No files empties it.
    pub(super) fn attach(
        &mut self,
        id: NodeId,
        labels: &[String],
        shown: &str,
    ) -> Result<bool, ActError> {
        let doc = &self.page.as_ref().ok_or(ActError::NoPage)?.document;
        let is_file = doc.element(id).is_some_and(|e| {
            e.is_html("input")
                && e.attr("type")
                    .is_some_and(|t| t.eq_ignore_ascii_case("file"))
        });
        if !is_file {
            return Err(ActError::NotApplicable("not a file box"));
        }
        if doc.attr(id, "disabled").is_some() {
            return Err(ActError::Disabled);
        }
        if labels.len() > 1 && doc.attr(id, "multiple").is_none() {
            return Err(ActError::NotApplicable("this box takes one file"));
        }
        let origin = Origin::of(&self.page_url()?).map_err(|_| ActError::FileOrigin)?;
        for (i, label) in labels.iter().enumerate() {
            // Each copy would be sent in full, so a long list of one file could fill the machine.
            if labels[..i].contains(label) {
                return Err(ActError::NotApplicable("the same file is named twice"));
            }
            let file = self.uploads.get(label).ok_or(ActError::UnknownFile)?;
            if !file.allows(&origin) {
                return Err(ActError::FileOrigin);
            }
        }
        self.log_action("attach", &format!("{shown} {}", labels.join(" ")));
        if labels.is_empty() {
            self.attached.remove(&id);
        } else {
            self.handed.extend(labels.iter().cloned());
            self.attached.insert(id, labels.to_vec());
        }
        self.script_changed(id)
    }
}

impl<R: Resolve> SessionNet<'_, R> {
    /// Encode a script's `FormData` for `target`, holding the request to the origins that every
    /// secret and file in it allows. Returns the body and its `Content-Type`.
    pub(super) fn form_body(
        &self,
        form: &[FormPart],
        target: &Origin,
        carried: &mut Carried,
    ) -> Result<(Vec<u8>, String), String> {
        let page = Origin::of(&self.page_url).map_err(|_| "the page has no origin".to_owned())?;
        let mut texts = Vec::new();
        for part in form {
            texts.push(match part {
                FormPart::Text { value, .. } => {
                    self.substitute(value, target, Written::Plain, carried)?
                }
                FormPart::Blob { text, .. } => {
                    self.substitute(text, target, Written::Plain, carried)?
                }
                FormPart::Held { .. } => String::new(),
            });
        }
        let mut parts = Vec::new();
        let mut file_bytes = 0;
        for (part, text) in form.iter().zip(&texts) {
            parts.push(match part {
                FormPart::Text { name, .. } => Part::Text { name, value: text },
                FormPart::Blob {
                    name,
                    file_name,
                    content_type,
                    ..
                } => Part::File {
                    name,
                    file_name,
                    content_type: header_safe(content_type),
                    data: text.as_bytes(),
                },
                FormPart::Held { name, label } => {
                    // Only what was put in a box of this page, whatever label a script names. A
                    // service worker has no file boxes, and runs while the page before it is open.
                    let file = Some(label)
                        .filter(|l| !self.workers.busy && self.handed.contains(*l))
                        .and_then(|l| self.uploads.get(l))
                        .ok_or("the page was not given that file")?;
                    if !file.allows(&page) || !file.allows(target) {
                        return Err("the file does not allow this origin".to_owned());
                    }
                    file_bytes += file.len();
                    if file_bytes > MAX_UPLOAD_BYTES {
                        return Err("the files of one request are too large".to_owned());
                    }
                    carried.hold_to(file.origins(), |o| file.allows(o));
                    Part::File {
                        name,
                        file_name: file.file_name(),
                        content_type: file.content_type(),
                        data: file.data(),
                    }
                }
            });
        }
        Ok(multipart(&parts))
    }
}

/// A type a script named, if it can go in a header line.
fn header_safe(content_type: &str) -> &str {
    let fits = !content_type.is_empty()
        && content_type.len() <= 100
        && content_type.bytes().all(|b| (b' '..=b'~').contains(&b));
    if fits {
        content_type
    } else {
        "application/octet-stream"
    }
}

/// One entry of a multipart body.
pub(super) enum Part<'a> {
    Text {
        name: &'a str,
        value: &'a str,
    },
    File {
        name: &'a str,
        file_name: &'a str,
        content_type: &'a str,
        data: &'a [u8],
    },
}

const BOUNDARY: &str = "----EkyumaFormBoundary";
const DIGITS: usize = 16;

/// The body and its `Content-Type`. The boundary is counted up, not drawn at random, so a run
/// replays byte for byte; its number is the first that no part contains.
pub(super) fn multipart(parts: &[Part]) -> (Vec<u8>, String) {
    // One pass over the content, however many numbers a page or a file has written into it.
    let mut taken = HashSet::new();
    for part in parts {
        part.each(|bytes| numbers_after_boundary(bytes, &mut taken));
    }
    let n = (0u64..).find(|n| !taken.contains(n)).unwrap_or_default();
    let boundary = format!("{BOUNDARY}{n:0DIGITS$}");
    let mut body = Vec::new();
    for part in parts {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        match part {
            Part::Text { name, value } => {
                let head = format!(
                    "Content-Disposition: form-data; name=\"{}\"\r\n\r\n",
                    quoted(&crlf(name))
                );
                body.extend_from_slice(head.as_bytes());
                body.extend_from_slice(crlf(value).as_bytes());
            }
            Part::File {
                name,
                file_name,
                content_type,
                data,
            } => {
                let head = format!(
                    "Content-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: {content_type}\r\n\r\n",
                    quoted(&crlf(name)),
                    quoted(file_name)
                );
                body.extend_from_slice(head.as_bytes());
                body.extend_from_slice(data);
            }
        }
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (body, format!("multipart/form-data; boundary={boundary}"))
}

fn numbers_after_boundary(hay: &[u8], taken: &mut HashSet<u64>) {
    let prefix = BOUNDARY.as_bytes();
    for window in hay.windows(prefix.len() + DIGITS) {
        if let Some(digits) = window.strip_prefix(prefix)
            && digits.iter().all(u8::is_ascii_digit)
            && let Ok(n) = String::from_utf8_lossy(digits).parse()
        {
            taken.insert(n);
        }
    }
}

impl Part<'_> {
    fn each(&self, mut f: impl FnMut(&[u8])) {
        match self {
            Part::Text { name, value } => {
                f(name.as_bytes());
                f(value.as_bytes());
            }
            Part::File {
                name,
                file_name,
                data,
                ..
            } => {
                f(name.as_bytes());
                f(file_name.as_bytes());
                f(data);
            }
        }
    }
}

/// Line breaks as forms send them.
fn crlf(s: &str) -> String {
    s.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n")
}

/// A name inside quotes, escaped as the HTML standard says.
fn quoted(s: &str) -> String {
    s.replace('\r', "%0D")
        .replace('\n', "%0A")
        .replace('"', "%22")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boundary_avoids_the_content_and_names_cannot_break_out() {
        let taken = b"x ----EkyumaFormBoundary0000000000000000 y";
        let (body, content_type) = multipart(&[Part::File {
            name: "a\"b",
            file_name: "c\r\nX: y.txt",
            content_type: "text/plain",
            data: taken,
        }]);
        assert!(content_type.ends_with("0000000000000001"), "{content_type}");
        let body = String::from_utf8(body).unwrap();
        assert!(
            body.contains("name=\"a%22b\"; filename=\"c%0D%0AX: y.txt\""),
            "{body}"
        );
    }
}
