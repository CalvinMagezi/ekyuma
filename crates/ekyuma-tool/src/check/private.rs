//! What may go into a saved check, which is a file meant to be kept with an app and passed on.
//! What the run typed is swapped for made-up words, and nothing is written that carries a login,
//! an email address, a long number, a key, or part of what was typed.
//!
//! This reads shapes. It cannot know that a word on a page is a person's name.

use ekyuma_net::{looks_like_token, sensitive_name};

use crate::server::Live;

/// The most digits of a number that is taken to be a quantity, not something about a person.
const SHORT_NUMBER: usize = 3;
/// The fewest digits, with their separators, that read as a phone, account or card number.
const LONG_NUMBER: usize = 5;

/// What was typed, what stands for it in the file, and what may stay as it is.
#[derive(Default)]
pub(super) struct Screen {
    swaps: Vec<(String, String)>,
    keep: Vec<String>,
    /// Passwords and logins, which may not be in the file in any shape.
    secrets: Vec<String>,
    /// Pieces of what was typed that name someone on their own.
    parts: Vec<String>,
}

fn digits_only(text: &str) -> bool {
    text.chars().any(|c| c.is_ascii_digit())
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || " +-().,/".contains(c))
}

fn digits(text: &str) -> usize {
    text.chars().filter(char::is_ascii_digit).count()
}

/// Something of the same kind as `value` that says nothing about anyone.
fn made_up(value: &str, n: usize) -> String {
    if value.contains('@') {
        return format!("person{n}@example.com");
    }
    if value.starts_with("http://") || value.starts_with("https://") {
        return format!("https://example.com/{n}");
    }
    if digits_only(value) {
        // The same layout, so that a form that wants one still takes it.
        let number: Vec<char> = n.to_string().chars().rev().collect();
        let mut at = 0;
        let mut out: Vec<char> = value
            .chars()
            .rev()
            .map(|c| {
                if !c.is_ascii_digit() {
                    return c;
                }
                let digit = number.get(at).copied().unwrap_or('0');
                at += 1;
                digit
            })
            .collect();
        out.reverse();
        return out.into_iter().collect();
    }
    format!("sample {n}")
}

/// Words of little account, that are not part of anyone.
const PLAIN: &[&str] = &[
    "and", "are", "but", "for", "from", "has", "have", "not", "our", "that", "the", "this", "was",
    "will", "with", "you", "your",
];

/// The words of a typed value that could name someone on their own: those of a sentence or a
/// name, and those before the `@` of an email address.
pub(super) fn pieces(value: &str) -> Vec<String> {
    let value = value.trim();
    let part = value.split_once('@').map_or(value, |(account, _)| account);
    let words: Vec<String> = part
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3)
        .map(str::to_lowercase)
        .filter(|w| !PLAIN.contains(&w.as_str()))
        .collect();
    // One word typed by itself is matched whole.
    if words.len() == 1 && words[0].len() == value.len() {
        return Vec::new();
    }
    words
}

/// Whether `text` has `word` among its words.
pub(super) fn says(text: &str, word: &str) -> bool {
    found(text, word).is_some()
}

/// `text` in small letters, each with where its letter stands. One letter can lower to two.
fn lowered(text: &str) -> Vec<(char, usize, usize)> {
    text.char_indices()
        .flat_map(|(at, c)| {
            let end = at + c.len_utf8();
            c.to_lowercase().map(move |low| (low, at, end))
        })
        .collect()
}

/// Where `needle` stands as whole words in `text`, letters of either case alike.
fn found(text: &str, needle: &str) -> Option<(usize, usize)> {
    let wanted: Vec<char> = lowered(needle).into_iter().map(|c| c.0).collect();
    let chars = lowered(text);
    let len = wanted.len();
    if len == 0 || len > chars.len() {
        return None;
    }
    (0..=chars.len() - len).find_map(|start| {
        let end = start + len;
        let here = &chars[start..end];
        let matches = here.iter().zip(&wanted).all(|(c, &w)| c.0 == w);
        let opens = start == 0 || !chars[start - 1].0.is_alphanumeric();
        let closes = end == chars.len() || !chars[end].0.is_alphanumeric();
        (matches && opens && closes).then(|| (here[0].1, here[len - 1].2))
    })
}

