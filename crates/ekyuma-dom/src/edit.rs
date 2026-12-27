//! Changing a parsed page: the list operations the tree builder and page scripts share, and the
//! checked, public edit methods on [`Document`].
//!
//! Page code is hostile, so every public edit is checked: no cycles, no text under text, a node cap
//! and a depth cap. The tree builder uses the unchecked list operations only, because it keeps its
//! own invariants.

use std::fmt;

use html5ever::tendril::TendrilSink;
use html5ever::{LocalName, QualName, ns, parse_fragment};

use crate::dom::{Document, Element, Namespace, Node, NodeId, NodeKind};
use crate::parse::{MAX_DEPTH, new_sink};

/// How many nodes a document may hold, scripts included. A page that wants more is refused the
/// next node, not crashed.
pub const MAX_NODES: usize = 500_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditError {
    /// The node would become its own ancestor.
    Cycle,
    /// The parent cannot hold children (text, comment, doctype) or the child cannot be moved
    /// (the document itself).
    BadParent,
    /// The reference node is not a child of the parent.
    NotAChild,
    TooManyNodes,
    TooDeep,
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::Cycle => write!(f, "a node cannot contain itself"),
            EditError::BadParent => write!(f, "that node cannot hold children"),
            EditError::NotAChild => write!(f, "the reference is not a child of the parent"),
            EditError::TooManyNodes => write!(f, "the page holds more than {MAX_NODES} nodes"),
            EditError::TooDeep => write!(f, "elements nest deeper than {MAX_DEPTH}"),
        }
    }
}

impl std::error::Error for EditError {}

pub(crate) fn detach(nodes: &mut [Node], id: NodeId) {
    let (parent, prev, next) = {
        let n = &mut nodes[id.0 as usize];
        (n.parent.take(), n.prev.take(), n.next.take())
    };
    match next {
        Some(nx) => nodes[nx.0 as usize].prev = prev,
        None => {
            if let Some(p) = parent {
                nodes[p.0 as usize].last_child = prev;
            }
        }
    }
    match prev {
        Some(pv) => nodes[pv.0 as usize].next = next,
        None => {
            if let Some(p) = parent {
                nodes[p.0 as usize].first_child = next;
            }
        }
    }
}

pub(crate) fn append(nodes: &mut [Node], parent: NodeId, child: NodeId) {
    detach(nodes, child);
    let last = nodes[parent.0 as usize].last_child;
    nodes[child.0 as usize].parent = Some(parent);
    nodes[child.0 as usize].prev = last;
    match last {
        Some(l) => nodes[l.0 as usize].next = Some(child),
        None => nodes[parent.0 as usize].first_child = Some(child),
    }
    nodes[parent.0 as usize].last_child = Some(child);
}

pub(crate) fn insert_before(nodes: &mut [Node], sibling: NodeId, new: NodeId) {
    detach(nodes, new);
    let parent = nodes[sibling.0 as usize].parent;
    let prev = nodes[sibling.0 as usize].prev;
    nodes[new.0 as usize].parent = parent;
    nodes[new.0 as usize].next = Some(sibling);
    nodes[new.0 as usize].prev = prev;
    nodes[sibling.0 as usize].prev = Some(new);
    match prev {
        Some(pv) => nodes[pv.0 as usize].next = Some(new),
        None => {
            if let Some(p) = parent {
                nodes[p.0 as usize].first_child = Some(new);
            }
        }
    }
}

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr", "frame", "basefont", "bgsound", "keygen",
];
const RAW_TEXT: &[&str] = &[
    "style",
    "script",
    "xmp",
    "iframe",
    "noembed",
    "noframes",
    "plaintext",
    "noscript",
];

/// Whether the text in `tag` is written as it is. A `noscript` holds text only where scripts run,
/// which is in the page: anywhere else, such as a document a sanitizer reads into, what it holds is
/// written escaped, so that reading it again makes no new element.
fn holds_raw_text(tag: &str, in_page: bool) -> bool {
    RAW_TEXT.contains(&tag) && (in_page || tag != "noscript")
}

