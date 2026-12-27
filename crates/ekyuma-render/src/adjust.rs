//! Changes made to the styled page before it is painted, for what the drawing engine reads and
//! does not act on. Each one reads computed styles, so it follows the page's own stylesheets, and
//! says the same thing again in a way the engine does act on.

use blitz_dom::node::SpecialElementData;
use blitz_dom::{Node, NodeId};
use blitz_html::HtmlDocument;
use style::properties::ComputedValues;
use style::values::computed::LineClamp;
use style::values::computed::font::LineHeight;
use style::values::specified::box_::Appearance;
use style_traits::ToCss as _;

/// An inline element longer than this is left in its line: as a box of its own it could not
/// break, and would push the text around it about.
const MAX_BOXED_TEXT: usize = 40;

/// `line-height: normal`, as a share of the font size. The compiled-in faces are all close to it.
const NORMAL_LINE: f32 = 1.15;

/// Elements that are drawn as one piece already.
const WHOLE: &[&str] = &[
    "img", "svg", "input", "textarea", "select", "button", "video", "canvas", "iframe", "br",
];

struct Change {
    id: NodeId,
    styles: Vec<(&'static str, String)>,
    /// A checkbox or radio the page draws itself.
    bare_control: bool,
}

pub(crate) fn adjust(doc: &mut HtmlDocument) {
    let mut changes = Vec::new();
    let mut stack = vec![doc.root_element().id];
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        stack.extend(node.children.iter().copied());
        let (Some(element), Some(styles)) = (node.element_data(), node.primary_styles()) else {
            continue;
        };
        let tag = &*element.name.local;
        let mut change = Change {
            id,
            styles: Vec::new(),
            bare_control: tag == "input" && styles.get_box().appearance == Appearance::None,
        };
        clamp_lines(node, &styles, &mut change);
        if !WHOLE.contains(&tag) && styles.get_box().display.to_css_string() == "inline" {
            box_inline(doc, node, &styles, &mut change);
        }
        if !change.styles.is_empty() || change.bare_control {
            changes.push(change);
        }
    }

    if changes.is_empty() {
        return;
    }
    for change in changes {
        if change.bare_control
            && let Some(element) = doc
                .get_node_mut(change.id)
                .and_then(|node| node.element_data_mut())
            && matches!(element.special_data, SpecialElementData::CheckboxInput(_))
        {
            // The engine paints its own tick over whatever the page styled.
            element.special_data = SpecialElementData::None;
        }
        for (name, value) in change.styles {
            doc.set_style_property(change.id, name, &value);
        }
    }
    doc.resolve(0.0);
}

/// `-webkit-line-clamp` is read and not acted on: cut the box off after that many lines.
fn clamp_lines(node: &Node, styles: &ComputedValues, change: &mut Change) {
    let lines = &styles.get_box().line_clamp;
    if *lines == LineClamp::none() {
        return;
    }
    let Ok(lines) = lines.to_css_string().parse::<u16>() else {
        return;
    };
    // The engine measures `lh` as nothing, so the line is worked out here.
    let font = styles.get_font();
    let size = font.font_size.computed_size().px();
    let line = match &font.line_height {
        LineHeight::Normal => size * NORMAL_LINE,
        LineHeight::Number(n) => size * n.0,
        LineHeight::Length(length) => length.0.px(),
    };
    let most = line * f32::from(lines);
    let layout = node.final_layout();
    let text = layout.size.height
        - layout.padding.top
        - layout.padding.bottom
        - layout.border.top
        - layout.border.bottom;
    // Less text than that stays as it is.
    if text <= most + 1.0 {
        return;
    }
    // A height, not a most: a grid sizes its row by what the text would take otherwise.
    change.styles.extend([
        ("height", format!("{most}px")),
        ("flex-shrink", "0".to_owned()),
        ("box-sizing", "content-box".to_owned()),
        ("overflow", "hidden".to_owned()),
    ]);
}

/// The engine gives an inline element no margin, border or padding across, so links in a menu and
/// labels in a line run together, and paints no background clipped to inline text, so such a
/// heading disappears. An inline box has both.
fn box_inline(doc: &HtmlDocument, node: &Node, styles: &ComputedValues, change: &mut Change) {
    let margin = styles.get_margin();
    let padding = styles.get_padding();
    let border = styles.get_border();
    let spaced = [
        margin.margin_left.to_css_string(),
        margin.margin_right.to_css_string(),
        padding.padding_left.to_css_string(),
        padding.padding_right.to_css_string(),
    ]
    .iter()
    .any(|side| side != "0px" && side != "auto")
        || border.border_left_width.0.0 != 0
        || border.border_right_width.0.0 != 0;

    let see_through = styles.get_inherited_text().color.alpha == 0.0;
    let painted_text = see_through
        && styles
            .get_background()
            .background_image
            .0
            .iter()
            .any(|image| image.to_css_string() != "none");

    if !painted_text && !(spaced && short_and_inline(doc, node)) {
        return;
    }
    // An inline element's padding and border do not make its line any taller. Take them back
    // above and below, so the box does not either.
    let above = format!(
        "calc(0px - ({}) - {}px)",
        padding.padding_top.to_css_string(),
        border.border_top_width.0.to_f32_px(),
    );
    let below = format!(
        "calc(0px - ({}) - {}px)",
        padding.padding_bottom.to_css_string(),
        border.border_bottom_width.0.to_f32_px(),
    );
    change.styles.extend([
        ("display", "inline-block".to_owned()),
        ("margin-top", above),
        ("margin-bottom", below),
    ]);
}

/// Little text, and nothing inside that is a block of its own.
fn short_and_inline(doc: &HtmlDocument, node: &Node) -> bool {
    let mut length = 0;
    let mut stack: Vec<NodeId> = node.children.clone().into_iter().collect();
    while let Some(id) = stack.pop() {
        let Some(child) = doc.get_node(id) else {
            continue;
        };
        if let Some(text) = child.text_data() {
            length += text.content.trim().chars().count();
        }
        if let Some(styles) = child.primary_styles()
            && child.element_data().is_some()
        {
            let display = styles.get_box().display.to_css_string();
            if !display.starts_with("inline") && display != "none" && display != "contents" {
                return false;
            }
        }
        if length > MAX_BOXED_TEXT {
            return false;
        }
        stack.extend(child.children.iter().copied());
    }
    true
}
