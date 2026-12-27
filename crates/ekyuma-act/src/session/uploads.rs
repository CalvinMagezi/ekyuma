//! Attaching a lane's files to a form and encoding them as a browser does (`multipart/form-data`).

use ekyuma_dom::NodeId;
use ekyuma_net::{Origin, Resolve};

use super::{ActError, Session};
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
        for label in labels {
            let file = self.uploads.get(label).ok_or(ActError::UnknownFile)?;
            if !file.allows(&origin) {
                return Err(ActError::FileOrigin);
            }
        }
        self.log_action("attach", &format!("{shown} {}", labels.join(" ")));
        if labels.is_empty() {
            self.attached.remove(&id);
        } else {
            self.attached.insert(id, labels.to_vec());
        }
        self.script_changed(id)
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

/// The body and its `Content-Type`. The boundary is counted up, not drawn at random, so a run
/// replays byte for byte; it moves on until no part contains it.
pub(super) fn multipart(parts: &[Part]) -> (Vec<u8>, String) {
    let mut n = 0u64;
    let boundary = loop {
        let candidate = format!("----EkyumaFormBoundary{n:016}");
        if !parts.iter().any(|p| p.contains(candidate.as_bytes())) {
            break candidate;
        }
        n += 1;
    };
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

impl Part<'_> {
    fn contains(&self, needle: &[u8]) -> bool {
        let has = |hay: &[u8]| hay.windows(needle.len()).any(|w| w == needle);
        match self {
            Part::Text { name, value } => has(name.as_bytes()) || has(value.as_bytes()),
            Part::File {
                name,
                file_name,
                data,
                ..
            } => has(name.as_bytes()) || has(file_name.as_bytes()) || has(data),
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
