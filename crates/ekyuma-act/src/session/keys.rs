//! Keys, and the things a tick box or switch does when it is pressed.

use ekyuma_dom::{Document, NodeId};
use ekyuma_net::Resolve;
use ekyuma_snapshot::Value;

use super::scripts::{LISTEN_ACT_MS, SETTLE_ACT_MS};
use super::{ActError, Outcome, RADIO_OFF, Session};
use crate::form;

const NAMES: [&str; 14] = [
    "Enter",
    "Escape",
    "Tab",
    "Backspace",
    "Delete",
    "ArrowUp",
    "ArrowDown",
    "ArrowLeft",
    "ArrowRight",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "Space",
];

/// The key a caller named, as a page hears it.
pub(super) fn name(key: &str) -> Option<String> {
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return (!c.is_control()).then(|| c.to_string());
    }
    let found = match key.to_ascii_lowercase().as_str() {
        "esc" => "Escape",
        "return" => "Enter",
        other => NAMES.iter().find(|n| n.eq_ignore_ascii_case(other))?,
    };
    Some(if found == "Space" { " " } else { found }.to_owned())
}

/// What an element's tick shows, or `None` when it is not something that can be ticked.
fn ticked(
    doc: &Document,
    id: NodeId,
    typed: &std::collections::HashMap<NodeId, Value>,
) -> Option<(bool, bool)> {
    let kind = doc
        .attr(id, "type")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if doc.tag(id) == Some("input") && matches!(kind.as_str(), "checkbox" | "radio") {
        return Some((form::is_checked(doc, id, typed), kind == "radio"));
    }
    let role = doc.attr(id, "role")?.trim().to_ascii_lowercase();
    let radio = matches!(role.as_str(), "radio" | "menuitemradio");
    if !radio && !matches!(role.as_str(), "checkbox" | "switch" | "menuitemcheckbox") {
        return None;
    }
    let on = doc
        .attr(id, "aria-checked")
        .is_some_and(|v| v.eq_ignore_ascii_case("true"));
    Some((on, radio))
}

impl<R: Resolve> Session<R> {
    /// Leave a box, radio or switch ticked or not, as asked. With scripts on it is pressed as a
    /// person presses it, so the page hears what it listens for.
    pub(super) fn check(&mut self, id: NodeId, checked: bool) -> Result<Outcome, ActError> {
        if self.runtime.is_none() {
            self.set_checked(id, checked)?;
            return Ok(self.outcome(false));
        }
        let doc = &self.page.as_ref().ok_or(ActError::NoPage)?.document;
        let (on, radio) = ticked(doc, id, &self.typed).ok_or(ActError::NotApplicable(
            "not a checkbox, radio or switch; use click for it",
        ))?;
        if radio && !checked {
            return Err(ActError::NotApplicable(RADIO_OFF));
        }
        if ekyuma_snapshot::is_disabled(doc, id) {
            return Err(ActError::Disabled);
        }
        if on == checked {
            return Ok(self.outcome(false));
        }
        let native = doc.tag(id) == Some("input");
        let out = self.click(id)?;
        let doc = &self.page.as_ref().ok_or(ActError::NoPage)?.document;
        if native && !out.navigated && ticked(doc, id, &self.typed).is_some_and(|t| t.0 != checked)
        {
            return Err(ActError::NotApplicable(
                "the page did not let it change; take a snapshot to see why",
            ));
        }
        Ok(out)
    }