fn escape(s: &str, attr: bool, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            '"' if attr => out.push_str("&quot;"),
            // In attributes too: markup that is read a second time must not find a tag in one.
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
}

impl Document {
    fn push(&mut self, kind: NodeKind) -> Result<NodeId, EditError> {
        if self.nodes.len() >= MAX_NODES {
            return Err(EditError::TooManyNodes);
        }
        self.nodes.push(Node::new(kind));
        Ok(NodeId((self.nodes.len() - 1) as u32))
    }

    /// A new, unattached HTML element. The tag is lowercased, as `document.createElement` does.
    pub fn create_element(&mut self, tag: &str) -> Result<NodeId, EditError> {
        let name = QualName::new(None, ns!(html), LocalName::from(tag.to_ascii_lowercase()));
        let template_contents = if tag.eq_ignore_ascii_case("template") {
            Some(self.push(NodeKind::Document)?)
        } else {
            None
        };
        self.push_element(Element {
            name,
            attrs: Vec::new(),
            template_contents,
        })
    }

    /// A new, unattached element of another vocabulary, whose names keep their case.
    pub fn create_element_ns(&mut self, tag: &str, ns: Namespace) -> Result<NodeId, EditError> {
        let ns = match ns {
            Namespace::Svg => ns!(svg),
            Namespace::MathMl => ns!(mathml),
            Namespace::Html | Namespace::Other => return self.create_element(tag),
        };
        self.push_element(Element {
            name: QualName::new(None, ns, LocalName::from(tag)),
            attrs: Vec::new(),
            template_contents: None,
        })
    }

    fn push_element(&mut self, element: Element) -> Result<NodeId, EditError> {
        let contents = element.template_contents;
        let id = self.push(NodeKind::Element(element))?;
        if let Some(c) = contents {
            self.nodes[c.0 as usize].host = Some(id);
        }
        Ok(id)
    }

    /// A new, empty `DocumentFragment`.
    pub fn create_fragment(&mut self) -> Result<NodeId, EditError> {
        self.push(NodeKind::Document)
    }

    /// A new, empty document beside the page's own, as `createHTMLDocument` starts with. Nothing in
    /// it is part of the page until it is moved there.
    pub fn create_document(&mut self) -> Result<NodeId, EditError> {
        let id = self.push(NodeKind::Document)?;
        self.scripted.documents.insert(id);
        Ok(id)
    }

    /// `DOMParser`: the whole of `html` read as a document of its own, with scripting off.
    pub fn parse_document_beside(&mut self, html: &str) -> Result<NodeId, EditError> {
        if crate::parse::estimated_depth(html) > MAX_DEPTH {
            return Err(EditError::TooDeep);
        }
        let parsed = crate::parse::parse_inert(html);
        if self.nodes.len() + parsed.nodes.len() > MAX_NODES {
            return Err(EditError::TooManyNodes);
        }
        let kids: Vec<NodeId> = parsed.children(parsed.root()).collect();
        if 1 + kids.iter().map(|k| parsed.height_of(*k)).max().unwrap_or(0) > MAX_DEPTH {
            return Err(EditError::TooDeep);
        }
        let document = self.create_document()?;
        for k in kids {
            let copy = self.graft(&parsed, k)?;
            append(&mut self.nodes, document, copy);
        }
        self.revision += 1;
        Ok(document)
    }

    /// Whether any document has been made beside the page's own.
    pub fn has_beside(&self) -> bool {
        !self.scripted.documents.is_empty()
    }

    /// Whether `id` is in a document beside the page's own.
    pub fn is_beside(&self, id: NodeId) -> bool {
        self.has_beside() && self.scripted.documents.contains(&self.top_of(id))
    }

