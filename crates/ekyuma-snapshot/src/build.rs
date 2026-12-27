use std::collections::{HashMap, HashSet};

use ekyuma_dom::{Document, Element, Namespace, NodeId, NodeKind};
use ekyuma_net::display_url;
use url::Url;

use crate::{SnapNode, Snapshot};

/// A value the lane has put into a field since the page loaded.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Text(String),
    /// Typed from a labelled secret. Only the label is ever shown.
    Secret(String),
    Checked(bool),
}

/// What the page's own markup does not say yet: what the agent has typed, and what the page's
/// stylesheets keep from view.
#[derive(Debug, Default, Clone)]
pub struct Overrides {
    pub values: HashMap<NodeId, Value>,
    /// `None` when no stylesheets were applied, and the snapshot says so.
    pub styled: Option<Styled>,
    /// Keep long names, values and runs of text whole. For asking what a page says: whoever shows
    /// them blanks secrets first and cuts after.
    pub whole: bool,
}

/// What styling the page found. Hidden things are still listed, marked, so that a wrong answer
/// here costs a mark and never takes a control away from the agent.
#[derive(Debug, Default, Clone)]
pub struct Styled {
    pub hidden: HashSet<NodeId>,
    /// Stylesheets the page names that could not be had.
    pub missing: u32,
}

const MAX_TEXT: usize = 300;
const MAX_DEPTH: usize = 400;

struct Ctx<'a> {
    doc: &'a Document,
    base: Url,
    /// The document's own address: where a form with no action goes, whatever the base says.
    url: &'a Url,
    epoch: u32,
    overrides: &'a Overrides,
    refs: HashMap<String, NodeId>,
    /// How many references each hash has been given. A table of like rows gives every "Buy" button
    /// the same hash, and trying the suffixes one by one would cost the square of their number.
    same_hash: HashMap<u64, u32>,
    /// Built on the first use: looking either up by walking the page costs the square of its size.
    labels: Option<HashMap<&'a str, Vec<NodeId>>>,
    ids: Option<HashMap<&'a str, NodeId>>,
}

pub fn snapshot(doc: &Document, url: &Url, epoch: u32, overrides: &Overrides) -> Snapshot {
    let mut cx = Ctx {
        doc,
        base: doc.base_url(url),
        url,
        epoch,
        overrides,
        refs: HashMap::new(),
        same_hash: HashMap::new(),
        labels: None,
        ids: None,
    };
    let body = doc
        .elements_by_tag("body")
        .first()
        .copied()
        .unwrap_or_else(|| doc.root());
    let mut nodes = Vec::new();
    walk_children(&mut cx, body, "", 0, &mut nodes);
    merge_text(&mut nodes, overrides.whole);
    Snapshot {
        url: display_url(url),
        title: doc.title(),
        epoch,
        visibility: match &overrides.styled {
            None => "attributes-only: hidden, aria-hidden and inline display:none; stylesheets are not applied".to_owned(),
            Some(s) if s.missing == 0 => "styled: what stylesheets hide is marked hidden".to_owned(),
            Some(s) => format!(
                "styled: what stylesheets hide is marked hidden, but {} of them could not be had",
                s.missing
            ),
        },
        nodes,
        refs: cx.refs,
    }
}

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clip(whole: bool, mut s: String) -> String {
    if !whole && s.chars().count() > MAX_TEXT {
        s = s.chars().take(MAX_TEXT).collect::<String>() + "…";
    }
    s
}

pub(crate) fn hidden(e: &Element) -> bool {
    if e.has_attr("hidden")
        || e.attr("aria-hidden")
            .is_some_and(|v| v.eq_ignore_ascii_case("true"))
    {
        return true;
    }
    if e.is_html("input")
        && e.attr("type")
            .is_some_and(|t| t.eq_ignore_ascii_case("hidden"))
    {
        return true;
    }
    if e.is_html("dialog") && !e.has_attr("open") {
        return true;
    }
    if let Some(style) = e.attr("style") {
        let s: String = style
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        if s.contains("display:none") || s.contains("visibility:hidden") {
            return true;
        }
    }
    false
}

