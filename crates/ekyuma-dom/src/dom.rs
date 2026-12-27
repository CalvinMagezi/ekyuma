use crate::sheets::Scripted;
use html5ever::QualName;
use html5ever::{local_name, ns};
use url::Url;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct NodeId(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Namespace {
    Html,
    Svg,
    MathMl,
    Other,
}

#[derive(Clone, Debug)]
pub struct Element {
    pub(crate) name: QualName,
    pub(crate) attrs: Vec<(String, String)>,
    pub(crate) template_contents: Option<NodeId>,
}

impl Element {
    /// The lowercase local name, `div` for `<DIV>`.
    pub fn tag(&self) -> &str {
        &self.name.local
    }

    pub fn namespace(&self) -> Namespace {
        if self.name.ns == ns!(html) {
            Namespace::Html
        } else if self.name.ns == ns!(svg) {
            Namespace::Svg
        } else if self.name.ns == ns!(mathml) {
            Namespace::MathMl
        } else {
            Namespace::Other
        }
    }

    pub fn is_html(&self, tag: &str) -> bool {
        self.namespace() == Namespace::Html && self.tag() == tag
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn has_attr(&self, name: &str) -> bool {
        self.attrs.iter().any(|(k, _)| k == name)
    }

    pub fn attrs(&self) -> impl Iterator<Item = (&str, &str)> {
        self.attrs.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    pub(crate) fn is_script_like(&self) -> bool {
        self.namespace() == Namespace::Html
            && (self.name.local == local_name!("script")
                || self.name.local == local_name!("style")
                || self.name.local == local_name!("noscript"))
    }
}

#[derive(Clone, Debug)]
pub enum NodeKind {
    Document,
    Doctype { name: String },
    Element(Element),
    Text(String),
    Comment(String),
    ProcessingInstruction,
}

#[derive(Clone, Debug)]
pub(crate) struct Node {
    pub(crate) parent: Option<NodeId>,
    pub(crate) first_child: Option<NodeId>,
    pub(crate) last_child: Option<NodeId>,
    pub(crate) prev: Option<NodeId>,
    pub(crate) next: Option<NodeId>,
    pub(crate) kind: NodeKind,
    /// The `<template>` whose contents this is. It has no parent, but it is not loose either: a
    /// template must not end up inside its own contents.
    pub(crate) host: Option<NodeId>,
}

impl Node {
    pub(crate) fn new(kind: NodeKind) -> Self {
        Self {
            parent: None,
            first_child: None,
            last_child: None,
            prev: None,
            next: None,
            kind,
            host: None,
        }
    }
}

/// A parsed page. Node 0 is always the document.
#[derive(Clone, Debug)]
pub struct Document {
    pub(crate) nodes: Vec<Node>,
    pub(crate) quirks: bool,
    pub(crate) revision: u64,
    /// Boxed, so that a page with none costs a document one word.
    pub(crate) scripted: Box<Scripted>,
}

impl Document {
    pub fn root(&self) -> NodeId {
        NodeId(0)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Goes up with every change to the tree, an attribute or a text, so that something worked out
    /// from the page knows when to work it out again.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// True when the page had no doctype or an old one and the parser used quirks rules.
    pub fn quirks_mode(&self) -> bool {
        self.quirks
    }

    fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0 as usize]
    }

    pub fn kind(&self, id: NodeId) -> &NodeKind {
        &self.node(id).kind
    }

    pub fn element(&self, id: NodeId) -> Option<&Element> {
        match &self.node(id).kind {
            NodeKind::Element(e) => Some(e),
            _ => None,
        }
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent
    }

    pub fn first_child(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).first_child
    }

    pub fn next_sibling(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).next
    }

    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.node(id).first_child, move |c| self.node(*c).next)
    }

    /// The fragment holding what is inside a `<template>`, which is not among its children.
    pub fn template_contents(&self, id: NodeId) -> Option<NodeId> {
        self.element(id).and_then(|e| e.template_contents)
    }

    /// Whether `id` is a fragment: a loose holder of nodes, such as a template's contents.
    pub fn is_fragment(&self, id: NodeId) -> bool {
        id != self.root()
            && matches!(self.node(id).kind, NodeKind::Document)
            && !self.scripted.documents.contains(&id)
    }

    /// Every node under `id` and inside any template under it.
    pub fn descendants_and_templates(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut roots = vec![id];
        while let Some(root) = roots.pop() {
            let here = std::iter::once(root).chain(self.descendants(root));
            roots.extend(here.filter_map(|n| self.template_contents(n)));
            out.extend(self.descendants(root));
        }
        out
    }

    /// Every node under `id`, in document order, not including `id`. Iterative, so a page nested
    /// a hundred thousand deep cannot overflow the stack.
    pub fn descendants(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.children(id).collect::<Vec<_>>();
        stack.reverse();
        while let Some(n) = stack.pop() {
            out.push(n);
            let before = stack.len();
            stack.extend(self.children(n));
            stack[before..].reverse();
        }
        out
    }

    pub fn tag(&self, id: NodeId) -> Option<&str> {
        self.element(id).map(Element::tag)
    }

    pub fn attr(&self, id: NodeId, name: &str) -> Option<&str> {
        self.element(id).and_then(|e| e.attr(name))
    }

    /// The first element with this `id` attribute.
    pub fn element_by_id(&self, wanted: &str) -> Option<NodeId> {
        self.descendants(self.root())
            .into_iter()
            .find(|n| self.attr(*n, "id") == Some(wanted))
    }

    pub fn elements_by_tag(&self, tag: &str) -> Vec<NodeId> {
        self.descendants(self.root())
            .into_iter()
            .filter(|n| self.element(*n).is_some_and(|e| e.is_html(tag)))
            .collect()
    }

    /// What relative addresses on this document resolve against: its first `<base href>`, or else
    /// `url`, the document's own address. Only an `http` or `https` base counts.
    pub fn base_url(&self, url: &Url) -> Url {
        self.elements_by_tag("base")
            .into_iter()
            .find_map(|n| self.attr(n, "href"))
            .and_then(|href| url.join(href.trim()).ok())
            .filter(|base| matches!(base.scheme(), "http" | "https"))
            .unwrap_or_else(|| url.clone())
    }

    /// The text of the subtree, without script, style or comments. Whitespace is kept as the page
    /// wrote it; the snapshot layer collapses it.
    pub fn text_content(&self, id: NodeId) -> String {
        let mut out = String::new();
        self.collect_text(id, &mut out);
        out
    }

    fn collect_text(&self, id: NodeId, out: &mut String) {
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            match &self.node(n).kind {
                NodeKind::Text(t) => out.push_str(t),
                NodeKind::Element(e) if e.is_script_like() && n != id => {}
                _ => {
                    let before = stack.len();
                    stack.extend(self.children(n));
                    stack[before..].reverse();
                }
            }
        }
    }

    /// The document title, trimmed and with runs of whitespace collapsed.
    pub fn title(&self) -> Option<String> {
        let t = self
            .elements_by_tag("title")
            .into_iter()
            .next()
            .map(|n| self.text_content(n))?;
        let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
        (!t.is_empty()).then_some(t)
    }
}
