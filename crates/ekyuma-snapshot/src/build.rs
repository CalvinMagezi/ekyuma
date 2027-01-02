use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

use ekyuma_dom::{Document, Element, Namespace, NodeId, NodeKind};
use ekyuma_net::display_url;
use url::Url;

use crate::names::{self, name_of};
use crate::widgets;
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
    /// What the page's running scripts listen to for a click.
    pub listening: HashSet<NodeId>,
    /// Keep long names, values and runs of text whole. For asking what a page says: whoever shows
    /// them blanks secrets first and cuts after.
    pub whole: bool,
}

/// What styling the page found. Hidden things are still listed, marked, so that a wrong answer
/// here costs a mark and never takes a control away from the agent.
#[derive(Debug, Default, Clone)]
pub struct Styled {
    pub hidden: HashSet<NodeId>,
    /// Where the pointer turns into a hand, outermost element only.
    pub pointer: HashSet<NodeId>,
    /// Where `pointer-events: none` lets a click pass through.
    pub dead: HashSet<NodeId>,
    /// Stylesheets the page names that could not be had.
    pub missing: u32,
}

const MAX_TEXT: usize = 300;
const MAX_DEPTH: usize = 400;

pub(crate) struct Ctx<'a> {
    pub(crate) doc: &'a Document,
    base: Url,
    /// The document's own address: where a form with no action goes, whatever the base says.
    url: &'a Url,
    epoch: u32,
    pub(crate) overrides: &'a Overrides,
    refs: HashMap<String, NodeId>,
    /// How many references each hash has been given. A table of like rows gives every "Buy" button
    /// the same hash, and trying the suffixes one by one would cost the square of their number.
    same_hash: HashMap<u64, u32>,
    /// Elements by `id` and `<label for>`, each made once: a page can ask for either thousands of
    /// times over.
    ids: OnceCell<HashMap<&'a str, NodeId>>,
    labels: OnceCell<HashMap<&'a str, Vec<NodeId>>>,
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
        ids: OnceCell::new(),
        labels: OnceCell::new(),
    };
    let body = doc
        .elements_by_tag("body")
        .first()
        .copied()
        .unwrap_or_else(|| doc.root());
    let mut nodes = Vec::new();
    walk_children(&mut cx, body, "", 0, &mut nodes);
    merge_text(&mut nodes, overrides.whole);
    drop_breaks(&mut nodes);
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

