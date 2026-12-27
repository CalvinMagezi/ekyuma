//! All the words a page has in view, whole. A snapshot cuts long runs to keep its size down, which
//! is right for reading a page and wrong for asking whether it says something.

use ekyuma_dom::{Document, NodeId, NodeKind};

use crate::Styled;
use crate::build::is_placed;

/// The text in view under `<body>`, one space between pieces. What fields hold is not part of it,
/// nor are the choices of a list.
pub fn shown_text(doc: &Document, styled: Option<&Styled>) -> String {
    let body = doc
        .elements_by_tag("body")
        .first()
        .copied()
        .unwrap_or_else(|| doc.root());
    let mut out = Vec::new();
    // By hand, so that a page nested very deeply cannot exhaust the stack.
    let mut left: Vec<NodeId> = vec![body];
    while let Some(id) = left.pop() {
        if styled.is_some_and(|s| s.hidden.contains(&id)) {
            continue;
        }
        match doc.kind(id) {
            NodeKind::Text(t) => out.extend(t.split_whitespace().map(str::to_owned)),
            NodeKind::Element(e) => {
                let field = matches!(e.tag(), "select" | "textarea" | "option");
                let skipped = matches!(
                    e.tag(),
                    "script" | "style" | "noscript" | "template" | "iframe" | "object" | "embed"
                );
                if field || skipped || !is_placed(doc, id) {
                    continue;
                }
                let folded = styled.is_some() && e.is_html("details") && !e.has_attr("open");
                let children: Vec<NodeId> = doc
                    .children(id)
                    .filter(|c| !folded || !matches!(doc.kind(*c), NodeKind::Text(_)))
                    .collect();
                left.extend(children.into_iter().rev());
            }
            _ => {}
        }
    }
    out.join(" ")
}