/// Whether a snapshot would show this element: nothing above it, itself included, is hidden.
pub fn is_shown(doc: &Document, id: NodeId) -> bool {
    let mut at = Some(id);
    while let Some(node) = at {
        if let Some(e) = doc.element(node)
            && (hidden(e) || skipped_tag(e.tag()))
        {
            return false;
        }
        at = doc.parent(node);
    }
    true
}

/// Like [`is_shown`], for an element a snapshot leaves out by its tag (a frame): whether the page
/// itself puts it in view.
pub fn is_placed(doc: &Document, id: NodeId) -> bool {
    doc.element(id).is_some_and(|e| !hidden(e)) && doc.parent(id).is_none_or(|p| is_shown(doc, p))
}

pub(crate) fn skipped_tag(tag: &str) -> bool {
    matches!(
        tag,
        "script"
            | "style"
            | "noscript"
            | "template"
            | "head"
            | "title"
            | "meta"
            | "link"
            | "base"
            | "iframe"
            | "object"
            | "embed"
    )
}

fn walk_children(cx: &mut Ctx, parent: NodeId, path: &str, depth: usize, out: &mut Vec<SnapNode>) {
    if depth > MAX_DEPTH {
        return;
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    let children: Vec<NodeId> = cx.doc.children(parent).collect();
    for c in children {
        match cx.doc.kind(c) {
            NodeKind::Text(t) => {
                let t = collapse(t);
                if !t.is_empty() {
                    let mut n = SnapNode::new("text", clip(cx.overrides.whole, t));
                    n.hidden = cx.unseen(parent) || cx.folded(parent);
                    out.push(n);
                }
            }
            NodeKind::Element(e) => {
                if e.namespace() != Namespace::Html && e.tag() != "svg" {
                    // Foreign content other than an svg wrapper has no meaning here.
                }
                if hidden(e) || skipped_tag(e.tag()) {
                    continue;
                }
                visit(cx, c, e, path, depth, &mut seen, out);
            }
            _ => {}
        }
    }
}

impl Ctx<'_> {
    /// Words loose in a closed `<details>`. The elements in it are marked by their styles, which
    /// text has none of.
    fn folded(&self, id: NodeId) -> bool {
        self.overrides.styled.is_some()
            && self
                .doc
                .element(id)
                .is_some_and(|e| e.is_html("details") && !e.has_attr("open"))
    }

    fn unseen(&self, id: NodeId) -> bool {
        self.overrides
            .styled
            .as_ref()
            .is_some_and(|s| s.hidden.contains(&id))
    }
}

fn key_of(cx: &Ctx, id: NodeId, e: &Element, name: &str) -> String {
    let stable = e
        .attr("id")
        .map(|v| format!("#{v}"))
        .or_else(|| e.attr("name").map(|v| format!("@{v}")))
        .or_else(|| e.attr("href").map(|v| format!("->{v}")))
        .unwrap_or_else(|| format!("'{}'", name.chars().take(30).collect::<String>()));
    let _ = (cx, id);
    format!(
        "{}{}{}",
        e.tag(),
        e.attr("type").map(|t| format!("[{t}]")).unwrap_or_default(),
        stable
    )
}

fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// A reference that does not change when something unrelated elsewhere on the page does: it is the
/// hash of the element's identity (tag, type, id or name or target or label) and its place among
/// identical siblings, under its parent's own path.
fn make_ref(
    cx: &mut Ctx,
    id: NodeId,
    path: &str,
    seen: &mut HashMap<String, usize>,
    e: &Element,
    name: &str,
) -> (String, String) {
    let key = key_of(cx, id, e, name);
    let n = seen.entry(key.clone()).or_insert(0);
    let here = format!("{path}/{key}#{n}");
    *n += 1;
    let hash = fnv(&here) & 0xff_ffff;
    let taken = cx.same_hash.entry(hash).or_insert(0);
    let reference = match *taken {
        0 => format!("e{}-{hash:06x}", cx.epoch),
        n => format!("e{}-{hash:06x}x{n}", cx.epoch),
    };
    *taken += 1;
    cx.refs.insert(reference.clone(), id);
    (reference, here)
}

