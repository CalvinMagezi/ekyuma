use ekyuma_core::{is_unseen, one_line};

use crate::{SnapNode, Snapshot};

/// The text an agent reads. `max_chars` is a budget (about four characters to a token): when it runs
/// out the output stops at a line boundary and says how much was left, so a long page costs a known
/// amount and the agent knows it is looking at part of it.
pub fn render(s: &Snapshot, max_chars: usize) -> String {
    let mut lines = Vec::new();
    // The title is quoted like any page text, so that it cannot pose as the address after it.
    let title = q(s.title.as_deref().unwrap_or(""));
    lines.push(format!(
        "page {title} {} [epoch {}]",
        address(&s.url),
        s.epoch
    ));
    lines.push(format!("visibility: {}", s.visibility));
    for n in &s.nodes {
        node_lines(n, 0, &mut lines);
    }
    let mut out = String::new();
    let total = lines.len();
    for (i, l) in lines.iter().enumerate() {
        if out.len() + l.len() + 1 > max_chars && i > 2 {
            out.push_str(&format!(
                "… {} more lines not shown (budget {max_chars} characters)\n",
                total - i
            ));
            return out;
        }
        out.push_str(l);
        out.push('\n');
    }
    out
}

fn q(s: &str) -> String {
    format!(
        "\"{}\"",
        one_line(s).replace('\\', "\\\\").replace('"', "\\\"")
    )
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
    out.push(format!("{}{}", "  ".repeat(depth), line(n)));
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
