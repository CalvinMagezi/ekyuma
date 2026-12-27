//! What on a page someone with a screen reader or only a keyboard could not make out or reach,
//! which is also what an agent cannot name. A few checks that are seldom wrong, not a standard.

use std::collections::{HashMap, HashSet};

use ekyuma_dom::{Document, Element, Namespace, NodeId, NodeKind};
use ekyuma_net::display_url;
use url::Url;

use crate::Styled;
use crate::build::is_shown;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub rule: &'static str,
    /// The element, as `<input type="text" name="q">`. Its attributes are the page's own words,
    /// whole: blank secrets before cutting or showing them.
    pub element: String,
    pub why: &'static str,
}

const NO_NAME: &str = "nothing says what it is: give it text, a label or aria-label";
const IMG_ALT: &str = "an image with no alt: describe it, or alt=\"\" when it is decoration";
const PAGE_TITLE: &str = "the page has no title";
const PAGE_LANG: &str = "the page does not say what language it is in: <html lang=\"…\">";
const MISSING_TARGET: &str = "it names an element by an id the page does not have";
const DUPLICATE_ID: &str = "more than one element has the id that a label or aria attribute names";
const NOT_A_CONTROL: &str =
    "it acts on a click but a keyboard cannot reach it: use a button or a link";

/// Roles that do nothing for someone who cannot tell which one it is.
const NAMED_ROLES: &[&str] = &[
    "button",
    "link",
    "checkbox",
    "radio",
    "switch",
    "tab",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "option",
    "combobox",
    "textbox",
    "searchbox",
    "slider",
    "spinbutton",
];

/// Roles whose own text is what they hold, not what they are called.
const VALUE_ROLES: &[&str] = &["combobox", "textbox", "searchbox", "slider", "spinbutton"];

struct Page<'a> {
    doc: &'a Document,
    styled: Option<&'a Styled>,
    ids: HashMap<&'a str, Vec<NodeId>>,
    /// The labels that name each id with `for`.
    labels: HashMap<&'a str, Vec<NodeId>>,
}

/// Every finding, in the order of the page. Only what is in view is judged.
pub fn audit(doc: &Document, styled: Option<&Styled>) -> Vec<Finding> {
    let mut page = Page {
        doc,
        styled,
        ids: HashMap::new(),
        labels: HashMap::new(),
    };
    let all: Vec<(NodeId, &Element)> = doc
        .descendants(doc.root())
        .into_iter()
        .filter_map(|id| doc.element(id).map(|e| (id, e)))
        .collect();
    for &(id, e) in &all {
        if let Some(v) = e.attr("id").filter(|v| !v.is_empty()) {
            page.ids.entry(v).or_default().push(id);
        }
        if e.is_html("label")
            && let Some(v) = e.attr("for")
        {
            page.labels.entry(v).or_default().push(id);
        }
    }
    let mut out = Vec::new();
    page.whole(&all, &mut out);
    let mut twice = HashSet::new();
    for &(id, e) in &all {
        if page.in_view(id) {
            page.element(id, e, &mut twice, &mut out);
        }
    }
    out
}