    /// Press a key: the page hears it first, then the key does what it does in a browser unless
    /// the page dealt with it.
    pub(super) fn press(&mut self, id: NodeId, key: &str) -> Result<Outcome, ActError> {
        let doc = &self.page.as_ref().ok_or(ActError::NoPage)?.document;
        if ekyuma_snapshot::is_disabled(doc, id) {
            return Err(ActError::Disabled);
        }
        if self.runtime.is_some() {
            self.feed_runtime();
            let (prevented, report) = self
                .with_runtime(|rt, net| {
                    let (prevented, mut r) = rt.key(id, key, net);
                    r.merge(rt.settle(SETTLE_ACT_MS, net));
                    r.merge(rt.listen(LISTEN_ACT_MS, net));
                    (prevented, r)
                })
                .expect("checked");
            let epoch = self.epoch;
            let navigated = self.after_scripts(report)?;
            if navigated || self.epoch != epoch {
                return Ok(self.outcome(true));
            }
            if prevented {
                return Ok(self.outcome(false));
            }
        } else if !matches!(key, "Enter" | " ") {
            return Err(ActError::Unsupported(
                "keys other than Enter and Space on a page without scripts",
            ));
        }
        self.key_default(id, key)
    }

    fn key_default(&mut self, id: NodeId, key: &str) -> Result<Outcome, ActError> {
        let doc = &self.page.as_ref().ok_or(ActError::NoPage)?.document;
        let tag = doc.tag(id).unwrap_or_default().to_owned();
        let kind = doc
            .attr(id, "type")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let button = matches!(tag.as_str(), "button" | "summary")
            || (tag == "input" && matches!(kind.as_str(), "submit" | "button" | "reset" | "image"));
        let editable = ekyuma_snapshot::is_editable(doc, id);
        match key {
            // In an editable box Enter is a new line or the page's own business: no form is sent.
            "Enter" if editable && !button => Ok(self.outcome(false)),
            "Enter" if button || (tag == "a" && doc.attr(id, "href").is_some()) => {
                self.click_with(id, true)
            }
            // A new line in a text area sends nothing.
            "Enter" if tag == "textarea" => Ok(self.outcome(false)),
            "Enter" => match form::owner(doc, id) {
                Some(form) => {
                    let button = form::default_button(doc, form);
                    self.request_submit(form, button)
                }
                None if self.runtime.is_some() => Ok(self.outcome(false)),
                None => Err(ActError::NotApplicable(
                    "the field is not in a form; click the button beside it instead",
                )),
            },
            " " if button || matches!(kind.as_str(), "checkbox" | "radio") => {
                self.click_with(id, true)
            }
            // The page has heard the key. In a browser it would also have edited the field, so
            // saying nothing would leave the caller thinking it had.
            _ if (key == "Backspace" || key == "Delete" || key.chars().count() == 1)
                && (editable || self.require_text_field(id).is_ok()) =>
            {
                Err(ActError::NotApplicable(
                    "a key does not edit a field here; use fill with the whole text",
                ))
            }
            _ => Ok(self.outcome(false)),
        }
    }

    /// A field that takes one shape of text only is told when it gets another, as a browser
    /// would not let a person type it.
    pub(super) fn require_shape(&self, id: NodeId, text: &str) -> Result<(), ActError> {
        let doc = &self.page.as_ref().ok_or(ActError::NoPage)?.document;
        if doc.tag(id) != Some("input") || text.is_empty() {
            return Ok(());
        }
        // `0` stands for a digit; anything else stands for itself.
        let like = |text: &str, shape: &str| {
            text.len() == shape.len()
                && text.bytes().zip(shape.bytes()).all(|(t, s)| match s {
                    b'0' => t.is_ascii_digit(),
                    _ => t == s,
                })
        };
        let kind = doc
            .attr(id, "type")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let (ok, takes) = match kind.as_str() {
            "date" => (like(text, "0000-00-00"), "a date as YYYY-MM-DD"),
            "month" => (like(text, "0000-00"), "a month as YYYY-MM"),
            "time" => (
                like(text, "00:00") || like(text, "00:00:00"),
                "a time as HH:MM",
            ),
            "datetime-local" => (
                like(text, "0000-00-00T00:00") || like(text, "0000-00-00T00:00:00"),
                "a date and time as YYYY-MM-DDTHH:MM",
            ),
            "number" => (
                text.parse::<f64>().is_ok_and(f64::is_finite),
                "a number, with a point for decimals and no commas",
            ),
            _ => return Ok(()),
        };
        if ok {
            Ok(())
        } else {
            Err(ActError::BadValue(takes))
        }
    }
}
