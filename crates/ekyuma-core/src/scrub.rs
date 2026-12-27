//! Taking secrets out of text and bytes. Every secret of a run is looked for in one pass, so that one
//! inside another, or two that overlap, leave nothing of either behind.

use crate::{Secret, one_line};
use std::borrow::Cow;

/// `data` with every secret replaced by its label, however it is written: as it is, in base64, or
/// under the escapes of HTML, JSON, an address or a form, one inside another. A label written under
/// those escapes becomes the plain label. Where finds touch the same bytes, the whole stretch is
/// replaced, by the label of the longest.
pub fn scrub_all(secrets: &[&Secret], data: &[u8]) -> Vec<u8> {
    let needles: Vec<(Vec<u8>, &Secret)> = secrets
        .iter()
        .filter(|secret| !secret.expose().is_empty())
        .flat_map(|secret| {
            // Base64 with or without its padding, and in the alphabet an address can carry.
            let coded = base64(secret.expose().as_bytes());
            let coded = coded.trim_end_matches('=');
            [
                secret.expose().as_bytes().to_vec(),
                // As page text is put on a line, before it gets here.
                one_line(secret.expose()).into_bytes(),
                coded.as_bytes().to_vec(),
                coded.replace('+', "-").replace('/', "_").into_bytes(),
                secret.redacted().into_bytes(),
            ]
            .map(|needle| (needle, *secret))
        })
        .collect();
    if needles.is_empty() {
        return data.to_vec();
    }
    let mut found = Vec::new();
    let raw = View::of(data);
    raw.find(&needles, &mut found);
    // A form's `+` is a space before its `%2B` is a plus, so that order is tried too.
    for order in [
        &[entity, json, percent][..],
        &[entity, json, plus, percent],
        &[json, entity],
    ] {
        let mut view = None;
        // Three rounds, for an address inside an address or JSON inside JSON.
        for escape in order.iter().cycle().take(order.len() * 3) {
            if let Some(read) = view.as_ref().unwrap_or(&raw).read(*escape) {
                read.find(&needles, &mut found);
                view = Some(read);
            }
        }
    }
    replace(data, found)
}

/// Page text is often cut to a length before it is scrubbed, and a cut through a value leaves its
/// start, which matches nothing. This replaces a start of four characters or more that ends where
/// text was cut: before each `…`, and at the very end if `end_is_cut`.
pub fn scrub_cut(secrets: &[&Secret], text: &str, end_is_cut: bool) -> String {
    let mut out = text.to_owned();
    let mut cuts: Vec<usize> = text.match_indices('…').map(|(at, _)| at).collect();
    if end_is_cut {
        cuts.push(text.len());
    }
    // From the back, so that the earlier places stay where they are. A cut inside what was just
    // replaced is gone with it.
    let mut kept = out.len();
    for cut in cuts.into_iter().rev() {
        if cut > kept {
            continue;
        }
        let before = &out[..cut];
        let start = secrets
            .iter()
            .flat_map(|secret| {
                // As it is, and as a snapshot quotes it.
                let value = secret.expose();
                let quoted = value.replace('\\', "\\\\").replace('"', "\\\"");
                [value.to_owned(), quoted, one_line(value)]
                    .into_iter()
                    .filter_map(|spelling| {
                        spelling
                            .char_indices()
                            .map(|(at, _)| at)
                            .skip(4)
                            .filter(|at| before.ends_with(&spelling[..*at]))
                            .last()
                            .map(|length| (length, *secret))
                    })
            })
            .max_by_key(|(length, _)| *length);
        if let Some((length, secret)) = start {
            out.replace_range(cut - length..cut, &secret.redacted());
            kept = cut - length;
        }
    }
    out
}

type Find<'a> = (usize, usize, &'a Secret);

fn replace(data: &[u8], mut found: Vec<Find<'_>>) -> Vec<u8> {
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

/// What an escape at the start of some bytes stands for, and how many bytes it takes.
type Escape = fn(&[u8]) -> Option<(usize, Chars)>;

/// Up to one character's worth of bytes.
struct Chars([u8; 4], usize);

impl Chars {
    fn byte(b: u8) -> Self {
        Self([b, 0, 0, 0], 1)
    }

    fn of(c: char) -> Self {
        let mut bytes = [0; 4];
        let len = c.encode_utf8(&mut bytes).len();
        Self(bytes, len)
    }
}

/// The data as it reads once some escapes are undone, and which of its bytes each came from.
struct View<'d> {
    bytes: Cow<'d, [u8]>,
    /// Empty for the data itself, where each byte came from its own place.
    from: Vec<(u32, u32)>,
}

impl<'d> View<'d> {
    fn of(data: &'d [u8]) -> Self {
        Self {
            bytes: Cow::Borrowed(data),
            from: Vec::new(),
        }
    }

