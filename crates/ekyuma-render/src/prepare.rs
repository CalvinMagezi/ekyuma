//! The page as the drawing engine is given it. Small stand-ins for what a browser paints from
//! internal state and the engine does not paint yet.

use ekyuma_dom::Document;

use crate::stand_ins::{self, HINT_STYLE, add_style};
use crate::{fonts, pictures};

/// A character none of the compiled-in fonts can draw: the scripts of South Asia and of Ethiopia,
/// and the rarer Chinese characters and emoji. The serif face has an empty shape for what it
/// lacks, which would leave such text out of the picture altogether, so each one is drawn as a box.
fn has_no_glyph(c: char) -> bool {
    matches!(
        u32::from(c),
        0x0900..=0x0DFF
            | 0x0E01..=0x0E7F
            | 0x1000..=0x109F
            | 0x1100..=0x11FF
            | 0x1200..=0x139F
            | 0x1780..=0x17FF
            | 0x2E80..=0x2FDF
            | 0x3040..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0x1F300..=0x1F5FF
            | 0x1F680..=0x1F6FF
            | 0x1F900..=0x1FAFF
            | 0x20000..=0x3FFFF
    ) && !fonts::packed_draws(c)
}

const BOX: char = '\u{25a1}';

/// Put a box where a character has no glyph.
fn box_the_unknown(doc: &mut Document) {
    for id in doc.descendants(doc.root()) {
        let Some(text) = doc.data(id) else {
            continue;
        };
        if text.contains(has_no_glyph) {
            let boxed: String = text
                .chars()
                .map(|c| if has_no_glyph(c) { BOX } else { c })
                .collect();
            doc.set_data(id, &boxed);
        }
    }
}

/// Whether [`readable`] would say any of a sheet differently.
pub(crate) fn needs_rewording(css: &str) -> bool {
    ["@container", ":defined", "-webkit-line-clamp"]
        .iter()
        .any(|word| css.contains(word))
}

/// A stylesheet as the engine can follow it. It answers no container query and calls no element
/// defined, so a page that lays itself out by the first, or hides custom elements until they are
/// ready by the second, would be drawn without its sidebar, or blank.
///
/// A container is taken to be as wide as the window, which is so for the one that holds an app, and
/// every element is taken to be defined.
pub(crate) fn readable(css: &str) -> String {
    let css = css
        .replace(":defined", ":not(ek-undefined)")
        // The engine knows line clamping only by its unprefixed name.
        .replace("-webkit-line-clamp", "line-clamp");
    let mut parts = css.split("@container");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        match as_media(part) {
            Some(query) => out.push_str(&query),
            None => {
                out.push_str("@container");
                out.push_str(part);
            }
        }
    }
    out
}

/// What follows `@container`, as a media query: the container's name is dropped.
fn as_media(rest: &str) -> Option<String> {
    let (prelude, body) = rest.split_once('{')?;
    if !rest.starts_with(|c: char| c.is_whitespace() || c == '(') || prelude.contains([';', '}']) {
        return None;
    }
    let mut query = prelude.trim();
    if !starts_query(query) {
        let end = query.find(|c: char| c.is_whitespace() || c == '(')?;
        let (name, after) = query.split_at(end);
        // Anything else is not a name, and this was not a rule.
        if !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
        {
            return None;
        }
        query = after.trim_start();
    }
    // The window's inline direction is across.
    let query = query.replace("inline-size", "width");
    starts_query(&query).then(|| format!("@media {query}{{{body}"))
}

fn starts_query(query: &str) -> bool {
    let negated = query
        .get(..3)
        .is_some_and(|word| word.eq_ignore_ascii_case("not"))
        && query[3..].starts_with(|c: char| c.is_whitespace() || c == '(');
    query.starts_with('(') || negated
}

