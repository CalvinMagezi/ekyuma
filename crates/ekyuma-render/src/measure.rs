//! A look at a laid-out page: the things a person would see on it, where each is, and what is wrong
//! with where they are. It is laid out the way the picture is, with its pictures and fonts, so the
//! two agree.

use std::collections::{HashMap, HashSet};

use blitz_dom::{Node, NodeId};
use blitz_html::HtmlDocument;
use ekyuma_dom::{Document, Window};
use serde::{Deserialize, Serialize};
use style_traits::ToCss as _;

use crate::{Options, RenderError, UA_EXTRA, adjust, load, on_big_stack, prepare, read_back};

/// Things looked at on one page. The rest are left, and the look says so.
pub const MAX_ITEMS: usize = 1200;
/// Faults kept from one look.
const MAX_FAULTS: usize = 100;
/// Line boxes of one text compared for overlap.
const MAX_PIECES: usize = 60;
const MAX_NAME: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Text,
    Heading,
    Button,
    Link,
    Field,
    Picture,
    Video,
    Frame,
    Drawing,
}

/// One thing on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub kind: Kind,
    /// Its words, or what it calls itself.
    pub name: String,
    /// Its `id`, `name`, address or file, which stays when its words change.
    #[serde(default)]
    pub hint: String,
    /// Where it is in the page's structure.
    #[serde(default)]
    pub path: String,
    /// x, y, width and height, in CSS pixels from the top left of the page.
    pub at: [i32; 4],
}

/// Something wrong with where things are. The numbers are places in [`Look::items`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "fault", rename_all = "snake_case")]
pub enum Fault {
    /// Two things that are not part of one another are drawn over each other.
    Overlap { a: usize, b: usize },
    /// Part of a thing is clipped away with no way to scroll to it.
    CutOff { a: usize },
    /// A thing reaches past the right edge of the window.
    PastEdge { a: usize },
    /// The words of a button or link do not fit inside it.
    Spills { a: usize },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    /// The window it was looked at in.
    pub width: u32,
    pub height: u32,
    /// The address, safe to show.
    #[serde(default)]
    pub url: String,
    /// How wide the page is when it is wider than the window and can be scrolled sideways.
    #[serde(default)]
    pub scrolls_to: Option<u32>,
    /// The box that reaches furthest when it does, as `tag.class`.
    #[serde(default)]
    pub widest: String,
    pub items: Vec<Item>,
    #[serde(default)]
    pub faults: Vec<Fault>,
    /// Resources the page named that could not be had.
    #[serde(default)]
    pub missing: u32,
    #[serde(default)]
    pub too_many: bool,
    /// There were more faults of one kind than are kept.
    #[serde(default)]
    pub faults_capped: bool,
    /// The page does not say how wide it is to be on a phone.
    #[serde(default)]
    pub no_viewport: bool,
}

/// Lay `document` out in `window` and look at it. `fetch` is as for [`crate::screenshot`]. Also
/// returns every string of the page that the look could carry, whole and run together, for the
/// caller to check for secrets before any of the look is handed out.
pub fn measure(
    document: &Document,
    base_url: &str,
    window: Window,
    fetch: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> Result<(Look, Vec<String>), RenderError> {
    let options = Options {
        width: window.width,
        height: window.height,
        full_page: false,
    };
    options.check()?;
    let no_viewport = !fits_phones(document);
    let html = prepare::html(document, window.width);
    on_big_stack(fetch, move |fetch| {
        let (mut doc, missing) = load(&html, base_url, options, &[UA_EXTRA], fetch);
        adjust::adjust(&mut doc);
        let mut text = read_back(&doc)?.to_vec();
        let (mut look, said) = look(&doc, window);
        look.missing = missing;
        look.no_viewport = no_viewport;
        text.extend(said.joined());
        Ok((look, text))
    })
}

fn fits_phones(document: &Document) -> bool {
    document.elements_by_tag("meta").into_iter().any(|id| {
        document
            .attr(id, "name")
            .is_some_and(|n| n.eq_ignore_ascii_case("viewport"))
            && document
                .attr(id, "content")
                .is_some_and(|c| c.to_ascii_lowercase().contains("width"))
    })
}

/// A rectangle as left, top, right, bottom.
type Rect = [f64; 4];

const ALL: Rect = [f64::MIN, f64::MIN, f64::MAX, f64::MAX];

fn corners(x: f64, y: f64, width: f64, height: f64) -> Rect {
    [x, y, x + width, y + height]
}

/// Where a rectangle of `node` is once the `transform`s on it and around it are applied: layout
/// does not count them, and the eye does.
fn moved(doc: &HtmlDocument, node: NodeId, mut rect: Rect) -> Rect {
    let mut current = Some(node);
    for _ in 0..512 {
        let Some(id) = current else { break };
        let Some(node) = doc.get_node(id) else { break };
        current = node.containing_block();
        let Some(t) = node.transform() else { continue };
        let [a, b, c, d, e, f] = t.as_coeffs();
        let Some(own) = doc.get_client_bounding_rect(id) else {
            continue;
        };
        let at = |x: f64, y: f64| {
            let (x, y) = (x - own.x, y - own.y);
            (a * x + c * y + e + own.x, b * x + d * y + f + own.y)
        };
        let points = [
            at(rect[0], rect[1]),
            at(rect[2], rect[1]),
            at(rect[0], rect[3]),
            at(rect[2], rect[3]),
        ];
        rect = points
            .iter()
            .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |r, p| {
                [r[0].min(p.0), r[1].min(p.1), r[2].max(p.0), r[3].max(p.1)]
            });
    }
    rect
}