/// Whether `text` has `needle` anywhere in it, letters of either case alike.
fn within(text: &str, needle: &str) -> bool {
    let low = |t: &str| lowered(t).into_iter().map(|c| c.0).collect::<String>();
    low(text).contains(&low(needle))
}

/// `text` with what an address encodes written out, however many times over it was encoded.
pub(super) fn decoded(text: &str) -> String {
    let mut out = text.to_owned();
    for _ in 0..3 {
        let bytes = out.as_bytes();
        let mut read = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            let hex = |at: usize| bytes.get(at).and_then(|b| char::from(*b).to_digit(16));
            match (bytes[i], hex(i + 1), hex(i + 2)) {
                (b'%', Some(high), Some(low)) => {
                    read.push((high * 16 + low) as u8);
                    i += 3;
                }
                (byte, ..) => {
                    read.push(byte);
                    i += 1;
                }
            }
        }
        let next = String::from_utf8_lossy(&read).into_owned();
        if next == out {
            break;
        }
        out = next;
    }
    out
}

/// Whether `text` gives a value to something whose name says it is a credential.
fn credential(text: &str) -> bool {
    text.split(|c: char| "?&#;/ \"'".contains(c))
        .filter_map(|part| part.split_once('='))
        .any(|(name, value)| !value.is_empty() && sensitive_name(name))
}

/// The shortest typed value that is looked for inside other words too.
const GLUED: usize = 5;

/// A stand-in that no page holds and that none of the looks below take for anything.
fn mark(i: usize) -> String {
    let letter = |n: usize| char::from(b'a' + (n % 26) as u8);
    format!("\u{1}{}{}\u{1}", letter(i / 26), letter(i))
}

impl Screen {
    pub fn new(keep: &[String]) -> Self {
        Self {
            keep: keep.iter().filter(|k| !k.is_empty()).cloned().collect(),
            ..Self::default()
        }
    }

    fn kept(&self, value: &str) -> bool {
        self.keep.iter().any(|k| k.eq_ignore_ascii_case(value))
    }

    /// Take note of something the run typed, and give what the file says instead. `secret` is a
    /// password box or a value that holds a login, neither of which is ever kept. `own` are
    /// words of it that the page had already said.
    pub fn typed(&mut self, value: &str, secret: bool, own: &[String]) -> String {
        let trimmed = value.trim();
        let short = trimmed.chars().count() < SHORT_NUMBER
            || (digits_only(trimmed) && digits(trimmed) <= SHORT_NUMBER);
        if trimmed.is_empty() || (!secret && (short || self.kept(trimmed))) {
            return value.to_owned();
        }
        if secret && !self.secrets.iter().any(|v| v == trimmed) {
            self.secrets.push(trimmed.to_owned());
        }
        if let Some((_, to)) = self.swaps.iter().find(|(from, _)| from == trimmed) {
            return to.clone();
        }
        let to = made_up(trimmed, self.swaps.len() + 1);
        self.swaps.push((trimmed.to_owned(), to.clone()));
        // Longest first, so that a value inside another is not swapped first.
        self.swaps
            .sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
        let theirs = |word: &String| secret || !own.contains(word);
        self.parts
            .extend(pieces(trimmed).into_iter().filter(theirs));
        to
    }

    /// `text` as the file may say it, or why it may not.
    pub fn clean(&self, s: &Live, text: &str) -> Result<String, &'static str> {
        let mut out = text.to_owned();
        let mut back = Vec::new();
        let swaps = self.swaps.iter().map(|(a, b)| (a, b.clone()));
        let keeps = self.keep.iter().map(|k| (k, k.clone()));
        for (from, to) in swaps.chain(keeps) {
            while let Some((start, end)) = found(&out, from) {
                let mark = mark(back.len());
                out.replace_range(start..end, &mark);
                back.push((mark, to.clone()));
            }
        }
        // As written, and as an address would read.
        let read = decoded(&out);
        for text in [out.as_str(), read.as_str()] {
            if s.scrub(text) != text {
                return Err("a login or an account name");
            }
            if let Some(why) = looks_private(text) {
                return Err(why);
            }
            if credential(text) {
                return Err("a credential");
            }
            if self.parts.iter().any(|p| found(text, p).is_some()) {
                return Err("part of what was typed");
            }
        }
        // What was swapped above is gone, so anything still here is glued or encoded.
        let mut left = self.swaps.iter().filter(|(from, _)| !self.kept(from));
        if left.any(|(from, _)| {
            found(&read, from).is_some() || (from.chars().count() >= GLUED && within(&read, from))
        }) || self.secrets.iter().any(|v| within(&read, v))
        {
            return Err("part of what was typed");
        }
        for (mark, to) in back.into_iter().rev() {
            out = out.replace(&mark, &to);
        }
        Ok(out)
    }
}

