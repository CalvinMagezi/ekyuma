//! The page as the drawing engine is given it. Small stand-ins for what a browser paints from
//! internal state and the engine does not paint yet.

use ekyuma_dom::Document;

/// Grey, like a browser's field hint.
const HINT_STYLE: &str = "color:#757575";

pub(crate) fn html(document: &Document) -> String {
    let mut doc = document.clone();

    // A `select` with nothing marked shows its first option.
    for select in doc.elements_by_tag("select") {
        let options: Vec<_> = doc
            .descendants(select)
            .into_iter()
            .filter(|o| doc.tag(*o) == Some("option"))
            .collect();
        if let Some(first) = options.first()
            && !options.iter().any(|o| doc.attr(*o, "selected").is_some())
        {
            doc.set_attr(*first, "selected", "");
        }
    }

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
        let style = match doc.attr(input, "style") {
            Some(s) => format!("{s};{HINT_STYLE}"),
            None => HINT_STYLE.to_owned(),
        };
        // A password field would draw the hint as dots.
        doc.set_attr(input, "type", "text");
        doc.set_attr(input, "value", &hint);
        doc.set_attr(input, "style", &style);
    }

    doc.outer_html(doc.root())
}
