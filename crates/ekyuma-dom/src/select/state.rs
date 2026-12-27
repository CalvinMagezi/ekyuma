//! The pseudo-classes about fields, which ask what a field holds now and not only what the page
//! was written with.

use crate::dom::{Document, Element, Namespace, NodeId};

/// What has been done to the fields since the page was written.
pub trait FieldState {
    /// Whether a box has been ticked or unticked.
    fn checked(&self, _id: NodeId) -> Option<bool> {
        None
    }
    /// What has been typed into a field, or picked in a select.
    fn value(&self, _id: NodeId) -> Option<&str> {
        None
    }
}

/// The fields as the page wrote them.
pub struct AsWritten;

impl FieldState for AsWritten {}

#[derive(Debug, Clone, Copy)]
pub(super) enum Pseudo {
    Checked,
    Disabled,
    Enabled,
    Required,
    Optional,
    ReadOnly,
    ReadWrite,
    PlaceholderShown,
    Link,
    Defined,
    /// A field that takes part in validation.
    Field,
}

pub(super) fn is(doc: &Document, fields: &dyn FieldState, p: Pseudo, id: NodeId) -> bool {
    let Some(e) = doc.element(id) else {
        return false;
    };
    if matches!(p, Pseudo::Defined) {
        // No custom element is ever defined here.
        return e.namespace() != Namespace::Html || !e.tag().contains('-');
    }
    if e.namespace() != Namespace::Html {
        // An SVG `a` is a link too. Only reading applies to the rest.
        return match p {
            Pseudo::Link => e.tag() == "a" && e.has_attr("href"),
            Pseudo::ReadOnly => true,
            _ => false,
        };
    }
    let tag = e.tag();
    let can_be_disabled = matches!(
        tag,
        "button" | "input" | "select" | "textarea" | "optgroup" | "option" | "fieldset"
    );
    match p {
        Pseudo::Checked => match tag {
            "input" if kind(e, &["checkbox", "radio"]) => {
                fields.checked(id).unwrap_or(e.has_attr("checked"))
            }
            "option" => picked(doc, fields, id),
            _ => false,
        },
        Pseudo::Disabled => can_be_disabled && disabled(doc, id),
        Pseudo::Enabled => can_be_disabled && !disabled(doc, id),
        Pseudo::Required => {
            matches!(tag, "input" | "select" | "textarea") && e.has_attr("required")
        }
        Pseudo::Optional => {
            matches!(tag, "input" | "select" | "textarea") && !e.has_attr("required")
        }
        Pseudo::ReadWrite => editable(doc, id, e),
        Pseudo::ReadOnly => !editable(doc, id, e),
        Pseudo::PlaceholderShown => {
            matches!(tag, "input" | "textarea")
                && e.has_attr("placeholder")
                && match fields.value(id) {
                    Some(v) => v.is_empty(),
                    None if tag == "textarea" => doc.text_content(id).is_empty(),
                    None => e.attr("value").is_none_or(str::is_empty),
                }
        }
        Pseudo::Link => matches!(tag, "a" | "area") && e.has_attr("href"),
        Pseudo::Field => matches!(tag, "input" | "select" | "textarea" | "form" | "fieldset"),
        Pseudo::Defined => true,
    }
}

fn kind(e: &Element, any: &[&str]) -> bool {
    e.attr("type")
        .is_some_and(|t| any.iter().any(|k| t.eq_ignore_ascii_case(k)))
}

fn disabled(doc: &Document, id: NodeId) -> bool {
    let Some(e) = doc.element(id) else {
        return false;
    };
    if e.has_attr("disabled") {
        return true;
    }
    let tag = e.tag();
    let mut below = id;
    let mut above = doc.parent(id);
    while let Some(p) = above {
        let Some(outer) = doc.element(p) else {
            break;
        };
        if tag == "option" && outer.is_html("optgroup") && outer.has_attr("disabled") {
            return true;
        }
        if tag != "option"
            && tag != "optgroup"
            && outer.is_html("fieldset")
            && outer.has_attr("disabled")
        {
            // What is in the first legend of a disabled fieldset stays in use.
            let legend = doc
                .children(p)
                .find(|c| doc.element(*c).is_some_and(|c| c.is_html("legend")));
            if legend != Some(below) {
                return true;
            }
        }
        below = p;
        above = doc.parent(p);
    }
    false
}

fn editable(doc: &Document, id: NodeId, e: &Element) -> bool {
    match e.tag() {
        "textarea" => !e.has_attr("readonly") && !disabled(doc, id),
        "input" => {
            !kind(
                e,
                &[
                    "checkbox", "radio", "button", "submit", "reset", "image", "file", "hidden",
                    "range", "color",
                ],
            ) && !e.has_attr("readonly")
                && !disabled(doc, id)
        }
        _ => std::iter::successors(Some(id), |n| doc.parent(*n))
            .find_map(|n| doc.attr(n, "contenteditable"))
            .is_some_and(|v| !v.eq_ignore_ascii_case("false")),
    }
}

/// Whether an option is the one, or one of those, its select holds.
fn picked(doc: &Document, fields: &dyn FieldState, id: NodeId) -> bool {
    let written = doc.attr(id, "selected").is_some();
    let select = std::iter::successors(doc.parent(id), |n| doc.parent(*n))
        .find(|n| doc.element(*n).is_some_and(|e| e.is_html("select")));
    let Some(select) = select else {
        return written;
    };
    if doc.attr(select, "multiple").is_some() {
        return written;
    }
    let options: Vec<NodeId> = doc
        .descendants(select)
        .into_iter()
        .filter(|n| doc.element(*n).is_some_and(|e| e.is_html("option")))
        .collect();
    if let Some(value) = fields.value(select) {
        let worth = |o: &NodeId| match doc.attr(*o, "value") {
            Some(v) => v.to_owned(),
            None => doc
                .text_content(*o)
                .split_ascii_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        };
        return options.iter().find(|o| worth(o) == value) == Some(&id);
    }
    let marked = options
        .iter()
        .rev()
        .find(|o| doc.attr(**o, "selected").is_some());
    marked.or(options.first()) == Some(&id)
}
