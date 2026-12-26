//! What a picture of the page is made from. A picture is one more way for a secret to reach an
//! agent, so it is drawn from a copy of the page with the form filled in as the agent left it and
//! every secret blanked, never from the live page.

use ekyuma_dom::{Document, NodeId, NodeKind, fetch_bytes};
use ekyuma_net::Resolve;
use ekyuma_snapshot::Value;

use super::{ActError, Session};
use crate::form;

/// Stands in for anything typed into a password field or taken from a profile.
const MASK: &str = "••••••••";

/// A copy of the open page that is safe to draw.
pub struct Picture {
    pub document: Document,
    /// The page's address, for resolving what it names. Not for showing to an agent.
    pub base_url: String,
}

impl<R: Resolve> Session<R> {
    /// The open page, ready to draw.
    pub fn picture(&mut self) -> Result<Picture, ActError> {
        self.drain_sockets()?;
        let page = self.page.as_ref().ok_or(ActError::NoPage)?;
        let base_url = page.url.to_string();
        let mut doc = page.document.clone();

        for (id, value) in &self.typed {
            apply(&mut doc, *id, value);
        }
        for id in self.secret_fields.keys() {
            set_value(&mut doc, *id, MASK);
        }
        for id in doc.elements_by_tag("input") {
            let password = doc
                .attr(id, "type")
                .is_some_and(|t| t.eq_ignore_ascii_case("password"));
            if password && doc.attr(id, "value").is_some_and(|v| !v.is_empty()) {
                doc.set_attr(id, "value", MASK);
            }
        }

        // With scripts on, a browser does not show `noscript`.
        let scripts = self.scripts_enabled;
        for id in doc.descendants(doc.root()) {
            let drop = matches!(doc.kind(id), NodeKind::Comment(_))
                || doc.tag(id) == Some("script")
                || (scripts && doc.tag(id) == Some("noscript"));
            if drop {
                doc.detach(id);
            }
        }

        self.blank_secrets(&mut doc)?;
        Ok(Picture {
            document: doc,
            base_url,
        })
    }

    /// Replace every known secret in the text and attributes, then make sure none is left spread
    /// across neighbouring elements, where a picture would show it and replacing cannot reach it.
    fn blank_secrets(&self, doc: &mut Document) -> Result<(), ActError> {
        let mut all_text = String::new();
        for id in doc.descendants(doc.root()) {
            if let Some(text) = doc.data(id).map(str::to_owned) {
                let clean = self.scrub(&text);
                all_text.push_str(&clean);
                if clean != text {
                    doc.set_data(id, &clean);
                }
            }
            let Some(element) = doc.element(id) else {
                continue;
            };
            let changed: Vec<(String, String)> = element
                .attrs()
                .filter_map(|(k, v)| {
                    let clean = self.scrub(v);
                    (clean != v).then(|| (k.to_owned(), clean))
                })
                .collect();
            for (name, value) in changed {
                doc.set_attr(id, &name, &value);
            }
        }
        if self.scrub(&all_text) != all_text {
            return Err(ActError::SecretVisible);
        }
        Ok(())
    }

    /// Bytes for a stylesheet, image or font the drawing asks for: through the door, with this
    /// lane's cookies, counted and logged like every other request.
    pub fn resource(&mut self, url: &str) -> Option<Vec<u8>> {
        fetch_bytes(
            &self.connector,
            &mut self.door,
            url,
            &*self.clock,
            &mut self.log,
            Some(&mut self.jar),
        )
        .ok()
        .map(|(body, _)| body)
    }
}

/// Put what the agent did to a control into the copy, where the drawing can see it.
fn apply(doc: &mut Document, id: NodeId, value: &Value) {
    match value {
        Value::Checked(true) => doc.set_attr(id, "checked", ""),
        Value::Checked(false) => doc.remove_attr(id, "checked"),
        Value::Secret(_) => set_value(doc, id, MASK),
        Value::Text(text) if doc.tag(id) == Some("select") => {
            for option in doc.descendants(id) {
                if doc.tag(option) != Some("option") {
                    continue;
                }
                if form::option_value(doc, option) == *text {
                    doc.set_attr(option, "selected", "");
                } else {
                    doc.remove_attr(option, "selected");
                }
            }
        }
        Value::Text(text) => {
            let password = doc
                .attr(id, "type")
                .is_some_and(|t| t.eq_ignore_ascii_case("password"));
            let shown = if password && !text.is_empty() {
                MASK
            } else {
                text
            };
            set_value(doc, id, shown);
        }
    }
}

fn set_value(doc: &mut Document, id: NodeId, value: &str) {
    if doc.tag(id) == Some("textarea") {
        // A full document only refuses new nodes; then the field keeps its old text, which the
        // scrub below still covers.
        let _ = doc.set_text_content(id, value);
    } else {
        doc.set_attr(id, "value", value);
    }
}
