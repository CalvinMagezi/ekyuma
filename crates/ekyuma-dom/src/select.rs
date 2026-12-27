//! The selector engine for page scripts: type, `*`, `#id`, `.class`, attributes, the four
//! combinators, comma lists, and the pseudo-classes that have an answer here. What it cannot answer
//! is a [`SelectorError`], never a silent wrong match. Nothing is hovered, focused or visited in a
//! page no one points at, so those match nothing, and a pseudo-element is not in the tree.

mod parse;
mod state;

use std::collections::HashSet;
use std::fmt;

use crate::dom::{Document, Element, Namespace, NodeId, NodeKind};

pub use state::{AsWritten, FieldState};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectorError(pub String);

impl fmt::Display for SelectorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unsupported selector: {}", self.0)
    }
}

impl std::error::Error for SelectorError {}

#[derive(Debug, Clone)]
enum Test {
    Id(String),
    Class(String),
    /// The name, and what the value must be: the last is `[a=v i]`, which ignores ASCII case.
    Attr(String, Option<(Op, String, bool)>),
    /// `:nth-child(an+b of list)` and everything that is a case of it.
    Nth {
        a: i64,
        b: i64,
        from_end: bool,
        same_type: bool,
        of: Vec<Complex>,
    },
    Empty,
    Root,
    Scope,
    /// `:is()` and `:where()`.
    Is(Vec<Complex>),
    Not(Vec<Complex>),
    Has(Vec<(Comb, Complex)>),
    State(state::Pseudo),
    /// Something that is never so here.
    Never,
}

#[derive(Debug, Clone, Copy)]
enum Op {
    Eq,
    Prefix,
    Suffix,
    Contains,
    Word,
    Dash,
}

#[derive(Debug, Clone, Default)]
struct Compound {
    tag: Option<String>,
    tests: Vec<Test>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Comb {
    Descendant,
    Child,
    /// `+`
    Next,
    /// `~`
    Later,
}

/// Compounds left to right; `combs[i]` joins `compounds[i]` to `compounds[i + 1]`.
#[derive(Debug, Clone)]
struct Complex {
    compounds: Vec<Compound>,
    combs: Vec<Comb>,
}

pub struct Selector(Vec<Complex>);

/// What a match is asked against: the node `:scope` names and what the fields hold now.
struct At<'a> {
    doc: &'a Document,
    scope: Option<NodeId>,
    fields: &'a dyn FieldState,
}

impl Selector {
    pub fn parse(src: &str) -> Result<Selector, SelectorError> {
        parse::list(src).map(Selector)
    }

    /// Whether `id` matches, with its fields as written and `:scope` naming itself.
    pub fn matches(&self, doc: &Document, id: NodeId) -> bool {
        self.matches_in(doc, id, Some(id), &AsWritten)
    }

    /// Whether `id` matches, where `:scope` is `scope` and `fields` says what has been typed.
    pub fn matches_in(
        &self,
        doc: &Document,
        id: NodeId,
        scope: Option<NodeId>,
        fields: &dyn FieldState,
    ) -> bool {
        let at = At { doc, scope, fields };
        doc.element(id).is_some() && at.any(&self.0, id)
    }
}

