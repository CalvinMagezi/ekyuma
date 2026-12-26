//! A small selector engine for page scripts: type, `*`, `#id`, `.class`, `[attr]`, `[attr=v]`,
//! `[attr^=v]`, `[attr$=v]`, `[attr*=v]`, `[attr~=v]`, `:first-child`, `:last-child`, `:not(simple)`,
//! the descendant and child combinators, and comma lists. Anything else is a [`SelectorError`],
//! never a silent wrong match.

use std::fmt;

use crate::dom::{Document, NodeId};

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
    FirstChild,
    LastChild,
    Not(Vec<Test>),
}

#[derive(Debug, Clone, Copy)]
enum Op {
    Eq,
    Prefix,
    Suffix,
    Contains,
    Word,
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
}

/// Compounds left to right; `combs[i]` joins `compounds[i]` to `compounds[i + 1]`.
#[derive(Debug, Clone)]
struct Complex {
    compounds: Vec<Compound>,
    combs: Vec<Comb>,
}

pub struct Selector(Vec<Complex>);

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

struct P<'a> {
    s: &'a [u8],
    i: usize,
    src: &'a str,
}

impl P<'_> {
    fn err<T>(&self) -> Result<T, SelectorError> {
        Err(SelectorError(self.src.chars().take(80).collect()))
    }

    fn peek(&self) -> Option<char> {
        self.s.get(self.i).map(|b| *b as char)
    }

    fn ident(&mut self) -> Result<String, SelectorError> {
        let start = self.i;
        while self.peek().is_some_and(is_ident) {
            self.i += 1;
        }
        if start == self.i {
            return self.err();
        }
        Ok(self.src[start..self.i].to_string())
    }

    fn ws(&mut self) -> bool {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
        self.i > start
    }

    fn test(&mut self) -> Result<Option<Test>, SelectorError> {
        match self.peek() {
            Some('#') => {
                self.i += 1;
                Ok(Some(Test::Id(self.ident()?)))
            }
            Some('.') => {
                self.i += 1;
                Ok(Some(Test::Class(self.ident()?)))
            }
            Some('[') => {
                self.i += 1;
                self.ws();
                let name = self.ident()?.to_ascii_lowercase();
                self.ws();
                let mut value = None;
                if self.peek() != Some(']') {
                    let op = match self.peek() {
                        Some('=') => {
                            self.i += 1;
                            Op::Eq
                        }
                        Some(c @ ('^' | '$' | '*' | '~'))
                            if self.s.get(self.i + 1) == Some(&b'=') =>
                        {
                            self.i += 2;
                            match c {
                                '^' => Op::Prefix,
                                '$' => Op::Suffix,
                                '*' => Op::Contains,
                                _ => Op::Word,
                            }
                        }
                        _ => return self.err(),
                    };
                    self.ws();
                    let v = match self.peek() {
                        Some(q @ ('"' | '\'')) => {
                            self.i += 1;
                            let start = self.i;
                            while self.peek().is_some_and(|c| c != q) {
                                self.i += 1;
                            }
                            if self.peek() != Some(q) {
                                return self.err();
                            }
                            let v = self.src[start..self.i].to_string();
                            self.i += 1;
                            v
                        }
                        _ => self.ident()?,
                    };
                    self.ws();
                    let mut any_case = false;
                    if let Some(flag @ ('i' | 'I' | 's' | 'S')) = self.peek() {
                        any_case = matches!(flag, 'i' | 'I');
                        self.i += 1;
                        self.ws();
                    }
                    value = Some((op, v, any_case));
                }
                if self.peek() != Some(']') {
                    return self.err();
                }
                self.i += 1;
                Ok(Some(Test::Attr(name, value)))
            }
            Some(':') => {
                self.i += 1;
                let name = self.ident()?.to_ascii_lowercase();
                match name.as_str() {
                    "first-child" => Ok(Some(Test::FirstChild)),
                    "last-child" => Ok(Some(Test::LastChild)),
                    "not" => {
                        if self.peek() != Some('(') {
                            return self.err();
                        }
                        self.i += 1;
                        let mut inner = Vec::new();
                        while let Some(t) = self.test()? {
                            inner.push(t);
                        }
                        if inner.is_empty() || self.peek() != Some(')') {
                            return self.err();
                        }
                        self.i += 1;
                        Ok(Some(Test::Not(inner)))
                    }
                    _ => self.err(),
                }
            }
            _ => Ok(None),
        }
    }

    fn compound(&mut self) -> Result<Compound, SelectorError> {
        let mut c = Compound::default();
        match self.peek() {
            Some('*') => self.i += 1,
            Some(ch) if is_ident(ch) => c.tag = Some(self.ident()?.to_ascii_lowercase()),
            _ => {}
        }
        while let Some(t) = self.test()? {
            c.tests.push(t);
        }
        if c.tag.is_none()
            && c.tests.is_empty()
            && self.s.get(self.i.wrapping_sub(1)) != Some(&b'*')
        {
            return self.err();
        }
        Ok(c)
    }

    fn complex(&mut self) -> Result<Complex, SelectorError> {
        self.ws();
        let mut compounds = vec![self.compound()?];
        let mut combs = Vec::new();
        loop {
            let spaced = self.ws();
            match self.peek() {
                None | Some(',') => break,
                Some('>') => {
                    self.i += 1;
                    self.ws();
                    combs.push(Comb::Child);
                }
                Some('+' | '~') => return self.err(),
                Some(_) if spaced => combs.push(Comb::Descendant),
                Some(_) => return self.err(),
            }
            compounds.push(self.compound()?);
        }
        Ok(Complex { compounds, combs })
    }
}

