//! Taking secrets out of text and bytes. Every secret of a run is looked for in one pass, so that one
//! inside another, or two that overlap, leave nothing of either behind.

use crate::Secret;

/// `data` with every spelling of every secret replaced by its label. Where spellings touch the same
/// bytes, the whole stretch is replaced, by the label of the longest.
pub fn scrub_all(secrets: &[&Secret], data: &[u8]) -> Vec<u8> {
    let mut found: Vec<(usize, usize, &Secret)> = Vec::new();
    for secret in secrets {
        for spelling in spellings(secret.expose()) {
            let needle = spelling.as_bytes();
            let first = needle[0];
            let mut at = 0;
            while let Some(step) = data[at..].iter().position(|b| *b == first) {
                at += step;
                if data[at..].starts_with(needle) {
                    found.push((at, at + needle.len(), secret));
                }
                at += 1;
            }
        }
    }
    if found.is_empty() {
        return data.to_vec();
    }
    found.sort_by_key(|(start, end, _)| (*start, std::cmp::Reverse(*end)));
    let mut out = Vec::with_capacity(data.len());
    let mut done = 0;
    let mut next = 0;
    while next < found.len() {
        let (start, mut end, mut secret) = found[next];
        let mut longest = end - start;
        next += 1;
        while let Some(&(s, e, other)) = found.get(next).filter(|(s, _, _)| *s < end) {
            end = end.max(e);
            if e - s > longest {
                longest = e - s;
                secret = other;
            }
            next += 1;
        }
        out.extend_from_slice(&data[done..start]);
        out.extend_from_slice(secret.redacted().as_bytes());
        done = end;
    }
    out.extend_from_slice(&data[done..]);
    out
}

/// The ways a page or a server writes a value back: as it is, in an address, in a form's body, in
/// HTML, in JSON and in base64. None is empty.
fn spellings(value: &str) -> Vec<String> {
    if value.is_empty() {
        return Vec::new();
    }
    let mut all = vec![value.to_owned(), base64(value.as_bytes())];
    // What is left alone by us, by a form, and by `encodeURIComponent`.
    for (plain, space_as_plus) in [("-._~", false), ("*-._", true), ("-_.!~*'()", false)] {
        for lower in [false, true] {
            all.push(percent_encode(value, plain, space_as_plus, lower));
        }
    }
    let amp = value.replace('&', "&amp;");
    let tags = amp.replace('<', "&lt;").replace('>', "&gt;");
    let quoted = tags.replace('"', "&quot;");
    all.push(quoted.replace('\'', "&#39;"));
    all.push(quoted.replace('\'', "&#x27;"));
    all.push(amp.replace('"', "&quot;"));
    all.push(quoted);
    all.push(tags);
    all.push(amp);
    let json = json_escape(value);
    all.push(json.replace('/', "\\/"));
    all.push(
        json.replace('<', "\\u003c")
            .replace('>', "\\u003e")
            .replace('&', "\\u0026"),
    );
    all.push(json);
    all.sort_unstable();
    all.dedup();
    all
}

fn percent_encode(s: &str, plain: &str, space_as_plus: bool, lower: bool) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || plain.as_bytes().contains(&b) {
            out.push(b as char);
        } else if space_as_plus && b == b' ' {
            out.push('+');
        } else if lower {
            out.push_str(&format!("%{b:02x}"));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The inside of a JSON string.
fn json_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(secrets: &[&Secret], text: &str) -> String {
        String::from_utf8(scrub_all(secrets, text.as_bytes())).unwrap()
    }

    #[test]
    fn what_a_form_a_page_and_a_server_write_back_is_found() {
        let s = Secret::new("p", "my pa&ss~\"w/d");
        for spelling in [
            "my+pa%26ss%7E%22w%2Fd",
            "my%20pa%26ss~%22w%2fd",
            "my pa&amp;ss~&quot;w/d",
            "my pa&ss~\\\"w\\/d",
            "my pa\\u0026ss~\\\"w/d",
        ] {
            assert_eq!(clean(&[&s], spelling), "[secret:p]", "{spelling}");
        }
    }

    #[test]
    fn a_secret_inside_or_across_another_leaves_nothing_of_it() {
        let user = Secret::new("user", "sam");
        let pass = Secret::new("pass", "sam-hunter2");
        let code = Secret::new("code", "ter2-9999");
        for order in [[&user, &pass, &code], [&code, &pass, &user]] {
            assert_eq!(clean(&order, "a sam-hunter2 b"), "a [secret:pass] b");
            assert_eq!(clean(&order, "sam-hunter2-9999!"), "[secret:pass]!");
            assert_eq!(clean(&order, "sam"), "[secret:user]");
        }
    }

    #[test]
    fn bytes_that_are_not_text_are_left_as_they_are() {
        let s = Secret::new("p", "abc");
        assert_eq!(scrub_all(&[&s], b"\xffabc\xfe"), b"\xff[secret:p]\xfe");
        assert_eq!(scrub_all(&[&Secret::new("e", "")], b"xyz"), b"xyz");
    }
}
