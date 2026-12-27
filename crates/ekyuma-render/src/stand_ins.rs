//! Parts of a page a browser draws from its own knowledge and the drawing engine leaves empty:
//! form controls, progress bars and SVG icons kept in a sprite. Each is said again, in the copy
//! that is drawn, as something the engine can draw.

use ekyuma_dom::{Document, NodeId};

/// On a field whose own width is not a text field's, the width a browser would give it.
pub(crate) const WIDTH_HINT: &str = "data-ek-width";

/// Grey, like a browser's field hint.
pub(crate) const HINT_STYLE: &str = "color:#757575";

const BLUE: &str = "#0075ff";
const GREEN: &str = "#107c10";

const FILE_BUTTON: &str = "width:auto;align-self:flex-start;background:#e9e9ed;color:#000;\
    border:1px solid #767676;border-radius:3px;padding:1px 6px;height:auto;\
    font:13.3333px/normal Arial,sans-serif";

pub(crate) fn apply(doc: &mut Document) {
    sprites(doc);
    controls(doc);
    bars(doc);
    empty_areas(doc);
}

/// `<use href="#id">` often names a symbol in another `<svg>` of the page, such as a hidden sheet
/// of icons. Each `<svg>` is drawn on its own, so it is given its own copy.
fn sprites(doc: &mut Document) {
    /// How many symbols one page may have copied, so that symbols naming symbols cannot grow
    /// the page without end.
    const MOST: usize = 2_000;
    let mut copied = 0;
    // Not `elements_by_tag`, which finds HTML elements only.
    let svgs: Vec<NodeId> = doc
        .descendants(doc.root())
        .into_iter()
        .filter(|id| doc.tag(*id) == Some("svg"))
        .collect();
    for svg in svgs {
        let mut wanted: Vec<NodeId> = doc.descendants(svg);
        while let Some(used) = wanted.pop() {
            if doc.tag(used) != Some("use") || copied >= MOST {
                continue;
            }
            let Some(name) = doc
                .attr(used, "href")
                .or_else(|| doc.attr(used, "xlink:href"))
                .and_then(|href| href.strip_prefix('#'))
                .map(str::to_owned)
            else {
                continue;
            };
            let inside = doc.descendants(svg);
            if inside.iter().any(|id| doc.attr(*id, "id") == Some(&name)) {
                continue;
            }
            let Some(symbol) = doc.element_by_id(&name) else {
                continue;
            };
            // Only fails on a page already at the node limit, which then keeps a bare icon.
            let Ok(defs) = doc.create_element("defs") else {
                return;
            };
            let Ok(copy) = doc.clone_node(symbol, true) else {
                return;
            };
            if doc.append_child(defs, copy).is_ok() && doc.append_child(svg, defs).is_ok() {
                copied += 1;
                wanted.extend(doc.descendants(copy));
            }
        }
    }
}

fn controls(doc: &mut Document) {
    for input in doc.elements_by_tag("input") {
        let kind = doc
            .attr(input, "type")
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let value = doc.attr(input, "value").unwrap_or_default().to_owned();
        match kind.as_str() {
            "submit" | "reset" if doc.attr(input, "value").is_none() => {
                let label = if kind == "submit" { "Submit" } else { "Reset" };
                doc.set_attr(input, "value", label);
            }
            "file" => {
                // Drawn as a browser's own button, not as the page draws its other buttons.
                doc.set_attr(input, "type", "button");
                doc.set_attr(input, "value", "Choose File");
                add_style(doc, input, FILE_BUTTON);
            }
            "date" | "time" | "datetime-local" | "month" | "week" => {
                let empty = value.is_empty();
                doc.set_attr(input, "type", "text");
                let width = if kind == "time" { "99" } else { "121" };
                doc.set_attr(input, WIDTH_HINT, width);
                if empty {
                    let hint = match kind.as_str() {
                        "time" => "--:--",
                        "month" => "month",
                        "week" => "week",
                        _ => "yyyy-mm-dd",
                    };
                    doc.set_attr(input, "value", hint);
                    add_style(doc, input, HINT_STYLE);
                }
            }
            "color" => {
                let colour = if is_hex_colour(&value) {
                    value.as_str()
                } else {
                    "#000000"
                };
                // The swatch fills what is inside the field's padding.
                let style = format!(
                    "background-image:linear-gradient({colour},{colour});\
                     background-origin:content-box;background-clip:content-box,border-box"
                );
                add_style(doc, input, &style);
            }
            "range" => {
                let min = number(doc, input, "min").unwrap_or(0.0);
                let max = number(doc, input, "max").unwrap_or(100.0);
                let at = number(doc, input, "value").unwrap_or((min + max) / 2.0);
                let share = share(at - min, max - min);
                // A track, filled as far as the value.
                let style = format!(
                    "background-image:linear-gradient(to right,{BLUE} {share}%,#d0d0d7 {share}%);\
                     background-size:100% 6px;background-position:center;\
                     background-repeat:no-repeat"
                );
                add_style(doc, input, &style);
            }
            _ => {}
        }
    }
}

/// `progress` and `meter`: their bar, and none of the words written for browsers without them.
fn bars(doc: &mut Document) {
    for (tag, colour) in [("progress", BLUE), ("meter", GREEN)] {
        for bar in doc.elements_by_tag(tag) {
            for child in doc.children(bar).collect::<Vec<_>>() {
                doc.detach(child);
            }
            let Some(value) = number(doc, bar, "value") else {
                continue;
            };
            let min = match tag {
                "meter" => number(doc, bar, "min").unwrap_or(0.0),
                _ => 0.0,
            };
            let max = number(doc, bar, "max").unwrap_or(1.0);
            let share = share(value - min, max - min);
            let style = format!(
                "background-image:linear-gradient(to right,{colour} {share}%,transparent {share}%)"
            );
            add_style(doc, bar, &style);
        }
    }
}

/// An empty `textarea` shows its hint.
fn empty_areas(doc: &mut Document) {
    for area in doc.elements_by_tag("textarea") {
        let Some(hint) = doc.attr(area, "placeholder").map(str::to_owned) else {
            continue;
        };
        if !hint.is_empty()
            && doc.text_content(area).is_empty()
            && doc.set_text_content(area, &hint).is_ok()
        {
            add_style(doc, area, HINT_STYLE);
        }
    }
}

pub(crate) fn add_style(doc: &mut Document, id: NodeId, style: &str) {
    let style = match doc.attr(id, "style") {
        Some(written) => format!("{written};{style}"),
        None => style.to_owned(),
    };
    doc.set_attr(id, "style", &style);
}

fn number(doc: &Document, id: NodeId, name: &str) -> Option<f64> {
    doc.attr(id, name)?
        .trim()
        .parse()
        .ok()
        .filter(|n: &f64| n.is_finite())
}

/// `part` of `whole`, as a percentage from 0 to 100.
fn share(part: f64, whole: f64) -> f64 {
    if whole > 0.0 {
        (part / whole * 100.0).clamp(0.0, 100.0).round()
    } else {
        0.0
    }
}

/// A page's value goes into a style, so only the one form a colour field takes is let through.
fn is_hex_colour(value: &str) -> bool {
    value.len() == 7 && value.starts_with('#') && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
}