fn cross(a: Rect, b: Rect) -> Rect {
    [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ]
}

fn width(r: Rect) -> f64 {
    (r[2] - r[0]).max(0.0)
}

fn height(r: Rect) -> f64 {
    (r[3] - r[1]).max(0.0)
}

/// An item and what is needed to judge it.
struct Found {
    item: Item,
    node: NodeId,
    /// The node and everything it is inside.
    chain: HashSet<NodeId>,
    /// What of it is drawn: its box, or a box for each line of text, already clipped.
    pieces: Vec<Rect>,
    cut: bool,
    /// Inside something that scrolls sideways.
    scrolls: bool,
    /// The right edge of what is drawn or can be scrolled to in the window itself.
    right: f64,
    /// Stuck to the window, so the page slides under it.
    fixed: bool,
    spills: bool,
}

/// The page's strings that a look carries, before they are cut to length. Each kind is run
/// together, so that a value split between two things is still seen as one.
#[derive(Default)]
struct Said {
    names: String,
    hints: String,
    both: String,
    paths: String,
    widest: String,
}

impl Said {
    fn item(&mut self, name: &str, hint: &str, path: &str) {
        self.names.push_str(name);
        self.hints.push_str(hint);
        self.both.push_str(name);
        self.both.push_str(hint);
        self.paths.push_str(path);
    }

    fn joined(self) -> [String; 5] {
        [self.names, self.hints, self.both, self.paths, self.widest]
    }
}

