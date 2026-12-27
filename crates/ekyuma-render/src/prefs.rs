//! CSS the style engine knows and leaves off unless asked.

use std::sync::Once;

pub(crate) fn enable() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // Modern sheets style a parent by what it holds, and clamp text to a number of lines.
        style_config::set_pref!("layout.css.has-selector.enabled", true);
        style_config::set_pref!("layout.css.line-clamp.enabled", true);
    });
}
