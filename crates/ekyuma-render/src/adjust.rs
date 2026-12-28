//! Changes made to the styled page before it is painted, for what the drawing engine reads and
//! does not act on. Each one reads computed styles, so it follows the page's own stylesheets, and
//! says the same thing again in a way the engine does act on.

use blitz_dom::node::{ImageData, SpecialElementData};
use blitz_dom::{ElementData, Node, NodeId, QualName, local_name, ns};
use blitz_html::HtmlDocument;
use style::properties::ComputedValues;
use style::values::computed::LineClamp;
use style::values::computed::font::LineHeight;
use style::values::specified::box_::Appearance;
use style_traits::ToCss as _;

use crate::stand_ins::WIDTH_HINT;

/// An inline element longer than this is left in its line: as a box of its own it could not
/// break, and would push the text around it about.
const MAX_BOXED_TEXT: usize = 40;

/// `line-height: normal`, as a share of the font size. The compiled-in faces are all close to it.
const NORMAL_LINE: f32 = 1.15;

/// How wide a browser makes a text field, and a text area, that no style gives a width to, at the
/// 13.333px it writes fields in.
const FIELD_WIDTH: f32 = 177.0;
const AREA_WIDTH: f32 = 176.0;
const FIELD_FONT: f32 = 40.0 / 3.0;

/// The arrow of a closed `select`, a small triangle pointing down. Drawn with a gradient, as a
/// picture named this late would not be loaded.
const ARROW: &str = "conic-gradient(from 315deg at 50% 100%, #222 90deg, transparent 90deg)";

/// A blur this wide leaves no edge to speak of.
const SOFT_BLUR: f32 = 16.0;

/// Elements that are drawn as one piece already.
const WHOLE: &[&str] = &[
    "img", "svg", "input", "textarea", "select", "button", "video", "canvas", "iframe", "br",
];