fn look(doc: &HtmlDocument, window: Window) -> (Look, Said) {
    let (order, held) = walk(doc);
    let labels = labels(doc, &order);
    let mut found: Vec<Found> = Vec::new();
    let mut said = Said::default();
    let mut too_many = false;
    // Nodes that are a control or inside one, so that the words in one are not counted again.
    let mut within: HashSet<NodeId> = HashSet::new();
    for &id in &order {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        let Some(element) = node.element_data() else {
            continue;
        };
        // Parents come before their children in `order`.
        let inside_control = [
            held.get(&id).copied(),
            node.parent.or_else(|| node.layout_parent.get()),
        ]
        .into_iter()
        .flatten()
        .any(|p| within.contains(&p));
        if inside_control {
            within.insert(id);
        }
        // A picture or drawing inside a control is part of it.
        if let Some(kind) = kind_of(node)
            && !(inside_control && matches!(kind, Kind::Picture | Kind::Drawing))
        {
            if matches!(
                kind,
                Kind::Button | Kind::Link | Kind::Field | Kind::Drawing
            ) {
                within.insert(id);
            }
            if found.len() >= MAX_ITEMS {
                too_many = true;
            } else if let Some(rect) = doc.get_client_bounding_rect(id) {
                let rect = moved(doc, id, corners(rect.x, rect.y, rect.width, rect.height));
                // A link that wraps is drawn line by line, not as the box around its lines.
                let mut pieces: Vec<Rect> = doc
                    .node_client_rects(id)
                    .into_iter()
                    .map(|r| moved(doc, id, corners(r.x, r.y, r.width, r.height)))
                    .take(MAX_PIECES)
                    .collect();
                let fit = match kind {
                    Kind::Button | Kind::Link => fit(doc, id, rect),
                    _ => Fit::Inside,
                };
                if let Fit::Spills(over) = &fit {
                    pieces.extend(over.iter().copied());
                }
                let chain = chain(doc, id, &held);
                if let Some(mut it) = place(doc, id, chain, (rect, ALL), pieces, window) {
                    it.cut |= matches!(fit, Fit::Cut);
                    it.spills = matches!(fit, Fit::Spills(_));
                    let (name, hint) = names(doc, id, kind, &labels);
                    let path = path(doc, id);
                    said.item(&name, &hint, &path);
                    found.push(it.into_found(kind, short(&name), short(&hint), path));
                }
            }
        }
        // The words laid out in this box.
        if node.flags.is_inline_root()
            && !within.contains(&id)
            && let Some(text) = element.inline_layout_data.as_ref()
            && loose_words(doc, id)
        {
            let words = text.text.replace('\u{fffc}', " ");
            let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
            if words.is_empty() {
                continue;
            }
            if found.len() >= MAX_ITEMS {
                too_many = true;
                continue;
            }
            let pieces = lines(doc, id);
            let Some(all) = pieces.iter().copied().reduce(around) else {
                continue;
            };
            let chain = chain(doc, id, &held);
            let heading = chain.iter().any(|c| {
                doc.get_node(*c)
                    .and_then(Node::element_data)
                    .is_some_and(|e| {
                        matches!(&*e.name.local, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
                    })
            });
            let kind = if heading { Kind::Heading } else { Kind::Text };
            let hint = attr_of(node, "id").unwrap_or_default();
            let shown = own_box(doc, id, all);
            if let Some(it) = place(doc, id, chain, (all, shown), pieces, window) {
                let path = path(doc, id);
                said.item(&words, hint, &path);
                found.push(it.into_found(kind, short(&words), short(hint), path));
            }
        }
    }

    // Words drawn in place of a picture that did not load are part of the picture.
    let pictures: Vec<(Rect, String)> = found
        .iter()
        .filter(|f| f.item.kind == Kind::Picture)
        .filter_map(|f| Some((*f.pieces.first()?, f.item.name.clone())))
        .collect();
    found.retain(|f| {
        f.item.kind != Kind::Text
            || !pictures
                .iter()
                .any(|(at, name)| *name == f.item.name && f.pieces.iter().all(|p| inside(*p, *at)))
    });
    let (scrolls_to, widest) = scrolls_to(doc, &order, window).unzip();
    said.widest = widest.clone().unwrap_or_default();
    let (faults, faults_capped) = faults(doc, &found, window);
    let look = Look {
        width: window.width,
        height: window.height,
        url: String::new(),
        scrolls_to,
        widest: short(&widest.unwrap_or_default()),
        items: found.into_iter().map(|f| f.item).collect(),
        faults,
        missing: 0,
        too_many,
        faults_capped,
        no_viewport: false,
    };
    (look, said)
}

/// The smallest rectangle holding both.
fn around(a: Rect, b: Rect) -> Rect {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// Where each line of the words laid out in a box is.
fn lines(doc: &HtmlDocument, id: NodeId) -> Vec<Rect> {
    let Some(node) = doc.get_node(id) else {
        return Vec::new();
    };
    let Some(text) = node
        .flags
        .is_inline_root()
        .then(|| node.element_data())
        .flatten()
        .and_then(|e| e.inline_layout_data.as_ref())
    else {
        return Vec::new();
    };
    let Some(rect) = doc.get_client_bounding_rect(id) else {
        return Vec::new();
    };
    let layout = node.final_layout();
    let left = rect.x + f64::from(layout.border.left + layout.padding.left);
    let top =
        rect.y + f64::from(layout.border.top + layout.padding.top) + f64::from(text.block_offset);
    let mut out = Vec::new();
    for line in text.layout.lines().take(MAX_PIECES) {
        let m = line.metrics();
        let wide = f64::from(m.advance - m.hanging_advance);
        if wide < 1.0 {
            continue;
        }
        let x = left + f64::from(m.offset);
        let line = [
            x,
            top + f64::from(m.content_block_min_coord),
            x + wide,
            top + f64::from(m.content_block_max_coord),
        ];
        out.push(moved(doc, id, line));
    }
    out
}

/// Whether the words of a control fit in it.
enum Fit {
    Inside,
    /// Some of them are clipped away.
    Cut,
    /// These lines are drawn outside it.
    Spills(Vec<Rect>),
}

fn fit(doc: &HtmlDocument, control: NodeId, its_box: Rect) -> Fit {
    // A control of no size is one hidden on purpose.
    if width(its_box) <= 1.5 || height(its_box) <= 1.5 {
        return Fit::Inside;
    }
    let mut over = Vec::new();
    let (mut wide, mut tall) = (false, false);
    let mut stack = vec![control];
    let mut tried = 0;
    while let Some(id) = stack.pop() {
        tried += 1;
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        if tried > 200 || over.len() >= MAX_PIECES {
            break;
        }
        let mut shown = ALL;
        if id != control && node.element_data().is_some() {
            // What is taken out of the flow (a menu, words for a screen reader) is not meant to
            // be inside, and what keeps its own overflow to itself does not spill.
            if matches!(position(doc, id).as_str(), "absolute" | "fixed") {
                continue;
            }
            let unseen = node.primary_styles().is_some_and(|s| {
                s.get_box().get_display().is_none()
                    || s.get_effects().opacity == 0.0
                    || s.get_inherited_box().visibility.to_css_string() != "visible"
            });
            if unseen {
                continue;
            }
            if overflow(doc, id)
                .iter()
                .any(|o| !o.is_empty() && o != "visible")
                && let Some(r) = doc.get_client_bounding_rect(id)
            {
                shown = moved(doc, id, corners(r.x, r.y, r.width, r.height));
            }
        }
        for line in lines(doc, id) {
            let line = cross(line, shown);
            // Words nowhere near the control were put there, to show a picture in their place.
            if width(cross(line, its_box)) <= 0.0 || height(cross(line, its_box)) <= 0.0 {
                continue;
            }
            let side = (line[2] - its_box[2]).max(its_box[0] - line[0]) > 4.0;
            let below = line[3] - its_box[3] > (height(line) * 0.35).max(6.0);
            if side || below {
                wide |= side;
                tall |= below;
                over.push(line);
            }
        }
        match node.layout_children.borrow().as_ref() {
            Some(laid) => stack.extend(laid.iter().copied()),
            None => stack.extend(node.children.iter().copied()),
        }
    }
    if over.is_empty() {
        return Fit::Inside;
    }
    let [x, y] = overflow(doc, control);
    let hides = |said: &str| matches!(said, "hidden" | "clip");
    let dots = doc
        .get_node(control)
        .and_then(Node::primary_styles)
        .is_some_and(|s| {
            s.get_text()
                .text_overflow
                .to_css_string()
                .contains("ellipsis")
        });
    let (hidden_side, hidden_below) = (wide && hides(&x), tall && hides(&y));
    if hidden_below || (hidden_side && !dots) {
        Fit::Cut
    } else if hidden_side || matches!(x.as_str(), "auto" | "scroll") {
        Fit::Inside
    } else {
        Fit::Spills(over)
    }
}

/// What kind of control or picture a node is, or `None` for anything else.
fn kind_of(node: &Node) -> Option<Kind> {
    match tag_of(node)? {
        "button" | "summary" => Some(Kind::Button),
        "a" if attr_of(node, "href").is_some() => Some(Kind::Link),
        "input" => match attr_of(node, "type")
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("hidden") => None,
            Some("submit" | "button" | "reset" | "image") => Some(Kind::Button),
            _ => Some(Kind::Field),
        },
        "select" | "textarea" => Some(Kind::Field),
        "img" => Some(Kind::Picture),
        "video" => Some(Kind::Video),
        "iframe" => Some(Kind::Frame),
        "canvas" | "svg" => Some(Kind::Drawing),
        _ => match attr_of(node, "role") {
            Some("button" | "tab" | "menuitem" | "switch" | "checkbox") => Some(Kind::Button),
            Some("link") => Some(Kind::Link),
            _ => None,
        },
    }
}

/// Whether a box holds words that are not the name of a control in it.
fn loose_words(doc: &HtmlDocument, id: NodeId) -> bool {
    let mut stack = vec![id];
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        if matches!(
            kind_of(node),
            Some(Kind::Button | Kind::Link | Kind::Field | Kind::Drawing)
        ) {
            continue;
        }
        if node
            .text_data()
            .is_some_and(|t| !t.content.trim().is_empty())
        {
            return true;
        }
        // The words of `::before` and `::after` count too.
        if let Some(element) = node.element_data() {
            stack.extend(element.before.into_iter().chain(element.after));
        }
        stack.extend(node.children.iter().copied());
    }
    false
}