    /// Whether `id` is connected to a document beside the page's own: in its tree, not merely in the
    /// contents of a template there.
    pub fn is_connected_beside(&self, id: NodeId) -> bool {
        if !self.has_beside() {
            return false;
        }
        let mut at = id;
        while let Some(up) = self.nodes[at.0 as usize].parent {
            at = up;
        }
        self.scripted.documents.contains(&at)
    }

    /// The top of the tree `id` is in, counting out through any templates.
    pub fn top_of(&self, id: NodeId) -> NodeId {
        let mut at = id;
        while let Some(up) = self.nodes[at.0 as usize]
            .parent
            .or(self.nodes[at.0 as usize].host)
        {
            at = up;
        }
        at
    }

    pub fn create_text(&mut self, text: &str) -> Result<NodeId, EditError> {
        self.push(NodeKind::Text(text.to_string()))
    }

    pub fn create_comment(&mut self, text: &str) -> Result<NodeId, EditError> {
        self.push(NodeKind::Comment(text.to_string()))
    }

    pub fn last_child(&self, id: NodeId) -> Option<NodeId> {
        self.nodes[id.0 as usize].last_child
    }

    pub fn previous_sibling(&self, id: NodeId) -> Option<NodeId> {
        self.nodes[id.0 as usize].prev
    }

    fn can_hold_children(&self, id: NodeId) -> bool {
        matches!(
            self.nodes[id.0 as usize].kind,
            NodeKind::Document | NodeKind::Element(_)
        )
    }

    /// How far down `id` is, counting out through any templates it is inside.
    fn depth_of(&self, id: NodeId) -> usize {
        let mut depth = 0;
        let mut at = id;
        loop {
            let node = &self.nodes[at.0 as usize];
            let Some(up) = node.parent.or(node.host) else {
                return depth;
            };
            depth += 1;
            at = up;
        }
    }

    fn height_of(&self, id: NodeId) -> usize {
        let (mut max, mut stack) = (0usize, vec![(id, 0usize)]);
        while let Some((n, d)) = stack.pop() {
            max = max.max(d);
            stack.extend(self.children(n).map(|c| (c, d + 1)));
            stack.extend(self.template_contents(n).map(|c| (c, d + 1)));
        }
        max
    }

    fn check_insert(&self, parent: NodeId, child: NodeId) -> Result<(), EditError> {
        let document = child == self.root() || self.scripted.documents.contains(&child);
        if !self.can_hold_children(parent) || document {
            return Err(EditError::BadParent);
        }
        let mut at = Some(parent);
        while let Some(a) = at {
            if a == child {
                return Err(EditError::Cycle);
            }
            let node = &self.nodes[a.0 as usize];
            at = node.parent.or(node.host);
        }
        if self.depth_of(parent) + 1 + self.height_of(child) > MAX_DEPTH {
            return Err(EditError::TooDeep);
        }
        Ok(())
    }

    /// Put `child` last under `parent`, moving it if it is already somewhere.
    pub fn append_child(&mut self, parent: NodeId, child: NodeId) -> Result<(), EditError> {
        if self.is_fragment(child) {
            return self.insert_fragment(parent, child, None);
        }
        self.check_insert(parent, child)?;
        append(&mut self.nodes, parent, child);
        self.revision += 1;
        Ok(())
    }

    /// Put `child` under `parent` before `reference`, or last when `reference` is `None`.
    pub fn insert_before(
        &mut self,
        parent: NodeId,
        child: NodeId,
        reference: Option<NodeId>,
    ) -> Result<(), EditError> {
        let Some(reference) = reference else {
            return self.append_child(parent, child);
        };
        if self.nodes[reference.0 as usize].parent != Some(parent) {
            return Err(EditError::NotAChild);
        }
        if reference == child {
            return Ok(());
        }
        if self.is_fragment(child) {
            return self.insert_fragment(parent, child, Some(reference));
        }
        self.check_insert(parent, child)?;
        insert_before(&mut self.nodes, reference, child);
        self.revision += 1;
        Ok(())
    }

