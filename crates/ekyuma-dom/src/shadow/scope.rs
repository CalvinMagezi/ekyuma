//! A shadow tree's styles are its own. The page is drawn from one tree, so each rule written for a
//! shadow tree is narrowed to that tree before it gets there: its elements carry `data-ek-in`, its
//! host `data-ek-host`, and `:host` and `::slotted()` are rewritten in those terms.

/// How deep `@media` and its kind may nest before what is inside is left out.
const MAX_BLOCKS: usize = 16;

/// The next of `stop` in `css` from `at` that is in no string, comment or bracket.
fn find(css: &str, at: usize, stop: &[u8]) -> Option<usize> {
    let bytes = css.as_bytes();
    let (mut i, mut quote, mut round) = (at, 0u8, 0usize);
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\\' {
            i += 2;
            continue;
        }
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i = css[i + 2..].find("*/").map_or(bytes.len(), |e| i + 4 + e);
            continue;
        } else if round == 0 && stop.contains(&c) {
            return Some(i);
        } else if c == b'(' || c == b'[' {
            round += 1;
        } else if c == b')' || c == b']' {
            round = round.saturating_sub(1);
        }
        i += 1;
    }
    None
}

/// The `}` that closes a block whose inside starts at `at`, or the end of the text.
fn close(css: &str, at: usize) -> usize {
    let (mut from, mut depth) = (at, 0usize);
    while let Some(i) = find(css, from, b"{}") {
        if css.as_bytes()[i] == b'{' {
            depth += 1;
        } else if depth == 0 {
            return i;
        } else {
            depth -= 1;
        }
        from = i + 1;
    }
    css.len()
}

fn without_comments(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(at) = rest.find("/*") {
        out.push_str(&rest[..at]);
        rest = rest[at + 2..]
            .find("*/")
            .map_or("", |e| &rest[at + 4 + e..]);
    }
    out.push_str(rest);
    out.trim().to_owned()
}

/// `css` with every rule narrowed to the shadow tree numbered `tree`.
pub(super) fn scope(css: &str, tree: u32) -> String {
    let mut out = String::new();
    rules(css, tree, 0, &mut out);
    out
}

fn rules(css: &str, tree: u32, depth: usize, out: &mut String) {
    let mut at = 0;
    while at < css.len() {
        let Some(end) = find(css, at, b"{;}") else {
            break;
        };
        let before = without_comments(&css[at..end]);
        if css.as_bytes()[end] != b'{' {
            // A statement such as `@import`, or a brace nothing opened.
            if css.as_bytes()[end] == b';' && before.starts_with('@') {
                out.push_str(&before);
                out.push(';');
            }
            at = end + 1;
            continue;
        }
        let shut = close(css, end + 1);
        let inside = &css[end + 1..shut];
        at = shut + 1;
        if let Some(name) = before.strip_prefix('@') {
            let name: String = name
                .chars()
                .take_while(|c| c.is_ascii_alphabetic() || *c == '-')
                .collect();
            out.push_str(&before);
            out.push('{');
            if matches!(
                name.as_str(),
                "media" | "supports" | "container" | "layer" | "scope"
            ) {
                if depth < MAX_BLOCKS {
                    rules(inside, tree, depth + 1, out);
                }
            } else {
                out.push_str(inside);
            }
        } else {
            let mut from = 0;
            let mut first = true;
            loop {
                let comma = find(&before, from, b",");
                let one = before[from..comma.unwrap_or(before.len())].trim();
                if !first {
                    out.push(',');
                }
                first = false;
                out.push_str(&selector(one, tree));
                let Some(c) = comma else { break };
                from = c + 1;
            }
            out.push('{');
            out.push_str(inside);
        }
        out.push_str("}\n");
    }
}

/// Where the last compound of a selector begins.
fn subject(s: &str) -> usize {
    let (mut from, mut start) = (0, 0);
    while let Some(i) = find(s, from, b" \t\r\n\x0c>+~") {
        start = i + 1;
        from = i + 1;
    }
    start
}