/// Every node of the laid-out page in page order, including the boxes the engine made for loose
/// text and for `::before` and `::after`. Also says which of those boxes each node is laid out in,
/// which the tree of the page does not.
fn walk(doc: &HtmlDocument) -> (Vec<NodeId>, HashMap<NodeId, NodeId>) {
    let mut order = Vec::new();
    let mut held = HashMap::new();
    let mut seen = HashSet::new();
    let mut stack = vec![doc.root_element().id];
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        order.push(id);
        let mut below: Vec<NodeId> = node.children.to_vec();
        if let Some(laid) = node.layout_children.borrow().as_ref() {
            let had: HashSet<NodeId> = below.iter().copied().collect();
            // A box the engine made goes where it is laid out: before the first child it holds.
            let mut before: HashMap<NodeId, NodeId> = HashMap::new();
            let mut after = Vec::new();
            for extra in laid.iter().copied().filter(|c| !had.contains(c)) {
                let Some(made) = doc.get_node(extra) else {
                    continue;
                };
                for child in &made.children {
                    held.insert(*child, extra);
                }
                match made.children.first().filter(|c| had.contains(c)) {
                    Some(first) => {
                        before.insert(*first, extra);
                    }
                    None => after.push(extra),
                }
            }
            if !before.is_empty() {
                below = below
                    .into_iter()
                    .flat_map(|c| before.remove(&c).into_iter().chain([c]))
                    .collect();
            }
            below.extend(after);
        }
        stack.extend(below.into_iter().rev());
    }
    (order, held)
}

/// The node and everything it is inside.
fn chain(doc: &HtmlDocument, id: NodeId, held: &HashMap<NodeId, NodeId>) -> HashSet<NodeId> {
    let mut out = HashSet::new();
    let mut next = vec![id];
    while let Some(id) = next.pop() {
        if !out.insert(id) {
            continue;
        }
        next.extend(held.get(&id).copied());
        next.extend(
            doc.get_node(id)
                .and_then(|n| n.parent.or_else(|| n.layout_parent.get())),
        );
    }
    out
}

fn attr_of<'a>(node: &'a Node, name: &str) -> Option<&'a str> {
    node.element_data()?
        .attrs()
        .iter()
        .find(|a| &*a.name.local == name)
        .map(|a| a.value.as_str())
}

fn tag_of(node: &Node) -> Option<&str> {
    node.element_data().map(|e| &*e.name.local)
}

