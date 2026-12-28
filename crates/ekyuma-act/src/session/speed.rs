//! A first visit to a page, measured: every file it asked for, which of them stand before the
//! first paint, and what went wrong on the way. These are facts. What they come to on a slow
//! connection is for the caller to say.

use std::collections::{HashMap, HashSet};

use ekyuma_connect::{Spent, address_key};
use ekyuma_core::Event;
use ekyuma_dom::{Document, LoadError, NodeId, Page};
use ekyuma_net::Resolve;
use ekyuma_script::ScriptRuntime;
use url::Url;

use super::workers::Workers;
use super::{ActError, Arrival, Request, Session, Window, display_url};

/// The window widths a page can be measured at.
const WIDTHS: std::ops::RangeInclusive<u32> = 200..=1920;
/// Fewer words than this in a page's own HTML, beside scripts, and it is the scripts that draw it.
const FEW_WORDS: usize = 40;
/// Page time given after the load, for what a page fetches once it is idle.
const SETTLE_MORE_MS: u32 = 8_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FileKind {
    /// The page itself, and the redirects on the way to it.
    Page,
    Script,
    Style,
    Image,
    Font,
    /// What scripts asked for: JSON, mostly.
    Data,
    Other,
}

impl FileKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Page => "page",
            Self::Script => "script",
            Self::Style => "style",
            Self::Image => "image",
            Self::Font => "font",
            Self::Data => "data",
            Self::Other => "other",
        }
    }

    fn of(content_type: &str, address: &str) -> Self {
        let path = address.split('?').next().unwrap_or_default();
        let ends = |ends: &[&str]| {
            ends.iter()
                .any(|e| path.len() >= e.len() && path.to_ascii_lowercase().ends_with(e))
        };
        if content_type.contains("javascript") || ends(&[".js", ".mjs"]) {
            Self::Script
        } else if content_type == "text/css" || ends(&[".css"]) {
            Self::Style
        } else if content_type.starts_with("image/") {
            Self::Image
        } else if content_type.contains("font") || ends(&[".woff", ".woff2", ".ttf", ".otf"]) {
            Self::Font
        } else if content_type.contains("json") || content_type.contains("xml") {
            Self::Data
        } else {
            Self::Other
        }
    }
}

/// One file of a visit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub spent: Spent,
    pub kind: FileKind,
    /// Named in the head of the page's HTML in a way that holds back the first paint.
    pub blocking: bool,
    /// From another origin than the page.
    pub third_party: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Visit {
    /// The page arrived at, in its log-safe form.
    pub url: String,
    pub status: u16,
    pub width: u32,
    pub items: Vec<Item>,
    /// The HTML holds scripts and next to no words: nothing is there to read until they ran.
    pub drawn_by_script: bool,
    pub scripts_ran: bool,
    pub pictures_weighed: bool,
    /// Pictures left out because they load only when scrolled near.
    pub lazy_pictures: usize,
    /// Script modules Ekyuma fetched ahead that a browser would not have asked for yet, and their
    /// bytes. They are not among `items`.
    pub lazy_modules: (usize, u64),
    /// Requests that did not end well, and why.
    pub failed: Vec<(String, String)>,
    pub errors: usize,
    /// Things the page asked of the engine that it does not do.
    pub unsupported: usize,
}

/// What a page's HTML names, read as it arrived, before any script ran.
#[derive(Default)]
pub(super) struct Named {
    blocking: HashSet<u64>,
    /// What the page says it will need, which a browser fetches at once.
    preloaded: HashSet<u64>,
    drawn_by_script: bool,
}

impl Named {
    pub(super) fn read(&mut self, page: &Page) {
        let doc = &page.document;
        let base = doc.base_url(&page.url);
        let mut scripts = false;
        for id in doc.elements_by_tag("script") {
            let kind = doc
                .attr(id, "type")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            let classic = kind.is_empty() || kind.contains("javascript");
            scripts |= classic || kind == "module";
            // A module waits for the page as `defer` does. `nomodule` is for browsers of old.
            let waits = ["async", "defer", "nomodule"]
                .iter()
                .any(|a| doc.attr(id, a).is_some());
            if classic && !waits && in_head(doc, id) {
                self.block(&base, doc.attr(id, "src"));
            }
        }
        for id in doc.elements_by_tag("link") {
            let rel = doc.attr(id, "rel").unwrap_or_default().to_ascii_lowercase();
            let rel: Vec<&str> = rel.split_ascii_whitespace().collect();
            if rel.contains(&"preload") || rel.contains(&"modulepreload") {
                self.preloaded.extend(key_of(&base, doc.attr(id, "href")));
            }
            let media = doc
                .attr(id, "media")
                .unwrap_or_default()
                .to_ascii_lowercase();
            let print =
                !media.is_empty() && media.split(',').all(|q| q.trim().starts_with("print"));
            if rel.contains(&"stylesheet")
                && !rel.contains(&"alternate")
                && doc.attr(id, "disabled").is_none()
                && !print
                && in_head(doc, id)
            {
                self.block(&base, doc.attr(id, "href"));
            }
        }
        self.drawn_by_script = scripts && words(doc) < FEW_WORDS;
    }

