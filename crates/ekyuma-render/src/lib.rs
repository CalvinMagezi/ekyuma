//! Pixels, on request. A page that is already loaded (and already blanked of secrets by whoever
//! hands it over) is styled, laid out and painted to a PNG.
//!
//! Nothing here opens a socket: every stylesheet, image and font a page names is asked for through
//! the caller's `fetch`, which is the policy door. Page text is set in the compiled-in fonts. The picture is how Ekyuma draws the page, not proof of how another browser
//! would.

mod adjust;
pub mod compare;
mod fonts;
mod measure;
pub mod pdf;
mod pictures;
mod prefs;
mod prepare;
mod stand_ins;
mod styles;

pub use measure::{Fault, Item, Kind, Look, MAX_ITEMS, measure};
pub use styles::{Unseen, element_boxes, unseen_by_style};

use std::fmt;
use std::sync::{Arc, Mutex, mpsc};

use anyrender_vello_cpu::VelloCpuImageRenderer;
use base64::Engine as _;
use blitz_dom::DocumentConfig;
use blitz_html::HtmlDocument;
use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use blitz_traits::shell::{ColorScheme, Viewport};
use ekyuma_dom::Document;

/// The smallest and largest side of a picture, in pixels.
pub const MIN_SIDE: u32 = 100;
pub const MAX_WIDTH: u32 = 1920;
/// A full-page picture stops here and says it was cut.
pub const MAX_HEIGHT: u32 = 8000;
/// How many stylesheets, images and fonts one picture may ask for.
pub const MAX_RESOURCES: u32 = 200;

/// Seconds after loading at which a page is looked at. A browser plays a page's animations while
/// it loads, so one that fades the page in, or slides a cover away, is over by the time anyone
/// looks. Drawn at time nothing, such a page is blank. One that never ends is caught part way, at
/// the same point every time.
const SETTLED: f64 = 10.0;

/// Laying out a page recurses once per level of nesting, and `ekyuma-dom` allows 2,000 levels.
const STACK_BYTES: usize = 64 << 20;

/// Applied under the page's own styles. A closed `select` shows its chosen option and nothing else;
/// `prepare` makes sure one is marked.
const UA_EXTRA: &str = "select { display: inline-block; min-height: 1.2em; } \
     select option, select optgroup { display: none; } select option[selected] { display: block; } \
     button, select, input[type=button], input[type=submit], input[type=reset] { box-sizing: border-box; } \
     button, input, select { font: 13.3333px Arial, sans-serif; } textarea { font: 13.3333px monospace; } \
     input[type=checkbox], input[type=radio] { appearance: auto; color: #0075ff; width: 13px; \
     height: 13px; margin: 3px 3px 3px 4px; padding: 0; border: 0; } \
     input[type=radio] { margin: 3px 3px 0 5px; } \
     input[type=color] { display: inline-block; width: 44px; height: 23px; padding: 1px 2px; \
     border: 1px solid #767676; background-color: #e9e9ed; } \
     input[type=range] { display: inline-block; width: 129px; height: 16px; margin: 2px; padding: 0; \
     border: 0; background-color: transparent; } \
     progress, meter { display: inline-block; width: 160px; height: 16px; background-color: #e9e9ed; } \
     meter { width: 80px; } \
     select:not([multiple]) { appearance: auto; border: 1px solid #767676; border-radius: 3px; \
     padding: 0 20px 0 4px; background-color: #fff; }";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub width: u32,
    pub height: u32,
    /// Draw down to the end of the page (up to [`MAX_HEIGHT`]), not just the first screen.
    pub full_page: bool,
}

impl Options {
    fn check(&self) -> Result<(), RenderError> {
        if !(MIN_SIDE..=MAX_WIDTH).contains(&self.width)
            || !(MIN_SIDE..=MAX_HEIGHT).contains(&self.height)
        {
            return Err(RenderError::Size);
        }
        Ok(())
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 800,
            full_page: false,
        }
    }
}

#[derive(Debug)]
pub struct Shot {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Resources the picture was drawn without: refused by the door, failed, or over the limit.
    pub missing: u32,
    /// The page is taller than [`MAX_HEIGHT`].
    pub cut: bool,
    /// The words that went into the picture, as the drawing engine read them: every text node and
    /// field value, then only those not under `display: none`. For the caller to check for secrets.
    pub text: [String; 2],
}