/// The words under an element, as one line.
fn words_in(doc: &HtmlDocument, id: NodeId) -> String {
    let mut out = String::new();
    let mut stack = vec![id];
    let root = id;
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        if matches!(
            tag_of(node),
            Some("style" | "script" | "select" | "textarea")
        ) {
            continue;
        }
        // Words not shown at this size are not what it reads, nor is the `alt` of a picture
        // whose words were drawn in its place.
        if id != root
            && node
                .primary_styles()
                .is_some_and(|s| s.get_box().get_display().is_none())
        {
            continue;
        }
        let mut add = |words: &str| {
            for word in words.split_whitespace() {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(word);
            }
        };
        if let Some(text) = node.text_data() {
            add(&text.content);
        }
        if tag_of(node) == Some("img")
            && let Some(alt) = attr_of(node, "alt")
        {
            add(alt);
        }
        if out.len() > 4 * MAX_NAME {
            break;
        }
        stack.extend(node.children.iter().rev().copied());
    }
    out
}

/// The words of the option a closed `select` shows.
fn chosen(doc: &HtmlDocument, id: NodeId) -> Option<String> {
    let node = doc.get_node(id)?;
    if tag_of(node) != Some("select") {
        return None;
    }
    let mut stack: Vec<NodeId> = node.children.iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        let node = doc.get_node(id)?;
        if tag_of(node) == Some("option") && attr_of(node, "selected").is_some() {
            return Some(words_in(doc, id));
        }
        stack.extend(node.children.iter().rev().copied());
    }
    None
}

/// What each field's `<label>` says, by the field.
fn labels(doc: &HtmlDocument, order: &[NodeId]) -> HashMap<NodeId, String> {
    let mut by_id = HashMap::new();
    for &id in order {
        if let Some(node) = doc.get_node(id)
            && let Some(name) = attr_of(node, "id")
        {
            by_id.entry(name.to_owned()).or_insert(id);
        }
    }
    let mut out = HashMap::new();
    for &id in order {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        if tag_of(node) != Some("label") {
            continue;
        }
        let field = match attr_of(node, "for") {
            Some(name) => by_id.get(name).copied(),
            None => inner_field(doc, id),
        };
        if let Some(field) = field {
            out.insert(field, words_in(doc, id));
        }
    }
    out
}

fn inner_field(doc: &HtmlDocument, id: NodeId) -> Option<NodeId> {
    let mut stack = vec![id];
    while let Some(id) = stack.pop() {
        let node = doc.get_node(id)?;
        if matches!(tag_of(node), Some("input" | "select" | "textarea")) {
            return Some(id);
        }
        stack.extend(node.children.iter().copied());
    }
    None
}

/// What a control or a picture is called, and what stays of it when that changes.
fn names(
    doc: &HtmlDocument,
    id: NodeId,
    kind: Kind,
    labels: &HashMap<NodeId, String>,
) -> (String, String) {
    let Some(node) = doc.get_node(id) else {
        return Default::default();
    };
    let said = |name: &str| attr_of(node, name).map(str::trim).filter(|v| !v.is_empty());
    let file = || {
        said("src")
            .filter(|s| !s.starts_with("data:"))
            .and_then(|s| s.split(['?', '#']).next())
            .and_then(|s| s.rsplit('/').find(|p| !p.is_empty()))
    };
    let name = said("aria-label")
        .map(str::to_owned)
        .or_else(|| match kind {
            Kind::Button | Kind::Link => Some(words_in(doc, id))
                .filter(|w| !w.is_empty())
                .or_else(|| said("value").map(str::to_owned))
                .or_else(|| said("alt").map(str::to_owned)),
            Kind::Field => labels
                .get(&id)
                .cloned()
                .or_else(|| said("placeholder").map(str::to_owned))
                .or_else(|| chosen(doc, id)),
            Kind::Picture => said("alt")
                .map(str::to_owned)
                .or_else(|| file().map(str::to_owned)),
            _ => None,
        })
        .filter(|w| !w.is_empty())
        .or_else(|| said("title").map(str::to_owned))
        .unwrap_or_default();
    let hint = said("id")
        .or_else(|| said("name"))
        .or_else(|| match kind {
            Kind::Link => said("href"),
            Kind::Picture | Kind::Video | Kind::Frame => file(),
            Kind::Field => said("type"),
            _ => None,
        })
        .unwrap_or_default();
    (name, hint.to_owned())
}

fn short(words: &str) -> String {
    words.chars().take(MAX_NAME).collect()
}

/// `body>main>div[2]>p`: where an element is, whatever it says.
fn path(doc: &HtmlDocument, id: NodeId) -> String {
    let mut steps = Vec::new();
    let mut next = Some(id);
    while let Some(id) = next {
        let Some(node) = doc.get_node(id) else {
            break;
        };
        next = node.parent.or_else(|| node.layout_parent.get());
        let tag = tag_of(node).unwrap_or("text");
        if tag == "html" {
            break;
        }
        let place = next.and_then(|p| doc.get_node(p)).map_or(1, |p| {
            1 + p
                .children
                .iter()
                .take_while(|c| **c != id)
                .filter(|c| doc.get_node(**c).and_then(tag_of) == Some(tag))
                .count()
        });
        steps.push(if place > 1 {
            format!("{tag}[{place}]")
        } else {
            tag.to_owned()
        });
        if steps.len() == 12 {
            break;
        }
    }
    steps.reverse();
    steps.join(">")
}

