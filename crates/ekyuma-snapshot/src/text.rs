//! All the words a page has in view, whole. A snapshot cuts long runs to keep its size down, which
//! is right for reading a page and wrong for asking whether it says something.

use ekyuma_dom::{Document, Element, NodeId, NodeKind};

use crate::Styled;
use crate::build::is_placed;

/// The text in view under `<body>`: inline pieces run together as they are written, blocks are
/// set apart. With it what stands for a picture or a button (`alt`, `aria-label`, a button's
/// value, an empty field's hint). What fields hold is not part of it, nor the choices of a list.
pub fn shown_text(doc: &Document, styled: Option<&Styled>) -> String {
    let body = doc
        .elements_by_tag("body")
        .first()
        .copied()
        .unwrap_or_else(|| doc.root());
    let mut out = String::new();
    // By hand, so that a page nested very deeply cannot exhaust the stack. `None` ends a block.
    let mut left: Vec<Option<NodeId>> = vec![Some(body)];
    while let Some(next) = left.pop() {
        let Some(id) = next else {
            out.push(' ');
            continue;
        };
        if styled.is_some_and(|s| s.hidden.contains(&id)) {
            continue;
        }
        match doc.kind(id) {
            NodeKind::Text(t) => out.push_str(t),
            NodeKind::Element(e) => {
                let skipped = matches!(
                    e.tag(),
                    "script" | "style" | "noscript" | "template" | "iframe" | "object" | "embed"
                );
                if skipped || !is_placed(doc, id) {
                    continue;
                }
                apart(&mut out, stands_for(doc, id, e));
                if matches!(e.tag(), "select" | "textarea" | "option") {
                    continue;
                }
                if is_block(e.tag()) {
                    out.push(' ');
                    left.push(None);
                }
                let folded = styled.is_some() && e.is_html("details") && !e.has_attr("open");
                let children: Vec<NodeId> = doc
                    .children(id)
                    .filter(|c| !folded || !matches!(doc.kind(*c), NodeKind::Text(_)))
                    .collect();
                left.extend(children.into_iter().rev().map(Some));
            }
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn apart(out: &mut String, words: [Option<&str>; 2]) {
    for w in words.into_iter().flatten() {
        out.push(' ');
        out.push_str(w);
        out.push(' ');
    }
}

fn stands_for<'a>(doc: &Document, id: NodeId, e: &'a Element) -> [Option<&'a str>; 2] {
    let label = e.attr("aria-label");
    let other = match e.tag() {
        "img" => e.attr("alt"),
        "input" => {
            let kind = e.attr("type").unwrap_or("text").to_ascii_lowercase();
            match kind.as_str() {
                "button" | "submit" | "reset" => e.attr("value"),
                "hidden" => None,
                _ if e.attr("value").unwrap_or("").is_empty() => e.attr("placeholder"),
                _ => None,
            }
        }
        "textarea" if doc.text_content(id).is_empty() => e.attr("placeholder"),
        _ => None,
    };
    [label, other]
}

fn is_block(tag: &str) -> bool {
    matches!(
        tag,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "body"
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
            | "li"
            | "main"
            | "nav"
            | "ol"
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