    /// Where byte `at` of the view starts and ends in the data.
    fn span(&self, at: usize) -> (usize, usize) {
        match self.from.get(at) {
            Some(&(start, end)) => (start as usize, end as usize),
            None => (at, at + 1),
        }
    }

    /// This view with `escape` undone, or nothing when it has none.
    fn read(&self, escape: Escape) -> Option<View<'static>> {
        let mut at = 0;
        // Most data has no escape of a kind at all, and then nothing is built.
        while at < self.bytes.len() && escape(&self.bytes[at..]).is_none() {
            at += 1;
        }
        if at == self.bytes.len() {
            return None;
        }
        let mut bytes = self.bytes[..at].to_vec();
        let mut from: Vec<(u32, u32)> = (0..at).map(|i| pair(self.span(i))).collect();
        while at < self.bytes.len() {
            if let Some((taken, chars)) = escape(&self.bytes[at..]) {
                let span = pair((self.span(at).0, self.span(at + taken - 1).1));
                for b in &chars.0[..chars.1] {
                    bytes.push(*b);
                    from.push(span);
                }
                at += taken;
            } else {
                bytes.push(self.bytes[at]);
                from.push(pair(self.span(at)));
                at += 1;
            }
        }
        Some(View {
            bytes: Cow::Owned(bytes),
            from,
        })
    }

    fn find<'a>(&self, needles: &[(Vec<u8>, &'a Secret)], found: &mut Vec<Find<'a>>) {
        for (needle, secret) in needles {
            let first = needle[0];
            let mut at = 0;
            while let Some(step) = self.bytes[at..].iter().position(|b| *b == first) {
                at += step;
                if self.bytes[at..].starts_with(needle) {
                    let (start, end) = (self.span(at).0, self.span(at + needle.len() - 1).1);
                    found.push((start, end, secret));
                }
                at += 1;
            }
        }
    }
}

/// A span as it is kept. What is scrubbed is bounded by a run's byte budget, far below 4 GB.
fn pair((start, end): (usize, usize)) -> (u32, u32) {
    let small = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    (small(start), small(end))
}

fn number(digits: &[u8], radix: u32) -> Option<u32> {
    u32::from_str_radix(std::str::from_utf8(digits).ok()?, radix).ok()
}

/// `&amp;`, `&#34;`, `&#x27;` and their like.
fn entity(s: &[u8]) -> Option<(usize, Chars)> {
    let body = s.strip_prefix(b"&")?;
    let end = body.iter().take(10).position(|b| *b == b';')?;
    let c = match &body[..end] {
        b"amp" => '&',
        b"lt" => '<',
        b"gt" => '>',
        b"quot" => '"',
        b"apos" => '\'',
        [b'#', b'x' | b'X', hex @ ..] => char::from_u32(number(hex, 16)?)?,
        [b'#', digits @ ..] => char::from_u32(number(digits, 10)?)?,
        _ => return None,
    };
    Some((end + 2, Chars::of(c)))
}

/// The escapes of a JSON or script string.
fn json(s: &[u8]) -> Option<(usize, Chars)> {
    let c = match s.strip_prefix(b"\\")?.first()? {
        b'"' => '"',
        b'\'' => '\'',
        b'\\' => '\\',
        b'/' => '/',
        b'$' => '$',
        b'`' => '`',
        b'x' => {
            let byte = number(s.get(2..4)?, 16)?;
            return Some((4, Chars::of(char::from_u32(byte)?)));
        }
        b'n' => '\n',
        b'r' => '\r',
        b't' => '\t',
        b'b' => '\u{8}',
        b'f' => '\u{c}',
        b'u' => {
            let unit = |at: usize| number(s.get(at..at + 4)?, 16);
            let first = unit(2)?;
            if let Some(c) = char::from_u32(first) {
                return Some((6, Chars::of(c)));
            }
            // Half of a pair, for a character past the first 65,536.
            let second = s.get(6..8).filter(|p| p == b"\\u").and_then(|_| unit(8))?;
            let both = 0x10000 + (first.checked_sub(0xd800)? << 10) + second.checked_sub(0xdc00)?;
            return Some((12, Chars::of(char::from_u32(both)?)));
        }
        _ => return None,
    };
    Some((2, Chars::of(c)))
}

fn percent(s: &[u8]) -> Option<(usize, Chars)> {
    let hex = s.strip_prefix(b"%")?.get(..2)?;
    if !hex.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    Some((3, Chars::byte(u8::try_from(number(hex, 16)?).ok()?)))
}

