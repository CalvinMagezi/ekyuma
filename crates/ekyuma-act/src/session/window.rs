//! The window the page is shown in: its size, and a look at how the page sits in it.

use ekyuma_net::Resolve;

use super::scripts::SETTLE_ACT_MS;
use super::{ActError, Session};

/// The size of a window, in CSS pixels.
pub use ekyuma_script::Window;

/// Widths one look may take.
pub const MAX_WIDTHS: usize = 3;

impl<R: Resolve> Session<R> {
    pub fn window(&self) -> Window {
        self.window.get()
    }

    /// Show the page in a window of this size from now on. An open page's scripts are told, as
    /// when a phone is turned.
    pub fn set_window(&mut self, window: Window) -> Result<(), ActError> {
        if !window.is_drawable() {
            return Err(ActError::BadSize);
        }
        if self.window.replace(window) == window || self.runtime.is_none() {
            return Ok(());
        }
        self.feed_runtime();
        let report = self
            .with_runtime(|rt, net| {
                let mut r = rt.listen(0, net);
                r.merge(rt.resize(window, net));
                r.merge(rt.settle(SETTLE_ACT_MS, net));
                r
            })
            .expect("checked");
        self.after_scripts(report).map(|_| ())
    }
}

#[cfg(feature = "screenshot")]
impl<R: Resolve> Session<R> {
    /// Look at the open page at each of `widths`: what a person would see, where each thing is and
    /// what is wrong with where it is. The page hears each change of size, and the window is put
    /// back afterwards. Secrets are blanked as for a picture.
    pub fn look(&mut self, widths: &[u32]) -> Result<Vec<ekyuma_render::Look>, ActError> {
        if widths.is_empty() || widths.len() > MAX_WIDTHS {
            return Err(ActError::BadSize);
        }
        if self.page.is_none() {
            return Err(ActError::NoPage);
        }
        let before = self.window();
        let sized: Vec<Window> = widths
            .iter()
            .map(|&width| match width == before.width {
                true => before,
                false => Window::of_width(width),
            })
            .collect();
        // Refused before the page hears of any of them.
        if !sized.iter().all(Window::is_drawable) {
            return Err(ActError::BadSize);
        }
        let looks: Result<Vec<_>, _> = sized.into_iter().map(|w| self.look_in(w)).collect();
        // Put back whether or not the looks came off.
        let restored = self.set_window(before);
        let looks = looks?;
        restored?;
        Ok(looks)
    }

    /// Keep looks as the ones a later look is compared with.
    pub fn keep_looks(&mut self, looks: Vec<ekyuma_render::Look>) {
        self.kept_looks = looks;
    }

    pub fn kept_looks(&self) -> &[ekyuma_render::Look] {
        &self.kept_looks
    }

    fn look_in(&mut self, window: Window) -> Result<ekyuma_render::Look, ActError> {
        self.set_window(window)?;
        let picture = self.picture()?;
        let (mut look, text) =
            ekyuma_render::measure(&picture.document, &picture.base_url, window, &mut |url| {
                self.page_file(url)
            })
            .map_err(|e| match e {
                ekyuma_render::RenderError::Size => ActError::BadSize,
                ekyuma_render::RenderError::Failed => ActError::RenderFailed,
            })?;
        if text.iter().any(|t| self.shows_secret(t)) {
            return Err(ActError::SecretVisible);
        }
        if let Some(page) = self.page.as_ref() {
            look.url = self.scrub(&ekyuma_net::display_url(&page.url));
        }
        Ok(look)
    }
}