impl At<'_> {
    fn any(&self, list: &[Complex], id: NodeId) -> bool {
        list.iter().any(|c| self.complex(c, id, None))
    }

    /// Whether `c` matches ending at `id`. With an `anchor`, its first compound must also stand in
    /// that relation to the anchor, as inside `:has()`.
    fn complex(&self, c: &Complex, id: NodeId, anchor: Option<(Comb, NodeId)>) -> bool {
        let last = c.compounds.len() - 1;
        if !self.compound(&c.compounds[last], id) {
            return false;
        }
        // Walk left. A step may have several candidates, so keep a stack of choices, and take each
        // only once: without that, a deep tree makes the choices multiply.
        let mut stack: Vec<(usize, NodeId)> = vec![(last, id)];
        let mut tried = HashSet::new();
        while let Some((i, node)) = stack.pop() {
            if i == 0 {
                match anchor {
                    None => return true,
                    Some((comb, from)) => {
                        if self.related(node, comb).any(|n| n == from) {
                            return true;
                        }
                        continue;
                    }
                }
            }
            let want = &c.compounds[i - 1];
            for n in self.related(node, c.combs[i - 1]) {
                if tried.insert((i - 1, n)) && self.compound(want, n) {
                    stack.push((i - 1, n));
                }
            }
        }
        false
    }

    /// The elements that stand to the left of `node` across `comb`.
    fn related(&self, node: NodeId, comb: Comb) -> impl Iterator<Item = NodeId> + '_ {
        let step = move |n: NodeId| match comb {
            Comb::Child | Comb::Descendant => self
                .doc
                .parent(n)
                .filter(|p| self.doc.element(*p).is_some()),
            Comb::Next | Comb::Later => prev_element(self.doc, n),
        };
        let once = matches!(comb, Comb::Child | Comb::Next);
        std::iter::successors(step(node), move |n| if once { None } else { step(*n) })
    }

    fn compound(&self, c: &Compound, id: NodeId) -> bool {
        self.doc.element(id).is_some_and(|e| {
            c.tag.as_ref().is_none_or(|t| named(e, t))
                && c.tests.iter().all(|t| self.test(t, id, e))
        })
    }

    fn test(&self, t: &Test, id: NodeId, e: &Element) -> bool {
        match t {
            Test::Id(v) => e.attr("id") == Some(v),
            Test::Class(v) => e
                .attr("class")
                .is_some_and(|c| c.split_ascii_whitespace().any(|w| w == v)),
            Test::Attr(name, value) => {
                // HTML elements keep their attribute names in small letters. Others do not.
                let had = e.attr(name).or_else(|| {
                    (e.namespace() == Namespace::Html)
                        .then(|| e.attr(&name.to_ascii_lowercase()))
                        .flatten()
                });
                match value {
                    None => had.is_some(),
                    Some((op, v, any_case)) => {
                        let any_case = *any_case
                            || (e.namespace() == Namespace::Html
                                && ANY_CASE.contains(&name.to_ascii_lowercase().as_str()));
                        had.is_some_and(|a| compare(*op, a, v, any_case))
                    }
                }
            }
            Test::Nth {
                a,
                b,
                from_end,
                same_type,
                of,
            } => {
                if !of.is_empty() && !self.any(of, id) {
                    return false;
                }
                let mut at = id;
                let mut place = 1i64;
                loop {
                    let next = if *from_end {
                        next_element(self.doc, at)
                    } else {
                        prev_element(self.doc, at)
                    };
                    let Some(n) = next else { break };
                    at = n;
                    let kind = !*same_type
                        || self
                            .doc
                            .element(n)
                            .is_some_and(|o| o.tag() == e.tag() && o.namespace() == e.namespace());
                    if kind && (of.is_empty() || self.any(of, n)) {
                        place += 1;
                    }
                }
                // Is there an n of zero or more with `a * n + b == place`?
                let gap = place - b;
                if *a == 0 {
                    gap == 0
                } else {
                    gap % a == 0 && gap / a >= 0
                }
            }
            Test::Empty => self.doc.children(id).all(|c| match self.doc.kind(c) {
                NodeKind::Comment(_) => true,
                NodeKind::Text(t) => t.is_empty(),
                _ => false,
            }),
            // A fragment is not the document, though they are the same kind of node.
            Test::Root => self.doc.parent(id) == Some(self.doc.root()),
            Test::Scope => match self.scope {
                Some(s) if self.doc.element(s).is_some() => s == id,
                _ => self.test(&Test::Root, id, e),
            },
            Test::Is(list) => self.any(list, id),
            Test::Not(list) => !self.any(list, id),
            Test::Has(list) => list.iter().any(|(comb, c)| {
                // Where the last compound of a relative selector can be.
                let within: Vec<NodeId> = match comb {
                    Comb::Child | Comb::Descendant => self.doc.descendants(id),
                    Comb::Next | Comb::Later => {
                        std::iter::successors(next_element(self.doc, id), |n| {
                            next_element(self.doc, *n)
                        })
                        .flat_map(|n| std::iter::once(n).chain(self.doc.descendants(n)))
                        .collect()
                    }
                };
                within
                    .into_iter()
                    .any(|n| n != id && self.complex(c, n, Some((*comb, id))))
            }),
            Test::State(p) => state::is(self.doc, self.fields, *p, id),
            Test::Never => false,
        }
    }
}

