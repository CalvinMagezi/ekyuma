//! What a thing is called: the words a person would read on it.

use ekyuma_dom::{Element, NodeId, NodeKind};

use crate::build::{Ctx, clip, collapse, hidden, skipped_tag};

/// Elements that start on a line of their own, so their words are apart from their neighbours'.
pub(crate) fn is_block(tag: &str) -> bool {
    matches!(
        tag,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "br"
            | "caption"
            | "dd"
            | "details"
            | "dialog"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hr"
            | "legend"
            | "li"
            | "main"
            | "nav"
            | "ol"
            | "option"
            | "p"
            | "pre"
            | "section"
            | "summary"
            | "table"
            | "tbody"
            | "td"
            | "tfoot"
            | "th"
            | "thead"
            | "tr"
            | "ul"
    )
}

/// The words shown inside `id`: what is hidden is left out, a picture gives its description, and
/// with `skip_fields` a field's own content is not part of its label.
pub(crate) fn words(cx: &Ctx, id: NodeId, skip_fields: bool) -> String {
    let mut out = String::new();
    // A picture asked about itself answers with its description.
    match cx.doc.tag(id) {
        Some("img") => {
            out.push_str(cx.doc.attr(id, "alt").unwrap_or_default());
        }
        Some("svg") if svg_title(cx, id).is_some() => {
            out.push_str(&svg_title(cx, id).unwrap_or_default());
        }
        _ => gather(cx, id, cx.unseen(id), skip_fields, 0, &mut out),
    }
    clip(cx.overrides.whole, collapse(&out))
}

/// Past this much text a name is cut anyway.
const ENOUGH: usize = 4_000;

fn gather(cx: &Ctx, id: NodeId, unseen: bool, skip_fields: bool, depth: usize, out: &mut String) {
    for c in cx.doc.children(id) {
        if out.len() > ENOUGH || depth > 200 {
            return;
        }
        match cx.doc.kind(c) {
            NodeKind::Text(t) => out.push_str(t),
            NodeKind::Element(e) => {
                if hidden(e) || skipped_tag(e.tag()) || (!unseen && cx.unseen(c)) {
                    continue;
                }
                if skip_fields && matches!(e.tag(), "select" | "textarea") {
                    continue;
                }
                if e.tag() == "svg" {
                    if let Some(title) = svg_title(cx, c) {
                        out.push(' ');
                        out.push_str(&title);
                        out.push(' ');
                    }
                    continue;
                }
                let apart = is_block(e.tag()) || e.tag() == "img";
                if apart {
                    out.push(' ');
                }
                if e.tag() == "img" {
                    out.push_str(e.attr("alt").unwrap_or_default());
                }
                gather(cx, c, unseen, skip_fields, depth + 1, out);
                if apart {
                    out.push(' ');
                }
            }
            _ => {}
        }
    }
}

fn svg_title(cx: &Ctx, svg: NodeId) -> Option<String> {
    cx.doc
        .children(svg)
        .find(|c| cx.doc.tag(*c) == Some("title"))
        .map(|t| collapse(&cx.doc.text_content(t)))
        .filter(|t| !t.is_empty())
}

fn labelled_by(cx: &Ctx, e: &Element) -> Option<String> {
    let ids = e.attr("aria-labelledby")?;
    let text: Vec<String> = ids
        .split_whitespace()
        .filter_map(|i| cx.by_id(i))
        .map(|n| collapse(&cx.doc.text_content(n)))
        .filter(|t| !t.is_empty())
        .collect();
    (!text.is_empty()).then(|| clip(cx.overrides.whole, text.join(" ")))
}

/// The name the page gives outright, with `aria-label` or `aria-labelledby`.
pub(crate) fn given(cx: &Ctx, e: &Element) -> Option<String> {
    e.attr("aria-label")
        .map(collapse)
        .filter(|s| !s.is_empty())
        .map(|s| clip(cx.overrides.whole, s))
        .or_else(|| labelled_by(cx, e))
}

fn label_for(cx: &Ctx, id: NodeId, e: &Element) -> Option<String> {
    if let Some(i) = e.attr("id") {
        for l in cx.labels_of(i) {
            let t = words(cx, *l, true);
            if !t.is_empty() {
                return Some(t);
            }
        }
    }
    let mut p = cx.doc.parent(id);
    while let Some(n) = p {
        if cx.doc.element(n).is_some_and(|x| x.is_html("label")) {
            let t = words(cx, n, true);
            return (!t.is_empty()).then_some(t);
        }
        p = cx.doc.parent(n);
    }
    None
}

pub(crate) fn name_of(cx: &Ctx, id: NodeId, e: &Element) -> String {
    if let Some(a) = given(cx, e) {
        return a;
    }
    let control = matches!(e.tag(), "input" | "select" | "textarea");
    if control && let Some(l) = label_for(cx, id, e) {
        return l;
    }
    let fallback = if control {
        e.attr("placeholder")
            .or_else(|| e.attr("title"))
            .or_else(|| e.attr("name"))
    } else if e.tag() == "img" {
        e.attr("alt")
    } else {
        e.attr("title")
    };
    let content = if control || e.tag() == "img" {
        String::new()
    } else {
        words(cx, id, false)
    };
    if !content.is_empty() {
        return content;
    }
    clip(
        cx.overrides.whole,
        fallback.map(collapse).unwrap_or_default(),
    )
}

/// The longest hint given. A longer one is left out, never cut: a cut secret is one the scrubber
/// would no longer know.
const MAX_HINT: usize = 40;

/// What tells a nameless control apart: its `id`, else its first class.
pub(crate) fn hint(e: &Element) -> Option<String> {
    e.attr("id")
        .or_else(|| e.attr("data-testid"))
        .or_else(|| e.attr("class").and_then(|c| c.split_whitespace().next()))
        .map(collapse)
        .filter(|h| {
            !h.is_empty() && h.chars().count() <= MAX_HINT && !h.chars().any(char::is_control)
        })
}
