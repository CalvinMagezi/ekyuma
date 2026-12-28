//! HTML's constraint validation: what keeps a browser from sending a form a person filled in
//! badly. Without it a test can pass here by sending what no browser would send.
//!
//! The rules are the standard's ("constraints" of each input type). What a field holds now is not
//! in the tree, so the caller hands it in as [`Held`].

use crate::{Document, NodeId};

/// What a control holds now. `None` in a field means the page's own markup still says it.
#[derive(Debug, Default)]
pub struct Held {
    /// What was written or chosen.
    pub value: Option<String>,
    pub checked: Option<bool>,
    /// How many files are attached.
    pub files: usize,
    /// It holds a secret whose value is not here to be judged, only that it is there.
    pub secret: bool,
}

/// The names of the standard's `ValidityState` flags that are set, so none when the control is
/// valid. `None` for what a browser does not judge at all: disabled, read only, hidden, a plain
/// button, anything that is not a control.
pub fn faults(
    doc: &Document,
    id: NodeId,
    now: &dyn Fn(NodeId) -> Held,
) -> Option<Vec<&'static str>> {
    let e = doc.element(id)?;
    let tag = e.tag();
    let kind = e.attr("type").unwrap_or("").to_ascii_lowercase();
    if !matches!(tag, "input" | "select" | "textarea" | "button") || barred(doc, id, tag, &kind) {
        return None;
    }
    if tag == "button" {
        return Some(Vec::new());
    }
    Some(judge(doc, id, &kind, now))
}

fn judge(
    doc: &Document,
    id: NodeId,
    kind: &str,
    now: &dyn Fn(NodeId) -> Held,
) -> Vec<&'static str> {
    let Some(e) = doc.element(id) else {
        return Vec::new();
    };
    let tag = e.tag();
    let required = e.has_attr("required");
    let held = now(id);
    let missing = |empty: bool| {
        if required && empty {
            vec!["valueMissing"]
        } else {
            Vec::new()
        }
    };
    if tag == "select" {
        return missing(nothing_chosen(doc, id, held.value.as_deref()));
    }
    if tag == "input" && kind == "checkbox" {
        return missing(!held.checked.unwrap_or_else(|| e.has_attr("checked")));
    }
    if tag == "input" && kind == "radio" {
        return radio_faults(doc, id, now);
    }
    // A slider and a colour box always hold something.
    if tag == "input" && matches!(kind, "range" | "color") {
        return Vec::new();
    }
    if tag == "input" && kind == "file" {
        return missing(held.files == 0);
    }
    if held.secret {
        return Vec::new();
    }
    let initial = if tag == "textarea" {
        doc.text_content(id)
    } else {
        e.attr("value").unwrap_or("").to_owned()
    };
    let written = held.value.unwrap_or_else(|| initial.clone());
    // What a browser keeps of the value before it judges it.
    let value = match kind {
        _ if tag == "textarea" => written.clone(),
        "email" | "url" => written.replace(['\r', '\n'], "").trim().to_owned(),
        "number" => match written.parse::<f64>() {
            Ok(n) if n.is_finite() => written.clone(),
            _ => String::new(),
        },
        _ => written.replace(['\r', '\n'], ""),
    };
    if matches!(kind, "submit" | "image") {
        return Vec::new();
    }
    if value.is_empty() {
        return missing(true);
    }
    let mut out = Vec::new();
    let length = value.encode_utf16().count();
    let textual = tag == "textarea"
        || matches!(
            kind,
            "" | "text" | "search" | "url" | "tel" | "email" | "password"
        );
    // Only what a person typed can be too short, and what stands as the page wrote it was not.
    if textual
        && written != initial
        && e.attr("minlength")
            .and_then(|m| m.trim().parse::<usize>().ok())
            .is_some_and(|min| length < min)
    {
        out.push("tooShort");
    }
    if tag == "textarea" {
        return out;
    }
    let parts: Vec<&str> = if kind == "email" && e.has_attr("multiple") {
        value.split(',').map(str::trim).collect()
    } else {
        vec![value.as_str()]
    };
    if (kind == "email" && !parts.iter().all(|p| is_email(p)))
        || (kind == "url" && url::Url::parse(&value).is_err())
    {
        out.push("typeMismatch");
    }
    if textual
        && let Some(pattern) = e.attr("pattern")
        // A pattern that does not compile is one a browser ignores.
        && !browser_refuses(pattern)
        && regress::Regex::with_flags(pattern, "v").is_ok()
        && let Ok(whole) = regress::Regex::with_flags(&format!("^(?:{pattern})$"), "v")
        && !parts.iter().all(|p| whole.find(p).is_some())
    {
        out.push("patternMismatch");
    }
    range_faults(doc, id, kind, &value, &mut out);
    out
}

