//! Controls a page builds out of other elements: ARIA roles, click handlers and hand pointers.
//! A person sees a button, so an agent is offered one.

use ekyuma_dom::{Document, Element, NodeId, NodeKind};

use crate::SnapNode;
use crate::build::{Ctx, clip, collapse, hidden, skipped_tag};

/// Roles an agent acts on.
pub(crate) fn widget_role(e: &Element) -> Option<&'static str> {
    Some(match e.attr("role")?.split_whitespace().next()? {
        "button" => "button",
        "link" => "link",
        "tab" => "tab",
        "menuitem" => "menuitem",
        "menuitemcheckbox" => "menuitemcheckbox",
        "menuitemradio" => "menuitemradio",
        "option" => "option",
        "switch" => "switch",
        "checkbox" => "checkbox",
        "radio" => "radio",
        "combobox" => "combobox",
        "textbox" => "textbox",
        "searchbox" => "searchbox",
        "slider" => "slider",
        "spinbutton" => "spinbutton",
        "treeitem" => "treeitem",
        _ => return None,
    })
}

/// Roles that say what a part of the page is.
pub(crate) fn group_role(e: &Element) -> Option<&'static str> {
    Some(match e.attr("role")?.split_whitespace().next()? {
        "dialog" => "dialog",
        "alertdialog" => "alertdialog",
        "alert" => "alert",
        "status" => "status",
        "tablist" => "tablist",
        "tabpanel" => "tabpanel",
        "menu" | "menubar" => "menu",
        "listbox" => "listbox",
        "tree" => "tree",
        "table" | "grid" | "treegrid" => "table",
        "row" => "row",
        "cell" | "gridcell" => "cell",
        "columnheader" | "rowheader" => "columnheader",
        "list" => "list",
        "listitem" => "listitem",
        "navigation" => "navigation",
        "search" => "search",
        _ => return None,
    })
}

/// What an element says outright about being clicked: an `onclick` attribute, a place in the tab
/// order, or a hand pointer.
pub(crate) fn says_clickable(cx: &Ctx, id: NodeId, e: &Element) -> bool {
    e.has_attr("onclick")
        || e.attr("tabindex")
            .is_some_and(|t| t.trim().parse::<i32>().is_ok_and(|t| t >= 0))
        || cx.pointer(id)
}

/// Whether an element is offered for pressing on the strength of what it says or does. An `onclick`
/// attribute and a hand pointer are meant for a person. A listener or a place in the tab order is
/// weaker: pages put both on whole regions, so it counts only on something small with nothing else
/// to press inside.
pub(crate) fn pressed(cx: &Ctx, id: NodeId, e: &Element) -> bool {
    if e.tag() == "label" {
        return false;
    }
    if e.has_attr("onclick") || cx.pointer(id) {
        return true;
    }
    let weak = cx.overrides.listening.contains(&id) || says_clickable(cx, id, e);
    weak && !holds_controls(cx, id) && reads_as_one(cx, id, false)
}

const ONE_LINE_ELEMENTS: usize = 30;
const ONE_LINE_CHARS: usize = 200;

