//! Which elements the page's stylesheets keep from view, so that a snapshot can tell the agent a
//! closed menu or a pop-up that is not open from what is on the screen.

use std::collections::HashMap;

use ekyuma_dom::Page;
use ekyuma_net::Resolve;
use ekyuma_snapshot::{Styled, Value};

use super::Session;

/// The stylesheets of one page. Each is asked for once, as a browser would.
#[derive(Default)]
pub(super) struct Sheets {
    /// Where the document was loaded from, which its sheets are named against, wherever a script
    /// has since moved the address.
    base: String,
    got: HashMap<String, Option<Vec<u8>>>,
}

impl Sheets {
    pub(super) fn of(page: &Page) -> Self {
        Self {
            base: page.document.base_url(&page.url).to_string(),
            got: HashMap::new(),
        }
    }

    pub(super) fn forget_missing(&mut self) {
        self.got.retain(|_, sheet| sheet.is_some());
    }
}

impl<R: Resolve> Session<R> {
    /// `None` when there are no styles or they could not be applied, and the snapshot then says it
    /// used the page's attributes alone.
    pub(super) fn styled(&mut self) -> Option<Styled> {
        let page = self.page.as_ref()?;
        let mut copy = page.document.clone();
        // A ticked box can open a menu by style alone.
        for (id, value) in &self.typed {
            match value {
                Value::Checked(true) => copy.set_attr(*id, "checked", ""),
                Value::Checked(false) => copy.remove_attr(*id, "checked"),
                Value::Text(_) | Value::Secret(_) => {}
            }
        }
        // A style can ask for a file by what a field holds. Only what a box or a button is called
        // matters here, never what was written in a field.
        for id in copy.elements_by_tag("input") {
            let named = copy.attr(id, "type").is_some_and(|t| {
                ["radio", "checkbox", "button", "submit", "reset"]
                    .iter()
                    .any(|k| t.eq_ignore_ascii_case(k))
            });
            if !named {
                copy.remove_attr(id, "value");
            }
        }
        let mut sheets = std::mem::take(&mut self.sheets);
        let styled = ekyuma_render::unseen_by_style(&copy, &sheets.base, &mut |url| {
            sheets
                .got
                .entry(url.to_owned())
                .or_insert_with(|| {
                    // An address that carries a secret is not one to send anywhere.
                    if self.carries_secret(url) {
                        return None;
                    }
                    self.resource(url)
                })
                .clone()
        });
        self.sheets = sheets;
        let styled = styled.ok()??;
        Some(Styled {
            hidden: styled.hidden,
            missing: styled.missing,
        })
    }

    /// Whether an address shows a secret, as written or once its escapes are read.
    fn carries_secret(&self, url: &str) -> bool {
        [
            url.to_owned(),
            unescape(url),
            unescape(&url.replace('+', " ")),
        ]
        .iter()
        .any(|spelling| self.scrub(spelling) != *spelling)
    }
}

fn unescape(address: &str) -> String {
    let mut parts = address.split('%');
    let mut out = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        match part
            .get(..2)
            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            Some(byte) => {
                out.push(byte);
                out.extend_from_slice(&part.as_bytes()[2..]);
            }
            None => {
                out.push(b'%');
                out.extend_from_slice(part.as_bytes());
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
