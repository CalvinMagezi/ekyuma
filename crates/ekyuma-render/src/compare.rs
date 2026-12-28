//! Two looks at a page, told apart in plain words: what broke, what changed, what was put right.
//!
//! The aim is no false alarms. A fault is only news when the look before did not have it between
//! the same things, and things pushed along by one change are told as one line.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::measure::{Fault, Item, Kind, Look};

/// Moves and changes of size no larger than these are not told.
const MOVED: i32 = 4;
const RESIZED: i32 = 6;
/// Two moves this close are one move.
const SAME_MOVE: i32 = 3;
/// Lines told under one heading before the rest are counted.
const MAX_LINES: usize = 8;
const MAX_NAME: usize = 60;
/// Looks given by a caller are cut to this before they are matched.
const MAX_ITEMS: usize = crate::measure::MAX_ITEMS;

/// One thing to say, and where on the page it is (x, y, width, height, as it is now).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[i32; 4]>,
}

/// What differs between two looks at one width, or with no look before, what is wrong now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Findings {
    pub width: u32,
    /// Faults the look before did not have.
    pub broke: Vec<Line>,
    pub changed: Vec<Line>,
    /// Faults the look before had and this one does not.
    pub fixed: Vec<Line>,
    /// Faults both have.
    pub already: Vec<Line>,
    /// What makes the comparison less certain.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Same,
    Changed,
    Broke,
}

pub fn verdict(all: &[Findings]) -> Verdict {
    if all.iter().any(|f| !f.broke.is_empty()) {
        Verdict::Broke
    } else if all
        .iter()
        .any(|f| !f.changed.is_empty() || !f.fixed.is_empty())
    {
        Verdict::Changed
    } else {
        Verdict::Same
    }
}

/// The faults of one look, each said once.
pub fn inspect(look: &Look) -> Findings {
    let mut out = Findings {
        width: look.width,
        ..Findings::default()
    };
    let items = &look.items;
    if let Some(wide) = look.scrolls_to {
        out.broke.push(sideways(look, wide));
    }
    for fault in &look.faults {
        if matches!(fault, Fault::PastEdge { .. }) && look.scrolls_to.is_some() {
            continue;
        }
        if let Some(line) = said(fault, items) {
            out.broke.push(line);
        }
    }
    if unsized_phone(look) {
        out.broke.push(no_viewport());
    }
    out.notes = notes(look, None);
    out
}