#[derive(Debug, PartialEq, Eq)]
pub enum RenderError {
    /// A width or height outside the limits.
    Size,
    /// The layout or paint engine stopped on this page.
    Failed,
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RenderError::Size => write!(
                f,
                "width must be {MIN_SIDE} to {MAX_WIDTH} and height {MIN_SIDE} to {MAX_HEIGHT}"
            ),
            RenderError::Failed => f.write_str("this page could not be drawn"),
        }
    }
}

impl std::error::Error for RenderError {}

type Pending = Vec<(Request, Box<dyn NetHandler>)>;

/// Blitz asks for subresources through this; the render thread drains it.
#[derive(Default)]
struct Queue(Mutex<Pending>);

impl NetProvider for Queue {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        if let Ok(mut q) = self.0.lock() {
            q.push((request, handler));
        }
    }
}

/// Draw `document`, served from `base_url`. `fetch` gets the address of each `http` or `https` resource
/// the page names and returns its bytes, or `None` when it may not or could not be had.
pub fn screenshot(
    document: &Document,
    base_url: &str,
    options: Options,
    fetch: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> Result<Shot, RenderError> {
    options.check()?;
    let html = prepare::html(document, options.width);
    on_big_stack(fetch, move |fetch| draw(&html, base_url, options, fetch))
}

/// Ask `fetch` for everything a drawing of the page at this window `width` would, and draw
/// nothing. For weighing a page: its pictures, fonts and the files its stylesheets name.
pub fn fetch_named(
    document: &Document,
    base_url: &str,
    width: u32,
    fetch: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> Result<(), RenderError> {
    let options = Options {
        width,
        ..Options::default()
    };
    if !(MIN_SIDE..=MAX_WIDTH).contains(&width) {
        return Err(RenderError::Size);
    }
    let html = prepare::html(document, width);
    on_big_stack(fetch, move |fetch| {
        load(&html, base_url, options, &[UA_EXTRA], fetch);
        Ok(())
    })
}

/// Run the engine on its own thread for the larger stack. Fetching stays on the caller's, where the
/// session and its door live.
fn on_big_stack<T: Send>(
    fetch: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    work: impl FnOnce(&mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Result<T, RenderError> + Send,
) -> Result<T, RenderError> {
    let (ask, asked) = mpsc::channel::<String>();
    let (answer, answered) = mpsc::channel::<Option<Vec<u8>>>();
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .stack_size(STACK_BYTES)
            .spawn_scoped(scope, move || {
                work(&mut |url| {
                    ask.send(url.to_owned()).ok()?;
                    answered.recv().ok()?
                })
            })
            .map_err(|_| RenderError::Failed)?;
        // Ends when the worker finishes (or dies) and drops its sender.
        for url in asked {
            if answer.send(fetch(&url)).is_err() {
                break;
            }
        }
        worker.join().map_err(|_| RenderError::Failed)?
    })
}

/// Parse, style and lay out `html`, fetching what it names until it is quiet. Also says how many of
/// those could not be had.
fn load(
    html: &str,
    base_url: &str,
    options: Options,
    extra_css: &[&str],
    fetch: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> (HtmlDocument, u32) {
    prefs::enable();
    let queue = Arc::new(Queue::default());
    let mut config = DocumentConfig {
        viewport: Some(Viewport::new(
            options.width,
            options.height,
            1.0,
            ColorScheme::Light,
        )),
        base_url: Some(base_url.to_owned()),
        net_provider: Some(queue.clone()),
        font_ctx: Some(fonts::context(html)),
        ..Default::default()
    };
    config.ua_stylesheets.extend(
        extra_css
            .iter()
            .map(|css| blitz_dom::UserAgentStylesheet::parse(css)),
    );
    let mut doc = HtmlDocument::from_html(html, config);

    // A stylesheet can import another and name fonts and images, so keep going until it is quiet.
    let mut asked = 0;
    let mut missing = 0;
    loop {
        doc.resolve(0.0);
        let batch: Pending = queue
            .0
            .lock()
            .map(|mut q| q.drain(..).collect())
            .unwrap_or_default();
        if batch.is_empty() {
            break;
        }
        for (request, handler) in batch {
            let url = request.url.to_string();
            asked += 1;
            let bytes = if asked > MAX_RESOURCES {
                None
            } else {
                match request.url.scheme() {
                    "data" => data_url(&url),
                    "http" | "https" => fetch(&url),
                    _ => None,
                }
            };
            // A linked sheet is said the way the engine reads it, as the page's own are.
            let bytes = bytes.map(|b| match std::str::from_utf8(&b) {
                // A picture in SVG comes this way too, and its words are not a stylesheet.
                Ok(css) if !css.trim_start().starts_with('<') && prepare::needs_rewording(css) => {
                    prepare::readable(css).into_bytes()
                }
                _ => b,
            });
            match bytes {
                Some(b) => handler.bytes(url, Bytes::from(b)),
                None => {
                    missing += 1;
                    handler.error(url, "not loaded".to_owned());
                }
            }
        }
        doc.handle_messages();
        // A page cannot keep the loop alive by naming new resources for ever.
        if asked > MAX_RESOURCES {
            break;
        }
    }
    // Animations start when their element is first styled, and are then moved on.
    doc.resolve(0.0);
    doc.resolve(SETTLED);
    (doc, missing)
}

fn draw(
    html: &str,
    base_url: &str,
    options: Options,
    fetch: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> Result<Shot, RenderError> {
    let (mut doc, missing) = load(html, base_url, options, &[UA_EXTRA], fetch);
    adjust::adjust(&mut doc);
    let text = read_back(&doc)?;

    let width = options.width;
    let mut height = options.height;
    let mut cut = false;
    if options.full_page {
        let root = doc.root_element();
        let layout = root.final_layout();
        let bottom = (layout.location.y + layout.size.height.max(root.scroll_height())).ceil();
        if bottom.is_finite() && bottom > height as f32 {
            cut = bottom > MAX_HEIGHT as f32;
            height = (bottom as u32).min(MAX_HEIGHT);
        }
    }

    let mut pixels = anyrender::render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| blitz_paint::paint_scene(scene, &mut doc, 1.0, width, height, 0, 0),
        width,
        height,
    );
    over_white(&mut pixels);
    Ok(Shot {
        png: encode(&pixels, width, height)?,
        width,
        height,
        missing,
        cut,
        text,
    })
}

/// A box bigger than this is not a page to draw. A dashed edge on one costs memory in proportion to
/// its length, and running out of it ends the process.
const MAX_BOX: f32 = 1_000_000.0;

/// Walk the laid-out page: refuse absurd boxes, and collect the words for [`Shot::text`].
fn read_back(doc: &HtmlDocument) -> Result<[String; 2], RenderError> {
    let [mut all, mut shown] = [String::new(), String::new()];
    let mut stack = vec![(doc.root_element().id, false)];
    while let Some((id, mut hidden)) = stack.pop() {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        let mut words = node.text_data().map(|t| t.content.as_str());
        if let Some(element) = node.element_data() {
            if let Some(styles) = node.primary_styles() {
                hidden |= styles.get_box().get_display().is_none();
                let size = node.final_layout().size;
                if !(size.width <= MAX_BOX && size.height <= MAX_BOX) {
                    return Err(RenderError::Failed);
                }
            }
            if &*element.name.local == "input" {
                words = element
                    .attrs()
                    .iter()
                    .find(|a| &*a.name.local == "value")
                    .map(|a| &*a.value);
            }
        }
        if let Some(words) = words {
            all.push_str(words);
            if !hidden {
                shown.push_str(words);
            }
        }
        stack.extend(node.children.iter().rev().map(|c| (*c, hidden)));
    }
    Ok([all, shown])
}

/// The paper under a page is white. Pixels arrive premultiplied, so this is an addition.
fn over_white(pixels: &mut [u8]) {
    for p in pixels.chunks_exact_mut(4) {
        let rest = 255 - p[3];
        for c in &mut p[..3] {
            *c = c.saturating_add(rest);
        }
        p[3] = 255;
    }
}

fn encode(pixels: &[u8], width: u32, height: u32) -> Result<Vec<u8>, RenderError> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut w| w.write_image_data(pixels))
        .map_err(|_| RenderError::Failed)?;
    Ok(out)
}

/// The body of a `data:` URL.
fn data_url(url: &str) -> Option<Vec<u8>> {
    let (meta, body) = url.strip_prefix("data:")?.split_once(',')?;
    let body = percent_decode(body);
    if meta.ends_with(";base64") {
        let clean: Vec<u8> = body
            .into_iter()
            .filter(|b| !b.is_ascii_whitespace())
            .collect();
        base64::engine::general_purpose::STANDARD.decode(clean).ok()
    } else {
        Some(body)
    }
}

fn percent_decode(s: &str) -> Vec<u8> {
    let hex = |b: u8| (b as char).to_digit(16);
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests;
