use ekyuma_core::{is_unseen, one_line};

use crate::{SnapNode, Snapshot};

/// Which part of a page's text is wanted.
#[derive(Debug, Clone, Copy)]
pub struct View<'a> {
    /// A budget, about four characters to a token.
    pub max_chars: usize,
    /// How many lines of the page to pass over first.
    pub from: usize,
    /// Only the lines holding this text, with what surrounds them.
    pub find: Option<&'a str>,
}

/// The two lines every reply starts with: the page, and what was known about visibility.
const HEAD: usize = 2;
/// A list of choices longer than this is cut short, since `select` takes any of them by its text.
const OPTIONS: usize = 30;

/// The text an agent reads, within `max_chars`.
pub fn render(s: &Snapshot, max_chars: usize) -> String {
    view(
        &full(s),
        &View {
            max_chars,
            from: 0,
            find: None,
        },
    )
}

/// Every line of the page. [`view`] picks what to show of it.
pub fn full(s: &Snapshot) -> String {
    // The title is quoted like any page text, so that it cannot pose as the address after it.
    let title = q(s.title.as_deref().unwrap_or(""));
    let mut lines = vec![
        format!("page {title} {} [epoch {}]", address(&s.url), s.epoch),
        format!("visibility: {}", s.visibility),
    ];
    for n in &s.nodes {
        node_lines(n, 0, &mut lines);
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// The part of [`full`]'s text that `v` asks for. When it does not all fit, the output stops at a
/// line and says how much was left and how to get it, so a long page costs a known amount and the
/// agent knows it is looking at part of it. Secrets must be scrubbed from `text` before this, so
/// that a search cannot be used to learn one.
pub fn view(text: &str, v: &View) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let (head, body) = lines.split_at(HEAD.min(lines.len()));
    let mut out = String::new();
    for l in head {
        out.push_str(l);
        out.push('\n');
    }
    let wanted: Vec<String> = match v.find.filter(|f| !f.trim().is_empty()) {
        Some(needle) => {
            let (matched, picked) = search(body, needle);
            out.push_str(&format!("{matched} lines match\n"));
            picked.into_iter().map(str::to_owned).collect()
        }
        None => short_lists(body),
    };
    let from = v.from.min(wanted.len());
    if from > 0 {
        out.push_str(&format!("… {from} lines before this\n"));
    }
    for (i, l) in wanted.iter().enumerate().skip(from) {
        // At least one line is always given, so that asking again moves on.
        if out.len() + l.len() + 1 > v.max_chars && i > from {
            out.push_str(&format!(
                "… {} more lines not shown (budget {} characters); {}\n",
                wanted.len() - i,
                v.max_chars,
                match v.find {
                    Some(_) => format!("ask for a snapshot with the same find and from={i}"),
                    None => format!("ask for a snapshot with from={i}, or with find=text"),
                }
            ));
            return out;
        }
        out.push_str(l);
        out.push('\n');
    }
    out
}

fn depth(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// A row or list item longer than this is not brought along whole: a page laid out in one table
/// would otherwise answer a search with its own start.
const ITEM: usize = 30;

/// The lines holding `needle`, each with the lines it sits under. A match inside a table row or a
/// list item brings the whole of a short one, so the button beside a name comes with the name.
fn search<'a>(body: &[&'a str], needle: &str) -> (usize, Vec<&'a str>) {
    let needle = needle.to_lowercase();
    // For each line: its depth, the line past what it holds, and the row or item it is in.
    let depths: Vec<usize> = body.iter().map(|l| depth(l)).collect();
    let mut end = vec![body.len(); body.len()];
    let mut item = vec![None; body.len()];
    let mut parent = vec![None; body.len()];
    let mut above: Vec<usize> = Vec::new();
    for (i, l) in body.iter().enumerate() {
        while let Some(&a) = above.last()
            && depths[a] >= depths[i]
        {
            end[a] = i;
            above.pop();
        }
        parent[i] = above.last().copied();
        let t = l.trim_start();
        item[i] = if t.starts_with("- row") || t.starts_with("- listitem") {
            Some(i)
        } else {
            parent[i].and_then(|p| item[p])
        };
        above.push(i);
    }
    let mut keep = vec![false; body.len()];
    let mut under_kept = vec![false; body.len()];
    let mut matched = 0;
    for (i, l) in body.iter().enumerate() {
        let plain = l.replace("\\\"", "\"").replace("\\\\", "\\");
        if !plain.to_lowercase().contains(&needle) {
            continue;
        }
        matched += 1;
        keep[i] = true;
        // Up to the first line another match already brought, whose own are all here.
        let mut at = parent[i];
        while let Some(a) = at
            && !under_kept[a]
        {
            keep[a] = true;
            under_kept[a] = true;
            at = parent[a];
        }
        if let Some(top) = item[i]
            && end[top] - top <= ITEM
        {
            keep[top..end[top]].fill(true);
        }
    }
    let picked = body
        .iter()
        .zip(keep)
        .filter_map(|(l, k)| k.then_some(*l))
        .collect();
    (matched, picked)
}