/// What changed from `before` to `after`, two looks of the same width.
pub fn compare(before: &Look, after: &Look) -> Findings {
    let old = &before.items[..before.items.len().min(MAX_ITEMS)];
    let new = &after.items[..after.items.len().min(MAX_ITEMS)];
    let pairs = matched(old, new);
    // For each item now, which one it was.
    let was: HashMap<usize, usize> = pairs.iter().map(|&(b, a)| (a, b)).collect();
    let is: HashMap<usize, usize> = pairs.iter().copied().collect();

    let mut out = Findings {
        width: after.width,
        notes: notes(after, Some(before)),
        ..Findings::default()
    };

    match (before.scrolls_to, after.scrolls_to) {
        (None, Some(wide)) => out.broke.push(sideways(after, wide)),
        (Some(then), Some(wide)) if wide > then.saturating_add(8) => {
            out.broke.push(sideways(after, wide));
        }
        (Some(_), Some(wide)) => out.already.push(sideways(after, wide)),
        (Some(then), None) => out.fixed.push(Line {
            text: format!("The page no longer scrolls sideways (it was {then} wide)."),
            at: None,
        }),
        (None, None) => {}
    }

    let old_faults: HashSet<Fault> = before.faults.iter().map(|f| ordered(*f)).collect();
    let new_faults: HashSet<Fault> = after.faults.iter().map(|f| ordered(*f)).collect();
    for fault in &after.faults {
        if matches!(fault, Fault::PastEdge { .. }) && after.scrolls_to.is_some() {
            continue;
        }
        let Some(line) = said(fault, new) else {
            continue;
        };
        if renamed(*fault, &was).is_some_and(|f| old_faults.contains(&ordered(f))) {
            out.already.push(line);
        } else {
            out.broke.push(line);
        }
    }
    for fault in &before.faults {
        if matches!(fault, Fault::PastEdge { .. }) && before.scrolls_to.is_some() {
            continue;
        }
        // Only when everything in it is still there: a thing that went is told as gone.
        let Some(now) = renamed(*fault, &is) else {
            continue;
        };
        if !new_faults.contains(&ordered(now))
            && let Some(text) = put_right(&now, new)
        {
            out.fixed.push(text);
        }
    }
    match (unsized_phone(before), unsized_phone(after)) {
        (false, true) => out.broke.push(no_viewport()),
        (true, true) => out.already.push(no_viewport()),
        (true, false) => out.fixed.push(Line {
            text: "The page now says it fits a phone's screen.".to_owned(),
            at: None,
        }),
        (false, false) => {}
    }

    for (b, item) in old.iter().enumerate() {
        if !is.contains_key(&b) {
            out.changed.push(Line {
                text: format!("Gone: {}.", named(item)),
                at: None,
            });
        }
    }
    for (a, item) in new.iter().enumerate() {
        if !was.contains_key(&a) {
            out.changed.push(Line {
                text: format!("New: {}.", named(item)),
                at: Some(item.at),
            });
        }
    }
    for &(b, a) in &pairs {
        let (then, now) = (&old[b], &new[a]);
        if then.name != now.name {
            out.changed.push(Line {
                text: format!(
                    "Words changed: {} now reads {}.",
                    named(then),
                    quoted(&now.name)
                ),
                at: Some(now.at),
            });
        }
    }
    out.changed.extend(moves(old, new, &pairs));
    out
}

/// The report an agent reads.
pub fn report(all: &[Findings], compared: bool) -> String {
    let mut out = String::new();
    for f in all {
        let screen = match f.width {
            0..600 => " (phone)",
            600..1000 => " (tablet)",
            _ => "",
        };
        out.push_str(&format!("At {} wide{screen}:", f.width));
        let empty = f.broke.is_empty() && f.changed.is_empty() && f.fixed.is_empty();
        if empty {
            out.push_str(if compared {
                " looks the same.\n"
            } else {
                " nothing found wrong.\n"
            });
        } else {
            out.push('\n');
        }
        let broke = if compared { "Broke" } else { "Wrong" };
        for (title, lines) in [
            (broke, &f.broke),
            ("Changed", &f.changed),
            ("Fixed", &f.fixed),
        ] {
            if lines.is_empty() {
                continue;
            }
            out.push_str(&format!("  {title}:\n"));
            for line in lines.iter().take(MAX_LINES) {
                out.push_str(&format!("  - {}\n", line.text));
            }
            if lines.len() > MAX_LINES {
                out.push_str(&format!("  - and {} more.\n", lines.len() - MAX_LINES));
            }
        }
        if !f.already.is_empty() {
            out.push_str(&format!(
                "  Already like this before, not from this change: {} fault{}, such as: {}\n",
                f.already.len(),
                if f.already.len() == 1 { "" } else { "s" },
                f.already[0].text
            ));
        }
        for note in &f.notes {
            out.push_str(&format!("  Note: {note}\n"));
        }
    }
    out
}

fn notes(after: &Look, before: Option<&Look>) -> Vec<String> {
    let mut out = Vec::new();
    let had = before.map_or(0, |b| b.missing);
    if after.missing > had {
        out.push(format!(
            "{} stylesheet(s), picture(s) or font(s) could not be loaded this time{}, which may explain what differs.",
            after.missing,
            if before.is_some() {
                format!(" ({had} before)")
            } else {
                String::new()
            }
        ));
    }
    if after.too_many || before.is_some_and(|b| b.too_many) {
        out.push(format!(
            "The page holds more than {MAX_ITEMS} things, and the rest were not looked at."
        ));
    }
    if after.faults_capped || before.is_some_and(|b| b.faults_capped) {
        out.push("There are more faults than are listed here.".to_owned());
    }
    if let Some(before) = before
        && before.url != after.url
    {
        out.push(format!(
            "These are two different addresses: {} before, {} now.",
            clean(&before.url, 200),
            clean(&after.url, 200)
        ));
    }
    out
}