    fn block(&mut self, base: &Url, address: Option<&str>) {
        self.blocking.extend(key_of(base, address));
    }
}

/// The key of the address an attribute names.
fn key_of(base: &Url, address: Option<&str>) -> Option<u64> {
    let named = address.map(str::trim).filter(|a| !a.is_empty())?;
    let url = base.join(named).ok()?;
    Some(address_key(true, url.as_str()))
}

fn in_head(doc: &Document, id: NodeId) -> bool {
    std::iter::successors(doc.parent(id), |p| doc.parent(*p)).any(|p| doc.tag(p) == Some("head"))
}

/// How many characters of words the body holds.
fn words(doc: &Document) -> usize {
    let Some(body) = doc.elements_by_tag("body").first().copied() else {
        return 0;
    };
    doc.descendants(body)
        .into_iter()
        .filter(|id| {
            doc.parent(*id)
                .and_then(|p| doc.tag(p))
                .is_none_or(|t| !matches!(t, "script" | "style" | "noscript" | "template"))
        })
        .filter_map(|id| doc.data(id))
        .map(|text| text.chars().filter(|c| !c.is_whitespace()).count())
        .sum()
}

impl<R: Resolve> Session<R> {
    /// Visit `url`, or the open page again, as someone does the first time: nothing cached and no
    /// service worker. Cookies and storage stay, so a signed-in page is measured signed in. With
    /// `pictures`, also fetch the pictures and fonts a browser would at this window `width`.
    ///
    /// The requests are real ones, and count against the run's budgets like any other.
    pub fn visit(
        &mut self,
        url: Option<&str>,
        width: u32,
        pictures: bool,
    ) -> Result<Visit, ActError> {
        if !WIDTHS.contains(&width) {
            return Err(ActError::BadSize);
        }
        let before = self.window();
        if before.width != width {
            // The page's scripts and `@media` rules see the window being measured.
            self.window.set(Window::of_width(width));
        }
        let visit = self.visit_in_window(url, width, pictures);
        // Put back once everything is counted. The size is restored even if a script objects.
        let _ = self.set_window(before);
        visit
    }