struct Change {
    id: NodeId,
    styles: Vec<(&'static str, String)>,
    /// A checkbox or radio the page draws itself.
    bare_control: bool,
    /// The words to show for a picture that could not be had.
    instead: Option<String>,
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
            instead: (tag == "img").then(|| lost(element)).flatten(),
        };
        clamp_lines(node, &styles, &mut change);
        field_width(doc, node, &styles, &mut change);
        if tag == "select" {
            arrow(element.attr(local_name!("multiple")), &styles, &mut change);
        }
        soften(node, &styles, &mut change);
        if tag == "video" && styles.get_position().object_fit.to_css_string() == "cover" {
            change.styles.push(("background-size", "cover".to_owned()));
        }
        if !WHOLE.contains(&tag) && styles.get_box().display.to_css_string() == "inline" {
            box_inline(doc, node, &styles, &mut change);
        }
        if !change.styles.is_empty() || change.bare_control || change.instead.is_some() {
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
        if let Some(words) = change.instead {
            say_instead(doc, change.id, &words);
        }
    }
    doc.resolve(crate::SETTLED);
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

/// The `alt` of a picture that was not loaded.
fn lost(element: &ElementData) -> Option<String> {
    if matches!(
        &element.special_data,
        SpecialElementData::Image(image) if !matches!(**image, ImageData::None)
    ) {
        return None;
    }
    element
        .attr(local_name!("alt"))
        .filter(|alt| !alt.trim().is_empty())
        .map(str::to_owned)
}

/// Put the words where the picture would have been, in a box its size if it was given one.
fn say_instead(doc: &mut HtmlDocument, id: NodeId, words: &str) {
    let Some(size) = doc.get_node(id).map(|node| node.final_layout().size) else {
        return;
    };
    let span = QualName::new(None, ns!(html), local_name!("span"));
    let mut mutator = doc.mutate();
    let words = mutator.create_text_node(words);
    let span = mutator.create_element(span, Vec::new());
    mutator.append_children(span, &[words]);
    mutator.insert_nodes_before(id, &[span]);
    drop(mutator);
    if size.width > 0.0 && size.height > 0.0 {
        for (name, value) in [
            ("display", "inline-block".to_owned()),
            ("overflow", "hidden".to_owned()),
            ("width", format!("{}px", size.width)),
            ("height", format!("{}px", size.height)),
        ] {
            doc.set_style_property(span, name, &value);
        }
    }
    doc.set_style_property(id, "display", "none");
}

/// A closed `select` has an arrow, unless the page draws its own.
fn arrow(multiple: Option<&str>, styles: &ComputedValues, change: &mut Change) {
    let bare = styles
        .get_background()
        .background_image
        .0
        .iter()
        .all(|image| image.to_css_string() == "none");
    if multiple.is_some() || !bare || styles.get_box().appearance == Appearance::None {
        return;
    }
    change.styles.extend([
        ("background-image", ARROW.to_owned()),
        ("background-repeat", "no-repeat".to_owned()),
        ("background-size", "8px 4px".to_owned()),
        ("background-position", "right 5px center".to_owned()),
    ]);
}

/// The engine blurs nothing, so a soft glow behind a heading would be drawn as a hard shape. One
/// with no text in it fades from its middle.
fn soften(node: &Node, styles: &ComputedValues, change: &mut Change) {
    let filter = styles.get_effects().filter.to_css_string();
    let Some(radius) = filter
        .split_once("blur(")
        .and_then(|(_, rest)| rest.split_once("px"))
        .and_then(|(radius, _)| radius.parse::<f32>().ok())
    else {
        return;
    };
    let colour = styles.get_background().background_color.to_css_string();
    if radius < SOFT_BLUR || colour == "transparent" || !node.text_content().trim().is_empty() {
        return;
    }
    change.styles.extend([
        ("background-color", "transparent".to_owned()),
        (
            "background-image",
            format!("radial-gradient(closest-side, {colour}, transparent)"),
        ),
    ]);
}

/// The engine makes every text field 300px wide, which wraps a row of them where a browser would
/// not.
fn field_width(doc: &HtmlDocument, node: &Node, styles: &ComputedValues, change: &mut Change) {
    let Some(element) = node.element_data() else {
        return;
    };
    let attr = |wanted: &str| {
        element
            .attrs()
            .iter()
            .find(|a| &*a.name.local == wanted)
            .map(|a| a.value.as_str())
    };
    let width = match &*element.name.local {
        "textarea" if attr("cols").is_none() => AREA_WIDTH,
        "input" => match attr("type").map(str::to_ascii_lowercase).as_deref() {
            None | Some("text" | "password" | "email" | "search" | "tel" | "url" | "number") => {
                attr(WIDTH_HINT)
                    .and_then(|w| w.parse().ok())
                    .unwrap_or(FIELD_WIDTH)
            }
            _ => return,
        },
        _ => return,
    };
    if styles.get_position().width.to_css_string() != "auto" || stretched(doc, node, styles) {
        return;
    }
    let width = width * styles.get_font().font_size.computed_size().px() / FIELD_FONT;
    change.styles.extend([
        ("width", format!("{width}px")),
        ("box-sizing", "content-box".to_owned()),
    ]);
}

/// Whether the box around this one decides how wide it is.
fn stretched(doc: &HtmlDocument, node: &Node, styles: &ComputedValues) -> bool {
    let Some(parent) = node
        .parent
        .and_then(|id| doc.get_node(id))
        .and_then(Node::primary_styles)
    else {
        return false;
    };
    let display = parent.get_box().display.to_css_string();
    if display.ends_with("grid") {
        return true;
    }
    if !display.ends_with("flex")
        || !parent
            .get_position()
            .flex_direction
            .to_css_string()
            .starts_with("column")
    {
        return false;
    }
    let mut align = styles.get_position().align_self.to_css_string();
    if align == "auto" {
        align = parent.get_position().align_items.to_css_string();
    }
    align == "normal" || align == "stretch"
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