fn unsized_phone(look: &Look) -> bool {
    look.no_viewport && look.width < 600
}

fn no_viewport() -> Line {
    Line {
        text: "The page has no viewport meta tag, so a real phone would draw it about 980 wide and shrink it.".to_owned(),
        at: None,
    }
}

fn sideways(look: &Look, wide: u32) -> Line {
    let culprit = look
        .items
        .iter()
        .filter(|i| i.at[0].saturating_add(i.at[2]) > to_i32(look.width).saturating_add(4))
        .max_by_key(|i| i.at[0].saturating_add(i.at[2]));
    let what = match culprit {
        Some(i) => format!(" Furthest out: {}.", named(i)),
        None if !look.widest.is_empty() => {
            format!(" Widest: the box {}.", quoted(&look.widest))
        }
        None => String::new(),
    };
    Line {
        text: format!(
            "The page scrolls sideways: it is {wide} wide on a {} wide screen.{what}",
            look.width
        ),
        at: culprit.map(|i| i.at),
    }
}

fn to_i32(n: u32) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

fn said(fault: &Fault, items: &[Item]) -> Option<Line> {
    Some(match *fault {
        Fault::Overlap { a, b } => {
            let (a, b) = (items.get(a)?, items.get(b)?);
            Line {
                text: format!("{} and {} overlap.", capital(&named(a)), named(b)),
                at: Some(a.at),
            }
        }
        Fault::CutOff { a } => {
            let a = items.get(a)?;
            Line {
                text: format!("{} is cut off.", capital(&named(a))),
                at: Some(a.at),
            }
        }
        Fault::PastEdge { a } => {
            let a = items.get(a)?;
            Line {
                text: format!(
                    "{} runs off the right edge of the screen.",
                    capital(&named(a))
                ),
                at: Some(a.at),
            }
        }
        Fault::Spills { a } => {
            let a = items.get(a)?;
            Line {
                text: format!("The words of {} do not fit inside it.", named(a)),
                at: Some(a.at),
            }
        }
    })
}

fn put_right(fault: &Fault, items: &[Item]) -> Option<Line> {
    let (text, at) = match *fault {
        Fault::Overlap { a, b } => {
            let (a, b) = (items.get(a)?, items.get(b)?);
            (
                format!("{} and {} no longer overlap.", capital(&named(a)), named(b)),
                a.at,
            )
        }
        Fault::CutOff { a } => {
            let a = items.get(a)?;
            (
                format!("{} is no longer cut off.", capital(&named(a))),
                a.at,
            )
        }
        Fault::PastEdge { a } => {
            let a = items.get(a)?;
            (
                format!("{} no longer runs off the screen.", capital(&named(a))),
                a.at,
            )
        }
        Fault::Spills { a } => {
            let a = items.get(a)?;
            (
                format!("The words of {} fit inside it now.", named(a)),
                a.at,
            )
        }
    };
    Some(Line { text, at: Some(at) })
}

fn ordered(fault: Fault) -> Fault {
    match fault {
        Fault::Overlap { a, b } => Fault::Overlap {
            a: a.min(b),
            b: a.max(b),
        },
        other => other,
    }
}

/// The same fault under the other look's numbers, when everything in it is in both.
fn renamed(fault: Fault, to: &HashMap<usize, usize>) -> Option<Fault> {
    Some(match fault {
        Fault::Overlap { a, b } => Fault::Overlap {
            a: *to.get(&a)?,
            b: *to.get(&b)?,
        },
        Fault::CutOff { a } => Fault::CutOff { a: *to.get(&a)? },
        Fault::PastEdge { a } => Fault::PastEdge { a: *to.get(&a)? },
        Fault::Spills { a } => Fault::Spills { a: *to.get(&a)? },
    })
}

