//! What a page's stylesheets keep from view. The same engine as the picture styles the page, and the
//! answer is which elements a person would not see at all. Nothing is painted.

use std::collections::HashSet;

use blitz_html::HtmlDocument;
use ekyuma_dom::{Document, NodeId, Unseen};
use style::computed_values::visibility::T as Visibility;

use crate::{Options, RenderError, load, on_big_stack};

/// Ties an element of the engine's copy back to the element it was made from.
const TAG: &str = "data-ek-n";

/// Style `document`, served from `base_url`, in the default window. `fetch` gets the address of
/// each stylesheet and returns its bytes, or `None` when it may not or could not be had. Pictures
/// and fonts change nothing here and are never asked for.
pub fn unseen_by_style(
    document: &Document,
    base_url: &str,
    fetch: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> Result<Unseen, RenderError> {
    let mut copy = document.clone();
    let mut ids = Vec::new();
    for id in copy.descendants(copy.root()) {
        if copy.element(id).is_none() {
            continue;
        }
        // The engine reads `noscript` as markup, where nothing else here has looked.
        if copy.tag(id) == Some("noscript") {
            copy.detach(id);
            continue;
        }
        // Whether a popover is open is not tracked, so it is not taken to be closed.
        copy.remove_attr(id, "popover");
        copy.set_attr(id, TAG, &ids.len().to_string());
        ids.push(id);
    }
    let sheets = stylesheets(document, base_url);
    let html = copy.outer_html(copy.root());
    on_big_stack(fetch, move |fetch| {
        let mut only_sheets = |url: &str| {
            // A linked sheet, or one a sheet imports.
            let named = sheets.contains(url)
                || url::Url::parse(url).is_ok_and(|u| u.path().ends_with(".css"));
            if named { fetch(url) } else { None }
        };
        let (doc, _) = load(&html, base_url, Options::default(), &[], &mut only_sheets);
        Ok(collect(&doc, &ids))
    })
}

fn stylesheets(document: &Document, base_url: &str) -> HashSet<String> {
    let Ok(base) = url::Url::parse(base_url) else {
        return HashSet::new();
    };
    document
        .elements_by_tag("link")
        .into_iter()
        .filter(|l| {
            document.attr(*l, "rel").is_some_and(|r| {
                r.split_ascii_whitespace()
                    .any(|w| w.eq_ignore_ascii_case("stylesheet"))
            })
        })
        .filter_map(|l| base.join(document.attr(l, "href")?.trim()).ok())
        .map(String::from)
        .collect()
}

fn collect(doc: &HtmlDocument, ids: &[NodeId]) -> Unseen {
    let mut unseen = Unseen::default();
    let mut stack = vec![doc.root_element().id];
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        if let Some(element) = node.element_data()
            && let Some(styles) = node.primary_styles()
        {
            let ours = element
                .attrs()
                .iter()
                .find(|a| &*a.name.local == TAG)
                .and_then(|a| ids.get(a.value.parse::<usize>().ok()?))
                .copied();
            let gone = styles.get_box().get_display().is_none();
            if let Some(ours) = ours {
                if gone {
                    unseen.gone.insert(ours);
                } else if styles.get_inherited_box().visibility != Visibility::Visible {
                    unseen.invisible.insert(ours);
                }
            }
            if gone {
                continue;
            }
        }
        stack.extend(node.children.iter().copied());
    }
    unseen
}