/// Whether what is under `id` can be said in one line without losing anything. A control the page
/// declared with a role may hold a heading; a guessed one may not.
pub(crate) fn reads_as_one(cx: &Ctx, id: NodeId, declared: bool) -> bool {
    let (mut elements, mut chars) = (0, 0);
    let mut stack: Vec<NodeId> = cx.doc.children(id).collect();
    while let Some(n) = stack.pop() {
        match cx.doc.kind(n) {
            NodeKind::Text(t) => {
                chars += t
                    .split_whitespace()
                    .map(|w| w.chars().count() + 1)
                    .sum::<usize>();
            }
            NodeKind::Element(e) => {
                if hidden(e) || skipped_tag(e.tag()) {
                    continue;
                }
                let parts = matches!(e.tag(), "table" | "ul" | "ol" | "form" | "dialog")
                    || (!declared && matches!(e.tag(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6"));
                if parts {
                    return false;
                }
                elements += 1;
                stack.extend(cx.doc.children(n));
            }
            _ => {}
        }
        if elements > ONE_LINE_ELEMENTS || chars > ONE_LINE_CHARS {
            return false;
        }
    }
    true
}

/// Whether something under `id` is offered on its own, so `id` is a box around it.
pub(crate) fn holds_controls(cx: &Ctx, id: NodeId) -> bool {
    cx.doc.descendants(id).into_iter().any(|d| {
        d != id
            && cx.doc.element(d).is_some_and(|e| {
                matches!(
                    e.tag(),
                    "button" | "input" | "select" | "textarea" | "summary"
                ) || (e.tag() == "a" && e.has_attr("href"))
                    || widget_role(e).is_some()
                    || says_editable(e) == Some(true)
                    || says_clickable(cx, d, e)
                    || cx.overrides.listening.contains(&d)
            })
    })
}

/// Add what ARIA says of a control to its line.
pub(crate) fn states(e: &Element, n: &mut SnapNode, whole: bool) {
    let said = |name: &str| e.attr(name).map(|v| v.trim().to_ascii_lowercase());
    if said("aria-disabled").as_deref() == Some("true") {
        n.disabled = true;
    }
    if said("aria-required").as_deref() == Some("true") {
        n.required = true;
    }
    if let Some(c) = said("aria-checked") {
        n.checked = Some(c == "true");
    }
    if said("aria-selected").as_deref() == Some("true") {
        n.states.push("selected");
    }
    match said("aria-expanded").as_deref() {
        Some("true") => n.states.push("expanded"),
        Some("false") => n.states.push("collapsed"),
        _ => {}
    }
    if said("aria-pressed").as_deref() == Some("true") {
        n.states.push("pressed");
    }
    if said("aria-current").is_some_and(|c| c != "false") {
        n.states.push("current");
    }
    if n.value.is_none()
        && matches!(n.role, "slider" | "spinbutton")
        && let Some(v) = e.attr("aria-valuetext").or_else(|| e.attr("aria-valuenow"))
    {
        n.value = Some(clip(whole, collapse(v)));
    }
}

/// What a `contenteditable` attribute says, or `None` when it leaves the answer to what is above.
fn says_editable(e: &Element) -> Option<bool> {
    match e.attr("contenteditable")?.to_ascii_lowercase().as_str() {
        "" | "true" | "plaintext-only" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Whether an element's text may be typed over: it, or the nearest element above it that says, is
/// `contenteditable`. Form controls are typed into by their own rules and are not counted.
pub fn is_editable(doc: &Document, id: NodeId) -> bool {
    if matches!(
        doc.tag(id),
        None | Some("input" | "textarea" | "select" | "button")
    ) {
        return false;
    }
    let mut at = Some(id);
    while let Some(n) = at {
        if let Some(said) = doc.element(n).and_then(says_editable) {
            return said;
        }
        at = doc.parent(n);
    }
    false
}

/// Whether the page says this box is not to be written in just now: `aria-disabled` on it or
/// anything around it, or `aria-readonly` on it or the editable box around it.
pub fn is_write_locked(doc: &Document, id: NodeId) -> bool {
    let says = |n: NodeId, name: &str| {
        doc.attr(n, name)
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
    };
    let mut at = Some(id);
    while let Some(n) = at {
        if says(n, "aria-disabled") || (says(n, "aria-readonly") && is_editable(doc, n)) {
            return true;
        }
        at = doc.parent(n);
    }
    false
}

/// Whether an element is an editable box of its own: editable, with nothing editable around it.
pub(crate) fn is_editing_host(doc: &Document, id: NodeId) -> bool {
    doc.element(id).and_then(says_editable) == Some(true)
        && doc.parent(id).is_none_or(|p| !is_editable(doc, p))
        && is_editable(doc, id)
}

/// Whether a form control is switched off: itself, the button around it, or its `<fieldset>`.
pub fn is_disabled(doc: &Document, id: NodeId) -> bool {
    let control =
        |n: NodeId| matches!(doc.tag(n), Some("button" | "input" | "select" | "textarea"));
    let mut at = Some(id);
    let mut inside = None;
    let mut field = None;
    while let Some(n) = at {
        if field.is_none() && control(n) {
            field = Some(n);
        }
        if let Some(e) = doc.element(n) {
            if field == Some(n) && e.has_attr("disabled") {
                return true;
            }
            // A fieldset's own legend is not switched off with it.
            if field.is_some()
                && e.is_html("fieldset")
                && e.has_attr("disabled")
                && inside.is_none_or(|c| doc.tag(c) != Some("legend"))
            {
                return true;
            }
        }
        inside = Some(n);
        at = doc.parent(n);
    }
    false
}
