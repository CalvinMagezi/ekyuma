//! What a page's stylesheets keep from view. The same engine as the picture styles the page, and the
//! answer is which elements a person would not see. Nothing is painted.

use std::collections::{HashMap, HashSet};

use blitz_html::HtmlDocument;
use ekyuma_dom::{Document, ElementBox, NodeId, Window};
use style::computed_values::pointer_events::T as PointerEvents;
use style::computed_values::visibility::T as Visibility;
use style::values::specified::ui::CursorKind;
use style_traits::ToCss as _;
use url::Url;

use crate::prepare::{close_selects, readable};
use crate::{Options, RenderError, UA_EXTRA, load, on_big_stack};

/// Ties an element of the engine's copy back to the element it was made from.
const TAG: &str = "data-ek-n";

/// Past these a page is not styled: the pass runs for every snapshot, and its cost grows with both.
const MAX_ELEMENTS: usize = 20_000;
const MAX_CSS: usize = 2 << 20;
/// Inline elements given a rectangle. The engine finds each by going through its whole paragraph,
/// so a paragraph of thousands would take seconds. The ones past this have none.
const MAX_INLINE: u32 = 2_000;

/// The elements a page's styles keep from view.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Unseen {
    /// Under `display: none`, or `visibility: hidden`.
    pub hidden: HashSet<NodeId>,
    /// Where the pointer turns into a hand: the outermost element that does it. A page says this of
    /// what it means to be clicked, whatever tag it is.
    pub pointer: HashSet<NodeId>,
    /// Where `pointer-events: none` lets a click pass through.
    pub dead: HashSet<NodeId>,
    /// Stylesheets the page names that could not be had.
    pub missing: u32,
}