impl Page<'_> {
    fn in_view(&self, id: NodeId) -> bool {
        is_shown(self.doc, id) && !self.styled.is_some_and(|s| s.hidden.contains(&id))
    }

    /// What is wrong with the document rather than with one element in it.
    fn whole(&self, all: &[(NodeId, &Element)], out: &mut Vec<Finding>) {
        let titled = all
            .iter()
            .any(|&(id, e)| e.is_html("title") && !self.doc.text_content(id).trim().is_empty());
        if !titled {
            out.push(Finding {
                rule: "page-title",
                element: "<head>".to_owned(),
                why: PAGE_TITLE,
            });
        }
        let root = all.iter().find(|(_, e)| e.is_html("html"));
        if root.is_some_and(|(_, e)| e.attr("lang").is_none_or(|v| v.trim().is_empty())) {
            out.push(Finding {
                rule: "page-lang",
                element: "<html>".to_owned(),
                why: PAGE_LANG,
            });
        }
    }

    fn element(
        &self,
        id: NodeId,
        e: &Element,
        twice: &mut HashSet<String>,
        out: &mut Vec<Finding>,
    ) {
        let mut found = |rule, why| {
            out.push(Finding {
                rule,
                element: self.describe(id, e),
                why,
            });
        };
        let role = e
            .attr("role")
            .and_then(|r| r.split_whitespace().next())
            .map(str::to_ascii_lowercase);
        let role = role.as_deref();

        if self.needs_name(e, role) && !self.named(id, e, role) {
            found("no-name", NO_NAME);
        }
        let decoration = matches!(role, Some("presentation" | "none"))
            || matches!(e.attr("width").map(str::trim), Some("0" | "1"));
        if e.is_html("img") && !e.has_attr("alt") && !decoration && !self.aria_named(e) {
            found("img-alt", IMG_ALT);
        }
        if self.clicks_only(id, e, role) {
            found("not-a-control", NOT_A_CONTROL);
        }

        let labelled: Vec<&str> = e
            .attr("aria-labelledby")
            .map(|v| v.split_whitespace().collect())
            .unwrap_or_default();
        let for_id = e.is_html("label").then(|| e.attr("for")).flatten();
        let lost = (!labelled.is_empty() && labelled.iter().all(|i| !self.ids.contains_key(i)))
            || for_id.is_some_and(|i| !self.ids.contains_key(i));
        if lost {
            found("broken-reference", MISSING_TARGET);
        }
        let described = e.attr("aria-describedby").unwrap_or("").split_whitespace();
        for named in labelled.into_iter().chain(described).chain(for_id) {
            if self.ids.get(named).is_some_and(|n| n.len() > 1) && twice.insert(named.to_owned()) {
                found("duplicate-id", DUPLICATE_ID);
            }
        }
    }

    fn needs_name(&self, e: &Element, role: Option<&str>) -> bool {
        if role.is_some_and(|r| NAMED_ROLES.contains(&r)) {
            return true;
        }
        if e.namespace() != Namespace::Html {
            return false;
        }
        match e.tag() {
            "button" | "select" | "textarea" | "summary" => true,
            "a" => e.has_attr("href"),
            "input" => !kind(e).eq_ignore_ascii_case("hidden"),
            _ => false,
        }
    }

    /// Named by an attribute, whatever the element is.
    fn aria_named(&self, e: &Element) -> bool {
        let said = |a: &str| e.attr(a).is_some_and(|v| !v.trim().is_empty());
        said("aria-label")
            || said("title")
            || e.attr("aria-labelledby").is_some_and(|v| {
                v.split_whitespace()
                    .filter_map(|i| self.ids.get(i).and_then(|n| n.first()))
                    .any(|&n| !self.doc.text_content(n).trim().is_empty())
            })
    }

    fn named(&self, id: NodeId, e: &Element, role: Option<&str>) -> bool {
        if self.aria_named(e) || self.labelled(id, e) {
            return true;
        }
        let said = |a: &str| e.attr(a).is_some_and(|v| !v.trim().is_empty());
        match e.tag() {
            "input" => match kind(e).to_ascii_lowercase().as_str() {
                // A browser names these itself.
                "submit" | "reset" => true,
                "button" => said("value"),
                "image" => said("alt"),
                _ => said("placeholder"),
            },
            "select" => false,
            "textarea" => said("placeholder"),
            _ if role.is_some_and(|r| VALUE_ROLES.contains(&r)) => false,
            _ => self.says_something(id, None),
        }
    }

    /// A `<label>` with words of its own, around the element or pointing at it.
    fn labelled(&self, id: NodeId, e: &Element) -> bool {
        let pointing = e
            .attr("id")
            .and_then(|i| self.labels.get(i))
            .is_some_and(|l| l.iter().any(|&l| self.says_something(l, Some(id))));
        if pointing {
            return true;
        }
        let mut up = self.doc.parent(id);
        while let Some(n) = up {
            if self.doc.element(n).is_some_and(|x| x.is_html("label")) {
                return self.says_something(n, Some(id));
            }
            up = self.doc.parent(n);
        }
        false
    }

    /// Whether there are words inside, leaving `skip` out: text, a picture's `alt`, an
    /// `aria-label`, the title of an svg.
    fn says_something(&self, id: NodeId, skip: Option<NodeId>) -> bool {
        let mut left: Vec<NodeId> = self.doc.children(id).collect();
        while let Some(n) = left.pop() {
            if Some(n) == skip {
                continue;
            }
            match self.doc.kind(n) {
                NodeKind::Text(t) if !t.trim().is_empty() => return true,
                NodeKind::Element(e) => {
                    let svg_title = e.tag() == "title" && e.namespace() == Namespace::Svg;
                    if svg_title && !self.doc.text_content(n).trim().is_empty() {
                        return true;
                    }
                    if !self.in_view(n) {
                        continue;
                    }
                    let said = |a: &str| e.attr(a).is_some_and(|v| !v.trim().is_empty());
                    if said("aria-label") || (e.is_html("img") && said("alt")) {
                        return true;
                    }
                    left.extend(self.doc.children(n));
                }
                _ => {}
            }
        }
        false
    }

    /// An `onclick` on something a keyboard passes by, with no control inside to reach instead.
    fn clicks_only(&self, id: NodeId, e: &Element, role: Option<&str>) -> bool {
        let reachable = |e: &Element| {
            matches!(
                e.tag(),
                "button" | "input" | "select" | "textarea" | "summary"
            ) || (e.tag() == "a" && e.has_attr("href"))
                || e.has_attr("tabindex")
        };
        e.has_attr("onclick")
            && role.is_none()
            && !reachable(e)
            && !matches!(
                e.tag(),
                "label" | "details" | "option" | "body" | "html" | "form" | "dialog"
            )
            && !self
                .doc
                .descendants(id)
                .into_iter()
                .any(|n| self.doc.element(n).is_some_and(reachable))
    }

    fn describe(&self, id: NodeId, e: &Element) -> String {
        let mut out = format!("<{}", e.tag());
        for a in ["id", "name", "type", "class", "role", "for", "href", "src"] {
            if let Some(v) = e.attr(a) {
                let v = match a {
                    "href" | "src" => address(v),
                    _ => v.to_owned(),
                };
                out.push_str(&format!(" {a}=\"{v}\""));
            }
        }
        out.push('>');
        // Where it is, for an element with nothing of its own to know it by.
        if e.attr("id").is_none() {
            let mut up = self.doc.parent(id);
            while let Some(n) = up {
                if let Some(x) = self.doc.element(n)
                    && let Some(i) = x.attr("id")
                {
                    out.push_str(&format!(" in <{} id=\"{i}\">", x.tag()));
                    break;
                }
                up = self.doc.parent(n);
            }
        }
        out
    }
}

fn kind(e: &Element) -> &str {
    e.attr("type").unwrap_or("text")
}

/// An address without what can hide in one: a login, a query, a fragment, the bytes of a
/// `data:` address.
fn address(value: &str) -> String {
    let value = value.trim();
    let whole = if value.starts_with("//") {
        Url::parse(&format!("http:{value}")).ok()
    } else {
        Url::parse(value).ok()
    };
    match whole {
        Some(url) if matches!(url.scheme(), "http" | "https") => display_url(&url),
        Some(url) => format!("{}:…", url.scheme()),
        None => value.split(['?', '#']).next().unwrap_or("").to_owned(),
    }
}