/// A space in a form's body.
fn plus(s: &[u8]) -> Option<(usize, Chars)> {
    s.starts_with(b"+").then(|| (1, Chars::byte(b' ')))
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
    fn escapes_of_every_kind_are_seen_through() {
        let s = Secret::new("p", "pa\"ss'w+d \u{e9}/<K>");
        for written in [
            "pa&#34;ss&#39;w+d \u{e9}/&lt;K&gt;",
            "pa&#x22;ss&apos;w&#43;d \u{e9}&#47;&#60;K&#62;",
            r#"pa\"ss'w+d \u00e9\/<K>"#,
            "&quot;pa\\&quot;ss&#x27;w+d \\u00e9/&lt;K&gt;&quot;",
            "pa%22ss%27w%2Bd%20%C3%A9/%3cK%3e",
            r#"\u0070a\u0022ss\u0027w+d \u00E9/\u003cK\u003e"#,
        ] {
            let out = clean(&[&s], written);
            assert!(
                !out.contains("ss") && out.contains("[secret:p]"),
                "{written} {out}"
            );
        }
        let face = Secret::new("f", "a\u{1f600}b");
        assert_eq!(clean(&[&face], r"a\ud83d\ude00b"), "[secret:f]");
        for broken in [
            "\\u",
            "\\ud800x",
            "\\ud800\\u0000",
            "&#99999999;",
            "%",
            "%+1",
            "&",
            "\\",
        ] {
            assert_eq!(clean(&[&face], broken), broken);
        }
    }

    #[test]
    fn a_form_body_with_both_a_plus_and_a_space() {
        let s = Secret::new("p", "w+d x/y z");
        for written in ["w%2Bd+x%2Fy+z", "w%2bd%20x/y%20z", "w+d%20x/y%20z"] {
            assert_eq!(clean(&[&s], written), "[secret:p]", "{written}");
        }
    }

    #[test]
    fn one_escape_inside_another_is_seen_through() {
        for (value, written) in [
            ("pa&ss/9", "/login?next=%2Fcb%3Fp%3Dpa%2526ss%252F9"),
            ("w+d x", "next=p%3Dw%252Bd%2Bx"),
            ("pa\"ss9", r#"{"body":"{\"p\":\"pa\\\"ss9\"}"}"#),
            ("pa\"ss9", "?variables=%7B%22p%22%3A%22pa%5C%22ss9%22%7D"),
            ("pa&ss9", "pa&amp;amp;ss9"),
            ("pa&ss9", "h=pa%26amp%3Bss9"),
            ("pa$ss9", r"pa\$ss9"),
            ("pa&ss9", r"pa\x26ss9"),
            ("hunter22", "Basic aHVudGVyMjI"),
            ("a?>b?>c?>", "t=YT8-Yj8-Yz8-"),
        ] {
            let out = clean(&[&Secret::new("p", value)], written);
            assert!(out.contains("[secret:p]"), "{written} {out}");
        }
    }

    #[test]
    fn a_label_under_escapes_becomes_the_plain_label() {
        let user = Secret::new("my user", "sam");
        for written in [
            "?u=%5Bsecret%3Amy+user%5D",
            "?u=%5Bsecret%3Amy%20user%5D",
            "?u=[secret:my%20user]",
            "?u=sam",
        ] {
            assert_eq!(clean(&[&user], written), "?u=[secret:my user]", "{written}");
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
    fn the_start_of_a_value_left_by_a_cut_is_taken_out_too() {
        let s = Secret::new("p", "Tr0ub4\"dor");
        for (cut, end, want) in [
            ("say Tr0ub4… more", false, "say [secret:p]… more"),
            (
                "say Tr0ub4\\\"do… and Tr0u…",
                false,
                "say [secret:p]… and [secret:p]…",
            ),
            ("log Tr0ub4", true, "log [secret:p]"),
            // Too short to tell from chance, or not where a cut was.
            ("say Tr0…", false, "say Tr0…"),
            ("say Tr0ub4", false, "say Tr0ub4"),
        ] {
            assert_eq!(scrub_cut(&[&s], cut, end), want, "{cut}");
        }
        // A value with the mark of a cut in it.
        let odd = Secret::new("o", "abcdefghij\u{2026}klmn");
        assert_eq!(
            scrub_cut(&[&odd], "abcdefghij\u{2026}klm\u{2026}", false),
            "[secret:o]\u{2026}"
        );
        let spaced = Secret::new("s", "open\u{a0}sesame");
        assert_eq!(clean(&[&spaced], "say open sesame"), "say [secret:s]");
    }

    #[test]
    fn bytes_that_are_not_text_are_left_as_they_are() {
        let s = Secret::new("p", "abc");
        assert_eq!(scrub_all(&[&s], b"\xffabc\xfe"), b"\xff[secret:p]\xfe");
        assert_eq!(scrub_all(&[&Secret::new("e", "")], b"xyz"), b"xyz");
    }
}