pub(crate) fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn clip(whole: bool, mut s: String) -> String {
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

    /// The first element with this `id`.
    pub(crate) fn by_id(&self, id: &str) -> Option<NodeId> {
        let doc = self.doc;
        self.ids
            .get_or_init(|| {
                let mut map = HashMap::new();
                for n in doc.descendants(doc.root()) {
                    if let Some(i) = doc.attr(n, "id") {
                        map.entry(i).or_insert(n);
                    }
                }
                map
            })
            .get(id)
            .copied()
    }

    /// The labels that name this `id`.
    pub(crate) fn labels_of(&self, id: &str) -> &[NodeId] {
        let doc = self.doc;
        self.labels
            .get_or_init(|| {
                let mut map: HashMap<&str, Vec<NodeId>> = HashMap::new();
                for l in doc.elements_by_tag("label") {
                    if let Some(i) = doc.attr(l, "for") {
                        map.entry(i).or_default().push(l);
                    }
                }
                map
            })
            .get(id)
            .map_or(&[], Vec::as_slice)
    }

    pub(crate) fn pointer(&self, id: NodeId) -> bool {
        self.overrides
            .styled
            .as_ref()
            .is_some_and(|s| s.pointer.contains(&id))
    }

    pub(crate) fn unseen(&self, id: NodeId) -> bool {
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
        // A box the page lets a person write in: a chat, mail or post composer. One that is also
        // a heading, a cell or the like stays that, and is offered by its arm below.
        _ if widgets::is_editing_host(cx.doc, id)
            && !has_own_meaning(e)
            && matches!(
                widgets::widget_role(e),
                None | Some("textbox" | "searchbox" | "combobox")
            ) =>
        {
            out.push(editor(cx, id, e, path, depth, seen));
        }
        _ if widgets::widget_role(e).is_some()
            && !matches!(tag, "button" | "input" | "textarea" | "select")
            && !(tag == "a" && e.has_attr("href")) =>
        {
            let role = widgets::widget_role(e).unwrap_or("button");
            out.push(custom(cx, id, e, path, depth, seen, role));
        }
        "a" if e.has_attr("href") => {
            let name = name_of(cx, id, e);
            let (r, _) = make_ref(cx, id, path, seen, e, &name);
            let mut n = SnapNode::new(widgets::widget_role(e).unwrap_or("link"), name);
            n.reference = Some(r);
            n.hidden = cx.unseen(id);
            n.href = e
                .attr("href")
                .and_then(|h| cx.base.join(h.trim()).ok())
                .map(|u| display_url(&u));
            widgets::states(e, &mut n, cx.overrides.whole);
            if n.name.is_empty() {
                n.hint = names::hint(e);
            }
            out.push(n);
        }
        "button" => out.push(control(cx, id, e, path, seen, "button")),
        "summary" => {
            let mut n = custom(cx, id, e, path, depth, seen, "button");
            let open = cx
                .doc
                .parent(id)
                .and_then(|p| cx.doc.element(p))
                .is_some_and(|p| p.is_html("details") && p.has_attr("open"));
            n.states.push(if open { "expanded" } else { "collapsed" });
            out.push(n);
        }
        "input" => {
            let role = match input_type.as_str() {
                "button" | "submit" | "reset" | "image" => "button",
                "checkbox" => "checkbox",
                "radio" => "radio",
                "range" => "slider",
                "number" => "spinbutton",
                "search" => "searchbox",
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
            // What the agent or the page's script chose since the page was loaded.
            let chosen = match cx.overrides.values.get(&id) {
                Some(Value::Text(t)) => {
                    opts.iter()
                        .copied()
                        .find(|o| match cx.doc.attr(*o, "value") {
                            Some(v) => v == t,
                            None => collapse(&cx.doc.text_content(*o)) == *t,
                        })
                }
                _ => None,
            };
            for (i, o) in opts.iter().enumerate() {
                let oe = cx.doc.element(*o).expect("option is an element");
                let label = clip(cx.overrides.whole, collapse(&cx.doc.text_content(*o)));
                let mut on = SnapNode::new("option", label.clone());
                on.hidden = n.hidden;
                on.checked = Some(match chosen {
                    Some(c) => c == *o,
                    None => oe.has_attr("selected") || (!any_selected && i == 0),
                });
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
        "img" if widgets::pressed(cx, id, e) => {
            out.push(custom(cx, id, e, path, depth, seen, "clickable"));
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
        _ if level_of(tag).is_some() && widgets::widget_role(e).is_none() => {
            let name = name_of(cx, id, e);
            let mut inner = Vec::new();
            walk_children(cx, id, path, depth + 1, &mut inner);
            let mut controls = Vec::new();
            take_controls(inner, &mut controls);
            let editable = widgets::is_editing_host(cx.doc, id);
            let pressed = editable || widgets::pressed(cx, id, e);
            if !name.is_empty() || !controls.is_empty() || pressed {
                let mut n = SnapNode::new("heading", name);
                n.level = level_of(tag);
                n.hidden = cx.unseen(id);
                if editable {
                    n.states.push("editable");
                }
                if pressed {
                    // A title that can be rewritten is not named into its reference.
                    let key = if editable { "" } else { n.name.as_str() };
                    let (r, _) = make_ref(cx, id, path, seen, e, key);
                    n.reference = Some(r);
                } else if controls.len() == 1 && controls[0].name == n.name {
                    // A heading that is one link is said once, by the link.
                    n.name.clear();
                }
                n.children = controls;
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
            if widgets::is_editing_host(cx.doc, id) {
                n.states.push("editable");
            }
            n.href = e
                .attr("action")
                .and_then(|a| match a.trim() {
                    "" => Some(cx.url.clone()),
                    a => cx.base.join(a).ok(),
                })
                .map(|u| display_url(&u));
            walk_children(cx, id, &here, depth + 1, &mut n.children);
            merge_text(&mut n.children, cx.overrides.whole);
            drop_breaks(&mut n.children);
            out.push(n);
        }
        "ul" | "ol" | "menu" | "li" | "table" | "tr" | "td" | "th" | "nav" | "main" | "dialog"
        | "header" | "footer" | "aside" => container(cx, id, e, path, depth, seen, out),
        "section" | "article" if e.has_attr("aria-label") => {
            container(cx, id, e, path, depth, seen, out)
        }
        _ => other(cx, id, e, path, depth, seen, out),
    }
}

/// An element with no meaning of its own to an agent: a box to look inside, unless the page made
/// a control of it.
fn other(
    cx: &mut Ctx,
    id: NodeId,
    e: &Element,
    path: &str,
    depth: usize,
    seen: &mut HashMap<String, usize>,
    out: &mut Vec<SnapNode>,
) {
    if widgets::group_role(e).is_some() {
        container(cx, id, e, path, depth, seen, out);
    } else if widgets::pressed(cx, id, e) {
        out.push(custom(cx, id, e, path, depth, seen, "clickable"));
    } else if names::is_block(e.tag()) {
        // The words of one block do not run into the next one's.
        out.push(SnapNode::new(BREAK, String::new()));
        walk_children(cx, id, path, depth + 1, out);
        out.push(SnapNode::new(BREAK, String::new()));
    } else {
        walk_children(cx, id, path, depth + 1, out);
    }
}

/// A control the page built itself. With nothing to act on inside, it is one line named by what it
/// shows. Around other controls, it is a box with its own reference and they are listed under it.
fn custom(
    cx: &mut Ctx,
    id: NodeId,
    e: &Element,
    path: &str,
    depth: usize,
    seen: &mut HashMap<String, usize>,
    role: &'static str,
) -> SnapNode {
    // Listed part by part when something in it is pressed on its own, or one line would lose some.
    let inside =
        widgets::holds_controls(cx, id) || !widgets::reads_as_one(cx, id, role != "clickable");
    let given = names::given(cx, e);
    let shown = if inside {
        String::new()
    } else {
        names::words(cx, id, false)
    };
    // What a box that is typed or chosen in shows is what it holds, when it is named apart.
    let holds =
        matches!(role, "combobox" | "textbox" | "searchbox" | "spinbutton") && given.is_some();
    let name = given
        .or_else(|| (!shown.is_empty() && !holds).then(|| shown.clone()))
        .unwrap_or_else(|| {
            clip(
                cx.overrides.whole,
                e.attr("title").map(collapse).unwrap_or_default(),
            )
        });
    let (r, here) = make_ref(cx, id, path, seen, e, &name);
    let mut n = SnapNode::new(role, name);
    n.reference = Some(r);
    n.hidden = cx.unseen(id);
    if holds && !shown.is_empty() {
        n.value = Some(shown);
    }
    widgets::states(e, &mut n, cx.overrides.whole);
    if inside {
        walk_children(cx, id, &here, depth + 1, &mut n.children);
        merge_text(&mut n.children, cx.overrides.whole);
        drop_breaks(&mut n.children);
    }
    if n.name.is_empty() && n.value.is_none() {
        n.hint = names::hint(e);
    }
    n
}

/// Elements a snapshot already says something of, which being editable does not take away.
fn has_own_meaning(e: &Element) -> bool {
    level_of(e.tag()).is_some()
        || (e.tag() == "a" && e.has_attr("href"))
        || matches!(
            e.tag(),
            "form"
                | "summary"
                | "img"
                | "label"
                | "table"
                | "tr"
                | "td"
                | "th"
                | "ul"
                | "ol"
                | "li"
                | "menu"
                | "nav"
                | "main"
                | "dialog"
                | "header"
                | "footer"
                | "aside"
        )
}

/// An editable box. It is named by what the page calls it and never by what is written in it,
/// which is its value. A long or rich text is listed under it part by part, so it can be read.
fn editor(
    cx: &mut Ctx,
    id: NodeId,
    e: &Element,
    path: &str,
    depth: usize,
    seen: &mut HashMap<String, usize>,
) -> SnapNode {
    let whole = cx.overrides.whole;
    let given = names::given(cx, e);
    let name = given.clone().unwrap_or_else(|| {
        ["aria-placeholder", "data-placeholder", "title"]
            .iter()
            .find_map(|a| e.attr(a).map(collapse).filter(|v| !v.is_empty()))
            .map(|v| clip(whole, v))
            .unwrap_or_default()
    });
    // A placeholder goes when the box is written in, so it is no part of the reference.
    let (r, here) = make_ref(cx, id, path, seen, e, given.as_deref().unwrap_or_default());
    let mut n = SnapNode::new(widgets::widget_role(e).unwrap_or("textbox"), name);
    n.reference = Some(r);
    n.hidden = cx.unseen(id);
    widgets::states(e, &mut n, whole);
    if widgets::holds_controls(cx, id) || !widgets::reads_as_one(cx, id, true) {
        walk_children(cx, id, &here, depth + 1, &mut n.children);
        merge_text(&mut n.children, whole);
        drop_breaks(&mut n.children);
    } else {
        let shown = names::words(cx, id, false);
        n.value = (!shown.is_empty()).then_some(shown);
    }
    if n.name.is_empty() && n.value.is_none() {
        n.hint = names::hint(e);
    }
    n
}

/// The things with a reference among `nodes`, at any depth.
fn take_controls(nodes: Vec<SnapNode>, out: &mut Vec<SnapNode>) {
    for n in nodes {
        if n.reference.is_some() {
            out.push(n);
        } else {
            take_controls(n.children, out);
        }
    }
}

fn container(
    cx: &mut Ctx,
    id: NodeId,
    e: &Element,
    path: &str,
    depth: usize,
    seen: &mut HashMap<String, usize>,
    out: &mut Vec<SnapNode>,
) {
    // The role the page declares, else what the tag means.
    let role = widgets::group_role(e).unwrap_or(match e.tag() {
        "ul" | "ol" | "menu" => "list",
        "li" => "listitem",
        "table" => "table",
        "tr" => "row",
        "th" => "columnheader",
        "td" => "cell",
        "nav" => "navigation",
        "main" => "main",
        "dialog" => "dialog",
        "header" => "banner",
        "footer" => "contentinfo",
        "aside" => "complementary",
        _ => "region",
    });
    let mut n = SnapNode::new(role, e.attr("aria-label").map(collapse).unwrap_or_default());
    n.hidden = cx.unseen(id);
    let here = format!("{path}/{}", e.tag());
    walk_children(cx, id, &here, depth + 1, &mut n.children);
    merge_text(&mut n.children, cx.overrides.whole);
    drop_breaks(&mut n.children);
    let editable = widgets::is_editing_host(cx.doc, id);
    if editable || widgets::pressed(cx, id, e) {
        let (r, _) = make_ref(cx, id, path, seen, e, &n.name);
        n.reference = Some(r);
        widgets::states(e, &mut n, cx.overrides.whole);
        if editable {
            n.states.push("editable");
        }
    }
    // What an alert, a status or a part that is pressed says is the point of it, so it is said on
    // its own line.
    if (matches!(role, "alert" | "status") || n.reference.is_some())
        && n.name.is_empty()
        && matches!(n.children.as_slice(), [only] if only.role == "text")
    {
        n.name = n.children.remove(0).name;
    }
    if n.reference.is_some() && n.name.is_empty() && n.children.is_empty() {
        n.hint = names::hint(e);
    }
    if !n.name.is_empty() && matches!(role, "alert" | "status")
        || !n.children.is_empty()
        || n.reference.is_some()
    {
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
    let role = widgets::widget_role(e).unwrap_or(role);
    let mut n = SnapNode::new(role, name);
    n.reference = Some(r);
    n.hidden = cx.unseen(id);
    n.disabled = e.has_attr("disabled") || widgets::is_disabled(cx.doc, id);
    n.required = e.has_attr("required");
    let kind = e
        .attr("type")
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let is_password = kind == "password";
    let field_name = e.attr("name").or_else(|| e.attr("id")).unwrap_or("field");
    let typed = cx.overrides.values.get(&id);
    // What a field holds goes by what the element is, whatever role the page gives it.
    if e.is_html("input") && matches!(kind.as_str(), "checkbox" | "radio") {
        n.checked = Some(match typed {
            Some(Value::Checked(b)) => *b,
            _ => e.has_attr("checked"),
        });
    } else if e.is_html("input") && kind == "file" {
        if let Some(Value::Text(names)) = typed {
            n.value = Some(clip(cx.overrides.whole, names.clone()));
        }
    } else if e.is_html("textarea")
        || (e.is_html("input")
            && !matches!(
                kind.as_str(),
                "button" | "submit" | "reset" | "image" | "file" | "hidden"
            ))
    {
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
    widgets::states(e, &mut n, cx.overrides.whole);
    if n.name.is_empty() {
        n.hint = names::hint(e);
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

/// Marks where one block of text ends, so that two are not merged. Never in a finished snapshot.
const BREAK: &str = "";

fn drop_breaks(nodes: &mut Vec<SnapNode>) {
    nodes.retain(|n| n.role != BREAK);
}