    /// Inserting a fragment moves what is in it, all or nothing.
    fn insert_fragment(
        &mut self,
        parent: NodeId,
        fragment: NodeId,
        reference: Option<NodeId>,
    ) -> Result<(), EditError> {
        self.check_insert(parent, fragment)?;
        let kids: Vec<NodeId> = self.children(fragment).collect();
        for k in &kids {
            self.check_insert(parent, *k)?;
        }
        for k in kids {
            match reference {
                Some(r) => insert_before(&mut self.nodes, r, k),
                None => append(&mut self.nodes, parent, k),
            }
        }
        self.revision += 1;
        Ok(())
    }

    /// Take a node out of the tree. Its subtree goes with it and stays addressable.
    pub fn detach(&mut self, id: NodeId) {
        if id != self.root() {
            detach(&mut self.nodes, id);
            self.revision += 1;
        }
    }

    /// HTML folds the case of attribute names; other vocabularies (`viewBox`) keep it.
    fn attr_name(&self, id: NodeId, name: &str) -> String {
        match self.element(id) {
            Some(e) if e.namespace() != Namespace::Html => name.to_owned(),
            _ => name.to_ascii_lowercase(),
        }
    }

    pub fn set_attr(&mut self, id: NodeId, name: &str, value: &str) {
        let name = self.attr_name(id, name);
        self.revision += 1;
        if let NodeKind::Element(e) = &mut self.nodes[id.0 as usize].kind {
            match e.attrs.iter_mut().find(|(k, _)| *k == name) {
                Some((_, v)) => *v = value.to_string(),
                None => e.attrs.push((name, value.to_string())),
            }
        }
    }

    pub fn remove_attr(&mut self, id: NodeId, name: &str) {
        let name = self.attr_name(id, name);
        self.revision += 1;
        if let NodeKind::Element(e) = &mut self.nodes[id.0 as usize].kind {
            e.attrs.retain(|(k, _)| *k != name);
        }
    }

    /// Set the data of a text or comment node.
    pub fn set_data(&mut self, id: NodeId, data: &str) {
        self.revision += 1;
        match &mut self.nodes[id.0 as usize].kind {
            NodeKind::Text(t) | NodeKind::Comment(t) => *t = data.to_string(),
            _ => {}
        }
    }

    /// The data of a text or comment node.
    pub fn data(&self, id: NodeId) -> Option<&str> {
        match &self.nodes[id.0 as usize].kind {
            NodeKind::Text(t) | NodeKind::Comment(t) => Some(t),
            _ => None,
        }
    }

    fn clear_children(&mut self, id: NodeId) {
        while let Some(c) = self.nodes[id.0 as usize].first_child {
            detach(&mut self.nodes, c);
        }
    }

    /// `textContent = ...`: replace all children with one text node (none when empty).
    pub fn set_text_content(&mut self, id: NodeId, text: &str) -> Result<(), EditError> {
        if matches!(
            self.nodes[id.0 as usize].kind,
            NodeKind::Text(_) | NodeKind::Comment(_)
        ) {
            self.set_data(id, text);
            return Ok(());
        }
        if !self.can_hold_children(id) {
            return Err(EditError::BadParent);
        }
        self.revision += 1;
        self.clear_children(id);
        if !text.is_empty() {
            let t = self.create_text(text)?;
            append(&mut self.nodes, id, t);
        }
        Ok(())
    }

    /// Copy a node, and its subtree when `deep`. The copy has no parent.
    pub fn clone_node(&mut self, id: NodeId, deep: bool) -> Result<NodeId, EditError> {
        let (top, contents) = self.copy_one(id)?;
        if deep {
            let mut stack = vec![(id, top)];
            stack.extend(contents);
            while let Some((from, to)) = stack.pop() {
                let kids: Vec<NodeId> = self.children(from).collect();
                for k in kids {
                    let (kc, contents) = self.copy_one(k)?;
                    append(&mut self.nodes, to, kc);
                    stack.push((k, kc));
                    stack.extend(contents);
                }
            }
        }
        Ok(top)
    }

