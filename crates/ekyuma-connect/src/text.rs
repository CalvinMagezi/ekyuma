use encoding_rs::Encoding;

/// Turn response bytes into text. The charset comes from the `Content-Type` header, then a byte
/// order mark, and otherwise the page is UTF-8. A `<meta charset>` in the page is not read yet
/// (`docs/techdebt/meta-charset.md`). Bytes that do not fit become U+FFFD, never an error.
pub fn decode(bytes: &[u8], content_type: Option<&str>) -> String {
    let from_header = content_type.and_then(charset);
    let (enc, body) = match Encoding::for_bom(bytes) {
        Some((enc, len)) => (enc, &bytes[len..]),
        None => (from_header.unwrap_or(encoding_rs::UTF_8), bytes),
    };
    enc.decode_without_bom_handling(body).0.into_owned()
}

/// The character set a `Content-Type` names, if it is one that is known.
pub(crate) fn charset(content_type: &str) -> Option<&'static Encoding> {
    charset_param(content_type).and_then(|label| Encoding::for_label(label.as_bytes()))
}

fn charset_param(content_type: &str) -> Option<String> {
    content_type.split(';').skip(1).find_map(|p| {
        let (k, v) = p.split_once('=')?;
        k.trim()
            .eq_ignore_ascii_case("charset")
            .then(|| v.trim().trim_matches('"').to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_charset_wins_over_the_default() {
        let latin1 = [0x63, 0x61, 0x66, 0xE9];
        assert_eq!(
            decode(&latin1, Some("text/html; charset=ISO-8859-1")),
            "café"
        );
        assert_eq!(decode(&latin1, Some("text/html")), "caf\u{fffd}");
    }

    #[test]
    fn a_byte_order_mark_beats_the_header() {
        let mut b = vec![0xEF, 0xBB, 0xBF];
        b.extend_from_slice("héllo".as_bytes());
        assert_eq!(decode(&b, Some("text/html; charset=windows-1252")), "héllo");
    }

    #[test]
    fn unknown_labels_fall_back_to_utf8() {
        assert_eq!(
            decode("ok".as_bytes(), Some("text/html; charset=nonsense")),
            "ok"
        );
    }
}