/// `s` with `attr` on the element it picks, which is before any pseudo-element.
fn narrow(s: &str, attr: &str) -> String {
    let start = subject(s);
    let mut from = start;
    let mut at = s.len();
    while let Some(i) = find(s, from, b":") {
        let rest = s[i + 1..].to_ascii_lowercase();
        if rest.starts_with(':')
            || ["before", "after", "first-line", "first-letter"]
                .iter()
                .any(|p| rest.starts_with(p))
        {
            at = i;
            break;
        }
        from = i + 1;
    }
    format!("{}{attr}{}", &s[..at], &s[at..])
}

/// `name(` at the start of `s`: what is in the brackets, and what follows them.
fn argument(s: &str) -> Option<(&str, &str)> {
    let inside = s.strip_prefix('(')?;
    let end = find(inside, 0, b")")?;
    Some((&inside[..end], &inside[end + 1..]))
}

fn selector(one: &str, tree: u32) -> String {
    let within = format!("[data-ek-in=\"{tree}\"]");
    let host = format!("[data-ek-host=\"{tree}\"]");
    if let Some(at) = one.find("::slotted") {
        let Some((wanted, after)) = argument(&one[at + "::slotted".len()..]) else {
            return ":not(*)".to_owned();
        };
        let mut before = one[..at].to_owned();
        if before.is_empty() || before.ends_with([' ', '>', '+', '~']) {
            before.push_str("slot");
        }
        let slot = match before.strip_prefix(":host") {
            Some(_) => selector(&before, tree),
            None => before,
        };
        let slot = if slot.ends_with(&within) {
            slot
        } else {
            narrow(&slot, &within)
        };
        let wanted = match wanted.trim() {
            "" | "*" => "",
            w => w,
        };
        return format!("{slot} > {wanted}:not({within}){after}");
    }
    if one.starts_with(":host-context") {
        return ":not(*)".to_owned();
    }
    let Some(after) = one.strip_prefix(":host") else {
        return narrow(one, &within);
    };
    let (head, after) = match argument(after) {
        Some((which, after)) => (format!("{host}:is({which})"), after),
        None => (host, after),
    };
    // What is left of the host's own compound, then anything below it.
    match find(after, 0, b" \t\r\n\x0c>+~") {
        Some(i) => format!("{head}{}{}", &after[..i], narrow(&after[i..], &within)),
        None => format!("{head}{after}"),
    }
}

#[cfg(test)]
mod tests {
    use super::scope;

    #[test]
    fn rules_are_narrowed_to_their_tree() {
        let made = scope(
            "/* a, b { */ p, .a > b::before { x: 1 } @media print { i:hover { y: \"}\" } } \
             :host { z: 1 } :host([open]) .b { w: 1 } :host(.c)::after { v: 1 } \
             ::slotted(.d) { u: 1 } slot[name=t]::slotted(*) { t: 1 } @keyframes k { from { s: 1 } }",
            3,
        );
        let i = "[data-ek-in=\"3\"]";
        let h = "[data-ek-host=\"3\"]";
        for wanted in [
            format!("p{i},.a > b{i}::before{{ x: 1 }}"),
            format!("@media print{{i:hover{i}{{ y: \"}}\" }}"),
            format!("{h}{{ z: 1 }}"),
            format!("{h}:is([open]) .b{i}{{ w: 1 }}"),
            format!("{h}:is(.c)::after{{ v: 1 }}"),
            format!("slot{i} > .d:not({i}){{ u: 1 }}"),
            format!("slot[name=t]{i} > :not({i}){{ t: 1 }}"),
            "@keyframes k{ from { s: 1 } }".to_owned(),
        ] {
            assert!(made.contains(&wanted), "{wanted} not in {made}");
        }
    }
}
