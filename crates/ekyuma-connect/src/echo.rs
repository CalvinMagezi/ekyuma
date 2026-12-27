//! What a server says, cleaned of secrets that were sent to one. See [`Door::hide_from_answers`].

use ekyuma_net::{Door, Resolve};
use encoding_rs::{Encoding, UTF_8};

use crate::connector::Response;
use crate::text::{charset, decode};
use crate::ws::Message;

pub(crate) fn response<R: Resolve>(door: &Door<R>, resp: &mut Response) {
    if !door.has_sent_secrets() {
        return;
    }
    resp.headers.retain(|(name, _)| !door.names_secret(name));
    for (_, value) in &mut resp.headers {
        if let Some(clean) = door.clean(value.as_bytes()) {
            *value = String::from_utf8_lossy(&clean).into_owned();
        }
    }
    let content_type = resp.header("content-type").map(str::to_owned);
    let rewritten = body(&mut resp.body, content_type.as_deref(), |b| door.clean(b));
    if let (true, Some(was)) = (rewritten, content_type) {
        let essence = was.split(';').next().unwrap_or_default().trim();
        for (name, value) in &mut resp.headers {
            if name.eq_ignore_ascii_case("content-type") {
                *value = format!("{essence}; charset=utf-8");
            }
        }
    }
}

/// Clean a body with `clean`, which answers with nothing when there is nothing to take out. In
/// another character set a value is other bytes, so what the text reads as is looked at too, and a
/// body that has it there becomes UTF-8. Returns whether that happened.
pub(crate) fn body(
    bytes: &mut Vec<u8>,
    content_type: Option<&str>,
    clean: impl Fn(&[u8]) -> Option<Vec<u8>>,
) -> bool {
    if let Some(cleaned) = clean(bytes) {
        *bytes = cleaned;
    }
    let Some(text) = read_as_text(bytes, content_type) else {
        return false;
    };
    let Some(cleaned) = clean(text.as_bytes()) else {
        return false;
    };
    *bytes = cleaned;
    true
}

/// What a body in another character set than UTF-8 reads as. Nothing for a UTF-8 one, whose bytes
/// are its text.
pub(crate) fn read_as_text(bytes: &[u8], content_type: Option<&str>) -> Option<String> {
    let written_in: &Encoding = Encoding::for_bom(bytes)
        .map(|(encoding, _)| encoding)
        .or_else(|| content_type.and_then(charset))
        .unwrap_or(UTF_8);
    (written_in != UTF_8).then(|| decode(bytes, content_type))
}

pub(crate) fn message<R: Resolve>(door: &Door<R>, message: Message) -> Message {
    let text = |value: String| match door.clean(value.as_bytes()) {
        Some(clean) => String::from_utf8_lossy(&clean).into_owned(),
        None => value,
    };
    match message {
        Message::Text(t) => Message::Text(text(t)),
        Message::Binary(b) => Message::Binary(door.clean(&b).unwrap_or(b)),
        Message::Closed { code, reason } => Message::Closed {
            code,
            reason: text(reason),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ekyuma_core::Secret;
    use ekyuma_net::{Policy, StaticResolver};

    use super::*;

    #[test]
    fn what_a_socket_says_is_cleaned_like_any_other_answer() {
        let mut door = Door::new(Policy::listed(), StaticResolver::new(), 0);
        door.hide_from_answers(Arc::new(Secret::new("pass", "canary-7f3a")));
        for (said, heard) in [
            (
                Message::Text("hi canary-7f3a".into()),
                Message::Text("hi [secret:pass]".into()),
            ),
            (
                Message::Binary(b"\0canary-7f3a".to_vec()),
                Message::Binary(b"\0[secret:pass]".to_vec()),
            ),
            (
                Message::Closed {
                    code: 1000,
                    reason: "canary-7f3a".into(),
                },
                Message::Closed {
                    code: 1000,
                    reason: "[secret:pass]".into(),
                },
            ),
        ] {
            assert_eq!(message(&door, said), heard);
        }
    }
}