    fn visit_in_window(
        &mut self,
        url: Option<&str>,
        width: u32,
        pictures: bool,
    ) -> Result<Visit, ActError> {
        let here = self.page.as_ref().map(|p| p.url.to_string());
        let url = url.map(str::to_owned).or_else(|| here.clone());
        let url = url.ok_or(ActError::NoPage)?;
        let arrival = match here {
            Some(here) if here == url => Arrival::Replace,
            _ => Arrival::New,
        };
        self.connector.forget_cache();
        self.workers = Workers::default();
        let from = self.connector.spent_len();
        let logged = self.log.events().len();
        self.measuring = Some(Named::default());
        self.connector.set_weighing(true);
        let arrived = self
            .navigate(&url, Request::get(), arrival, None)
            .and_then(|done| {
                if done.navigated {
                    return self.settle_on(SETTLE_MORE_MS);
                }
                // A file was kept and the page before it stayed, which is not what was asked about.
                Err(ActError::Load(LoadError::NotHtml {
                    status: done.status.unwrap_or_default(),
                    content_type: "a file".to_owned(),
                }))
            });
        let weighed = arrived
            .as_ref()
            .ok()
            .map(|()| self.weigh(width, pictures, from));
        self.connector.set_weighing(false);
        let mut named = self.measuring.take().unwrap_or_default();
        arrived?;
        let (pictures_weighed, lazy_pictures) = weighed.unwrap_or_default();

        let page = self.page.as_ref().ok_or(ActError::NoPage)?;
        let origin = page.url.origin();
        let (status, shown) = (page.status, display_url(&page.url));
        let mut items: Vec<Item> = Vec::new();
        let mut had = HashSet::new();
        let lazy: HashSet<u64> = self
            .runtime
            .as_ref()
            .map(ScriptRuntime::unimported_modules)
            .unwrap_or_default()
            .iter()
            .map(|url| address_key(true, url))
            .collect();
        // What was only fetched ahead, unless something turns out to download it after all.
        let mut ahead: HashMap<u64, u64> = HashMap::new();
        let mut arriving = true;
        let spent_here = self.connector.spent_since(from);
        // What is said of an address holds for where it redirects to. Hops come in order.
        let mut lazy = lazy;
        for spent in &spent_here {
            let Some(to) = spent.leads_to else {
                continue;
            };
            for set in [&mut named.blocking, &mut named.preloaded, &mut lazy] {
                if set.contains(&spent.key) {
                    set.insert(to);
                }
            }
        }
        for mut spent in spent_here {
            let kind = if arriving {
                // Redirects, and then the page.
                arriving = (300..400).contains(&spent.status);
                FileKind::Page
            } else {
                FileKind::of(&spent.content_type, &spent.name)
            };
            // A file asked for twice here (once to run, once to draw) is one file to a browser.
            let file = matches!(
                kind,
                FileKind::Script | FileKind::Style | FileKind::Image | FileKind::Font
            );
            if spent.get
                && !spent.background
                && lazy.contains(&spent.key)
                && !named.blocking.contains(&spent.key)
                && !named.preloaded.contains(&spent.key)
                && !had.contains(&spent.key)
            {
                // A service worker that asked for it too does download it, later.
                if !self.connector.reused_in_background(spent.key) {
                    ahead.entry(spent.key).or_insert(spent.bytes);
                    continue;
                }
                spent.background = true;
            }
            if file && spent.get && !had.insert(spent.key) {
                continue;
            }
            let third_party = Url::parse(&spent.url).is_ok_and(|u| u.origin() != origin);
            items.push(Item {
                blocking: spent.get && named.blocking.contains(&spent.key),
                third_party,
                kind,
                spent,
            });
        }

        ahead.retain(|key, _| !had.contains(key));
        let lazy_modules = (ahead.len(), ahead.values().sum());
        let (mut failed, mut errors, mut unsupported) = (Vec::new(), 0, 0);
        for event in self.log.events().get(logged..).unwrap_or_default() {
            match event {
                Event::Response { url, status } if *status >= 400 => {
                    failed.push((url.clone(), format!("status {status}")));
                }
                Event::Failed { url, reason, .. } => failed.push((url.clone(), reason.clone())),
                Event::Refused { url, code } => failed.push((url.clone(), code.clone())),
                Event::Console { level, .. } if level == "error" => errors += 1,
                Event::Console { level, .. } if level == "unsupported" => unsupported += 1,
                _ => {}
            }
        }
        Ok(Visit {
            url: shown,
            status,
            width,
            items,
            drawn_by_script: named.drawn_by_script,
            scripts_ran: self.scripts_enabled,
            pictures_weighed,
            lazy_pictures,
            lazy_modules,
            failed,
            errors,
            unsupported,
        })
    }

    /// Ask for what a browser would and this engine has not yet: the stylesheets, and with
    /// `pictures`, what a drawing of the page needs. Says whether pictures were weighed, and how
    /// many were left for later.
    #[cfg(feature = "screenshot")]
    fn weigh(&mut self, width: u32, pictures: bool, from: usize) -> (bool, usize) {
        self.styled();
        if !pictures {
            return (false, 0);
        }
        let Ok(picture) = self.picture() else {
            return (false, 0);
        };
        let mut doc = picture.document;
        let mut lazy = 0;
        for img in doc.elements_by_tag("img") {
            if doc
                .attr(img, "loading")
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("lazy"))
            {
                doc.detach(img);
                lazy += 1;
            }
        }
        // A browser fetches what a page says it will need, whether or not anything here does.
        let base = Url::parse(&picture.base_url).ok();
        for link in doc.elements_by_tag("link") {
            let rel = doc
                .attr(link, "rel")
                .unwrap_or_default()
                .to_ascii_lowercase();
            let preload = rel
                .split_ascii_whitespace()
                .any(|r| r == "preload" || r == "modulepreload");
            let address = doc
                .attr(link, "href")
                .map(str::trim)
                .filter(|a| !a.is_empty());
            if preload && let Some(url) = address.and_then(|a| base.as_ref()?.join(a).ok()) {
                // What a script has since asked for is not fetched, or counted, twice.
                let key = address_key(true, url.as_str());
                if !self
                    .connector
                    .spent_since(from)
                    .iter()
                    .any(|s| s.key == key)
                {
                    self.resource(url.as_str());
                }
            }
        }
        let sheets = self.sheets.got();
        let drawn = ekyuma_render::fetch_named(&doc, &picture.base_url, width, &mut |url| {
            let had = sheets.borrow().get(url).cloned();
            had.unwrap_or_else(|| self.resource(url))
        });
        (drawn.is_ok(), lazy)
    }

    #[cfg(not(feature = "screenshot"))]
    fn weigh(&mut self, _width: u32, _pictures: bool, _from: usize) -> (bool, usize) {
        (false, 0)
    }
}