/// Which item before is which now: first the ones that read the same, kept in order, then the ones
/// with the same id or address, then the ones in the same place in the page.
fn matched(old: &[Item], new: &[Item]) -> Vec<(usize, usize)> {
    let key = |i: &Item| (i.kind, i.name.clone(), i.hint.clone());
    let a: Vec<_> = old.iter().map(key).collect();
    let b: Vec<_> = new.iter().map(key).collect();
    let mut pairs = common(&a, &b);
    let mut used_old: HashSet<usize> = pairs.iter().map(|p| p.0).collect();
    let mut used_new: HashSet<usize> = pairs.iter().map(|p| p.1).collect();
    type Name = fn(&Item) -> Option<(Kind, String)>;
    let passes: [Name; 3] = [
        // Moved within the page.
        |i| Some((i.kind, format!("{}\u{0}{}", i.name, i.hint))),
        |i| (!i.hint.is_empty()).then(|| (i.kind, i.hint.clone())),
        |i| Some((i.kind, i.path.clone())),
    ];
    for name in passes {
        let mut free: HashMap<(Kind, String), Vec<usize>> = HashMap::new();
        for (n, item) in new.iter().enumerate().rev() {
            if !used_new.contains(&n)
                && let Some(k) = name(item)
            {
                free.entry(k).or_default().push(n);
            }
        }
        for (o, item) in old.iter().enumerate() {
            if used_old.contains(&o) {
                continue;
            }
            if let Some(n) = name(item).and_then(|k| free.get_mut(&k)?.pop()) {
                used_old.insert(o);
                used_new.insert(n);
                pairs.push((o, n));
            }
        }
    }
    pairs.sort_by_key(|p| p.1);
    reworded(old, new, pairs)
}

/// Pairs what is left between the same two neighbours and is the same sort of thing in the same
/// sort of place: one thing whose words changed, not one gone and another come.
fn reworded(old: &[Item], new: &[Item], mut pairs: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    // `div[2]>p` and `div>p` are the same sort of place: a banner added above renumbers.
    let sort = |i: &Item| {
        (
            i.kind,
            i.path
                .split('>')
                .map(|s| s.split('[').next().unwrap_or(s))
                .collect::<Vec<_>>()
                .join(">"),
        )
    };
    let was: HashMap<usize, usize> = pairs.iter().map(|&(b, a)| (a, b)).collect();
    let mut used: HashSet<usize> = pairs.iter().map(|p| p.0).collect();
    let mut from = 0;
    for (n, item) in new.iter().enumerate() {
        if let Some(&o) = was.get(&n) {
            from = o + 1;
            continue;
        }
        // The next thing after it that was there before bounds where it can have been.
        let until = (n + 1..new.len())
            .find_map(|later| was.get(&later))
            .copied()
            .unwrap_or(old.len())
            .max(from);
        let near = |o: &usize| {
            let then = &old[*o];
            // Across the page it must be where it was, give or take, or be as wide.
            !used.contains(o)
                && sort(then) == sort(item)
                && (then.at[0].saturating_sub(item.at[0]).saturating_abs() <= 24
                    || then.at[2].saturating_sub(item.at[2]).saturating_abs() <= 24)
        };
        if let Some(o) = (from..until.min(old.len())).find(near) {
            used.insert(o);
            pairs.push((o, n));
            from = o + 1;
        }
    }
    pairs.sort_by_key(|p| p.1);
    pairs
}

