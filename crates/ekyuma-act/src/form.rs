//! Collecting a form's fields the way the standard says a browser does, before they are encoded.

use std::collections::HashMap;

use ekyuma_dom::{Document, Held, NodeId, faults};
use ekyuma_snapshot::{Value, is_disabled};

/// A field's value. A secret is a place to look it up, not the value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FieldValue {
    Text(String),
    Secret {
        profile: String,
        label: String,
    },
    /// One file of a file box, by its label; `None` for an empty box.
    File(Option<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Field {
    pub name: String,
    pub value: FieldValue,
}

pub(crate) fn is_submit_control(doc: &Document, id: NodeId) -> bool {
    let Some(e) = doc.element(id) else {
        return false;
    };
    let ty = e.attr("type").map(str::to_ascii_lowercase);
    match e.tag() {
        "button" => !matches!(ty.as_deref(), Some("button" | "reset")),
        "input" => matches!(ty.as_deref(), Some("submit" | "image")),
        _ => false,
    }
}

/// The form a control belongs to: its `form` attribute, else the nearest `<form>` above it. On a
/// page with shadow trees, only a form written in the same tree as the control.
pub(crate) fn owner(doc: &Document, id: NodeId) -> Option<NodeId> {
    let here = |n: NodeId| doc.tag(n) == Some("form") && doc.tree_of(n) == doc.tree_of(id);
    if let Some(fid) = doc.attr(id, "form") {
        return doc.element_by_id(fid).filter(|n| here(*n)).or_else(|| {
            let forms = doc.elements_by_tag("form");
            forms
                .into_iter()
                .find(|n| here(*n) && doc.attr(*n, "id") == Some(fid))
        });
    }
    let mut p = doc.parent(id);
    while let Some(n) = p {
        if here(n) {
            return Some(n);
        }
        p = doc.parent(n);
    }
    None
}

/// Every control that belongs to `form`, in document order.
pub(crate) fn controls(doc: &Document, form: NodeId) -> Vec<NodeId> {
    doc.descendants(doc.root())
        .into_iter()
        .filter(|n| {
            matches!(
                doc.tag(*n),
                Some("input" | "select" | "textarea" | "button")
            )
        })
        .filter(|n| owner(doc, *n) == Some(form))
        .collect()
}

/// The control that a bare Enter in a field of this form presses: the first submit button.
pub(crate) fn default_button(doc: &Document, form: NodeId) -> Option<NodeId> {
    controls(doc, form)
        .into_iter()
        .find(|c| is_submit_control(doc, *c))
}

pub(crate) fn is_checked(doc: &Document, id: NodeId, typed: &HashMap<NodeId, Value>) -> bool {
    match typed.get(&id) {
        Some(Value::Checked(b)) => *b,
        _ => doc.element(id).is_some_and(|e| e.has_attr("checked")),
    }
}

/// Why a browser would not send this form, or `None` when it would. For a page without running
/// scripts: a running one judges its own form (`act.js`).
pub(crate) fn held_back(
    doc: &Document,
    form: NodeId,
    submitter: Option<NodeId>,
    typed: &HashMap<NodeId, Value>,
    files: &HashMap<NodeId, Vec<String>>,
) -> Option<String> {
    if doc.attr(form, "novalidate").is_some()
        || submitter.is_some_and(|s| doc.attr(s, "formnovalidate").is_some())
    {
        return None;
    }
    let held = |id: NodeId| {
        let mut held = Held {
            files: files.get(&id).map_or(0, Vec::len),
            ..Held::default()
        };
        match typed.get(&id) {
            Some(Value::Text(v)) => held.value = Some(v.clone()),
            Some(Value::Checked(c)) => held.checked = Some(*c),
            Some(Value::Secret(_)) => held.secret = true,
            None => {}
        }
        held
    };
    controls(doc, form).into_iter().find_map(|c| {
        let fault = *faults(doc, c, &held)?.first()?;
        let named = ["name", "id", "type"]
            .iter()
            .find_map(|a| doc.attr(c, a))
            .unwrap_or("a field");
        Some(format!("the form was not sent: \"{named}\": {fault}"))
    })
}

/// The fields a submission carries. `secrets` says which controls were filled from a labelled secret.
pub(crate) fn collect(
    doc: &Document,
    form: NodeId,
    submitter: Option<NodeId>,
    typed: &HashMap<NodeId, Value>,
    secrets: &HashMap<NodeId, (String, String)>,
    files: &HashMap<NodeId, Vec<String>>,
) -> Vec<Field> {
    let mut out = Vec::new();
    for c in controls(doc, form) {
        let e = doc.element(c).expect("a control is an element");
        let name = e.attr("name").unwrap_or("");
        if name.is_empty() || e.has_attr("disabled") || is_disabled(doc, c) {
            continue;
        }
        let ty = e
            .attr("type")
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let text = |v: String| FieldValue::Text(v);
        match e.tag() {
            "button" | "input" if is_submit_control(doc, c) => {
                if Some(c) == submitter {
                    out.push(Field {
                        name: name.to_owned(),
                        value: text(e.attr("value").unwrap_or("").to_owned()),
                    });
                }
            }
            "button" => {}
            "input" => match ty.as_str() {
                "button" | "reset" => {}
                "file" => {
                    let held = files.get(&c).map(Vec::as_slice).unwrap_or_default();
                    let empty = held.is_empty().then_some(None);
                    for file in held.iter().cloned().map(Some).chain(empty) {
                        out.push(Field {
                            name: name.to_owned(),
                            value: FieldValue::File(file),
                        });
                    }
                }
                "checkbox" | "radio" => {
                    if is_checked(doc, c, typed) {
                        out.push(Field {
                            name: name.to_owned(),
                            value: text(e.attr("value").unwrap_or("on").to_owned()),
                        });
                    }
                }
                _ => out.push(Field {
                    name: name.to_owned(),
                    value: field_value(c, e.attr("value").unwrap_or(""), typed, secrets),
                }),
            },
            "textarea" => {
                out.push(Field {
                    name: name.to_owned(),
                    value: field_value(c, &doc.text_content(c), typed, secrets),
                });
            }
            "select" => {
                let options: Vec<NodeId> = doc
                    .descendants(c)
                    .into_iter()
                    .filter(|o| doc.tag(*o) == Some("option"))
                    .collect();
                let chosen = match typed.get(&c) {
                    // A script that picked nothing (`selectedIndex = -1`) sends nothing.
                    Some(Value::Text(v)) if v == "\u{0}none" => Vec::new(),
                    Some(Value::Text(v)) => vec![v.clone()],
                    _ => {
                        let marked: Vec<NodeId> = options
                            .iter()
                            .copied()
                            .filter(|o| doc.attr(*o, "selected").is_some())
                            .collect();
                        let picks = if marked.is_empty() && !e.has_attr("multiple") {
                            options.iter().copied().take(1).collect()
                        } else {
                            marked
                        };
                        picks.into_iter().map(|o| option_value(doc, o)).collect()
                    }
                };
                for v in chosen {
                    out.push(Field {
                        name: name.to_owned(),
                        value: text(v),
                    });
                }
            }
            _ => {}
        }
    }
    // A library sends a form with a button it puts in, clicks and takes out again. The button is
    // gone from the form by now, and which one was pressed still has to be said.
    if let Some(s) = submitter.filter(|s| owner(doc, *s).is_none() && is_submit_control(doc, *s))
        && let Some(name) = doc.attr(s, "name").filter(|n| !n.is_empty())
        && !is_disabled(doc, s)
    {
        out.push(Field {
            name: name.to_owned(),
            value: FieldValue::Text(doc.attr(s, "value").unwrap_or("").to_owned()),
        });
    }
    out
}

pub(crate) fn option_value(doc: &Document, option: NodeId) -> String {
    match doc.attr(option, "value") {
        Some(v) => v.to_owned(),
        None => doc
            .text_content(option)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    }
}

fn field_value(
    id: NodeId,
    page_value: &str,
    typed: &HashMap<NodeId, Value>,
    secrets: &HashMap<NodeId, (String, String)>,
) -> FieldValue {
    if let Some((profile, label)) = secrets.get(&id) {
        return FieldValue::Secret {
            profile: profile.clone(),
            label: label.clone(),
        };
    }
    match typed.get(&id) {
        Some(Value::Text(t)) => FieldValue::Text(t.clone()),
        _ => FieldValue::Text(page_value.to_owned()),
    }
}