fn labelled_by(cx: &mut Ctx, e: &Element) -> Option<String> {
    let wanted = e.attr("aria-labelledby")?;
    let doc = cx.doc;
    let by_id = cx.ids.get_or_insert_with(|| {
        let mut by_id = HashMap::new();
        for n in doc.descendants(doc.root()) {
            if let Some(i) = doc.attr(n, "id") {
                by_id.entry(i).or_insert(n);
            }
        }
        by_id
    });
    let text: Vec<String> = wanted
        .split_whitespace()
        .filter_map(|i| by_id.get(i))
        .map(|n| collapse(&doc.text_content(*n)))
        .filter(|t| !t.is_empty())
        .collect();
    (!text.is_empty()).then(|| text.join(" "))
}

fn label_for(cx: &mut Ctx, id: NodeId, e: &Element) -> Option<String> {
    let doc = cx.doc;
    if let Some(i) = e.attr("id") {
        // The labels are indexed, not their words: labels nest, and the words of every one of
        // them at once would be the page's text over and over.
        let labels = cx.labels.get_or_insert_with(|| {
            let mut labels: HashMap<_, Vec<_>> = HashMap::new();
            for l in doc.elements_by_tag("label") {
                if let Some(target) = doc.attr(l, "for") {
                    labels.entry(target).or_default().push(l);
                }
            }
            labels
        });
        let named = labels.get(i).into_iter().flatten();
        if let Some(t) = named
            .map(|l| collapse(&doc.text_content(*l)))
            .find(|t| !t.is_empty())
        {
            return Some(t);
        }
    }
    let mut p = doc.parent(id);
    while let Some(n) = p {
        if doc.element(n).is_some_and(|x| x.is_html("label")) {
            let t = collapse(&doc.text_content(n));
            return (!t.is_empty()).then_some(t);
        }
        p = doc.parent(n);
    }
    None
}

fn name_of(cx: &mut Ctx, id: NodeId, e: &Element) -> String {
    if let Some(a) = e.attr("aria-label").map(collapse).filter(|s| !s.is_empty()) {
        return a;
    }
    if let Some(l) = labelled_by(cx, e) {
        return l;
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
        collapse(&cx.doc.text_content(id))
    };
    if !content.is_empty() {
        return clip(cx.overrides.whole, content);
    }
    clip(
        cx.overrides.whole,
        fallback.map(collapse).unwrap_or_default(),
    )
}

fn level_of(tag: &str) -> Option<u8> {
    let b = tag.as_bytes();
    (b.len() == 2 && b[0] == b'h' && (b'1'..=b'6').contains(&b[1])).then(|| b[1] - b'0')
}