/// An item that is on the page to be seen, before it is given its name.
struct Placed {
    node: NodeId,
    chain: HashSet<NodeId>,
    rect: Rect,
    pieces: Vec<Rect>,
    cut: bool,
    scrolls: bool,
    right: f64,
    fixed: bool,
    spills: bool,
}

impl Placed {
    fn into_found(self, kind: Kind, name: String, hint: String, path: String) -> Found {
        let px = |v: f64| v.round().clamp(-1e7, 1e7) as i32;
        let r = self.rect;
        Found {
            item: Item {
                kind,
                name,
                hint,
                path,
                at: [px(r[0]), px(r[1]), px(width(r)), px(height(r))],
            },
            node: self.node,
            chain: self.chain,
            pieces: self.pieces,
            cut: self.cut,
            scrolls: self.scrolls,
            right: self.right,
            fixed: self.fixed,
            spills: self.spills,
        }
    }
}

/// Where a thing is and how much of it can be seen. `None` when none of it can.
fn place(
    doc: &HtmlDocument,
    node: NodeId,
    chain: HashSet<NodeId>,
    (rect, own): (Rect, Rect),
    pieces: Vec<Rect>,
    window: Window,
) -> Option<Placed> {
    // One pixel and less is the way to hide words from the eye and keep them for a screen reader.
    if width(rect) <= 1.5 || height(rect) <= 1.5 {
        return None;
    }
    for c in &chain {
        let Some(styles) = doc.get_node(*c).and_then(Node::primary_styles) else {
            continue;
        };
        if styles.get_effects().opacity == 0.0 {
            return None;
        }
        if *c == node && styles.get_inherited_box().visibility.to_css_string() != "visible" {
            return None;
        }
    }
    let (clip, scroll, sideways_scroll) = clips(doc, node);
    let clip = cross(clip, own);
    let kept = cross(rect, clip);
    // Wholly clipped away, or parked off the left or the top, as a closed side menu is.
    if width(kept) <= 1.5 || height(kept) <= 1.5 || rect[2] <= 0.0 || rect[3] <= 0.0 {
        return None;
    }
    let lost = |whole: f64, left: f64| whole - left > (whole * 0.1).max(4.0);
    let cut = lost(width(rect), width(kept)) || lost(height(rect), height(kept));
    let pieces = pieces
        .into_iter()
        .map(|p| cross(cross(p, clip), scroll))
        .filter(|p| width(*p) >= 1.0 && height(*p) >= 1.0)
        .collect();
    let fixed = chain.iter().any(|c| position(doc, *c) == "fixed");
    if fixed && rect[0] >= f64::from(window.width) {
        return None;
    }
    let stuck = chain
        .iter()
        .any(|c| matches!(position(doc, *c).as_str(), "fixed" | "sticky"));
    Some(Placed {
        fixed: stuck,
        spills: false,
        node,
        chain,
        rect,
        pieces,
        cut,
        scrolls: sideways_scroll,
        right: if sideways_scroll || fixed {
            0.0
        } else {
            kept[2]
        },
    })
}

fn position(doc: &HtmlDocument, id: NodeId) -> String {
    doc.get_node(id)
        .and_then(Node::primary_styles)
        .map(|s| s.get_box().position.to_css_string())
        .unwrap_or_default()
}

/// The `overflow-x` and `overflow-y` of a node.
fn overflow(doc: &HtmlDocument, id: NodeId) -> [String; 2] {
    doc.get_node(id)
        .and_then(Node::primary_styles)
        .map(|s| {
            [
                s.get_box().overflow_x.to_css_string(),
                s.get_box().overflow_y.to_css_string(),
            ]
        })
        .unwrap_or_default()
}

/// What the boxes around a node cut away for good, what they show at first and can scroll to the
/// rest of, and whether any of them scrolls sideways.
fn clips(doc: &HtmlDocument, node: NodeId) -> (Rect, Rect, bool) {
    let (mut clip, mut scroll, mut sideways) = (ALL, ALL, false);
    // Past a box that scrolls, what is cut away outside it only limits what is seen at first.
    let (mut slides_x, mut slides_y) = (false, false);
    let mut current = node;
    for _ in 0..512 {
        if position(doc, current) == "fixed" {
            break;
        }
        let Some(around) = doc.get_node(current).and_then(Node::containing_block) else {
            break;
        };
        current = around;
        let Some(box_) = doc.get_node(around) else {
            break;
        };
        // What these two say of overflow is said of the window.
        if matches!(tag_of(box_), Some("html" | "body")) {
            continue;
        }
        let [x, y] = overflow(doc, around);
        if x.is_empty() || (x == "visible" && y == "visible") {
            continue;
        }
        let Some(r) = doc.get_client_bounding_rect(around) else {
            continue;
        };
        let border = box_.final_layout().border;
        let inside = [
            r.x + f64::from(border.left),
            r.y + f64::from(border.top),
            r.x + r.width - f64::from(border.right),
            r.y + r.height - f64::from(border.bottom),
        ];
        let across = [inside[0], f64::MIN, inside[2], f64::MAX];
        match x.as_str() {
            "hidden" | "clip" if slides_x => scroll = cross(scroll, across),
            "hidden" | "clip" => clip = cross(clip, across),
            "auto" | "scroll" => {
                (sideways, slides_x) = (true, true);
                scroll = cross(scroll, across);
            }
            _ => {}
        }
        let down = [f64::MIN, inside[1], f64::MAX, inside[3]];
        match y.as_str() {
            "hidden" | "clip" if slides_y => scroll = cross(scroll, down),
            "hidden" | "clip" => clip = cross(clip, down),
            "auto" | "scroll" => {
                slides_y = true;
                scroll = cross(scroll, down);
            }
            _ => {}
        }
    }
    (clip, scroll, sideways)
}

