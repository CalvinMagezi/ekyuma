//! What a picture of the page is made from. A picture is one more way for a secret to reach an
//! agent, so it is drawn from a copy of the page with the form filled in as the agent left it and
//! every secret blanked, never from the live page, and the words that were drawn are read back and
//! checked before the picture is handed out.
//!
//! This guards against a page that echoes a secret. A server that already holds the value and sets
//! out to disguise it (inside an image, reordered by styles) is not something a picture can detect.

#[cfg(feature = "screenshot")]
use ekyuma_dom::fetch_bytes;
use ekyuma_dom::{Document, NodeId, NodeKind};
#[cfg(feature = "screenshot")]
use ekyuma_net::Origin;
use ekyuma_net::Resolve;
#[cfg(feature = "screenshot")]
use ekyuma_render::{Options as ShotOptions, RenderError, Shot, pdf::Pdf};
use ekyuma_snapshot::Value;

use super::{ActError, Session};
#[cfg(feature = "screenshot")]
use crate::cookies::OwnCookies;
use crate::form;
use crate::profile::Profile;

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
        let base_url = page.document.base_url(&page.url).to_string();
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

        // `noscript` is kept as unread markup, which the blanking below could not see into.
        for id in doc.descendants(doc.root()) {
            let drop = matches!(doc.kind(id), NodeKind::Comment(_))
                // A template is not drawn, and the blanking below does not look inside one.
                || matches!(doc.tag(id), Some("script" | "noscript" | "template"));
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
        if self.shows_secret(&all_text) {
            return Err(ActError::SecretVisible);
        }
        Ok(())
    }

    pub(super) fn shows_secret(&self, text: &str) -> bool {
        self.scrub(text) != text
            || self
                .profiles
                .values()
                .flat_map(Profile::secrets)
                .any(|s| s.shows_through(text))
    }

    /// The open page as a PNG, with every secret blanked.
    #[cfg(feature = "screenshot")]
    pub fn screenshot(&mut self, options: ShotOptions) -> Result<Shot, ActError> {
        let picture = self.picture()?;
        let shot =
            ekyuma_render::screenshot(&picture.document, &picture.base_url, options, &mut |url| {
                self.page_file(url)
            })
            .map_err(|e| match e {
                RenderError::Size => ActError::BadSize,
                RenderError::Failed => ActError::RenderFailed,
            })?;
        // The drawing engine reads the page again for itself, so ask it what it read.
        if shot.text.iter().any(|t| self.shows_secret(t)) {
            return Err(ActError::SecretVisible);
        }
        Ok(shot)
    }

    /// The whole page, as far as a picture goes, as a PDF of A4 sheets. It is the screenshot cut
    /// into sheets, so what a screenshot blanks and refuses, this does too.
    #[cfg(feature = "screenshot")]
    pub fn pdf(&mut self, width: Option<u32>) -> Result<(Shot, Pdf), ActError> {
        let defaults = ShotOptions::default();
        let width = width.unwrap_or(self.window().width);
        let shot = self.screenshot(ShotOptions {
            width,
            // Never a window taller than a sheet, or a short page would run onto a second one.
            height: defaults.height.min(ekyuma_render::pdf::sheet_rows(width)),
            full_page: true,
        })?;
        let pdf = ekyuma_render::pdf::from_png(&shot.png).map_err(|_| ActError::RenderFailed)?;
        Ok((shot, pdf))
    }

    /// Bytes for a stylesheet, image or font the drawing asks for: through the door, counted and
    /// logged like every other request. Cookies go only to the page's own origin, which is stricter
    /// than a browser: a picture of another site's signed-in image is not wanted.
    #[cfg(feature = "screenshot")]
    pub(super) fn resource(&mut self, url: &str) -> Option<Vec<u8>> {
        if let Some(answer) = self.worker_resource(url) {
            return answer;
        }
        if let Some(origin) = self.page.as_ref().and_then(|p| Origin::of(&p.url).ok()) {
            self.connector.set_site(&super::origin_string(&origin));
        }
        // Decided at every hop, so a redirect elsewhere takes no cookie along.
        let mut held = self.jar.borrow_mut();
        let mut jar = self
            .page
            .as_ref()
            .and_then(|p| Origin::of(&p.url).ok())
            .map(|origin| OwnCookies::new(&mut held, origin));
        fetch_bytes(
            &self.connector,
            &mut self.door,
            url,
            &*self.clock,
            &mut self.log,
            jar.as_mut()
                .map(|j| j as &mut dyn ekyuma_connect::CookieStore),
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