impl Selector {
    pub fn parse(src: &str) -> Result<Selector, SelectorError> {
        if src.len() > 1024 {
            return Err(SelectorError("longer than 1024 bytes".into()));
        }
        let mut p = P {
            s: src.as_bytes(),
            i: 0,
            src,
        };
        let mut list = vec![p.complex()?];
        while p.peek() == Some(',') {
            p.i += 1;
            list.push(p.complex()?);
        }
        if p.i != src.len() {
            return p.err();
        }
        Ok(Selector(list))
    }

    pub fn matches(&self, doc: &Document, id: NodeId) -> bool {
        doc.element(id).is_some() && self.0.iter().any(|c| match_complex(doc, c, id))
    }
}

fn match_test(doc: &Document, t: &Test, id: NodeId) -> bool {
    let Some(e) = doc.element(id) else {
        return false;
    };
    match t {
        Test::Id(v) => e.attr("id") == Some(v),
        Test::Class(v) => e
            .attr("class")
            .is_some_and(|c| c.split_ascii_whitespace().any(|w| w == v)),
        Test::Attr(name, None) => e.has_attr(name),
        Test::Attr(name, Some((op, v, any_case))) => e.attr(name).is_some_and(|a| {
            let fold = |s: &str| {
                if *any_case {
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
            }
        }),
        Test::FirstChild => !prev_element(doc, id),
        Test::LastChild => !next_element(doc, id),
        Test::Not(inner) => !inner.iter().all(|t| match_test(doc, t, id)),
    }
}

fn prev_element(doc: &Document, id: NodeId) -> bool {
    let mut at = doc.previous_sibling(id);
    while let Some(n) = at {
        if doc.element(n).is_some() {
            return true;
        }
        at = doc.previous_sibling(n);
    }
    false
}

fn next_element(doc: &Document, id: NodeId) -> bool {
    let mut at = doc.next_sibling(id);
    while let Some(n) = at {
        if doc.element(n).is_some() {
            return true;
        }
        at = doc.next_sibling(n);
    }
    false
}

fn match_compound(doc: &Document, c: &Compound, id: NodeId) -> bool {
    doc.element(id).is_some_and(|e| {
        c.tag.as_ref().is_none_or(|t| e.tag() == t)
            && c.tests.iter().all(|t| match_test(doc, t, id))
    })
}

fn match_complex(doc: &Document, c: &Complex, id: NodeId) -> bool {
    let last = c.compounds.len() - 1;
    if !match_compound(doc, &c.compounds[last], id) {
        return false;
    }
    // Walk left. A descendant step may need to try several ancestors, so keep a stack of choices.
    let mut stack: Vec<(usize, NodeId)> = vec![(last, id)];
    while let Some((i, node)) = stack.pop() {
        if i == 0 {
            return true;
        }
        let want = &c.compounds[i - 1];
        match c.combs[i - 1] {
            Comb::Child => {
                if let Some(p) = doc.parent(node)
                    && match_compound(doc, want, p)
                {
                    stack.push((i - 1, p));
                }
            }
            Comb::Descendant => {
                let mut at = doc.parent(node);
                while let Some(p) = at {
                    if match_compound(doc, want, p) {
                        stack.push((i - 1, p));
                    }
                    at = doc.parent(p);
                }
            }
        }
    }
    false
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
            .filter(|n| sel.matches(self, *n))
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
            .find(|n| sel.matches(self, *n)))
    }

    /// The closest ancestor-or-self that matches.
    pub fn closest(&self, id: NodeId, selector: &str) -> Result<Option<NodeId>, SelectorError> {
        let sel = Selector::parse(selector)?;
        let mut at = Some(id);
        while let Some(n) = at {
            if sel.matches(self, n) {
                return Ok(Some(n));
            }
            at = self.parent(n);
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use crate::parse_html;

    fn ids(html: &str, sel: &str) -> Vec<String> {
        let d = parse_html(html).unwrap();
        d.query_selector_all(d.root(), sel)
            .unwrap()
            .into_iter()
            .map(|n| d.attr(n, "id").unwrap_or("?").to_string())
            .collect()
    }

    const PAGE: &str = "<body><div id=a class='x y'><p id=b>t</p><span id=c class=y></span></div>\
        <ul><li id=l1>1<li id=l2>2<li id=l3 data-k='v-1'>3</ul><a id=lnk href='/docs/a.pdf'></a></body>";

    #[test]
    fn basics() {
        assert_eq!(ids(PAGE, "#a"), ["a"]);
        assert_eq!(ids(PAGE, ".y"), ["a", "c"]);
        assert_eq!(ids(PAGE, "div.x.y"), ["a"]);
        assert_eq!(ids(PAGE, "p"), ["b"]);
        assert_eq!(ids(PAGE, "li"), ["l1", "l2", "l3"]);
    }

    #[test]
    fn combinators_and_lists() {
        assert_eq!(ids(PAGE, "div p"), ["b"]);
        assert_eq!(ids(PAGE, "div > span"), ["c"]);
        assert_eq!(ids(PAGE, "body > p"), Vec::<String>::new());
        assert_eq!(ids(PAGE, "p, span"), ["b", "c"]);
        assert_eq!(ids(PAGE, "body div .y"), ["c"]);
    }

    #[test]
    fn attributes_and_pseudos() {
        assert_eq!(ids(PAGE, "[data-k]"), ["l3"]);
        assert_eq!(ids(PAGE, "[data-k='v-1']"), ["l3"]);
        assert_eq!(ids(PAGE, "a[href$='.pdf']"), ["lnk"]);
        assert_eq!(ids(PAGE, "a[href^=\"/docs\"]"), ["lnk"]);
        assert_eq!(ids(PAGE, "li:first-child"), ["l1"]);
        assert_eq!(ids(PAGE, "li:last-child"), ["l3"]);
        assert_eq!(ids(PAGE, "li:not(:first-child)"), ["l2", "l3"]);
    }

    #[test]
    fn unsupported_is_an_error() {
        let d = parse_html(PAGE).unwrap();
        for s in [
            "p + p",
            "p ~ p",
            "li:nth-child(2)",
            "",
            "div >",
            "[",
            "::before",
            "a,",
        ] {
            assert!(d.query_selector_all(d.root(), s).is_err(), "{s}");
        }
    }

    #[test]
    fn closest_walks_up() {
        let d = parse_html(PAGE).unwrap();
        let b = d.element_by_id("b").unwrap();
        let a = d.closest(b, "div").unwrap().unwrap();
        assert_eq!(d.attr(a, "id"), Some("a"));
        assert!(d.closest(b, "ul").unwrap().is_none());
    }
}