/// What a box lets its own words be seen through: all of them, unless it hides its overflow.
/// Words ended with `...` on purpose are not counted as cut at the side.
fn own_box(doc: &HtmlDocument, node: NodeId, words: Rect) -> Rect {
    let [x, y] = overflow(doc, node);
    let hides = |said: &str| matches!(said, "hidden" | "clip");
    let Some(found) = doc.get_node(node) else {
        return ALL;
    };
    if matches!(tag_of(found), Some("html" | "body")) || !(hides(&x) || hides(&y)) {
        return ALL;
    }
    let Some(r) = doc.get_client_bounding_rect(node) else {
        return ALL;
    };
    let border = found.final_layout().border;
    let inside = moved(
        doc,
        node,
        [
            r.x + f64::from(border.left),
            r.y + f64::from(border.top),
            r.x + r.width - f64::from(border.right),
            r.y + r.height - f64::from(border.bottom),
        ],
    );
    let ellipsis = found.primary_styles().is_some_and(|styles| {
        styles
            .get_text()
            .text_overflow
            .to_css_string()
            .contains("ellipsis")
    });
    let mut own = ALL;
    if hides(&x) {
        (own[0], own[2]) = (inside[0], inside[2]);
        // The dots are the page's way of saying there is more.
        if ellipsis && width(cross(words, inside)) > 1.5 {
            (own[0], own[2]) = (words[0].min(inside[0]), words[2].max(inside[2]));
        }
    }
    if hides(&y) {
        (own[1], own[3]) = (inside[1], inside[3]);
    }
    own
}

/// How wide the page is, when that is wider than the window and it can be scrolled there, and
/// which box reaches furthest. Every box counts, not only the things listed: an empty one too wide
/// for the screen scrolls it all the same.
fn scrolls_to(doc: &HtmlDocument, order: &[NodeId], window: Window) -> Option<(u32, String)> {
    let root = doc.root_element();
    let body = root
        .children
        .iter()
        .copied()
        .find(|c| doc.get_node(*c).and_then(tag_of) == Some("body"));
    let held = [Some(root.id), body]
        .into_iter()
        .flatten()
        .any(|id| matches!(overflow(doc, id)[0].as_str(), "hidden" | "clip"));
    if held {
        return None;
    }
    let edge = f64::from(window.width) + 2.0;
    let mut widest = (edge, String::new());
    let mut looked = 0;
    for &id in order {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        let Some(tag) = tag_of(node) else {
            continue;
        };
        if matches!(tag, "html" | "body") {
            continue;
        }
        let Some(r) = doc.get_client_bounding_rect(id) else {
            continue;
        };
        if r.width < 1.5 || r.height < 1.5 {
            continue;
        }
        let rect = moved(doc, id, corners(r.x, r.y, r.width, r.height));
        // Only what reaches further than anything so far is asked about, which costs more.
        if rect[2] <= widest.0 + 0.5 {
            continue;
        }
        looked += 1;
        if looked > 20_000 {
            break;
        }
        if pinned(doc, id) {
            continue;
        }
        let (clip, _, sideways) = clips(doc, id);
        if sideways || width(cross(rect, clip)) < 1.0 {
            continue;
        }
        let right = cross(rect, clip)[2];
        // The first to reach that far is the outermost, which is the one to name.
        if right > widest.0 + 0.5 {
            let mut said = tag.to_owned();
            if let Some(id) = attr_of(node, "id") {
                said = format!("{tag}#{id}");
            } else if let Some(class) =
                attr_of(node, "class").and_then(|c| c.split_ascii_whitespace().next())
            {
                said = format!("{tag}.{class}");
            }
            widest = (right, said);
        }
    }
    (widest.0 > edge).then(|| (widest.0.ceil().min(1e7) as u32, widest.1))
}

/// Whether a box is stuck to the window, or inside one that is: the page does not scroll to it.
fn pinned(doc: &HtmlDocument, node: NodeId) -> bool {
    let mut current = Some(node);
    for _ in 0..512 {
        let Some(id) = current else { break };
        if position(doc, id) == "fixed" {
            return true;
        }
        current = doc.get_node(id).and_then(Node::containing_block);
    }
    false
}

