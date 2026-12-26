//! The page as the drawing engine is given it. Small stand-ins for what a browser paints from
//! internal state and the engine does not paint yet.

use ekyuma_dom::Document;

/// Grey, like a browser's field hint.
const HINT_STYLE: &str = "color:#757575";

pub(crate) fn html(document: &Document) -> String {
    let mut doc = document.clone();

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

    // A closed `select` shows one option: the last one marked, or the first.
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