fn visit(
    cx: &mut Ctx,
    id: NodeId,
    e: &Element,
    path: &str,
    depth: usize,
    seen: &mut HashMap<String, usize>,
    out: &mut Vec<SnapNode>,
) {
    let tag = e.tag();
    let input_type = e
        .attr("type")
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match tag {
        "a" if e.has_attr("href") => {
            let name = name_of(cx, id, e);
            let (r, _) = make_ref(cx, id, path, seen, e, &name);
            let mut n = SnapNode::new("link", name);
            n.reference = Some(r);
            n.hidden = cx.unseen(id);
            n.href = e
                .attr("href")
                .and_then(|h| cx.base.join(h.trim()).ok())
                .map(|u| display_url(&u));
            out.push(n);
        }
        "button" => out.push(control(cx, id, e, path, seen, "button")),
        "input" => {
            let role = match input_type.as_str() {
                "button" | "submit" | "reset" | "image" => "button",
                "checkbox" => "checkbox",
                "radio" => "radio",
                "range" => "slider",
                "file" => "file",
                _ => "textbox",
            };
            let mut n = control(cx, id, e, path, seen, role);
            if matches!(input_type.as_str(), "button" | "submit" | "reset") && n.name.is_empty() {
                n.name = e
                    .attr("value")
                    .map(collapse)
                    .unwrap_or_else(|| input_type.clone());
            }
            out.push(n);
        }
        "textarea" => out.push(control(cx, id, e, path, seen, "textbox")),
        "select" => {
            let mut n = control(cx, id, e, path, seen, "combobox");
            let opts: Vec<NodeId> = cx
                .doc
                .descendants(id)
                .into_iter()
                .filter(|o| cx.doc.element(*o).is_some_and(|x| x.is_html("option")))
                .collect();
            let any_selected = opts
                .iter()
                .any(|o| cx.doc.element(*o).is_some_and(|x| x.has_attr("selected")));
            for (i, o) in opts.iter().enumerate() {
                let oe = cx.doc.element(*o).expect("option is an element");
                let label = clip(cx.overrides.whole, collapse(&cx.doc.text_content(*o)));
                let mut on = SnapNode::new("option", label.clone());
                on.hidden = n.hidden;
                on.checked = Some(oe.has_attr("selected") || (!any_selected && i == 0));
                if on.checked == Some(true) && n.value.is_none() {
                    n.value = Some(
                        oe.attr("value")
                            .map(collapse)
                            .filter(|v| !v.is_empty())
                            .unwrap_or(label),
                    );
                }
                n.children.push(on);
            }
            out.push(n);
        }
        "img" => {
            let name = name_of(cx, id, e);
            if !name.is_empty() {
                let mut n = SnapNode::new("img", name);
                n.hidden = cx.unseen(id);
                out.push(n);
            }
        }
        "label" => {
            // A label that names a control is that control's name, not text of its own.
            let names_a_control = e.has_attr("for")
                || cx.doc.descendants(id).into_iter().any(|d| {
                    cx.doc
                        .element(d)
                        .is_some_and(|x| matches!(x.tag(), "input" | "select" | "textarea"))
                });
            if names_a_control {
                let mut inner = Vec::new();
                walk_children(cx, id, path, depth + 1, &mut inner);
                out.extend(inner.into_iter().filter(|n| n.role != "text"));
            } else {
                walk_children(cx, id, path, depth + 1, out);
            }
        }
        _ if level_of(tag).is_some() => {
            let name = name_of(cx, id, e);
            if !name.is_empty() {
                let mut n = SnapNode::new("heading", name);
                n.level = level_of(tag);
                n.hidden = cx.unseen(id);
                out.push(n);
            }
        }
        "form" => {
            let name = e
                .attr("aria-label")
                .or_else(|| e.attr("name"))
                .or_else(|| e.attr("id"))
                .map(collapse)
                .unwrap_or_default();
            let (r, here) = make_ref(cx, id, path, seen, e, &name);
            let mut n = SnapNode::new("form", name);
            n.reference = Some(r);
            n.hidden = cx.unseen(id);
            n.href = e
                .attr("action")
                .and_then(|a| match a.trim() {
                    "" => Some(cx.url.clone()),
                    a => cx.base.join(a).ok(),
                })
                .map(|u| display_url(&u));
            walk_children(cx, id, &here, depth + 1, &mut n.children);
            merge_text(&mut n.children, cx.overrides.whole);
            out.push(n);
        }
        "ul" | "ol" | "menu" => container(cx, id, e, path, depth, "list", out),
        "li" => container(cx, id, e, path, depth, "listitem", out),
        "table" => container(cx, id, e, path, depth, "table", out),
        "tr" => container(cx, id, e, path, depth, "row", out),
        "td" | "th" => container(
            cx,
            id,
            e,
            path,
            depth,
            if tag == "th" { "columnheader" } else { "cell" },
            out,
        ),
        "nav" => container(cx, id, e, path, depth, "navigation", out),
        "main" => container(cx, id, e, path, depth, "main", out),
        "header" => container(cx, id, e, path, depth, "banner", out),
        "footer" => container(cx, id, e, path, depth, "contentinfo", out),
        "aside" => container(cx, id, e, path, depth, "complementary", out),
        "section" | "article" if e.has_attr("aria-label") => {
            container(cx, id, e, path, depth, "region", out)
        }
        _ => walk_children(cx, id, path, depth + 1, out),
    }
}