/// Whether a browser leaves this control out of validation.
fn barred(doc: &Document, id: NodeId, tag: &str, kind: &str) -> bool {
    if (tag == "input" && matches!(kind, "hidden" | "button" | "reset"))
        || (tag == "button" && matches!(kind, "button" | "reset"))
    {
        return true;
    }
    let read_only = doc.attr(id, "readonly").is_some()
        && (tag == "textarea"
            || (tag == "input"
                && !matches!(kind, "checkbox" | "radio" | "file" | "range" | "color")));
    if read_only || doc.attr(id, "disabled").is_some() {
        return true;
    }
    let mut inside = id;
    let mut at = doc.parent(id);
    while let Some(n) = at {
        match doc.tag(n) {
            Some("datalist") => return true,
            // A fieldset's own legend is not switched off with it.
            Some("fieldset")
                if doc.attr(n, "disabled").is_some() && doc.tag(inside) != Some("legend") =>
            {
                return true;
            }
            _ => {}
        }
        inside = n;
        at = doc.parent(n);
    }
    false
}

fn form_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    if let Some(named) = doc.attr(id, "form") {
        return doc
            .elements_by_tag("form")
            .into_iter()
            .find(|f| doc.attr(*f, "id") == Some(named));
    }
    let mut at = doc.parent(id);
    while let Some(n) = at {
        if doc.tag(n) == Some("form") {
            return Some(n);
        }
        at = doc.parent(n);
    }
    None
}

/// One required radio makes its whole group required, and one ticked answers for all.
fn radio_faults(doc: &Document, id: NodeId, now: &dyn Fn(NodeId) -> Held) -> Vec<&'static str> {
    let name = doc.attr(id, "name").filter(|n| !n.is_empty());
    let group: Vec<NodeId> = match name {
        None => vec![id],
        Some(name) => {
            let form = form_of(doc, id);
            doc.elements_by_tag("input")
                .into_iter()
                .filter(|o| {
                    doc.attr(*o, "type")
                        .is_some_and(|t| t.eq_ignore_ascii_case("radio"))
                        && doc.attr(*o, "name") == Some(name)
                        && form_of(doc, *o) == form
                })
                .collect()
        }
    };
    let required = group.iter().any(|o| doc.attr(*o, "required").is_some());
    let ticked = group.iter().any(|o| {
        now(*o)
            .checked
            .unwrap_or_else(|| doc.attr(*o, "checked").is_some())
    });
    if required && !ticked {
        vec!["valueMissing"]
    } else {
        Vec::new()
    }
}

/// Whether a list has nothing chosen but, at most, the placeholder that asks for a choice.
fn nothing_chosen(doc: &Document, id: NodeId, typed: Option<&str>) -> bool {
    let options: Vec<NodeId> = doc
        .descendants(id)
        .into_iter()
        .filter(|o| doc.tag(*o) == Some("option"))
        .collect();
    let value = |o: NodeId| match doc.attr(o, "value") {
        Some(v) => v.to_owned(),
        None => doc
            .text_content(o)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    };
    let many = doc.attr(id, "multiple").is_some()
        || doc
            .attr(id, "size")
            .and_then(|s| s.trim().parse::<u32>().ok())
            .is_some_and(|s| s > 1);
    let placeholder = options
        .first()
        .copied()
        .filter(|o| !many && doc.parent(*o) == Some(id) && value(*o).is_empty());
    let chosen = match typed {
        Some(v) => options.iter().copied().find(|o| value(*o) == v),
        None => {
            let marked = options
                .iter()
                .copied()
                .find(|o| doc.attr(*o, "selected").is_some());
            marked.or_else(|| options.first().copied().filter(|_| !many))
        }
    };
    chosen.is_none() || chosen == placeholder
}