    /// A copy of one node, with the template contents still to be filled from and to.
    fn copy_one(&mut self, id: NodeId) -> Result<(NodeId, Option<(NodeId, NodeId)>), EditError> {
        match self.nodes[id.0 as usize].kind.clone() {
            NodeKind::Element(mut e) => {
                let mut contents = None;
                if let Some(from) = e.template_contents {
                    let to = self.push(NodeKind::Document)?;
                    e.template_contents = Some(to);
                    contents = Some((from, to));
                }
                Ok((self.push_element(e)?, contents))
            }
            kind => Ok((self.push(kind)?, None)),
        }
    }

    /// `innerHTML = ...`: parse `html` as a fragment in the context of this element and replace
    /// its children with the result.
    pub fn set_inner_html(&mut self, id: NodeId, html: &str) -> Result<(), EditError> {
        self.set_inner_html_as(id, html, false)
    }

    /// `set_inner_html`, as `inner_html_as` reads `beside`.
    pub fn set_inner_html_as(
        &mut self,
        id: NodeId,
        html: &str,
        beside: bool,
    ) -> Result<(), EditError> {
        // A shadow root reads markup as its host would.
        let Some(el) = self.element(self.shadow_host(id).unwrap_or(id)) else {
            return Err(EditError::BadParent);
        };
        if crate::parse::estimated_depth(html) > MAX_DEPTH {
            return Err(EditError::TooDeep);
        }
        let context = el.name.clone();
        let into = match self.shadow_host(id) {
            Some(_) => id,
            None => el.template_contents.unwrap_or(id),
        };
        // A document beside the page runs no script, so `noscript` holds elements there.
        let mut opts = html5ever::ParseOpts::default();
        opts.tree_builder.scripting_enabled = !beside && !self.is_beside(id);
        let parsed = parse_fragment(new_sink(), opts, context, Vec::new(), false).one(html);
        // The fragment parser puts everything under one `html` element child of the document.
        let Some(root) = parsed
            .children(parsed.root())
            .find(|c| parsed.element(*c).is_some())
        else {
            self.clear_children(into);
            self.revision += 1;
            return Ok(());
        };
        if self.nodes.len() + parsed.nodes.len() > MAX_NODES {
            return Err(EditError::TooManyNodes);
        }
        let kids: Vec<NodeId> = parsed.children(root).collect();
        if self.depth_of(into) + 1 + kids.iter().map(|k| parsed.height_of(*k)).max().unwrap_or(0)
            > MAX_DEPTH
        {
            return Err(EditError::TooDeep);
        }
        self.revision += 1;
        self.clear_children(into);
        for k in kids {
            let copy = self.graft(&parsed, k)?;
            append(&mut self.nodes, into, copy);
        }
        Ok(())
    }

    /// Copy a subtree out of another document into this one, unattached.
    fn graft(&mut self, from: &Document, root: NodeId) -> Result<NodeId, EditError> {
        let (top, contents) = self.graft_one(from, root)?;
        let mut stack = vec![(root, top)];
        stack.extend(contents);
        while let Some((src, dst)) = stack.pop() {
            for k in from.children(src) {
                let (kc, contents) = self.graft_one(from, k)?;
                append(&mut self.nodes, dst, kc);
                stack.push((k, kc));
                stack.extend(contents);
            }
        }
        Ok(top)
    }

