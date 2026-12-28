/// Where one element was laid out, said the way `getBoundingClientRect` and its neighbours say it.
/// Lengths are CSS pixels.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ElementBox {
    /// Whether it takes part in layout at all: false under `display: none`.
    pub shown: bool,
    /// x, y, width and height from the top left of the window.
    pub rect: [f64; 4],
    /// `offsetLeft`, `offsetTop`, `offsetWidth`, `offsetHeight`.
    pub offset: [f64; 4],
    /// `clientWidth`, `clientHeight`.
    pub client: [f64; 2],
    /// `scrollWidth`, `scrollHeight`.
    pub scroll: [f64; 2],
    /// The computed `display` of the element itself, and `none` under a hidden one.
    pub display: String,
    /// Its computed `position`.
    pub position: String,
    /// Its computed `visibility` is `visible`.
    pub visible: bool,
}

/// The size of the window a page is shown in, in CSS pixels. Styles, scripts, element boxes and
/// pictures all go by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub width: u32,
    pub height: u32,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 800,
        }
    }
}

impl Window {
    /// Whether a page can be laid out and drawn at this size.
    pub fn is_drawable(&self) -> bool {
        (100..=1920).contains(&self.width) && (100..=8000).contains(&self.height)
    }

    /// The height a screen of this width usually has: a phone, a tablet or a desktop.
    pub fn of_width(width: u32) -> Self {
        let height = match width {
            0..600 => 844,
            600..1000 => 1024,
            _ => 800,
        };
        Self { width, height }
    }
}
