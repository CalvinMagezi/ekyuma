use std::collections::HashMap;

use crate::render::line;
use crate::{SnapNode, Snapshot};

#[derive(Debug, Default, PartialEq)]
pub struct Diff {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<String>,
}

impl Diff {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }

    /// Lines an agent can read instead of the whole page again.
    pub fn render(&self) -> String {
        let mut out = String::new();
        for (sign, list) in [
            ("+", &self.added),
            ("-", &self.removed),
            ("~", &self.changed),
        ] {
            for l in list {
                out.push_str(&format!("{sign} {l}\n"));
            }
        }
        if out.is_empty() {
            out.push_str("no change\n");
        }
        out
    }
}

fn flatten<'a>(nodes: &'a [SnapNode], out: &mut Vec<&'a SnapNode>) {
    for n in nodes {
        out.push(n);
        flatten(&n.children, out);
    }
}

/// What changed between two snapshots of the same navigation. Elements with a reference are matched
/// by it; a reference only in the new one is added, only in the old one removed, in both with a
/// different line changed. Text and structure without references are compared as lines.
pub fn diff(prev: &Snapshot, next: &Snapshot) -> Diff {
    let (mut a, mut b) = (Vec::new(), Vec::new());
    flatten(&prev.nodes, &mut a);
    flatten(&next.nodes, &mut b);
    let mut d = Diff::default();

    let old_refs: HashMap<&str, &SnapNode> = a
        .iter()
        .filter_map(|n| n.reference.as_deref().map(|r| (r, *n)))
        .collect();
    let new_refs: HashMap<&str, &SnapNode> = b
        .iter()
        .filter_map(|n| n.reference.as_deref().map(|r| (r, *n)))
        .collect();
    for n in &b {
        let Some(r) = n.reference.as_deref() else {
            continue;
        };
        match old_refs.get(r) {
            None => d.added.push(line(n)),
            Some(old) if line(old) != line(n) => {
                d.changed.push(format!("{} (was: {})", line(n), line(old)))
            }
            _ => {}
        }
    }
    for n in &a {
        if let Some(r) = n.reference.as_deref()
            && !new_refs.contains_key(r)
        {
            d.removed.push(line(n));
        }
    }

    // Lines without a reference: count each, so a repeated line is not lost.
    let mut counts: HashMap<String, i64> = HashMap::new();
    for n in a.iter().filter(|n| n.reference.is_none()) {
        *counts.entry(line(n)).or_default() -= 1;
    }
    for n in b.iter().filter(|n| n.reference.is_none()) {
        *counts.entry(line(n)).or_default() += 1;
    }
    let mut extra: Vec<_> = counts.into_iter().filter(|(_, c)| *c != 0).collect();
    extra.sort();
    for (l, c) in extra {
        let target = if c > 0 { &mut d.added } else { &mut d.removed };
        for _ in 0..c.abs() {
            target.push(l.clone());
        }
    }
    d
}