/// An option that is chosen, or one with a reference of its own, which only its line gives. What
/// follows the name is the engine's: the name's own quotes are escaped.
fn must_show(line: &str) -> bool {
    let marks = line.rsplit('"').next().unwrap_or("");
    marks
        .split_whitespace()
        .any(|w| w == "checked" || w == "selected" || w.starts_with("[e"))
}

/// Long runs of options cut to the first few and whichever is chosen.
fn short_lists(body: &[&str]) -> Vec<String> {
    let option = |l: &str| l.trim_start().starts_with("- option ");
    let mut out = Vec::with_capacity(body.len());
    let mut i = 0;
    while i < body.len() {
        if !option(body[i]) {
            out.push(body[i].to_owned());
            i += 1;
            continue;
        }
        let indent = depth(body[i]);
        let mut end = i + 1;
        while end < body.len() && option(body[end]) && depth(body[end]) == indent {
            end += 1;
        }
        if end - i <= OPTIONS {
            out.extend(body[i..end].iter().map(|l| (*l).to_owned()));
        } else {
            let mut left = 0;
            for (n, l) in body[i..end].iter().enumerate() {
                if n < OPTIONS / 2 || must_show(l) {
                    out.push((*l).to_owned());
                } else {
                    left += 1;
                }
            }
            if left > 0 {
                out.push(format!(
                    "{}- … {left} more options; select takes any by its text, and find=text shows them",
                    " ".repeat(indent)
                ));
            }
        }
        i = end;
    }
    out
}

fn q(s: &str) -> String {
    format!(
        "\"{}\"",
        one_line(s).replace('\\', "\\\\").replace('"', "\\\"")
    )
}

/// The one piece of text a node holds, when that is all it says: a cell, say, or a list item.
fn only_text(n: &SnapNode) -> Option<&str> {
    match n.children.as_slice() {
        [c] if n.name.is_empty()
            && n.value.is_none()
            && c.role == "text"
            && c.children.is_empty()
            && c.reference.is_none()
            && c.hidden == n.hidden =>
        {
            Some(&c.name)
        }
        _ => None,
    }
}

/// An address as one word. Its query is shown decoded, so it can hold anything a page chose,
/// spaces and what looks like a reference among them.
fn address(url: &str) -> String {
    // Brackets are part of an IPv6 host. After the host they could pose as a reference.
    let host = url.find("://").map_or(0, |at| at + 3);
    let after = url[host..]
        .find(['/', '?'])
        .filter(|_| host > 0)
        .map_or(host, |at| host + at);
    let mut out = String::with_capacity(url.len());
    for (at, c) in url.char_indices() {
        let bracket = matches!(c, '[' | ']') && at >= after;
        if c.is_control() || c.is_whitespace() || is_unseen(c) || c == '"' || bracket {
            let mut bytes = [0; 4];
            for b in c.encode_utf8(&mut bytes).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    // The mark `display_url` puts in place of a credential is ours.
    out.replace("=%5Bredacted%5D", "=[redacted]")
}

fn node_lines(n: &SnapNode, depth: usize, out: &mut Vec<String>) {
    let indent = "  ".repeat(depth);
    if let Some(text) = only_text(n) {
        let mut one = n.clone();
        one.name = text.to_owned();
        one.children.clear();
        out.push(format!("{indent}{}", line(&one)));
        return;
    }
    out.push(format!("{indent}{}", line(n)));
    for c in &n.children {
        node_lines(c, depth + 1, out);
    }
}

pub(crate) fn line(n: &SnapNode) -> String {
    let mut l = format!("- {}", n.role);
    if !n.name.is_empty() {
        l.push(' ');
        l.push_str(&q(&n.name));
    }
    if let Some(level) = n.level {
        l.push_str(&format!(" level={level}"));
    }
    if let Some(v) = &n.value {
        l.push_str(&format!(" value={}", q(v)));
    }
    if let Some(h) = &n.hint {
        l.push_str(&format!(" hint={}", q(h)));
    }
    if let Some(c) = n.checked {
        l.push_str(if c { " checked" } else { " unchecked" });
    }
    for s in &n.states {
        l.push(' ');
        l.push_str(s);
    }
    if n.disabled {
        l.push_str(" disabled");
    }
    if n.required {
        l.push_str(" required");
    }
    if n.hidden {
        l.push_str(" hidden");
    }
    if let Some(h) = &n.href {
        l.push_str(&format!(" -> {}", address(h)));
    }
    if let Some(r) = &n.reference {
        l.push_str(&format!(" [{r}]"));
    }
    l
}