fn email(word: &str) -> bool {
    let word = word.trim_matches(|c: char| !c.is_alphanumeric());
    let Some((account, host)) = word.split_once('@') else {
        return false;
    };
    // The domains set aside for examples name nobody.
    let example = ["example.com", "example.org", "example.net"]
        .iter()
        .any(|d| host.eq_ignore_ascii_case(d));
    !account.is_empty() && host.contains('.') && !example
}

fn long_number(text: &str) -> bool {
    let mut run = 0;
    for c in text.chars() {
        if c.is_ascii_digit() {
            run += 1;
            if run >= LONG_NUMBER {
                return true;
            }
        } else if !" -().,/+".contains(c) {
            run = 0;
        }
    }
    false
}

fn token(word: &str) -> bool {
    word.split(|c: char| "/?&=#:\"'<>[]{}|".contains(c))
        .any(looks_like_token)
}

/// What about `text` reads as belonging to someone.
pub(super) fn looks_private(text: &str) -> Option<&'static str> {
    if text.split_whitespace().any(email) {
        Some("an email address")
    } else if text.split_whitespace().any(token) {
        Some("what looks like a key or an id")
    } else if long_number(text) {
        Some("a long number")
    } else {
        None
    }
}

/// Whether a host name carries something of someone's: an account or an id before the domain.
pub(super) fn private_host_label(label: &str) -> bool {
    looks_like_token(label) || long_number(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn made_up_values_keep_their_kind() {
        assert_eq!(made_up("jane@doe.example", 2), "person2@example.com");
        assert_eq!(made_up("+999 123 456789", 3), "+000 000 000003");
        assert_eq!(made_up("Jane Doe", 1), "sample 1");
    }

    #[test]
    fn private_shapes_are_seen_and_ordinary_words_are_not() {
        for text in [
            "Signed in as jane@doe.example",
            "Call +999 123 456789",
            "Account 0012-3456",
            "a1b2c3d4e5f6a7b8c9d0e1f2", // gitleaks:allow (made up)
        ] {
            assert!(looks_private(text).is_some(), "{text}");
        }
        for text in [
            "Add to cart",
            "Page 2 of 10",
            "person1@example.com",
            "2 left",
        ] {
            assert_eq!(looks_private(text), None, "{text}");
        }
    }

    #[test]
    fn what_an_address_hides_is_read() {
        assert_eq!(decoded("a%2540b"), "a@b");
        assert!(credential(&decoded("/a?next=%2Freset%3Ftoken%3DXy7")));
        assert!(credential("/#/cb?access_token=Xy7"));
        assert!(!credential("/list?page=2"));
    }

    #[test]
    fn a_letter_that_lowers_to_two_is_still_found() {
        assert_eq!(found("Hi \u{130}pek", "\u{130}pek"), Some((3, 8)));
    }

    #[test]
    fn the_words_of_a_typed_value_are_held_back() {
        assert_eq!(pieces("jane doe"), ["jane", "doe"]);
        assert_eq!(pieces("jane.doe@personal.example"), ["jane", "doe"]);
        assert_eq!(pieces("buy the milk"), ["buy", "milk"]);
        assert!(pieces("milk").is_empty());
    }

    #[test]
    fn a_value_is_found_as_words_only() {
        assert_eq!(found("Delete Milk now", "milk"), Some((7, 11)));
        assert_eq!(found("milkshake", "milk"), None);
    }
}
