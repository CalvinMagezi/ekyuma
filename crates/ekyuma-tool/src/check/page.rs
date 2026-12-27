//! Looking things up on a page as a person names them: by role and name, not by a reference that
//! changes from run to run. Names are matched after secrets are blanked, so that a check cannot be
//! used to guess at one.

use ekyuma_act::{SnapNode, Snapshot};

use super::spec::Target;
use crate::server::Live;

/// The most like things named when something is not found.
const MAX_CLOSEST: usize = 5;

/// The most of one string of a page that is shown. A snapshot cuts at 300 characters before any
/// secret is blanked, so what is shown stops well short of that cut.
const MAX_SHOWN: usize = 200;

/// The most lines of the page a failure shows.
const MAX_LINES: usize = 60;

/// A page's words as they are shown to the person: every secret blanked, then cut.
pub fn shown(s: &Live, text: &str) -> String {
    let text = words(&s.scrub(text));
    match text.char_indices().nth(MAX_SHOWN) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

#[derive(Debug, Clone)]
pub struct Node {
    pub role: &'static str,
    /// For matching, never for showing: an account name is left in it.
    name: String,
    value: String,
    shown_name: String,
    shown_value: Option<String>,
    pub checked: Option<bool>,
    pub disabled: bool,
    pub hidden: bool,
    pub reference: Option<String>,
    parent: Option<usize>,
}

impl Node {
    pub fn describe(&self) -> String {
        let mut out = self.role.to_owned();
        if !self.shown_name.is_empty() {
            out.push_str(&format!(" \"{}\"", self.shown_name));
        }
        out
    }

    pub fn holds(&self, value: &str) -> bool {
        self.value == words(value)
    }

    pub fn shown_value(&self) -> &str {
        self.shown_value.as_deref().unwrap_or("")
    }
}

#[derive(Default)]
pub struct View {
    /// In the order of the page.
    pub nodes: Vec<Node>,
    /// Every word in view, for matching.
    text: String,
}

fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl View {
    pub fn of(s: &Live, tree: &Snapshot, text: &str) -> Self {
        let mut view = Self {
            nodes: Vec::new(),
            text: words(&s.scrub_for_matching(text)),
        };
        for node in &tree.nodes {
            view.add(s, node, None);
        }
        view
    }

    fn add(&mut self, s: &Live, node: &SnapNode, parent: Option<usize>) {
        let at = self.nodes.len();
        let value = node.value.as_deref();
        self.nodes.push(Node {
            role: node.role,
            name: words(&s.scrub_for_matching(&node.name)),
            value: words(&s.scrub_for_matching(value.unwrap_or(""))),
            shown_name: shown(s, &node.name),
            shown_value: value.map(|v| shown(s, v)),
            checked: node.checked,
            disabled: node.disabled,
            hidden: node.hidden || parent.is_some_and(|p| self.nodes[p].hidden),
            reference: node.reference.clone(),
            parent,
        });
        for child in &node.children {
            self.add(s, child, Some(at));
        }
    }

    /// The page as a failure shows it: what is in view, without references.
    pub fn lines(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (i, node) in self.nodes.iter().enumerate() {
            if node.hidden {
                continue;
            }
            if out.len() == MAX_LINES {
                let more = self.nodes[i..].iter().filter(|n| !n.hidden).count();
                out.push(format!("… {more} more not shown"));
                break;
            }
            let mut depth = 0;
            let mut up = node.parent;
            while let Some(p) = up {
                depth += 1;
                up = self.nodes[p].parent;
            }
            let mut line = format!("{}- {}", "  ".repeat(depth.min(12)), node.describe());
            if let Some(value) = &node.shown_value {
                line.push_str(&format!(" value=\"{value}\""));
            }
            if let Some(checked) = node.checked {
                line.push_str(if checked { " checked" } else { " unchecked" });
            }
            if node.disabled {
                line.push_str(" disabled");
            }
            out.push(line);
        }
        out
    }

    fn matches(node: &Node, target: &Target) -> bool {
        target.role.as_deref().is_none_or(|r| r == node.role)
            && target.name.as_deref().is_none_or(|n| words(n) == node.name)
            && target
                .name_has
                .as_deref()
                .is_none_or(|p| node.name.contains(&words(p)))
    }

    fn inside(&self, at: usize, outer: &[usize]) -> bool {
        let mut up = self.nodes[at].parent;
        while let Some(p) = up {
            if outer.contains(&p) {
                return true;
            }
            up = self.nodes[p].parent;
        }
        false
    }

    /// What the target names, shown or not, `nth` aside.
    fn all(&self, target: &Target) -> Vec<usize> {
        let outer = target.within.as_ref().map(|w| self.find(w));
        (0..self.nodes.len())
            .filter(|&i| Self::matches(&self.nodes[i], target))
            .filter(|&i| outer.as_ref().is_none_or(|o| self.inside(i, o)))
            .collect()
    }

    /// The things in view that the target names.
    pub fn find(&self, target: &Target) -> Vec<usize> {
        let mut found = self.all(target);
        found.retain(|&i| !self.nodes[i].hidden);
        match target.nth {
            Some(n) => found.get(n - 1).copied().into_iter().collect(),
            None => found,
        }
    }

    /// The one thing the target names, to act on.
    pub fn one(&self, target: &Target) -> Result<&Node, Missing> {
        let found = self.find(target);
        match found.as_slice() {
            [only] => Ok(&self.nodes[*only]),
            [] => Err(self.missing(target)),
            many => Err(Missing {
                why: format!(
                    "{} things are {}: say which with nth or within",
                    many.len(),
                    target.describe()
                ),
                closest: many
                    .iter()
                    .take(MAX_CLOSEST)
                    .map(|&i| self.nodes[i].describe())
                    .collect(),
            }),
        }
    }

    /// Why nothing in view is what the target names, and what on the page comes nearest.
    pub fn missing(&self, target: &Target) -> Missing {
        if self.all(target).iter().any(|&i| self.nodes[i].hidden) {
            return Missing {
                why: format!("{} is on the page but hidden", target.describe()),
                closest: Vec::new(),
            };
        }
        let wanted = target
            .name
            .as_ref()
            .or(target.name_has.as_ref())
            .map(|n| words(n).to_lowercase());
        let mut close: Vec<(u8, usize)> = (0..self.nodes.len())
            .filter(|&i| !self.nodes[i].hidden && !self.nodes[i].shown_name.is_empty())
            .filter_map(|i| {
                let node = &self.nodes[i];
                let name = node.shown_name.to_lowercase();
                let mut score = u8::from(target.role.as_deref() == Some(node.role));
                if let Some(wanted) = &wanted {
                    if name == *wanted {
                        score += 6;
                    } else if name.contains(wanted.as_str()) || wanted.contains(&name) {
                        score += 3;
                    }
                }
                (score > 0).then_some((score, i))
            })
            .collect();
        close.sort_by_key(|&(score, i)| (std::cmp::Reverse(score), i));
        Missing {
            why: format!("nothing on the page is {}", target.describe()),
            closest: close
                .iter()
                .take(MAX_CLOSEST)
                .map(|&(_, i)| self.nodes[i].describe())
                .collect(),
        }
    }

    /// Whether the words are in view: in the page's text across the pieces it splits them into,
    /// or in what names a control or a picture. What a field holds is not the page saying it.
    pub fn says(&self, text: &str) -> bool {
        let wanted = words(text);
        self.text.contains(&wanted)
            || self
                .nodes
                .iter()
                .filter(|n| !n.hidden && n.role != "option")
                .any(|n| n.name.contains(&wanted))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Missing {
    pub why: String,
    pub closest: Vec<String>,
}

impl From<String> for Missing {
    fn from(why: String) -> Self {
        Self {
            why,
            closest: Vec::new(),
        }
    }
}
