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