fn container(
    cx: &mut Ctx,
    id: NodeId,
    e: &Element,
    path: &str,
    depth: usize,
    role: &'static str,
    out: &mut Vec<SnapNode>,
) {
    let mut n = SnapNode::new(role, e.attr("aria-label").map(collapse).unwrap_or_default());
    n.hidden = cx.unseen(id);
    let here = format!("{path}/{}", e.tag());
    walk_children(cx, id, &here, depth + 1, &mut n.children);
    merge_text(&mut n.children, cx.overrides.whole);
    if !n.children.is_empty() {
        out.push(n);
    }
}

fn control(
    cx: &mut Ctx,
    id: NodeId,
    e: &Element,
    path: &str,
    seen: &mut HashMap<String, usize>,
    role: &'static str,
) -> SnapNode {
    let name = name_of(cx, id, e);
    let (r, _) = make_ref(cx, id, path, seen, e, &name);
    let mut n = SnapNode::new(role, name);
    n.reference = Some(r);
    n.hidden = cx.unseen(id);
    n.disabled = e.has_attr("disabled");
    n.required = e.has_attr("required");
    let is_password = e
        .attr("type")
        .is_some_and(|t| t.eq_ignore_ascii_case("password"));
    let field_name = e.attr("name").or_else(|| e.attr("id")).unwrap_or("field");
    let typed = cx.overrides.values.get(&id);
    match role {
        "checkbox" | "radio" => {
            n.checked = Some(match typed {
                Some(Value::Checked(b)) => *b,
                _ => e.has_attr("checked"),
            });
        }
        "file" => {
            if let Some(Value::Text(names)) = typed {
                n.value = Some(clip(cx.overrides.whole, names.clone()));
            }
        }
        "textbox" => {
            let page_value = if e.is_html("textarea") {
                Some(cx.doc.text_content(id))
            } else {
                e.attr("value").map(str::to_owned)
            };
            n.value = match typed {
                Some(Value::Secret(label)) => Some(format!("[secret:{label}]")),
                Some(Value::Text(t)) if is_password => {
                    (!t.is_empty()).then(|| format!("[secret:{field_name}]"))
                }
                Some(Value::Text(t)) => Some(clip(cx.overrides.whole, t.clone())),
                _ => page_value.filter(|v| !v.is_empty()).map(|v| {
                    if is_password {
                        format!("[secret:{field_name}]")
                    } else {
                        clip(cx.overrides.whole, v)
                    }
                }),
            };
        }
        _ => {}
    }
    n
}

/// Neighbouring text runs become one.
fn merge_text(nodes: &mut Vec<SnapNode>, whole: bool) {
    let mut out: Vec<SnapNode> = Vec::with_capacity(nodes.len());
    for n in nodes.drain(..) {
        match out.last_mut() {
            Some(prev) if prev.role == "text" && n.role == "text" && prev.hidden == n.hidden => {
                // Added in place: a whole run is not to be copied once for every piece.
                prev.name.push(' ');
                prev.name.push_str(&n.name);
                prev.name = clip(whole, std::mem::take(&mut prev.name));
            }
            _ => out.push(n),
        }
    }
    *nodes = out;
}