/// A closed `select` shows one option: the last one marked, or the first. The rest are taken out,
/// and the one left is marked, which the engine's own styles go by.
pub(crate) fn close_selects(doc: &mut Document) {
    for select in doc.elements_by_tag("select") {
        if doc.attr(select, "multiple").is_some() {
            continue;
        }
        let options: Vec<_> = doc
            .descendants(select)
            .into_iter()
            .filter(|o| doc.tag(*o) == Some("option"))
            .collect();
        let Some(chosen) = options
            .iter()
            .rev()
            .find(|o| doc.attr(**o, "selected").is_some())
            .or(options.first())
            .copied()
        else {
            continue;
        };
        let label = doc.text_content(chosen);
        // Only fails on a page already at the node limit, which then keeps its options.
        if doc.set_text_content(chosen, &label).is_ok() {
            doc.set_attr(chosen, "selected", "");
            let rest: Vec<_> = doc.children(select).collect();
            for child in rest {
                doc.detach(child);
            }
            let _ = doc.append_child(select, chosen);
        }
    }
}

/// `width` is that of the window the page will be drawn in.
pub(crate) fn html(document: &Document, width: u32) -> String {
    let mut doc = document.for_style();

    for id in doc.elements_by_tag("style") {
        let css = doc.text_content(id);
        let said = readable(&css);
        // Only fails on a page already at the node limit, which then keeps its styles as written.
        if said != css {
            let _ = doc.set_text_content(id, &said);
        }
    }

    for id in doc.descendants(doc.root()) {
        // The drawing engine reads `noscript` as markup, where nothing else here has looked.
        if doc.tag(id) == Some("noscript") {
            doc.detach(id);
        }
        // A tiny dash on a long path costs more memory than the process has.
        if doc.attr(id, "stroke-dasharray").is_some() {
            doc.remove_attr(id, "stroke-dasharray");
        }
        if doc
            .attr(id, "style")
            .is_some_and(|s| s.to_ascii_lowercase().contains("stroke-dasharray"))
        {
            doc.remove_attr(id, "style");
        }
    }

    for id in doc.descendants(doc.root()) {
        if let Some(style) = doc.attr(id, "style")
            && style.contains("-webkit-line-clamp")
        {
            let said = readable(style);
            doc.set_attr(id, "style", &said);
        }
    }

    close_selects(&mut doc);
    box_the_unknown(&mut doc);

    // An empty field shows its hint.
    for input in doc.elements_by_tag("input") {
        let hint = match doc.attr(input, "placeholder") {
            Some(h) if !h.is_empty() => h.to_owned(),
            _ => continue,
        };
        let textual = doc.attr(input, "type").is_none_or(|t| {
            matches!(
                t.to_ascii_lowercase().as_str(),
                "" | "text" | "email" | "search" | "url" | "tel" | "number" | "password"
            )
        });
        if !textual || doc.attr(input, "value").is_some_and(|v| !v.is_empty()) {
            continue;
        }
        // A password field would draw the hint as dots.
        doc.set_attr(input, "type", "text");
        doc.set_attr(input, "value", &hint);
        add_style(&mut doc, input, HINT_STYLE);
    }

    stand_ins::apply(&mut doc);
    pictures::apply(&mut doc, width);

    doc.outer_html(doc.root())
}

#[cfg(test)]
mod tests {
    use super::readable;

    #[test]
    fn container_queries_are_asked_of_the_window() {
        for (written, read) in [
            (
                "@container app (min-width:768px){a{}}",
                "@media (min-width:768px){a{}}",
            ),
            (
                "@container(width >= 40rem){a{}}",
                "@media (width >= 40rem){a{}}",
            ),
            (
                "@container side not (min-width: 1px) {a{}}",
                "@media not (min-width: 1px){a{}}",
            ),
            ("p:defined{}", "p:not(ek-undefined){}"),
            ("p{-webkit-line-clamp:2}", "p{line-clamp:2}"),
            (
                "@container not\n(min-width: 1px){a{}}",
                "@media not\n(min-width: 1px){a{}}",
            ),
            (
                "@container (min-inline-size: 2px){a{}}",
                "@media (min-width: 2px){a{}}",
            ),
            // Not a rule at all.
            (
                "/*! @container */.x:not(.y){}",
                "/*! @container */.x:not(.y){}",
            ),
            (
                ".\\@container .menu:not(.open){}",
                ".\\@container .menu:not(.open){}",
            ),
            // Nothing to ask the window: left as written.
            ("@container card{a{}}", "@container card{a{}}"),
            ("@containerish (x){}", "@containerish (x){}"),
            (
                "a::after{content:'@container'}",
                "a::after{content:'@container'}",
            ),
        ] {
            assert_eq!(readable(written), read);
        }
    }
}
