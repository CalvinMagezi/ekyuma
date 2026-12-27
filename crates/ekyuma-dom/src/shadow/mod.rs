//! Shadow trees. A host's shadow tree is kept beside the page's own tree, as a fragment the host
//! points to, so that scripts see the two apart as they do in a browser. What shows the page, or
//! lets an agent act on it, reads [`Document::composed`].

mod scope;

use crate::{Document, EditError, NodeId, NodeKind};

/// The elements a shadow tree may be put on, besides custom ones (whose names have a `-`).
const HOSTS: [&str; 18] = [
    "article",
    "aside",
    "blockquote",
    "body",
    "div",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "main",
    "nav",
    "p",
    "section",
    "span",
];

impl Document {
    /// Give `host` a shadow tree, and return its root. A host has one at most.
    pub fn attach_shadow(&mut self, host: NodeId) -> Result<NodeId, EditError> {
        let may = self.element(host).is_some_and(|e| {
            e.namespace() == crate::Namespace::Html
                && (HOSTS.contains(&e.tag()) || e.tag().contains('-'))
        });
        if !may || self.scripted.shadows.contains_key(&host) {
            return Err(EditError::BadParent);
        }
        let root = self.create_fragment()?;
        // So that the host cannot be moved into its own shadow tree.
        self.nodes[root.0 as usize].host = Some(host);
        self.scripted.shadows.insert(host, root);
        self.revision += 1;
        Ok(root)
    }

    pub fn shadow_root(&self, host: NodeId) -> Option<NodeId> {
        self.scripted.shadows.get(&host).copied()
    }

    /// The element `root` is the shadow root of.
    pub fn shadow_host(&self, root: NodeId) -> Option<NodeId> {
        self.scripted
            .shadows
            .iter()
            .find_map(|(host, r)| (*r == root).then_some(*host))
    }

    /// The host of the shadow tree `id` was written in, on a composed page. `None` for the page's
    /// own. A form and its fields must be in the same one.
    pub fn tree_of(&self, id: NodeId) -> Option<NodeId> {
        self.scripted.trees.get(&id).copied()
    }

    /// The page as it is shown: each host holds its shadow tree, and what the host held is in the
    /// `slot` that asks for it, or nowhere. Every node keeps its number.
    pub fn composed(&self) -> Document {
        let mut page = self.clone();
        if page.scripted.shadows.is_empty() {
            return page;
        }
        // From the top down: a host inside another's shadow tree is met once that tree is in place.
        let mut ahead = vec![page.root()];
        while let Some(at) = ahead.pop() {
            if let Some(root) = page.scripted.shadows.remove(&at) {
                page.fill(at, root);
            }
            ahead.extend(page.children(at));
        }
        page.scripted.shadows.clear();
        page
    }

    /// Remember which elements are this tree's, and narrow its styles to them.
    fn settle_styles(&mut self, host: NodeId, root: NodeId) {
        let elements: Vec<NodeId> = self
            .descendants(root)
            .into_iter()
            .filter(|n| self.element(*n).is_some())
            .collect();
        for n in &elements {
            self.scripted.trees.insert(*n, host);
        }
        let adopted = self.scripted.adopted.remove(&root).unwrap_or_default();
        let sheets: Vec<NodeId> = elements
            .iter()
            .copied()
            .filter(|n| self.element(*n).is_some_and(|e| e.tag() == "style"))
            .collect();
        if sheets.is_empty() && adopted.is_empty() {
            return;
        }
        let tree = host.0;
        for n in &elements {
            self.set_attr(*n, "data-ek-in", &tree.to_string());
        }
        self.set_attr(host, "data-ek-host", &tree.to_string());
        for node in sheets {
            let now = self.sheet_text(node);
            self.scripted.sheets.remove(&node);
            // Only fails on a page at the node limit, where the sheet is then left out.
            if self
                .set_text_content(node, &scope::scope(&now, tree))
                .is_err()
            {
                self.detach(node);
            }
        }
        if !adopted.is_empty() {
            self.add_style(&scope::scope(&adopted.join("\n"), tree));
        }
    }

    fn fill(&mut self, host: NodeId, root: NodeId) {
        let light: Vec<NodeId> = self.children(host).collect();
        for child in &light {
            self.detach(*child);
        }
        self.settle_styles(host, root);
        for child in self.children(root).collect::<Vec<_>>() {
            // Only fails past the limits of a page, where the node is then left out.
            let _ = self.append_child(host, child);
        }
        let slots: Vec<NodeId> = self
            .descendants(host)
            .into_iter()
            .filter(|n| self.element(*n).is_some_and(|e| e.is_html("slot")))
            .collect();
        let mut given: Vec<Vec<NodeId>> = vec![Vec::new(); slots.len()];
        for child in light {
            let wanted = match self.kind(child) {
                NodeKind::Element(e) => e.attr("slot").unwrap_or(""),
                NodeKind::Text(_) => "",
                _ => continue,
            };
            let slot = slots
                .iter()
                .position(|s| self.attr(*s, "name").unwrap_or("") == wanted);
            if let Some(i) = slot {
                given[i].push(child);
            }
        }
        for (slot, children) in slots.into_iter().zip(given) {
            // A slot nothing asks for keeps what was written in it.
            if children.is_empty() {
                continue;
            }
            for fallback in self.children(slot).collect::<Vec<_>>() {
                self.detach(fallback);
            }
            for child in children {
                let _ = self.append_child(slot, child);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::parse_html;

    #[test]
    fn the_shown_page_has_shadow_trees_with_light_children_in_their_slots() {
        let mut doc =
            parse_html("<body><x-a id=h><b slot=title>T</b>body<i slot=none>lost</i></x-a></body>")
                .unwrap();
        let host = doc.element_by_id("h").unwrap();
        let root = doc.attach_shadow(host).unwrap();
        doc.set_inner_html(
            root,
            "<h1><slot name=title>no title</slot></h1><p><slot>empty</slot></p><slot name=x>kept</slot>",
        )
        .unwrap();
        assert!(doc.attach_shadow(host).is_err());
        assert_eq!(doc.shadow_host(root), Some(host));
        assert_eq!(doc.text_content(host), "Tbodylost");

        let shown = doc.composed();
        assert_eq!(
            shown.inner_html(host),
            "<h1><slot name=\"title\"><b slot=\"title\">T</b></slot></h1><p><slot>body</slot></p><slot name=\"x\">kept</slot>"
        );
    }
}