/// Whether two boxes of ink are drawn over each other enough to be seen.
fn over(a: Rect, b: Rect) -> bool {
    let both = cross(a, b);
    let (w, h) = (width(both), height(both));
    if w <= 3.0 || h <= 3.0 {
        return false;
    }
    let smaller = (width(a) * height(a)).min(width(b) * height(b));
    w * h >= smaller * 0.15
}

fn inside(inner: Rect, outer: Rect) -> bool {
    inner[0] >= outer[0] - 2.0
        && inner[1] >= outer[1] - 2.0
        && inner[2] <= outer[2] + 2.0
        && inner[3] <= outer[3] + 2.0
}

/// Whether one thing is put on another on purpose: an icon or a label in a field, a caption or a
/// play button on a picture, a count on the corner of a button.
fn meant(doc: &HtmlDocument, under: &Found, over: &Found) -> bool {
    let area = |f: &Found| f64::from(f.item.at[2].max(0)) * f64::from(f.item.at[3].max(0));
    let box_of = |f: &Found| {
        let [x, y, w, h] = f.item.at.map(f64::from);
        [x, y, x + w, y + h]
    };
    let holds = matches!(
        under.item.kind,
        Kind::Field | Kind::Button | Kind::Picture | Kind::Video | Kind::Drawing | Kind::Frame
    );
    if holds && area(over) < area(under) * 0.5 && inside(box_of(over), box_of(under)) {
        return true;
    }
    let small = over.item.at[2] <= 48 && over.item.at[3] <= 32 && area(over) < area(under) * 0.5;
    let taken_out = over
        .chain
        .difference(&under.chain)
        .any(|c| position(doc, *c) == "absolute");
    let corner = matches!(
        under.item.kind,
        Kind::Button | Kind::Link | Kind::Picture | Kind::Field
    );
    small && taken_out && corner
}

/// What is wrong, and whether some of it had to be left out.
fn faults(doc: &HtmlDocument, found: &[Found], window: Window) -> (Vec<Fault>, bool) {
    // Each kind is kept up to its own limit, so that many of one cannot hide another.
    let (mut cut, mut past, mut spilled, mut over_each) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut capped = false;
    let mut keep = |list: &mut Vec<Fault>, fault| match list.len() < MAX_FAULTS {
        true => list.push(fault),
        false => capped = true,
    };
    for (i, f) in found.iter().enumerate() {
        if f.cut {
            keep(&mut cut, Fault::CutOff { a: i });
        }
        if f.spills {
            keep(&mut spilled, Fault::Spills { a: i });
        }
        if !f.scrolls && f.right > f64::from(window.width) + 4.0 {
            keep(&mut past, Fault::PastEdge { a: i });
        }
    }
    // On a page longer than the window, what passes under something stuck to it can be scrolled
    // out from under it.
    let slides = found.iter().any(|f| {
        f.item.at[1].saturating_add(f.item.at[3])
            > i32::try_from(window.height).unwrap_or(i32::MAX) + 4
    });
    // In order of where they start down the page, so that only neighbours are compared.
    let mut down: Vec<(Rect, usize)> = found
        .iter()
        .enumerate()
        .flat_map(|(i, f)| f.pieces.iter().map(move |p| (*p, i)))
        .collect();
    down.sort_by(|a, b| a.0[1].total_cmp(&b.0[1]));
    let mut seen = HashSet::new();
    let mut tried = 0usize;
    'all: for (n, (a, i)) in down.iter().enumerate() {
        for (b, j) in &down[n + 1..] {
            if b[1] >= a[3] - 3.0 {
                break;
            }
            tried += 1;
            if over_each.len() >= MAX_FAULTS || tried > 2_000_000 {
                capped = true;
                break 'all;
            }
            let pair = ((*i).min(*j), (*i).max(*j));
            if i == j || !over(*a, *b) || seen.contains(&pair) {
                continue;
            }
            let (x, y) = (&found[pair.0], &found[pair.1]);
            // What is inside a thing is meant to be drawn on it.
            if (slides && x.fixed != y.fixed)
                || x.chain.contains(&y.node)
                || y.chain.contains(&x.node)
                || meant(doc, x, y)
                || meant(doc, y, x)
            {
                continue;
            }
            seen.insert(pair);
            over_each.push(Fault::Overlap {
                a: pair.0,
                b: pair.1,
            });
        }
    }
    let mut out = cut;
    out.extend(spilled);
    out.extend(past);
    out.extend(over_each);
    (out, capped)
}

impl Look {
    /// Cut a look handed back by a caller to the sizes one made here can have.
    pub fn bound(&mut self) {
        self.items.truncate(MAX_ITEMS);
        self.faults.truncate(4 * MAX_FAULTS);
        self.url = self.url.chars().take(2000).collect();
        self.widest = short(&self.widest);
        for item in &mut self.items {
            item.name = short(&item.name);
            item.hint = short(&item.hint);
            item.path = item.path.chars().take(4 * MAX_NAME).collect();
        }
    }
}
