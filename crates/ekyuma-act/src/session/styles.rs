//! Which elements the page's stylesheets keep from view, so that a snapshot does not offer the
//! agent a closed menu or a pop-up that is not open.

use ekyuma_dom::{Document, NodeId, Unseen};
use ekyuma_net::Resolve;
use ekyuma_snapshot::Value;

use super::Session;

impl<R: Resolve> Session<R> {
    /// `None` when there are no styles or they could not be applied, and the snapshot then says it
    /// used the page's attributes alone.
    pub(super) fn unseen(&mut self) -> Option<Unseen> {
        let page = self.page.as_ref()?;
        if !styled(&page.document) {
            return None;
        }
        let base_url = page.document.base_url(&page.url).to_string();
        let mut copy = page.document.clone();
        // A ticked box can open a menu by style alone.
        for (id, value) in &self.typed {
            match value {
                Value::Checked(true) => copy.set_attr(*id, "checked", ""),
                Value::Checked(false) => copy.remove_attr(*id, "checked"),
                Value::Text(_) | Value::Secret(_) => {}
            }
        }
        // A style can ask for a file by what a field holds. No field's contents are needed here.
        for id in copy.elements_by_tag("input") {
            copy.remove_attr(id, "value");
        }
        // Each sheet is asked for once per page, as a browser would.
        if self.sheets.0 != self.epoch {
            self.sheets = (self.epoch, Default::default());
        }
        let mut sheets = std::mem::take(&mut self.sheets.1);
        let unseen = ekyuma_render::unseen_by_style(&copy, &base_url, &mut |url| {
            sheets
                .entry(url.to_owned())
                .or_insert_with(|| self.resource(url))
                .clone()
        });
        self.sheets.1 = sheets;
        let unseen = unseen.ok()?;
        // A page hidden whole is waiting for something (a script, a font). It is not empty.
        let whole = |id: &NodeId| unseen.gone.contains(id) || unseen.invisible.contains(id);
        let waiting = ["html", "body"]
            .iter()
            .any(|tag| copy.elements_by_tag(tag).first().is_some_and(whole));
        (!waiting).then_some(unseen)
    }
}

/// Whether anything on the page could style it.
fn styled(document: &Document) -> bool {
    document.descendants(document.root()).into_iter().any(|id| {
        document.tag(id) == Some("style")
            || document.attr(id, "style").is_some()
            || (document.tag(id) == Some("link")
                && document
                    .attr(id, "rel")
                    .is_some_and(|r| r.to_ascii_lowercase().contains("stylesheet")))
    })
}