/// The HTML attributes whose values a selector compares without regard to case.
const ANY_CASE: [&str; 20] = [
    "accept",
    "accept-charset",
    "charset",
    "dir",
    "disabled",
    "enctype",
    "hreflang",
    "http-equiv",
    "lang",
    "language",
    "media",
    "method",
    "multiple",
    "readonly",
    "rel",
    "scope",
    "selected",
    "shape",
    "target",
    "type",
];

/// HTML element names are not case sensitive. SVG and MathML ones are.
fn named(e: &Element, tag: &str) -> bool {
    e.tag() == tag || (e.namespace() == Namespace::Html && e.tag().eq_ignore_ascii_case(tag))
}

fn compare(op: Op, a: &str, v: &str, any_case: bool) -> bool {
    let fold = |s: &str| {
        if any_case {
            s.to_ascii_lowercase()
        } else {
            s.to_owned()
        }
    };
    let (a, v) = (fold(a), fold(v));
    match op {
        Op::Eq => a == v,
        Op::Prefix => !v.is_empty() && a.starts_with(&v),
        Op::Suffix => !v.is_empty() && a.ends_with(&v),
        Op::Contains => !v.is_empty() && a.contains(&v),
        Op::Word => a.split_ascii_whitespace().any(|w| w == v),
        Op::Dash => a
            .strip_prefix(&v)
            .is_some_and(|r| r.is_empty() || r.starts_with('-')),
    }
}

fn prev_element(doc: &Document, id: NodeId) -> Option<NodeId> {
    std::iter::successors(doc.previous_sibling(id), |n| doc.previous_sibling(*n))
        .find(|n| doc.element(*n).is_some())
}

fn next_element(doc: &Document, id: NodeId) -> Option<NodeId> {
    std::iter::successors(doc.next_sibling(id), |n| doc.next_sibling(*n))
        .find(|n| doc.element(*n).is_some())
}

impl Document {
    /// Every element under `scope` (not `scope` itself) that matches, in document order.
    pub fn query_selector_all(
        &self,
        scope: NodeId,
        selector: &str,
    ) -> Result<Vec<NodeId>, SelectorError> {
        let sel = Selector::parse(selector)?;
        Ok(self
            .descendants(scope)
            .into_iter()
            .filter(|n| sel.matches_in(self, *n, Some(scope), &AsWritten))
            .collect())
    }

    pub fn query_selector(
        &self,
        scope: NodeId,
        selector: &str,
    ) -> Result<Option<NodeId>, SelectorError> {
        let sel = Selector::parse(selector)?;
        Ok(self
            .descendants(scope)
            .into_iter()
            .find(|n| sel.matches_in(self, *n, Some(scope), &AsWritten)))
    }

    /// The closest ancestor-or-self that matches.
    pub fn closest(&self, id: NodeId, selector: &str) -> Result<Option<NodeId>, SelectorError> {
        let sel = Selector::parse(selector)?;
        Ok(std::iter::successors(Some(id), |n| self.parent(*n))
            .find(|n| sel.matches_in(self, *n, Some(id), &AsWritten)))
    }
}

#[cfg(test)]
mod tests;
