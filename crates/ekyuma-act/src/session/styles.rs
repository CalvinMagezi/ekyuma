//! Which elements the page's stylesheets keep from view, so that a snapshot can tell the agent a
//! closed menu or a pop-up that is not open from what is on the screen, and where each element is,
//! so that a page's scripts can measure it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use ekyuma_dom::Page;
use ekyuma_net::Resolve;
use ekyuma_snapshot::{Styled, Value};

use super::Session;

/// Most bytes of pictures and fonts one page holds on to for later drawings.
const MAX_HELD: usize = 32 << 20;

/// The files one page has been given. Each is asked for once, as a browser would, so that a page
/// still open keeps its look when the run can no longer ask for anything.
#[derive(Default)]
pub(super) struct Sheets {
    /// Where the document was loaded from, which its sheets are named against, wherever a script
    /// has since moved the address.
    base: String,
    /// Shared with the running page, which is laid out from what has been had and asks for nothing.
    got: Rc<RefCell<HashMap<String, Option<Vec<u8>>>>>,
    /// What a drawing was given besides, by address: pictures, fonts and any sheet it met first.
    drawn: HashMap<String, Vec<u8>>,
    held: usize,
}

impl Sheets {
    pub(super) fn of(page: &Page) -> Self {
        Self {
            base: page.document.base_url(&page.url).to_string(),
            got: Rc::default(),
            drawn: HashMap::new(),
            held: 0,
        }
    }

    /// The sheets had so far, by address.
    pub(super) fn got(&self) -> Rc<RefCell<HashMap<String, Option<Vec<u8>>>>> {
        Rc::clone(&self.got)
    }

    fn had(&self, url: &str) -> Option<Vec<u8>> {
        let sheet = self.got.borrow().get(url).cloned().flatten();
        sheet.or_else(|| self.drawn.get(url).cloned())
    }

    fn keep(&mut self, url: &str, bytes: &[u8]) {
        if self.held + bytes.len() <= MAX_HELD {
            self.held += bytes.len();
            self.drawn.insert(url.to_owned(), bytes.to_vec());
        }
    }

    pub(super) fn forget_missing(&mut self) {
        self.got.borrow_mut().retain(|_, sheet| sheet.is_some());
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
        let sheets = std::mem::take(&mut self.sheets);
        let window = self.window.get();
        let styled = ekyuma_render::unseen_by_style(&copy, &sheets.base, window, &mut |url| {
            let had = sheets.got.borrow().get(url).cloned();
            had.unwrap_or_else(|| {
                // An address that carries a secret is not one to send anywhere.
                let sheet = if self.carries_secret(url) {
                    None
                } else {
                    self.resource(url)
                };
                sheets
                    .got
                    .borrow_mut()
                    .insert(url.to_owned(), sheet.clone());
                sheet
            })
        });
        self.sheets = sheets;
        let styled = styled.ok()??;
        Some(Styled {
            hidden: styled.hidden,
            pointer: styled.pointer,
            dead: styled.dead,
            missing: styled.missing,
        })
    }

    /// A stylesheet, picture or font for a drawing of the open page: the copy the page already
    /// has, or one asked for now and kept. One that could not be had is asked for again next time.
    pub(super) fn page_file(&mut self, url: &str) -> Option<Vec<u8>> {
        if let Some(bytes) = self.sheets.had(url) {
            return Some(bytes);
        }
        let bytes = self.resource(url)?;
        self.sheets.keep(url, &bytes);
        Some(bytes)
    }

    /// How a running page's elements are measured: laid out with the sheets this session has
    /// fetched so far, so that measuring never sends a request.
    pub(super) fn layout(&self) -> ekyuma_script::Layout {
        let base = self.sheets.base.clone();
        let got = Rc::clone(&self.sheets.got);
        let had = Rc::clone(&self.sheets.got);
        let window = Rc::clone(&self.window);
        ekyuma_script::Layout {
            lay_out: Rc::new(move |document| {
                ekyuma_render::element_boxes(document, &base, window.get(), &mut |url| {
                    got.borrow().get(url).cloned().flatten()
                })
                .ok()
            }),
            sheets: Rc::new(move || had.borrow().values().flatten().count() as u64),
        }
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
