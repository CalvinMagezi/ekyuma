//! What a server says, cleaned of secrets that were sent to one. See [`Door::hide_from_answers`].

use ekyuma_net::{Door, Resolve};
use encoding_rs::{Encoding, UTF_8};

use crate::connector::Response;
use crate::text::{charset, decode};
use crate::ws::Message;

pub(crate) fn response<R: Resolve>(door: &Door<R>, resp: &mut Response) {
    for (_, value) in &mut resp.headers {
        if let Some(clean) = door.clean(value.as_bytes()) {
            *value = String::from_utf8_lossy(&clean).into_owned();
        }
    }
    if let Some(clean) = door.clean(&resp.body) {
        resp.body = clean;
    }
    // In another character set the value is other bytes, so what the text reads as is looked at
    // too. A body that has it there is handed on as UTF-8.
    let content_type = resp.header("content-type").map(str::to_owned);
    let written_in: &Encoding = Encoding::for_bom(&resp.body)
        .map(|(encoding, _)| encoding)
        .or_else(|| content_type.as_deref().and_then(charset))
        .unwrap_or(UTF_8);
    if written_in == UTF_8 {
        return;
    }
    let text = decode(&resp.body, content_type.as_deref());
    if let Some(clean) = door.clean(text.as_bytes()) {
        resp.body = clean;
        let essence = content_type
            .as_deref()
            .and_then(|c| c.split(';').next())
            .unwrap_or("text/plain")
            .trim()
            .to_owned();
        resp.headers
            .retain(|(k, _)| !k.eq_ignore_ascii_case("content-type"));
        resp.headers.push((
            "Content-Type".to_owned(),
            format!("{essence}; charset=utf-8"),
        ));
    }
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