/// Whether the pattern escapes something a browser's `v` mode does not let be escaped, such as
/// `\-` outside a class. The engine here takes those, so a browser would ignore a pattern that
/// would be enforced.
fn browser_refuses(pattern: &str) -> bool {
    let mut chars = pattern.chars();
    let mut classes = 0u32;
    while let Some(c) = chars.next() {
        match c {
            '[' => classes += 1,
            ']' => classes = classes.saturating_sub(1),
            '\\' => {
                let Some(next) = chars.next() else {
                    return true;
                };
                let known = "dDsSwWbBfnrtvcxupPk0123456789^$\\.*+?()[]{}|/".contains(next)
                    || (classes > 0 && "q-&!#%,:;<=>@`~".contains(next));
                if !known {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn is_email(s: &str) -> bool {
    const SHAPE: &str = r"^[a-zA-Z0-9.!#$%&'*+/=?^_`{|}~-]+@[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(?:\.[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?)*$";
    // A domain in another script is judged as a browser sends it, in its `xn--` form.
    let spelled = match s.rsplit_once('@') {
        Some((name, domain)) if !domain.is_ascii() => match url::Host::parse(domain) {
            Ok(host) => format!("{name}@{host}"),
            Err(_) => return false,
        },
        _ => s.to_owned(),
    };
    regress::Regex::new(SHAPE).is_ok_and(|shape| shape.find(&spelled).is_some())
}

/// `min`, `max` and `step`, for the types that count.
fn range_faults(doc: &Document, id: NodeId, kind: &str, value: &str, out: &mut Vec<&'static str>) {
    let attr = |name: &str| doc.attr(id, name).map(str::trim).filter(|v| !v.is_empty());
    if kind == "number" {
        let read = |v: &str| v.parse::<f64>().ok().filter(|n| n.is_finite());
        let Some(now) = read(value) else { return };
        let (min, max) = (attr("min").and_then(read), attr("max").and_then(read));
        if min.is_some_and(|m| now < m) {
            out.push("rangeUnderflow");
        }
        if max.is_some_and(|m| now > m) {
            out.push("rangeOverflow");
        }
        // Whole numbers unless `step` says otherwise, counted from `min`, or from where it began.
        let step = match attr("step") {
            Some(s) if s.eq_ignore_ascii_case("any") => return,
            Some(s) => read(s).filter(|s| *s > 0.0).unwrap_or(1.0),
            None => 1.0,
        };
        let base = min.or_else(|| attr("value").and_then(read)).unwrap_or(0.0);
        let steps = (now - base) / step;
        if (steps - steps.round()).abs() > 1e-7 * steps.abs().max(1.0) {
            out.push("stepMismatch");
        }
    } else if matches!(kind, "date" | "month" | "week" | "time" | "datetime-local") {
        // These are written with fixed widths, so their order is the order of the text. A limit
        // not written so is one a browser ignores.
        let shaped = |v: &&str| same_shape(v, value);
        let (min, max) = (attr("min").filter(shaped), attr("max").filter(shaped));
        let under = min.is_some_and(|m| value < m);
        let over = max.is_some_and(|m| value > m);
        // A time whose range runs over midnight is wrong only between its two ends.
        if kind == "time" && min.zip(max).is_some_and(|(a, b)| a > b) {
            if under && over {
                out.push("rangeUnderflow");
                out.push("rangeOverflow");
            }
            return;
        }
        if under {
            out.push("rangeUnderflow");
        }
        if over {
            out.push("rangeOverflow");
        }
    }
}

/// Digits where `like` has digits, and the same marks elsewhere.
fn same_shape(text: &str, like: &str) -> bool {
    text.len() == like.len()
        && text.bytes().zip(like.bytes()).all(|(t, l)| {
            if l.is_ascii_digit() {
                t.is_ascii_digit()
            } else {
                t == l
            }
        })
}