    fn graft_one(
        &mut self,
        from: &Document,
        id: NodeId,
    ) -> Result<(NodeId, Option<(NodeId, NodeId)>), EditError> {
        match &from.nodes[id.0 as usize].kind {
            NodeKind::Element(e) => {
                let mut contents = None;
                let template_contents = match e.template_contents {
                    Some(src) => {
                        let dst = self.push(NodeKind::Document)?;
                        contents = Some((src, dst));
                        Some(dst)
                    }
                    None => None,
                };
                let element = Element {
                    name: e.name.clone(),
                    attrs: e.attrs.clone(),
                    template_contents,
                };
                Ok((self.push_element(element)?, contents))
            }
            k => Ok((self.push(k.clone())?, None)),
        }
    }

    /// The HTML of the children of `id`, as `innerHTML` returns it.
    pub fn inner_html(&self, id: NodeId) -> String {
        self.inner_html_as(id, false)
    }

    /// `inner_html`, where `beside` says that a node in no tree belongs to a document beside the
    /// page.
    pub fn inner_html_as(&self, id: NodeId, beside: bool) -> String {
        let mut out = String::new();
        let in_page = !beside && !self.is_beside(id);
        let raw = self
            .element(id)
            .is_some_and(|e| holds_raw_text(e.tag(), in_page));
        for c in self.children(self.template_contents(id).unwrap_or(id)) {
            self.serialize(c, raw, in_page, &mut out);
        }
        out
    }

    /// The HTML of `id` itself and its subtree, as `outerHTML` returns it.
    pub fn outer_html(&self, id: NodeId) -> String {
        self.outer_html_as(id, false)
    }

    /// `outer_html`, as `inner_html_as` does it.
    pub fn outer_html_as(&self, id: NodeId, beside: bool) -> String {
        let mut out = String::new();
        self.serialize(id, false, !beside && !self.is_beside(id), &mut out);
        out
    }

    fn serialize(&self, root: NodeId, raw_parent: bool, in_page: bool, out: &mut String) {
        enum Step {
            Open(NodeId, bool),
            Close(NodeId),
        }
        let mut stack = vec![Step::Open(root, raw_parent)];
        while let Some(step) = stack.pop() {
            match step {
                Step::Close(n) => {
                    if let Some(e) = self.element(n) {
                        out.push_str("</");
                        out.push_str(e.tag());
                        out.push('>');
                    }
                }
                Step::Open(n, raw) => match &self.nodes[n.0 as usize].kind {
                    NodeKind::Text(t) => {
                        if raw {
                            out.push_str(t);
                        } else {
                            escape(t, false, out);
                        }
                    }
                    NodeKind::Comment(t) => {
                        out.push_str("<!--");
                        out.push_str(t);
                        out.push_str("-->");
                    }
                    NodeKind::Doctype { name } => {
                        out.push_str("<!DOCTYPE ");
                        out.push_str(name);
                        out.push('>');
                    }
                    NodeKind::ProcessingInstruction => {}
                    NodeKind::Document => {
                        let kids: Vec<_> = self.children(n).collect();
                        stack.extend(kids.into_iter().rev().map(|k| Step::Open(k, false)));
                    }
                    NodeKind::Element(e) => {
                        out.push('<');
                        out.push_str(e.tag());
                        for (k, v) in e.attrs() {
                            out.push(' ');
                            out.push_str(k);
                            out.push_str("=\"");
                            escape(v, true, out);
                            out.push('"');
                        }
                        out.push('>');
                        let void =
                            e.namespace() == crate::dom::Namespace::Html && VOID.contains(&e.tag());
                        if !void {
                            stack.push(Step::Close(n));
                            let raw_kids = e.namespace() == crate::dom::Namespace::Html
                                && holds_raw_text(e.tag(), in_page);
                            let inside = e.template_contents.unwrap_or(n);
                            let kids: Vec<_> = self.children(inside).collect();
                            stack.extend(kids.into_iter().rev().map(|k| Step::Open(k, raw_kids)));
                        }
                    }
                },
            }
        }
    }
}

#[cfg(test)]
mod tests;
