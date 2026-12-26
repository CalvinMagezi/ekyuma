//! What a page's stylesheets keep from view. The same engine as the picture styles the page, and the
//! answer is which elements a person would not see. Nothing is painted.

use std::collections::HashSet;

use blitz_html::HtmlDocument;
use ekyuma_dom::{Document, NodeId};
use style::computed_values::visibility::T as Visibility;
use url::Url;

use crate::{Options, RenderError, load, on_big_stack};

/// Ties an element of the engine's copy back to the element it was made from.
const TAG: &str = "data-ek-n";

/// Past these a page is not styled: the pass runs for every snapshot, and its cost grows with both.
const MAX_ELEMENTS: usize = 20_000;
const MAX_CSS: usize = 2 << 20;

/// The elements a page's styles keep from view.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Unseen {
    /// Under `display: none`, or `visibility: hidden`.
    pub hidden: HashSet<NodeId>,
    /// Stylesheets the page names that could not be had.
    pub missing: u32,
}

/// Style `document`, served from `base_url`, in the default window. `fetch` gets the address of
/// each stylesheet and returns its bytes, or `None` when it may not or could not be had. Nothing
/// else the page names is asked for. `None` when nothing on the page could style it.
pub fn unseen_by_style(
    document: &Document,
    base_url: &str,
    fetch: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> Result<Option<Unseen>, RenderError> {
    let Ok(base) = Url::parse(base_url) else {
        return Ok(None);
    };
    let mut copy = document.clone();
    let mut sheets = HashSet::new();
    let mut inline = 0;
    let mut styled = false;
    for id in copy.descendants(copy.root()) {
        match copy.tag(id) {
            // Neither is part of the page as shown, whatever styles are written inside. The engine
            // would read and apply them.
            Some("noscript" | "template") => copy.detach(id),
            Some("style") => {
                let css = copy.text_content(id);
                inline += css.len();
                let kind = copy.attr(id, "type").map(str::to_ascii_lowercase);
                match medium(&copy, id) {
                    Some(medium) if matches!(kind.as_deref(), None | Some("" | "text/css")) => {
                        styled = true;
                        sheets.extend(imports(&css, &base));
                        if let Some(medium) = medium
                            && copy
                                .set_text_content(id, &format!("@media {medium} {{ {css} }}"))
                                .is_err()
                        {
                            copy.detach(id);
                        }
                    }
                    _ => copy.detach(id),
                }
            }
            Some("link") if is_sheet(&copy, id) => {
                let href = copy.attr(id, "href").map(str::trim).unwrap_or_default();
                let url = (!href.is_empty()).then(|| base.join(href).ok()).flatten();
                let off = copy.attr(id, "disabled").is_some();
                match (url, medium(&copy, id)) {
                    (Some(url), Some(medium)) if !off => {
                        styled = true;
                        sheets.insert(url.to_string());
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
    if !styled {
        return Ok(None);
    }
    if ids.len() > MAX_ELEMENTS || inline > MAX_CSS {
        return Err(RenderError::Failed);
    }
    let html = copy.outer_html(copy.root());
    on_big_stack(fetch, move |fetch| {
        let mut missing = HashSet::new();
        let mut css = inline;
        let mut only_sheets = |url: &str| {
            if !sheets.contains(url) {
                return None;
            }
            let got = fetch(url).filter(|sheet| css + sheet.len() <= MAX_CSS);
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
        let (doc, _) = load(&html, base_url, Options::default(), &[], &mut only_sheets);
        Ok(Some(Unseen {
            hidden: collect(&doc, &ids),
            missing: u32::try_from(missing.len()).unwrap_or(u32::MAX),
        }))
    })
}

fn is_sheet(document: &Document, id: NodeId) -> bool {
    document.attr(id, "rel").is_some_and(|rel| {
        let mut words = rel.split_ascii_whitespace();
        words.clone().any(|w| w.eq_ignore_ascii_case("stylesheet"))
            && !words.any(|w| w.eq_ignore_ascii_case("alternate"))
    })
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

fn collect(doc: &HtmlDocument, ids: &[NodeId]) -> HashSet<NodeId> {
    let mut hidden = HashSet::new();
    let mut stack = vec![(doc.root_element().id, false)];
    while let Some((id, mut gone)) = stack.pop() {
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
            if (gone || invisible)
                && let Some(ours) = element
                    .attrs()
                    .iter()
                    .find(|a| &*a.name.local == TAG)
                    .and_then(|a| ids.get(a.value.parse::<usize>().ok()?))
            {
                hidden.insert(*ours);
            }
        }
        stack.extend(node.children.iter().map(|c| (*c, gone)));
    }
    hidden
}
