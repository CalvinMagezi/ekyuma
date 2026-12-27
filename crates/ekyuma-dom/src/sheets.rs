//! Style rules that scripts wrote through the CSS object model. They apply to the page without
//! being part of its tree: a `style` element's text stays as written while its sheet has moved on,
//! and a sheet made by a script is in no element at all. Whatever styles or draws the page asks for
//! [`Document::for_style`] first.

use std::collections::BTreeMap;

use crate::{Document, NodeId};

/// What scripts have added beside the tree: the sheets they wrote and the shadow trees they made.
#[derive(Clone, Debug, Default)]
pub(crate) struct Scripted {
    pub(crate) sheets: BTreeMap<NodeId, Sheet>,
    /// The sheets the document, and each shadow root, has adopted.
    pub(crate) adopted: BTreeMap<NodeId, Vec<String>>,
    pub(crate) shadows: BTreeMap<NodeId, NodeId>,
    /// The roots of the documents a script made or parsed beside the page.
    pub(crate) documents: std::collections::BTreeSet<NodeId>,
    /// On a composed page, the host of the shadow tree each element was written in.
    pub(crate) trees: BTreeMap<NodeId, NodeId>,
    /// Bytes of style text held in `sheets` and `adopted`.
    held: usize,
}

/// A `style` element's rules once a script has changed them.
#[derive(Clone, Debug)]
pub(crate) struct Sheet {
    /// The element's text when the rules were taken from it. New text makes a new sheet.
    source: String,
    rules: Vec<String>,
}

fn size(rules: &[String]) -> usize {
    rules.iter().map(String::len).sum()
}

impl Document {
    /// Bytes of style text scripts have handed over that the page still holds.
    pub fn scripted_style_bytes(&self) -> usize {
        self.scripted.held
    }

    /// The rules `node`'s sheet now holds, in place of what its text says.
    pub fn set_sheet(&mut self, node: NodeId, rules: Vec<String>) {
        let source = self.text_content(node);
        self.scripted.held += size(&rules);
        if let Some(old) = self.scripted.sheets.insert(node, Sheet { source, rules }) {
            self.scripted.held -= size(&old.rules);
        }
        self.revision += 1;
    }

    /// Put one rule into a sheet that [`Document::set_sheet`] began, at `index` or at the end.
    pub fn insert_sheet_rule(&mut self, node: NodeId, index: usize, rule: String) {
        if let Some(sheet) = self.scripted.sheets.get_mut(&node) {
            let at = index.min(sheet.rules.len());
            self.scripted.held += rule.len();
            sheet.rules.insert(at, rule);
            self.revision += 1;
        }
    }

    /// Take one rule out of a sheet that [`Document::set_sheet`] began.
    pub fn delete_sheet_rule(&mut self, node: NodeId, index: usize) {
        if let Some(sheet) = self.scripted.sheets.get_mut(&node)
            && index < sheet.rules.len()
        {
            self.scripted.held -= sheet.rules.remove(index).len();
            self.revision += 1;
        }
    }

    /// The text of the sheets `owner` (the document's root, or a shadow root) has adopted, which
    /// come after its own.
    pub fn set_adopted_sheets(&mut self, owner: NodeId, css: Vec<String>) {
        self.scripted.held += size(&css);
        if let Some(old) = self.scripted.adopted.insert(owner, css) {
            self.scripted.held -= size(&old);
        }
        self.revision += 1;
    }

    /// What `node`, a `style` element, says now.
    pub(crate) fn sheet_text(&self, node: NodeId) -> String {
        let written = self.text_content(node);
        match self.scripted.sheets.get(&node) {
            Some(sheet) if written == sheet.source => sheet.rules.join("\n"),
            _ => written,
        }
    }

    /// A `style` element of `css` at the end of the head.
    pub(crate) fn add_style(&mut self, css: &str) {
        let head = self.elements_by_tag("head").first().copied();
        let into = head.or_else(|| self.elements_by_tag("html").first().copied());
        if let Some(into) = into
            && let Ok(style) = self.create_element("style")
            && self.set_text_content(style, css).is_ok()
        {
            let _ = self.append_child(into, style);
        }
    }

    /// A copy whose `style` elements say what applies now, for whatever reads styles from the tree.
    /// It is for styling and drawing only: the page's own tree does not change.
    pub fn for_style(&self) -> Document {
        let mut copy = self.clone();
        for node in self.scripted.sheets.keys() {
            let now = self.sheet_text(*node);
            if now != self.text_content(*node) {
                // Only fails on a page already at the node limit, which keeps its text.
                let _ = copy.set_text_content(*node, &now);
            }
        }
        if let Some(css) = self.scripted.adopted.get(&self.root())
            && !css.is_empty()
        {
            copy.add_style(&css.join("\n"));
        }
        copy
    }
}

#[cfg(test)]
mod tests {
    use crate::parse_html;

    #[test]
    fn a_sheet_applies_until_its_element_is_given_new_text() {
        let mut doc = parse_html("<style>a{}</style><body></body>").unwrap();
        let style = doc.elements_by_tag("style")[0];
        doc.set_sheet(style, vec!["a{}".to_owned()]);
        doc.insert_sheet_rule(style, 9, "b{}".to_owned());
        doc.delete_sheet_rule(style, 0);
        assert_eq!(doc.text_content(style), "a{}");
        assert_eq!(doc.for_style().text_content(style), "b{}");

        doc.set_text_content(style, "c{}").unwrap();
        assert_eq!(doc.for_style().text_content(style), "c{}");
    }

    #[test]
    fn an_adopted_sheet_is_styled_and_is_not_in_the_page() {
        let mut doc = parse_html("<body><p>x</p></body>").unwrap();
        doc.set_adopted_sheets(doc.root(), vec!["p{display:none}".to_owned()]);
        assert!(doc.elements_by_tag("style").is_empty());
        let styled = doc.for_style();
        let style = styled.elements_by_tag("style")[0];
        assert_eq!(styled.text_content(style), "p{display:none}");
    }
}