/// Style `document`, served from `base_url`, in `window`. `fetch` gets the address of
/// each stylesheet and returns its bytes, or `None` when it may not or could not be had. Nothing
/// else the page names is asked for. `None` when nothing on the page could style it.
pub fn unseen_by_style(
    document: &Document,
    base_url: &str,
    window: Window,
    fetch: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> Result<Option<Unseen>, RenderError> {
    laid_out(
        document,
        base_url,
        window,
        fetch,
        None,
        |doc, ids, missing| {
            let (hidden, pointer, dead) = collect(doc, ids);
            Unseen {
                hidden,
                pointer,
                dead,
                missing,
            }
        },
    )
}

/// Lay `document` out as [`unseen_by_style`] styles it, and say where each element is. A page with
/// no styles of its own is laid out too, the way a browser shows it.
pub fn element_boxes(
    document: &Document,
    base_url: &str,
    window: Window,
    fetch: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> Result<HashMap<NodeId, ElementBox>, RenderError> {
    laid_out(
        document,
        base_url,
        window,
        fetch,
        Some(UA_EXTRA),
        move |doc, ids, _| boxes(doc, ids, window),
    )
    .map(Option::unwrap_or_default)
}

/// Style and lay out a copy of the page and `read` the result. `ids` names the element of
/// `document` that each tag in the copy was made from. `None` when there is nothing to read.
fn laid_out<T: Send>(
    document: &Document,
    base_url: &str,
    window: Window,
    fetch: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    // Given for measuring: the picture's own defaults, and a page with no styles is laid out too.
    measuring: Option<&'static str>,
    read: impl FnOnce(&HtmlDocument, &[NodeId], u32) -> T + Send,
) -> Result<Option<T>, RenderError> {
    let Ok(base) = Url::parse(base_url) else {
        return Ok(None);
    };
    let mut copy = document.for_style();
    let mut sheets = HashSet::new();
    let mut inline = 0;
    let mut styled = false;
    for id in copy.descendants(copy.root()) {
        match copy.tag(id) {
            // Nothing inside either is part of the page as shown, though the engine would apply
            // styles written there. The element stays, so that `:first-child` and `+` count it.
            Some("noscript") => {
                if copy.set_text_content(id, "").is_err() {
                    copy.detach(id);
                }
            }
            Some("template") => {
                if let Some(contents) = copy.template_contents(id) {
                    for child in copy.children(contents).collect::<Vec<_>>() {
                        copy.detach(child);
                    }
                }
            }
            Some("style") => {
                let css = copy.text_content(id);
                inline += css.len();
                let kind = copy.attr(id, "type").map(str::to_ascii_lowercase);
                let applies = matches!(kind.as_deref(), None | Some("" | "text/css"));
                match medium(&copy, id) {
                    Some(medium) if applies && !runaway(&css) => {
                        styled = true;
                        sheets.extend(imports(&css, &base));
                        let said = match medium {
                            Some(medium) => for_medium(&css, &medium),
                            None => Some(css),
                        };
                        match said {
                            Some(css) if copy.set_text_content(id, &readable(&css)).is_ok() => {}
                            _ => copy.detach(id),
                        }
                    }
                    _ => copy.detach(id),
                }
            }
            Some("link") if is_sheet(&copy, id) || turns_into_sheet(&copy, id) => {
                let href = copy.attr(id, "href").map(str::trim).unwrap_or_default();
                let url = (!href.is_empty()).then(|| base.join(href).ok()).flatten();
                let off = copy.attr(id, "disabled").is_some();
                // A sheet loaded out of the way names its medium only until it has arrived.
                let late = script_sets(&copy, id, "media");
                let medium = medium(&copy, id).map(|m| m.filter(|_| !late));
                match (url, medium) {
                    (Some(url), Some(medium)) if !off => {
                        styled = true;
                        sheets.insert(url.to_string());
                        copy.set_attr(id, "rel", "stylesheet");
                        // The engine does not read `media` on a link, but does on an import.
                        if let Some(medium) = medium {
                            let import = format!("@import url(\"{url}\") {medium};");
                            if let Ok(wrapper) = copy.create_element("style")
                                && copy.set_text_content(wrapper, &import).is_ok()
                                && let Some(parent) = copy.parent(id)
                            {
                                let _ = copy.insert_before(parent, wrapper, Some(id));
                            }
                            copy.detach(id);
                        }
                    }
                    _ => copy.detach(id),
                }
            }
            _ => {}
        }
    }
    let mut ids = Vec::new();
    for id in copy.descendants(copy.root()) {
        if copy.element(id).is_none() {
            continue;
        }
        // Whether a popover is open is not tracked, so it is not taken to be closed.
        copy.remove_attr(id, "popover");
        styled |= copy.attr(id, "style").is_some();
        copy.set_attr(id, TAG, &ids.len().to_string());
        ids.push(id);
    }
    if !styled && measuring.is_none() {
        return Ok(None);
    }
    if ids.len() > MAX_ELEMENTS || inline > MAX_CSS {
        return Err(RenderError::Failed);
    }
    if measuring.is_some() {
        close_selects(&mut copy);
    }
    let html = copy.outer_html(copy.root());
    on_big_stack(fetch, move |fetch| {
        let mut missing = HashSet::new();
        let mut css = inline;
        let mut only_sheets = |url: &str| {
            if !sheets.contains(url) {
                return None;
            }
            let got = fetch(url).filter(|sheet| {
                css + sheet.len() <= MAX_CSS && !runaway(&String::from_utf8_lossy(sheet))
            });
            match (&got, Url::parse(url)) {
                (Some(sheet), Ok(at)) => {
                    css += sheet.len();
                    sheets.extend(imports(&String::from_utf8_lossy(sheet), &at));
                }
                _ => {
                    missing.insert(url.to_owned());
                }
            }
            got
        };
        let (doc, _) = load(
            &html,
            base_url,
            Options {
                width: window.width,
                height: window.height,
                full_page: false,
            },
            measuring.as_slice(),
            &mut only_sheets,
        );
        let missing = u32::try_from(missing.len()).unwrap_or(u32::MAX);
        Ok(Some(read(&doc, &ids, missing)))
    })
}

fn is_sheet(document: &Document, id: NodeId) -> bool {
    document.attr(id, "rel").is_some_and(|rel| {
        let mut words = rel.split_ascii_whitespace();
        words.clone().any(|w| w.eq_ignore_ascii_case("stylesheet"))
            && !words.any(|w| w.eq_ignore_ascii_case("alternate"))
    })
}

/// A preload that makes itself a sheet once it has arrived.
fn turns_into_sheet(document: &Document, id: NodeId) -> bool {
    document
        .attr(id, "rel")
        .is_some_and(|r| r.trim().eq_ignore_ascii_case("preload"))
        && document
            .attr(id, "as")
            .is_some_and(|a| a.eq_ignore_ascii_case("style"))
        && script_sets(document, id, "rel")
}

/// Whether the element's `onload` assigns `this.<name>`. Its `load` is not run here, so what it
/// would have done is taken as done.
fn script_sets(document: &Document, id: NodeId, name: &str) -> bool {
    let script: String = document
        .attr(id, "onload")
        .unwrap_or_default()
        .split_whitespace()
        .collect();
    script
        .split(&format!("this.{name}="))
        .skip(1)
        .any(|after| !after.starts_with('='))
}

/// The `media` of a sheet: `None` when it cannot be taken, `Some(None)` when it applies anyway.
fn medium(document: &Document, id: NodeId) -> Option<Option<String>> {
    let medium = document
        .attr(id, "media")
        .map(str::trim)
        .unwrap_or_default();
    if medium.contains(['<', '{', '}', ';', '"', '\'']) {
        return None;
    }
    let plain = medium.is_empty()
        || medium.eq_ignore_ascii_case("all")
        || medium.eq_ignore_ascii_case("screen");
    Some((!plain).then(|| medium.to_owned()))
}

/// A `<style>` for one medium, said the way the engine reads it. `None` when its braces do not
/// balance, because what follows a stray one would apply to the screen.
fn for_medium(css: &str, medium: &str) -> Option<String> {
    let mut imports = String::new();
    let mut rest = css.trim_start();
    // Imports come first in a sheet, and cannot be put inside a block.
    while rest.starts_with("@import") || rest.starts_with("@charset") {
        let (rule, after) = rest.split_once(';')?;
        if rule.starts_with("@import") {
            // One that already names a medium keeps its own.
            let ends = rule.trim_end().ends_with(['"', '\'', ')']);
            imports.push_str(rule);
            if ends {
                imports.push(' ');
                imports.push_str(medium);
            }
            imports.push(';');
        }
        rest = after.trim_start();
    }
    braces(rest)
        .1
        .then(|| format!("{imports}\n@media {medium} {{\n{rest}\n}}"))
}

/// The most that nested rules may multiply to, and go deep.
const MAX_NESTING: u64 = 512;
const MAX_BLOCKS: usize = 32;

/// Whether a sheet's nesting would keep the engine busy without end: each `&` in a rule repeats
/// everything the rules around it stand for.
fn runaway(css: &str) -> bool {
    braces(css).0 > MAX_NESTING
}

/// Walk the blocks of a sheet, outside strings and comments, and answer with the heaviest nesting
/// and whether the braces balance.
fn braces(css: &str) -> (u64, bool) {
    let mut stray = false;
    let mut chars = css.chars().peekable();
    let mut open: Vec<u64> = Vec::new();
    let (mut ampersands, mut heaviest) = (0u64, 0u64);
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '"' | '\'' => {
                while let Some(d) = chars.next() {
                    match d {
                        '\\' => {
                            chars.next();
                        }
                        d if d == c || d == '\n' => break,
                        _ => {}
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for d in chars.by_ref() {
                    if last == '*' && d == '/' {
                        break;
                    }
                    last = d;
                }
            }
            '&' => ampersands += 1,
            ';' => ampersands = 0,
            '{' => {
                let outer = open.last().copied().unwrap_or(1);
                let weight = outer.saturating_mul(ampersands.max(1));
                heaviest = heaviest.max(weight);
                if open.len() >= MAX_BLOCKS {
                    heaviest = u64::MAX;
                }
                open.push(weight);
                ampersands = 0;
            }
            '}' => {
                stray |= open.pop().is_none();
                ampersands = 0;
            }
            _ => {}
        }
    }
    (heaviest, open.is_empty() && !stray)
}

/// The addresses a sheet imports.
fn imports(css: &str, base: &Url) -> Vec<String> {
    css.split("@import")
        .skip(1)
        .filter_map(|rest| {
            let rest = rest.trim_start();
            let rest = rest.strip_prefix("url(").unwrap_or(rest).trim_start();
            let address = match rest.chars().next()? {
                quote @ ('"' | '\'') => rest[1..].split(quote).next()?,
                _ => rest.split([')', ';', ' ']).next()?,
            };
            Some(base.join(address.trim()).ok()?.to_string())
        })
        .collect()
}

type Sets = (HashSet<NodeId>, HashSet<NodeId>, HashSet<NodeId>);

fn collect(doc: &HtmlDocument, ids: &[NodeId]) -> Sets {
    let (mut hidden, mut pointer) = (HashSet::new(), HashSet::new());
    let mut dead = HashSet::new();
    let mut stack = vec![(doc.root_element().id, false, false)];
    while let Some((id, mut gone, mut hand)) = stack.pop() {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        if let Some(element) = node.element_data() {
            let styles = node.primary_styles();
            gone |= styles
                .as_ref()
                .is_some_and(|s| s.get_box().get_display().is_none());
            let invisible = styles
                .as_ref()
                .is_some_and(|s| s.get_inherited_box().visibility != Visibility::Visible);
            let pointing = styles
                .as_ref()
                .is_some_and(|s| s.get_inherited_ui().cursor.keyword == CursorKind::Pointer);
            // Inherited, so a child that asks for the pointer back is left out of the set.
            let passed = styles
                .as_ref()
                .is_some_and(|s| s.get_inherited_ui().pointer_events == PointerEvents::None);
            let starts = pointing && !hand;
            hand = pointing;
            let ours = element
                .attrs()
                .iter()
                .find(|a| &*a.name.local == TAG)
                .and_then(|a| ids.get(a.value.parse::<usize>().ok()?));
            if let Some(ours) = ours {
                if gone || invisible {
                    hidden.insert(*ours);
                }
                if starts {
                    pointer.insert(*ours);
                }
                if passed {
                    dead.insert(*ours);
                }
            }
        }
        stack.extend(node.children.iter().map(|c| (*c, gone, hand)));
    }
    (hidden, pointer, dead)
}

/// Every tagged element's box. The root element answers for the window, as it does in a browser.
fn boxes(doc: &HtmlDocument, ids: &[NodeId], window: Window) -> HashMap<NodeId, ElementBox> {
    let root = doc.root_element().id;
    let mut out = HashMap::new();
    let mut inline = 0;
    let mut stack = vec![(root, false)];
    while let Some((id, mut gone)) = stack.pop() {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        if let Some(element) = node.element_data() {
            let styles = node.primary_styles();
            gone |= styles
                .as_ref()
                .is_none_or(|s| s.get_box().get_display().is_none());
            let display = styles.as_ref().map_or_else(
                || "none".to_owned(),
                |s| s.get_box().get_display().to_css_string(),
            );
            let mut found = ElementBox {
                // `display: contents` has children on screen and no box of its own.
                shown: !gone && display != "contents",
                position: styles.as_ref().map_or_else(
                    || "static".to_owned(),
                    |s| s.get_box().position.to_css_string(),
                ),
                visible: styles
                    .as_ref()
                    .is_none_or(|s| s.get_inherited_box().visibility == Visibility::Visible),
                display,
                ..ElementBox::default()
            };
            inline += u32::from(found.display == "inline");
            if found.shown && (found.display != "inline" || inline <= MAX_INLINE) {
                if let Some(r) = doc.get_client_bounding_rect(id) {
                    found.rect = [r.x, r.y, r.width, r.height];
                }
                if let Some(r) = doc.offset_rect(id) {
                    found.offset = [r.x, r.y, r.width, r.height];
                }
                found.client = [node.client_width().into(), node.client_height().into()];
                found.scroll = [node.scroll_width().into(), node.scroll_height().into()];
                if id == root {
                    found.client = [window.width.into(), window.height.into()];
                    found.scroll = [
                        found.scroll[0].max(window.width.into()),
                        found.scroll[1].max(window.height.into()),
                    ];
                }
            }
            if let Some(ours) = element
                .attrs()
                .iter()
                .find(|a| &*a.name.local == TAG)
                .and_then(|a| ids.get(a.value.parse::<usize>().ok()?))
            {
                out.insert(*ours, found);
            }
        }
        stack.extend(node.children.iter().map(|c| (*c, gone)));
    }
    out
}
