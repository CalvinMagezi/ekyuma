use std::borrow::Cow;
use std::cell::{Cell, Ref, RefCell};

use html5ever::interface::{ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::{Attribute, QualName, parse_document};

use crate::dom::{Document, Element, Node, NodeId, NodeKind};

struct Sink {
    nodes: RefCell<Vec<Node>>,
    quirks: Cell<QuirksMode>,
}

impl Sink {
    fn add(&self, kind: NodeKind) -> NodeId {
        let mut nodes = self.nodes.borrow_mut();
        nodes.push(Node::new(kind));
        NodeId((nodes.len() - 1) as u32)
    }

    fn detach(&self, id: NodeId) {
        let mut nodes = self.nodes.borrow_mut();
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

    fn append_node(&self, parent: NodeId, child: NodeId) {
        self.detach(child);
        let mut nodes = self.nodes.borrow_mut();
        let last = nodes[parent.0 as usize].last_child;
        nodes[child.0 as usize].parent = Some(parent);
        nodes[child.0 as usize].prev = last;
        match last {
            Some(l) => nodes[l.0 as usize].next = Some(child),
            None => nodes[parent.0 as usize].first_child = Some(child),
        }
        nodes[parent.0 as usize].last_child = Some(child);
    }

    fn insert_before(&self, sibling: NodeId, new: NodeId) {
        self.detach(new);
        let mut nodes = self.nodes.borrow_mut();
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

    /// Text next to existing text joins it, as the tree builder expects.
    fn merge_text(&self, existing: Option<NodeId>, text: &str) -> bool {
        let Some(id) = existing else { return false };
        let mut nodes = self.nodes.borrow_mut();
        if let NodeKind::Text(t) = &mut nodes[id.0 as usize].kind {
            t.push_str(text);
            true
        } else {
            false
        }
    }

    fn child_node(&self, child: NodeOrText<NodeId>) -> Option<NodeId> {
        match child {
            NodeOrText::AppendNode(n) => Some(n),
            NodeOrText::AppendText(_) => None,
        }
    }
}

impl TreeSink for Sink {
    type Handle = NodeId;
    type Output = Document;
    type ElemName<'a>
        = Ref<'a, QualName>
    where
        Self: 'a;

    fn finish(self) -> Document {
        Document {
            nodes: self.nodes.into_inner(),
            quirks: self.quirks.get() != QuirksMode::NoQuirks,
        }
    }

    fn parse_error(&self, _msg: Cow<'static, str>) {}

    fn get_document(&self) -> NodeId {
        NodeId(0)
    }

    fn set_quirks_mode(&self, mode: QuirksMode) {
        self.quirks.set(mode);
    }

    fn same_node(&self, x: &NodeId, y: &NodeId) -> bool {
        x == y
    }

    fn elem_name<'a>(&'a self, target: &'a NodeId) -> Ref<'a, QualName> {
        Ref::map(self.nodes.borrow(), |nodes| {
            match &nodes[target.0 as usize].kind {
                NodeKind::Element(e) => &e.name,
                _ => unreachable!("the tree builder asks for the name of elements only"),
            }
        })
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> NodeId {
        let template_contents = flags.template.then(|| self.add(NodeKind::Document));
        let attrs = attrs
            .into_iter()
            .map(|a| (a.name.local.to_string(), a.value.to_string()))
            .collect();
        self.add(NodeKind::Element(Element {
            name,
            attrs,
            template_contents,
        }))
    }

    fn create_comment(&self, text: StrTendril) -> NodeId {
        self.add(NodeKind::Comment(text.to_string()))
    }

    fn create_pi(&self, _target: StrTendril, _data: StrTendril) -> NodeId {
        self.add(NodeKind::ProcessingInstruction)
    }

    fn append(&self, parent: &NodeId, child: NodeOrText<NodeId>) {
        if let NodeOrText::AppendText(text) = &child {
            let last = self.nodes.borrow()[parent.0 as usize].last_child;
            if self.merge_text(last, text) {
                return;
            }
            let t = self.add(NodeKind::Text(text.to_string()));
            self.append_node(*parent, t);
        } else if let Some(n) = self.child_node(child) {
            self.append_node(*parent, n);
        }
    }

    fn append_before_sibling(&self, sibling: &NodeId, child: NodeOrText<NodeId>) {
        if let NodeOrText::AppendText(text) = &child {
            let prev = self.nodes.borrow()[sibling.0 as usize].prev;
            if self.merge_text(prev, text) {
                return;
            }
            let t = self.add(NodeKind::Text(text.to_string()));
            self.insert_before(*sibling, t);
        } else if let Some(n) = self.child_node(child) {
            self.insert_before(*sibling, n);
        }
    }

    fn append_based_on_parent_node(
        &self,
        element: &NodeId,
        prev_element: &NodeId,
        child: NodeOrText<NodeId>,
    ) {
        let has_parent = self.nodes.borrow()[element.0 as usize].parent.is_some();
        if has_parent {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(
        &self,
        name: StrTendril,
        _public: StrTendril,
        _system: StrTendril,
    ) {
        let d = self.add(NodeKind::Doctype {
            name: name.to_string(),
        });
        self.append_node(NodeId(0), d);
    }

    fn get_template_contents(&self, target: &NodeId) -> NodeId {
        match &self.nodes.borrow()[target.0 as usize].kind {
            NodeKind::Element(e) => e.template_contents.expect("a template has contents"),
            _ => unreachable!("the tree builder asks for the contents of templates only"),
        }
    }

    fn add_attrs_if_missing(&self, target: &NodeId, attrs: Vec<Attribute>) {
        let mut nodes = self.nodes.borrow_mut();
        if let NodeKind::Element(e) = &mut nodes[target.0 as usize].kind {
            for a in attrs {
                let name = a.name.local.to_string();
                if !e.attrs.iter().any(|(k, _)| *k == name) {
                    e.attrs.push((name, a.value.to_string()));
                }
            }
        }
    }

    fn remove_from_parent(&self, target: &NodeId) {
        self.detach(*target);
    }

    fn reparent_children(&self, node: &NodeId, new_parent: &NodeId) {
        let mut next = self.nodes.borrow()[node.0 as usize].first_child;
        while let Some(child) = next {
            next = self.nodes.borrow()[child.0 as usize].next;
            self.append_node(*new_parent, child);
        }
    }

    fn is_mathml_annotation_xml_integration_point(&self, _target: &NodeId) -> bool {
        false
    }
}

/// How deep elements may nest. Browsers stop near 512. The tree builder's cost grows faster than the
/// depth (8,000 nested elements take 150 ms here, 200,000 would take hours), so a hostile page is
/// refused up front instead of being parsed.
pub const MAX_DEPTH: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseError {
    TooDeep,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParseError::TooDeep => write!(f, "elements nest deeper than {MAX_DEPTH}"),
        }
    }
}

impl std::error::Error for ParseError {}

/// Elements whose end tag may be left out, so an unclosed one does not mean deeper nesting.
const IMPLIED_END: &[&str] = &[
    "p", "li", "dt", "dd", "tr", "td", "th", "option", "optgroup", "tbody", "thead", "tfoot",
    "head", "body", "html", "colgroup", "caption", "rp", "rt",
];
const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr", "frame", "basefont", "bgsound", "keygen",
];

/// A cheap upper estimate of nesting depth from the text alone, without building anything. It may
/// say a little more than the truth (script text that looks like tags), never much less.
fn estimated_depth(html: &str) -> usize {
    let b = html.as_bytes();
    let (mut depth, mut max, mut i) = (0usize, 0usize, 0usize);
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &b[i + 1..];
        if rest.starts_with(b"!--") {
            i = html[i..].find("-->").map_or(b.len(), |e| i + e + 3);
            continue;
        }
        let closing = rest.first() == Some(&b'/');
        let name_start = i + 1 + usize::from(closing);
        let name_len = b[name_start.min(b.len())..]
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || **c == b'-')
            .count();
        if name_len == 0 || !b[name_start].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let name = html[name_start..name_start + name_len].to_ascii_lowercase();
        let end = html[name_start..]
            .find('>')
            .map_or(b.len(), |e| name_start + e);
        let self_closing = !closing && b[..end].last() == Some(&b'/');
        i = end.max(i + 1);
        if closing {
            depth = depth.saturating_sub(1);
        } else if !self_closing
            && !VOID.contains(&name.as_str())
            && !IMPLIED_END.contains(&name.as_str())
        {
            depth += 1;
            max = max.max(depth);
        }
    }
    max
}

/// Parse HTML text the way a browser does, including the repairs for broken markup. Any input that
/// is not absurdly deep produces some document.
pub fn parse_html(html: &str) -> Result<Document, ParseError> {
    if estimated_depth(html) > MAX_DEPTH {
        return Err(ParseError::TooDeep);
    }
    let sink = Sink {
        nodes: RefCell::new(vec![Node::new(NodeKind::Document)]),
        quirks: Cell::new(QuirksMode::NoQuirks),
    };
    Ok(parse_document(sink, Default::default()).one(html))
}