/// The longest run of entries both lists have in the same order.
fn common<T: PartialEq>(a: &[T], b: &[T]) -> Vec<(usize, usize)> {
    let width = b.len() + 1;
    let mut table = vec![0u16; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            table[i * width + j] = if a[i] == b[j] {
                table[(i + 1) * width + j + 1].saturating_add(1)
            } else {
                table[(i + 1) * width + j].max(table[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            out.push((i, j));
            i += 1;
            j += 1;
        } else if table[(i + 1) * width + j] >= table[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// Things that moved or changed size, those that did so alike told together.
fn moves(old: &[Item], new: &[Item], pairs: &[(usize, usize)]) -> Vec<Line> {
    // (dx, dy), then the items, in page order.
    let mut groups: Vec<((i32, i32), Vec<usize>)> = Vec::new();
    let mut sized = Vec::new();
    for &(b, a) in pairs {
        let (then, now) = (old[b].at, new[a].at);
        let delta = |i: usize| now[i].saturating_sub(then[i]);
        let (dx, dy, dw, dh) = (delta(0), delta(1), delta(2), delta(3));
        if dx.saturating_abs() > MOVED || dy.saturating_abs() > MOVED {
            let near = |g: &(i32, i32)| {
                g.0.saturating_sub(dx).saturating_abs() <= SAME_MOVE
                    && g.1.saturating_sub(dy).saturating_abs() <= SAME_MOVE
            };
            match groups.iter_mut().find(|g| near(&g.0)) {
                Some(g) => g.1.push(a),
                None => groups.push(((dx, dy), vec![a])),
            }
        }
        // New words make a new size, which is already told.
        let resized = dw.saturating_abs() > RESIZED || dh.saturating_abs() > RESIZED;
        if resized && old[b].name == new[a].name {
            sized.push((a, dw, dh));
        }
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.1.len()));
    let mut out = Vec::new();
    for ((dx, dy), items) in groups {
        let first = &new[items[0]];
        let others = match items.len() - 1 {
            0 => String::new(),
            1 => " and 1 other".to_owned(),
            n => format!(" and {n} others"),
        };
        let mut way = Vec::new();
        if dy.saturating_abs() > MOVED {
            way.push(format!(
                "{}px {}",
                dy.saturating_abs(),
                if dy > 0 { "down" } else { "up" }
            ));
        }
        if dx.saturating_abs() > MOVED {
            way.push(format!(
                "{}px {}",
                dx.saturating_abs(),
                if dx > 0 { "right" } else { "left" }
            ));
        }
        out.push(Line {
            text: format!(
                "{}{others} moved {}.",
                capital(&named(first)),
                way.join(" and ")
            ),
            at: Some(first.at),
        });
    }
    for (a, dw, dh) in sized {
        let item = &new[a];
        let mut how = Vec::new();
        if dw.saturating_abs() > RESIZED {
            how.push(format!(
                "{}px {}",
                dw.saturating_abs(),
                if dw > 0 { "wider" } else { "narrower" }
            ));
        }
        if dh.saturating_abs() > RESIZED {
            how.push(format!(
                "{}px {}",
                dh.saturating_abs(),
                if dh > 0 { "taller" } else { "shorter" }
            ));
        }
        out.push(Line {
            text: format!("{} is {}.", capital(&named(item)), how.join(" and ")),
            at: Some(item.at),
        });
    }
    out
}

fn named(item: &Item) -> String {
    let kind = match item.kind {
        Kind::Text => "text",
        Kind::Heading => "heading",
        Kind::Button => "button",
        Kind::Link => "link",
        Kind::Field => "field",
        Kind::Picture => "picture",
        Kind::Video => "video",
        Kind::Frame => "frame",
        Kind::Drawing => "drawing",
    };
    if item.name.is_empty() {
        match item.hint.is_empty() {
            true => format!("an unnamed {kind}"),
            false => format!("the {kind} {}", quoted(&item.hint)),
        }
    } else {
        format!("the {kind} {}", quoted(&item.name))
    }
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", clean(name, MAX_NAME))
}

/// A page's words as one short line.
fn clean(words: &str, most: usize) -> String {
    // No more is read than could be kept, however long a caller made it.
    let read: String = words.chars().take(4 * most).collect();
    let mut out: String = read
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .replace('"', "'");
    if out.chars().count() > most {
        out = out.chars().take(most).collect::<String>() + "...";
    }
    out
}

fn capital(words: &str) -> String {
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}
