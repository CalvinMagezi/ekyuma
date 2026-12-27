use crate::{SnapNode, Snapshot};

/// The text an agent reads. `max_chars` is a budget (about four characters to a token): when it runs
/// out the output stops at a line boundary and says how much was left, so a long page costs a known
/// amount and the agent knows it is looking at part of it.
pub fn render(s: &Snapshot, max_chars: usize) -> String {
    let mut lines = Vec::new();
    let title = s.title.as_deref().unwrap_or("");
    lines.push(format!("page \"{title}\" {} [epoch {}]", s.url, s.epoch));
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
        s.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', " ")
    )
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
        l.push_str(&format!(" -> {h}"));
    }
    if let Some(r) = &n.reference {
        l.push_str(&format!(" [{r}]"));
    }
    l
}
