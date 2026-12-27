//! Reading a selector. The text comes from the page: its length and its nesting are bounded.

use super::{Comb, Complex, Compound, Op, SelectorError, Test, state::Pseudo};

const MAX_LEN: usize = 16 * 1024;
const MAX_NEST: usize = 8;

struct P<'a> {
    src: &'a str,
    i: usize,
    nest: usize,
    in_has: bool,
    /// Inside the list of an `:nth-child(of ...)`.
    in_of: bool,
}

pub(super) fn list(src: &str) -> Result<Vec<Complex>, SelectorError> {
    if src.len() > MAX_LEN {
        return Err(SelectorError("longer than 16384 bytes".into()));
    }
    let mut p = P {
        src,
        i: 0,
        nest: 0,
        in_has: false,
        in_of: false,
    };
    let list = p.list()?;
    if p.i != src.len() {
        return p.err();
    }
    Ok(list)
}

fn names(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_' || !c.is_ascii()
}

fn space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

impl P<'_> {
    fn err<T>(&self) -> Result<T, SelectorError> {
        Err(SelectorError(self.src.chars().take(80).collect()))
    }

    fn peek(&self) -> Option<char> {
        self.src[self.i..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.i += c.len_utf8();
        Some(c)
    }

    fn eat(&mut self, c: char) -> bool {
        let is = self.peek() == Some(c);
        if is {
            self.i += c.len_utf8();
        }
        is
    }

    fn ws(&mut self) -> bool {
        let start = self.i;
        while self.peek().is_some_and(space) {
            self.i += 1;
        }
        self.i > start
    }

    /// What a backslash stands for: up to six hex digits of a code point, or the next character.
    fn escape(&mut self) -> Result<char, SelectorError> {
        let hex: String = self.src[self.i..]
            .chars()
            .take(6)
            .take_while(char::is_ascii_hexdigit)
            .collect();
        if hex.is_empty() {
            return match self.bump() {
                Some(c) if c != '\n' => Ok(c),
                _ => self.err(),
            };
        }
        self.i += hex.len();
        if self.peek().is_some_and(space) {
            self.i += 1;
        }
        let point = u32::from_str_radix(&hex, 16).unwrap_or(0);
        Ok(char::from_u32(point)
            .filter(|c| *c != '\0')
            .unwrap_or('\u{fffd}'))
    }

    fn ident(&mut self) -> Result<String, SelectorError> {
        let mut out = String::new();
        loop {
            if self.eat('\\') {
                out.push(self.escape()?);
            } else if let Some(c) = self.peek().filter(|c| names(*c)) {
                self.i += c.len_utf8();
                out.push(c);
            } else {
                break;
            }
        }
        if out.is_empty() {
            return self.err();
        }
        Ok(out)
    }

    fn string(&mut self, quote: char) -> Result<String, SelectorError> {
        let mut out = String::new();
        loop {
            match self.bump() {
                Some(c) if c == quote => return Ok(out),
                // A backslash before a newline joins the lines.
                Some('\\') if self.eat('\n') => {}
                Some('\\') => out.push(self.escape()?),
                Some(c) => out.push(c),
                None => return self.err(),
            }
        }
    }

    fn list(&mut self) -> Result<Vec<Complex>, SelectorError> {
        let mut list = vec![self.complex()?];
        while self.eat(',') {
            list.push(self.complex()?);
        }
        Ok(list)
    }

    fn comb(&mut self) -> Option<Comb> {
        let comb = match self.peek() {
            Some('>') => Comb::Child,
            Some('+') => Comb::Next,
            Some('~') => Comb::Later,
            _ => return None,
        };
        self.i += 1;
        self.ws();
        Some(comb)
    }

    fn complex(&mut self) -> Result<Complex, SelectorError> {
        self.ws();
        let mut compounds = vec![self.compound()?];
        let mut combs = Vec::new();
        loop {
            let spaced = self.ws();
            if matches!(self.peek(), None | Some(',' | ')')) {
                break;
            }
            match self.comb() {
                Some(comb) => combs.push(comb),
                None if spaced => combs.push(Comb::Descendant),
                None => return self.err(),
            }
            compounds.push(self.compound()?);
        }
        Ok(Complex { compounds, combs })
    }

    fn compound(&mut self) -> Result<Compound, SelectorError> {
        let start = self.i;
        let mut c = Compound::default();
        if !self.eat('*') && self.peek().is_some_and(|ch| names(ch) || ch == '\\') {
            c.tag = Some(self.ident()?);
        }
        while let Some(t) = self.test()? {
            c.tests.push(t);
        }
        if self.i == start {
            return self.err();
        }
        Ok(c)
    }

    fn test(&mut self) -> Result<Option<Test>, SelectorError> {
        if self.eat('#') {
            return Ok(Some(Test::Id(self.ident()?)));
        }
        if self.eat('.') {
            return Ok(Some(Test::Class(self.ident()?)));
        }
        if self.eat('[') {
            return self.attr().map(Some);
        }
        if self.eat(':') {
            return self.pseudo().map(Some);
        }
        Ok(None)
    }

    fn attr(&mut self) -> Result<Test, SelectorError> {
        self.ws();
        let name = self.ident()?;
        self.ws();
        let mut value = None;
        if self.peek() != Some(']') {
            let op = match self.bump() {
                Some('=') => Op::Eq,
                Some(c @ ('^' | '$' | '*' | '~' | '|')) if self.eat('=') => match c {
                    '^' => Op::Prefix,
                    '$' => Op::Suffix,
                    '*' => Op::Contains,
                    '~' => Op::Word,
                    _ => Op::Dash,
                },
                _ => return self.err(),
            };
            self.ws();
            let v = match self.peek() {
                Some(q @ ('"' | '\'')) => {
                    self.i += 1;
                    self.string(q)?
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
        if !self.eat(']') {
            return self.err();
        }
        Ok(Test::Attr(name, value))
    }

    fn pseudo(&mut self) -> Result<Test, SelectorError> {
        if self.eat(':') {
            // A pseudo-element, with whatever it takes.
            self.ident()?;
            if self.eat('(') {
                self.skip_to_close()?;
            }
            return Ok(Test::Never);
        }
        let name = self.ident()?.to_ascii_lowercase();
        if self.eat('(') {
            return self.function(&name);
        }
        let nth = |b, from_end, same_type| Test::Nth {
            a: 0,
            b,
            from_end,
            same_type,
            of: Vec::new(),
        };
        let only = |same_type| {
            Test::Is(vec![Complex {
                compounds: vec![Compound {
                    tag: None,
                    tests: vec![nth(1, false, same_type), nth(1, true, same_type)],
                }],
                combs: Vec::new(),
            }])
        };
        Ok(match name.as_str() {
            "first-child" => nth(1, false, false),
            "last-child" => nth(1, true, false),
            "first-of-type" => nth(1, false, true),
            "last-of-type" => nth(1, true, true),
            "only-child" => only(false),
            "only-of-type" => only(true),
            "empty" => Test::Empty,
            "root" => Test::Root,
            "scope" => Test::Scope,
            "checked" => Test::State(Pseudo::Checked),
            "disabled" => Test::State(Pseudo::Disabled),
            "enabled" => Test::State(Pseudo::Enabled),
            "required" => Test::State(Pseudo::Required),
            "optional" => Test::State(Pseudo::Optional),
            "read-only" => Test::State(Pseudo::ReadOnly),
            "read-write" => Test::State(Pseudo::ReadWrite),
            "placeholder-shown" => Test::State(Pseudo::PlaceholderShown),
            "link" | "any-link" => Test::State(Pseudo::Link),
            "defined" => Test::State(Pseudo::Defined),
            // What `checkValidity` says here: a field passes, since the server is the judge.
            "valid" => Test::State(Pseudo::Field),
            "invalid" | "user-invalid" | "hover" | "active" | "focus" | "focus-visible"
            | "focus-within" | "visited" | "target" | "indeterminate" | "autofill"
            | "-webkit-autofill" | "fullscreen" | "modal" | "popover-open" => Test::Never,
            "before" | "after" | "first-line" | "first-letter" => Test::Never,
            _ => return self.err(),
        })
    }

    /// The rest of a `name(...)` nothing here has to read.
    fn skip_to_close(&mut self) -> Result<(), SelectorError> {
        let mut depth = 1;
        while depth > 0 {
            match self.bump() {
                Some('(') => depth += 1,
                Some(')') => depth -= 1,
                Some(q @ ('"' | '\'')) => {
                    self.string(q)?;
                }
                Some(_) => {}
                None => return self.err(),
            }
        }
        Ok(())
    }

    fn function(&mut self, name: &str) -> Result<Test, SelectorError> {
        self.nest += 1;
        if self.nest > MAX_NEST {
            return self.err();
        }
        let test = match name {
            "not" => Test::Not(self.list()?),
            "is" | "where" | "matches" | "-webkit-any" => Test::Is(self.list()?),
            // `:has` inside `:has` is not CSS, and would make matching costly without end.
            "has" if !self.in_has && !self.in_of => {
                self.in_has = true;
                let mut list = Vec::new();
                loop {
                    self.ws();
                    let comb = self.comb().unwrap_or(Comb::Descendant);
                    list.push((comb, self.complex()?));
                    if !self.eat(',') {
                        break;
                    }
                }
                self.in_has = false;
                Test::Has(list)
            }
            "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                let (a, b) = self.formula()?;
                let same_type = name.ends_with("of-type");
                let mut of = Vec::new();
                self.ws();
                if !same_type && self.src[self.i..].starts_with("of") {
                    // One of these inside another, or inside `:has`, multiplies the work of
                    // matching by the number of elements at each step.
                    if self.in_of || self.in_has {
                        return self.err();
                    }
                    self.i += 2;
                    self.in_of = true;
                    of = self.list()?;
                    self.in_of = false;
                }
                Test::Nth {
                    a,
                    b,
                    from_end: name.contains("last"),
                    same_type,
                    of,
                }
            }
            _ => return self.err(),
        };
        self.ws();
        if !self.eat(')') {
            return self.err();
        }
        self.nest -= 1;
        Ok(test)
    }

    /// `odd`, `even`, `3`, `n`, `-n+3`, `2n - 1`.
    fn formula(&mut self) -> Result<(i64, i64), SelectorError> {
        self.ws();
        let start = self.i;
        while self.peek().is_some_and(|c| c != ')') {
            // ` of ` begins the list the count is taken over.
            if self.peek().is_some_and(space) && self.src[self.i..].trim_start().starts_with("of") {
                break;
            }
            self.bump();
        }
        let text: String = self.src[start..self.i]
            .chars()
            .filter(|c| !space(*c))
            .collect::<String>()
            .to_ascii_lowercase();
        let number = |s: &str| {
            s.parse::<i64>()
                .ok()
                .filter(|n| n.unsigned_abs() < 1_000_000_000)
        };
        let read = match text.as_str() {
            "odd" => Some((2, 1)),
            "even" => Some((2, 0)),
            t => match t.split_once('n') {
                None => number(t).map(|b| (0, b)),
                Some((a, b)) => {
                    let a = match a {
                        "" | "+" => Some(1),
                        "-" => Some(-1),
                        a => number(a),
                    };
                    let b = match b {
                        "" => Some(0),
                        b if b.starts_with(['+', '-']) => number(b),
                        _ => None,
                    };
                    a.zip(b)
                }
            },
        };
        read.map_or_else(|| self.err(), Ok)
    }
}
