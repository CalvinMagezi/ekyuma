//! The `speed` op's answer: why a page is slow or heavy, and what changed since an earlier look.
//!
//! The numbers are kept apart by who they hold for. Bytes, files and what blocks the first paint
//! are properties of the site, so another browser meets them too. Times measured here are this
//! machine's. Times on a slow connection are worked out from bytes and round trips, and are the
//! least such a connection allows.

use std::collections::{BTreeMap, HashMap};

use ekyuma_act::{FileKind, Item, Visit};
use ekyuma_connect::Keeping;
use ekyuma_net::Network;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use url::Url;

/// The connections estimates are made for.
const SLOW: [Network; 2] = [Network::ThreeG, Network::TwoG];
const HEAVIEST: usize = 10;
const NAMED: usize = 3;
/// The most files a baseline keeps, the biggest first.
const BASELINE_FILES: usize = 300;

/// Past these a finding is made.
const BIG_PICTURE: u64 = 150 * 1024;
const BIG_SCRIPTS: u64 = 300 * 1024;
const BIG_FONTS: u64 = 100 * 1024;
const WORTH_PACKING: u64 = 1_400;
const SLOW_ANSWER_MS: u64 = 1_000;
const MANY_DATA: usize = 10;

/// What an earlier answer kept for comparing with.
#[derive(Debug, Deserialize)]
pub(crate) struct Baseline {
    page: String,
    window_width: u32,
    bytes: u64,
    /// How many files there were, of which `files` keeps the biggest.
    #[serde(default)]
    count: usize,
    /// Name, bytes, and 1 when it blocked the first paint.
    files: Vec<(String, u64, u8)>,
    /// Seconds to first content and to everything, on 3g.
    seconds: (f64, f64),
}

impl Baseline {
    /// The `baseline` of an earlier answer, given alone or with the answer around it.
    pub(crate) fn read(given: &Value) -> Option<Self> {
        let inner = given.get("baseline").unwrap_or(given);
        let mut read: Self = serde_json::from_value(inner.clone()).ok()?;
        read.count = read.count.max(read.files.len());
        read.files.truncate(BASELINE_FILES);
        Some(read)
    }
}

fn kb(bytes: u64) -> u64 {
    bytes.div_ceil(1024)
}

fn tenth(seconds: f64) -> f64 {
    (seconds * 10.0).round() / 10.0
}

fn total<'a>(items: impl IntoIterator<Item = &'a &'a Item>) -> u64 {
    items.into_iter().map(|i| i.spent.bytes).sum()
}

/// A file as the answer names it: its path when it is the page's own, and the whole address when
/// it is another site's.
fn name(item: &Item) -> String {
    let full = &item.spent.name;
    match Url::parse(full) {
        Ok(url) if !item.third_party => full
            .strip_prefix(&url.origin().ascii_serialization())
            .unwrap_or(full)
            .to_owned(),
        _ => full.clone(),
    }
}

/// Round trips before the first byte of a request to a site not spoken to yet: to find it, to
/// connect, and on `https` to agree on keys.
fn setup(address: &str) -> f64 {
    if address.starts_with("https:") {
        3.0
    } else {
        2.0
    }
}

/// The longest of the setups the other sites among `items` need. They go on side by side.
fn other_setup(items: &[&Item]) -> f64 {
    items
        .iter()
        .filter(|i| i.third_party)
        .map(|i| setup(&i.spent.url))
        .fold(0.0, f64::max)
}

#[derive(Clone, Copy)]
struct Seconds {
    first_content: f64,
    /// When the scripts and styles the page needs have arrived, so that it can be used.
    scripts_ready: f64,
    everything: f64,
}

/// Whether an item is part of what a browser surely downloads before the page is ready: not a web
/// font (only the faces in use are asked for, and text shows without them) and not what a service
/// worker saves for later.
fn needed(item: &Item) -> bool {
    item.kind != FileKind::Font && !item.spent.background
}

/// The least a visit takes on a connection with this round trip and this many bytes a second.
/// Files asked for together share the line, so their bytes add up and their round trips do not.
fn estimate(visit: &Visit, rtt_ms: u64, down: u64) -> Seconds {
    let rtt = rtt_ms as f64 / 1000.0;
    let line = |items: &[&Item]| total(items) as f64 / down as f64;
    let step = |items: &[&Item]| {
        if items.is_empty() {
            0.0
        } else {
            (1.0 + other_setup(items)) * rtt + line(items)
        }
    };
    let (page, rest): (Vec<&Item>, Vec<&Item>) = visit
        .items
        .iter()
        .filter(|i| needed(i))
        .partition(|i| i.kind == FileKind::Page);
    let hops = page.len().saturating_sub(1) as f64;
    let opened = (setup(&visit.url) + 1.0 + hops) * rtt + line(&page);
    let blocking: Vec<&Item> = rest.iter().copied().filter(|i| i.blocking).collect();
    let painted = opened + step(&blocking);
    let of = |kinds: &[FileKind]| -> Vec<&Item> {
        rest.iter()
            .copied()
            .filter(|i| kinds.contains(&i.kind))
            .collect()
    };
    let code = of(&[FileKind::Script, FileKind::Style]);
    let data = of(&[FileKind::Data]);
    // A page drawn by its scripts shows nothing until they and what they ask for have arrived.
    let first_content = if visit.drawn_by_script {
        (opened + step(&code) + step(&data)).max(painted)
    } else {
        painted
    };
    let extra_round = if data.is_empty() || code.is_empty() {
        0.0
    } else {
        rtt
    };
    Seconds {
        first_content,
        scripts_ready: (opened + step(&code)).max(painted),
        everything: (opened + step(&rest) + extra_round).max(first_content),
    }
}

struct Finding {
    problem: String,
    fix: &'static str,
    files: Vec<String>,
    saves: Option<u64>,
}

/// The names of the biggest few of `items`, with their sizes.
fn biggest(items: &[&Item]) -> Vec<String> {
    let mut items = items.to_vec();
    items.sort_by_key(|i| std::cmp::Reverse(i.spent.bytes));
    items
        .iter()
        .take(NAMED)
        .map(|i| format!("{} ({} KB)", name(i), kb(i.spent.bytes)))
        .collect()
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn findings(visit: &Visit) -> Vec<Finding> {
    let mut found = Vec::new();
    let all: Vec<&Item> = visit.items.iter().collect();
    let of = |pick: &dyn Fn(&Item) -> bool| -> Vec<&Item> {
        all.iter().copied().filter(|i| pick(i)).collect()
    };
    let mut add = |problem: String, fix, items: &[&Item], saves: Option<u64>| {
        found.push(Finding {
            problem,
            fix,
            files: biggest(items),
            saves,
        });
    };

    let failed = visit.failed.len();
    if failed > 0 {
        add(
            format!("{} failed", count(failed, "request", "requests")),
            "See ekyuma_only.failed. A request that fails still costs the wait for it.",
            &[],
            None,
        );
    }
    let blocking = of(&|i| i.blocking && i.kind == FileKind::Script);
    if !blocking.is_empty() {
        let bytes = total(&blocking);
        add(
            format!(
                "{} in the head holding back the first paint, {} KB",
                count(blocking.len(), "script", "scripts"),
                kb(bytes)
            ),
            "Add defer, or type=\"module\", so the page is drawn without waiting for them.",
            &blocking,
            None,
        );
    }
    let plain = of(&|i| {
        !i.spent.compressed && i.spent.gzipped.is_some() && i.spent.unpacked >= WORTH_PACKING
    });
    let saved: u64 = plain
        .iter()
        .map(|i| {
            i.spent
                .unpacked
                .saturating_sub(i.spent.gzipped.unwrap_or(0))
        })
        .sum();
    if saved >= WORTH_PACKING {
        add(
            format!(
                "{} sent without compression",
                count(plain.len(), "text file is", "text files are")
            ),
            "Turn on Brotli or gzip on the server.",
            &plain,
            Some(saved),
        );
    }
    let fixed = |i: &Item| {
        i.spent.get
            && matches!(
                i.kind,
                FileKind::Script | FileKind::Style | FileKind::Image | FileKind::Font
            )
            && i.spent.status == 200
    };
    let lost = of(&|i| fixed(i) && i.spent.keeping == Keeping::Nothing);
    if !lost.is_empty() {
        add(
            format!(
                "{} downloaded again on every visit, {} KB",
                count(lost.len(), "file is", "files are"),
                kb(total(&lost))
            ),
            "Send Cache-Control: max-age=31536000, immutable for files whose name changes with their content, and an ETag for the others.",
            &lost,
            None,
        );
    }
    let asked = of(&|i| fixed(i) && i.spent.keeping == Keeping::Asks);
    if asked.len() >= NAMED {
        add(
            format!(
                "{} files are asked about on every visit, a round trip each",
                asked.len()
            ),
            "Give them a max-age, so a returning visitor does not ask.",
            &asked,
            None,
        );
    }
    let pictures = of(&|i| i.kind == FileKind::Image && i.spent.bytes > BIG_PICTURE);
    if !pictures.is_empty() {
        add(
            format!(
                "{} over {} KB, {} KB together",
                count(pictures.len(), "picture", "pictures"),
                kb(BIG_PICTURE),
                kb(total(&pictures))
            ),
            "Serve them at the size they are shown, as WebP or AVIF, and add loading=\"lazy\" below the first screen.",
            &pictures,
            None,
        );
    }
    let saved_for_later = of(&|i| i.spent.background);
    if total(&saved_for_later) > BIG_SCRIPTS {
        add(
            format!(
                "The service worker downloads another {} KB on the first visit",
                kb(total(&saved_for_later))
            ),
            "Precache only what is needed offline. It is paid for in data, and shares the line with the page.",
            &saved_for_later,
            None,
        );
    }
    let scripts = of(&|i| i.kind == FileKind::Script && !i.spent.background);
    if total(&scripts) > BIG_SCRIPTS {
        add(
            format!(
                "Scripts are {} KB over the wire, {} KB to run",
                kb(total(&scripts)),
                kb(scripts.iter().map(|i| i.spent.unpacked).sum())
            ),
            "Load only what the first screen needs (split by route), and drop unused libraries. A cheap phone is also slow to run them.",
            &scripts,
            None,
        );
    }
    let fonts = of(&|i| i.kind == FileKind::Font);
    if total(&fonts) > BIG_FONTS {
        add(
            format!("Web fonts are {} KB", kb(total(&fonts))),
            "Ship fewer weights, subset them, or use the phone's own fonts.",
            &fonts,
            None,
        );
    }
    let others = of(&|i| i.third_party);
    if !others.is_empty() {
        let mut sites: Vec<String> = others
            .iter()
            .filter_map(|i| Url::parse(&i.spent.url).ok())
            .map(|u| u.origin().ascii_serialization())
            .collect();
        sites.sort();
        sites.dedup();
        add(
            format!(
                "{} KB come from {}, each needing its own connection",
                kb(total(&others)),
                count(sites.len(), "other site", "other sites")
            ),
            "Serve what you can from your own site, and load the rest after the page shows.",
            &others,
            None,
        );
    }
    let data = of(&|i| i.kind == FileKind::Data);
    if data.len() > MANY_DATA {
        add(
            format!("{} data requests are made on load", data.len()),
            "Combine them, or ask for what the first screen needs first.",
            &data,
            None,
        );
    }
    found
}

/// A file name with the parts a build changes each time, content hashes, replaced by `*`.
fn loose(name: &str) -> String {
    let (path, file) = name.rsplit_once('/').unwrap_or(("", name));
    let (mut stem, end) = file
        .rsplit_once('.')
        .map_or((file, String::new()), |(s, e)| (s, format!(".{e}")));
    // `name-DqXyZkLm`: eight characters after a dash, which a name in camel case never follows
    // with a digit or two capitals apart.
    let mut tail = "";
    let dash = stem.len().checked_sub(9);
    if let Some(at) = dash.filter(|at| *at > 0 && stem.as_bytes()[*at] == b'-') {
        let hash = &stem.as_bytes()[at + 1..];
        let digit = hash.iter().any(u8::is_ascii_digit);
        let capitals = hash
            .iter()
            .skip(1)
            .filter(|b| b.is_ascii_uppercase())
            .count();
        if digit || (capitals >= 2 && hash.iter().any(u8::is_ascii_lowercase)) {
            stem = &stem[..at];
            tail = "-*";
        }
    }
    let mut out = format!("{path}/");
    for piece in stem.split_inclusive(['.', '-', '_']) {
        let part = piece.trim_end_matches(['.', '-', '_']);
        let digit = part.bytes().any(|b| b.is_ascii_digit());
        let hex = part.len() >= 6 && part.bytes().all(|b| b.is_ascii_hexdigit());
        let long = part.len() >= 16 && part.bytes().all(|b| b.is_ascii_alphanumeric());
        if digit && (hex || long) {
            out.push('*');
            out.push_str(&piece[part.len()..]);
        } else {
            out.push_str(piece);
        }
    }
    out + tail + &end
}

/// Take the one of `among` closest in size to `bytes`, so that files that share a name keep
/// their places.
fn closest<'a>(
    among: &mut Vec<usize>,
    old: &mut [Option<&'a (String, u64, u8)>],
    bytes: u64,
) -> Option<&'a (String, u64, u8)> {
    let size = |i: usize| old.get(i).copied().flatten().map_or(u64::MAX, |f| f.1);
    let at = (0..among.len()).min_by_key(|at| size(among[*at]).abs_diff(bytes))?;
    let index = among.swap_remove(at);
    old.get_mut(index)?.take()
}

/// What is different from `before`, file by file.
fn changes(before: &Baseline, now: &Baseline) -> Value {
    let mut old: Vec<Option<&(String, u64, u8)>> = before.files.iter().map(Some).collect();
    let mut pairs = Vec::new();
    let mut unmatched = Vec::new();
    // The same name first, and then the same name once content hashes are set aside.
    let mut at: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, (name, ..)) in before.files.iter().enumerate() {
        at.entry(name).or_default().push(i);
    }
    for file in &now.files {
        let among = at.get_mut(file.0.as_str());
        match among.and_then(|a| closest(a, &mut old, file.1)) {
            Some(was) => pairs.push((was, file)),
            None => unmatched.push(file),
        }
    }
    let mut left: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, file) in old.iter().enumerate() {
        if let Some(file) = file {
            left.entry(loose(&file.0)).or_default().push(i);
        }
    }
    let mut added = Vec::new();
    for file in unmatched {
        let among = left.get_mut(&loose(&file.0));
        match among.and_then(|a| closest(a, &mut old, file.1)) {
            Some(was) => pairs.push((was, file)),
            None => added.push(file),
        }
    }
    let one = |f: &(String, u64, u8)| json!({ "file": f.0, "kb": kb(f.1) });
    let (mut grown, mut shrunk, mut blocks) = (Vec::new(), Vec::new(), Vec::new());
    for (was, is) in pairs {
        // Headers move by a few bytes from one answer to the next.
        if was.1.abs_diff(is.1) > 512 && was.1.abs_diff(is.1) > was.1 / 20 {
            let change = json!({ "file": is.0, "from_kb": kb(was.1), "to_kb": kb(is.1) });
            if is.1 > was.1 {
                &mut grown
            } else {
                &mut shrunk
            }
            .push(change);
        }
        if was.2 == 0 && is.2 == 1 {
            blocks.push(is.0.clone());
        }
    }
    blocks.extend(added.iter().filter(|f| f.2 == 1).map(|f| f.0.clone()));
    let mut result = json!({
        "kb": { "before": kb(before.bytes), "now": kb(now.bytes) },
        "files": { "before": before.count, "now": now.count },
        "first_content_s_3g": { "before": before.seconds.0, "now": now.seconds.0 },
        "everything_s_3g": { "before": before.seconds.1, "now": now.seconds.1 },
        "added": added.into_iter().map(one).collect::<Vec<_>>(),
        "removed": old.into_iter().flatten().map(one).collect::<Vec<_>>(),
        "grown": grown,
        "shrunk": shrunk,
        "newly_blocking": blocks,
    });
    if before.page != now.page || before.window_width != now.window_width {
        result["warning"] = json!("the baseline is of another page or window width");
    } else if before.count > before.files.len() || now.count > now.files.len() {
        result["warning"] = json!(format!(
            "only the {BASELINE_FILES} biggest files are compared"
        ));
    }
    result
}

fn file_line(item: &Item) -> Value {
    let mut line = json!({
        "file": name(item),
        "kind": item.kind.name(),
        "kb": kb(item.spent.bytes),
    });
    if item.spent.compressed {
        line["unpacked_kb"] = json!(kb(item.spent.unpacked));
    }
    if item.blocking {
        line["blocks_first_paint"] = json!(true);
    }
    if item.spent.background {
        line["by_service_worker"] = json!(true);
    }
    match item.spent.keeping {
        Keeping::Kept => {}
        Keeping::Asks => line["kept"] = json!("asks again"),
        Keeping::Nothing => line["kept"] = json!("no"),
    }
    line
}

fn by_bytes(visit: &Visit) -> Vec<&Item> {
    let mut items: Vec<&Item> = visit.items.iter().collect();
    items.sort_by_key(|i| std::cmp::Reverse(i.spent.bytes));
    items
}

fn notes(visit: &Visit) -> Vec<String> {
    let mut notes = vec![
        "any_browser: sizes are what went over the wire with gzip, without TLS. A browser that is sent Brotli gets a little less.".to_owned(),
        "estimated_s is worked out, not measured: the least that connection allows, with no time for the server to think or the phone to run scripts.".to_owned(),
        "ekyuma_only was measured on the machine Ekyuma runs on, not where your users are.".to_owned(),
    ];
    let local = Url::parse(&visit.url).is_ok_and(|u| {
        u.host_str()
            .is_some_and(|h| h == "localhost" || h == "127.0.0.1" || h == "[::1]")
    });
    if local {
        notes.push("This is a local server. Development builds are bigger than what is shipped, and often not compressed or cached.".to_owned());
    }
    if !visit.scripts_ran {
        notes.push("Scripts were off, so script files and what they ask for are not counted. Set policy.scripts to true at init.".to_owned());
    }
    if visit.errors + visit.unsupported > 0 {
        notes.push("The page hit errors or things Ekyuma does not do (see the problems op), so another browser may ask for more.".to_owned());
    }
    if !visit.pictures_weighed {
        notes.push("Pictures and fonts were not weighed.".to_owned());
    }
    if visit.lazy_pictures > 0 {
        notes.push(format!(
            "Not counted: {}, which load only when scrolled near.",
            count(visit.lazy_pictures, "lazy picture", "lazy pictures")
        ));
    }
    if visit.items.iter().any(|i| i.kind == FileKind::Font) {
        notes.push("web_fonts_up_to is every face the page names. A browser fetches only the ones it uses, so they are left out of the total and the times.".to_owned());
    }
    if visit.lazy_modules.0 > 0 {
        notes.push(format!(
            "Not counted: {} ({} KB) that Ekyuma fetched ahead and the page had not imported ten seconds after loading. A browser asks for them only when they are used.",
            count(visit.lazy_modules.0, "lazy script", "lazy scripts"),
            kb(visit.lazy_modules.1)
        ));
    }
    notes
}

pub(crate) fn report(visit: &Visit, before: Option<&Baseline>) -> Value {
    let (fonts, items): (Vec<&Item>, Vec<&Item>) =
        visit.items.iter().partition(|i| i.kind == FileKind::Font);
    let bytes = total(&items);
    let later: Vec<&Item> = items
        .iter()
        .copied()
        .filter(|i| i.spent.background)
        .collect();
    let mut kinds: BTreeMap<FileKind, (usize, u64)> = BTreeMap::new();
    for item in &items {
        let kind = kinds.entry(item.kind).or_default();
        kind.0 += 1;
        kind.1 += item.spent.bytes;
    }
    let by_kind: Map<String, Value> = kinds
        .into_iter()
        .map(|(k, (files, bytes))| {
            (
                k.name().to_owned(),
                json!({ "files": files, "kb": kb(bytes) }),
            )
        })
        .collect();
    let mut estimated = Map::new();
    let mut slow = Vec::new();
    for network in SLOW {
        let Some((rtt, down)) = network.figures() else {
            continue;
        };
        let s = estimate(visit, rtt, down);
        estimated.insert(
            network.name().to_owned(),
            json!({
                "first_content": tenth(s.first_content),
                "scripts_ready": tenth(s.scripts_ready),
                "everything": tenth(s.everything),
            }),
        );
        slow.push((s, down));
    }
    let (three_g, down) = slow.first().map_or(
        (
            Seconds {
                first_content: 0.0,
                scripts_ready: 0.0,
                everything: 0.0,
            },
            1,
        ),
        |(s, d)| (*s, *d),
    );

    let mut found = findings(visit);
    // Savings first, the biggest first, and the rest in the order they were looked for.
    found.sort_by_key(|f| std::cmp::Reverse(f.saves.unwrap_or(0)));
    let found: Vec<Value> = found
        .into_iter()
        .map(|f| {
            let mut v = json!({ "problem": f.problem, "fix": f.fix });
            if !f.files.is_empty() {
                v["files"] = json!(f.files);
            }
            if let Some(saves) = f.saves {
                v["saves_kb"] = json!(kb(saves));
                v["saves_s_3g"] = json!(tenth(saves as f64 / down as f64));
            }
            v
        })
        .collect();

    let blocking: Vec<&Item> = items.iter().copied().filter(|i| i.blocking).collect();
    let mut heaviest = by_bytes(visit);
    heaviest.truncate(HEAVIEST);
    let mut slowest: Vec<(&Item, u64)> = items
        .iter()
        .filter_map(|i| Some((*i, i.spent.ms?)))
        .collect();
    slowest.sort_by_key(|(_, ms)| std::cmp::Reverse(*ms));
    let slowest: Vec<Value> = slowest
        .into_iter()
        .take(5)
        .map(|(i, ms)| {
            let mut v = json!({ "file": name(i), "ms": ms });
            if ms >= SLOW_ANSWER_MS {
                v["slow"] = json!(true);
            }
            v
        })
        .collect();

    let now = Baseline {
        page: visit.url.clone(),
        window_width: visit.width,
        bytes,
        count: visit.items.len(),
        files: by_bytes(visit)
            .into_iter()
            .take(BASELINE_FILES)
            .map(|i| (name(i), i.spent.bytes, u8::from(i.blocking)))
            .collect(),
        seconds: (tenth(three_g.first_content), tenth(three_g.everything)),
    };
    let mut summary = format!(
        "First visit: {} KB in {}. On 3g, at least {} s to first content, {} s until its scripts are in and {} s for all the page needs.",
        kb(bytes),
        count(items.len(), "request", "requests"),
        tenth(three_g.first_content),
        tenth(three_g.scripts_ready),
        tenth(three_g.everything),
    );
    if !later.is_empty() {
        summary.push_str(&format!(
            " {} KB of the total is what a service worker saves for later.",
            kb(total(&later))
        ));
    }
    let mut result = json!({
        "page": visit.url,
        "status": visit.status,
        "window_width": visit.width,
        "summary": summary,
        "findings": found,
        "any_browser": {
            "kb": kb(bytes),
            "requests": items.len(),
            "by_kind": by_kind,
            "blocking_first_paint": { "files": blocking.len(), "kb": kb(total(&blocking)) },
            "by_service_worker": { "files": later.len(), "kb": kb(total(&later)) },
            "web_fonts_up_to": { "files": fonts.len(), "kb": kb(total(&fonts)) },
            "drawn_by_scripts": visit.drawn_by_script,
            "estimated_s": estimated,
            "heaviest": heaviest.into_iter().map(file_line).collect::<Vec<_>>(),
        },
        "ekyuma_only": {
            "slowest": slowest,
            "errors": visit.errors,
            "unsupported": visit.unsupported,
            "failed": visit.failed.iter().take(10).map(|(url, why)| json!({ "url": url, "why": why })).collect::<Vec<_>>(),
        },
        "notes": notes(visit),
    });
    if let Some(before) = before {
        result["changes"] = changes(before, &now);
    }
    result["baseline"] = json!({
        "page": now.page,
        "window_width": now.window_width,
        "bytes": now.bytes,
        "count": now.count,
        "files": now.files,
        "seconds": now.seconds,
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use ekyuma_connect::Spent;

    fn item(kind: FileKind, path: &str, bytes: u64) -> Item {
        let url = format!("https://app.example.com{path}");
        Item {
            spent: Spent {
                url: url.clone(),
                name: url,
                bytes,
                key: bytes,
                status: 200,
                leads_to: None,
                get: true,
                content_type: String::new(),
                unpacked: bytes * 3,
                compressed: true,
                gzipped: None,
                keeping: Keeping::Kept,
                background: false,
                ms: Some(20),
            },
            kind,
            blocking: false,
            third_party: false,
        }
    }

    fn visit(items: Vec<Item>, drawn_by_script: bool) -> Visit {
        Visit {
            url: "https://app.example.com/".to_owned(),
            status: 200,
            width: 390,
            items,
            drawn_by_script,
            scripts_ran: true,
            pictures_weighed: true,
            lazy_pictures: 0,
            lazy_modules: (0, 0),
            failed: Vec::new(),
            errors: 0,
            unsupported: 0,
        }
    }

    #[test]
    fn a_page_drawn_by_scripts_shows_nothing_until_they_arrive() {
        let items = || {
            vec![
                item(FileKind::Page, "/", 5_000),
                item(FileKind::Script, "/app.js", 500_000),
                item(FileKind::Data, "/api/list", 5_000),
            ]
        };
        // 3 round trips to connect and 1 to ask, then the page: 0.4 s each, 50,000 bytes a second.
        let written = estimate(&visit(items(), false), 400, 50_000);
        assert!(
            (written.first_content - 1.7).abs() < 1e-9,
            "{}",
            written.first_content
        );
        let drawn = estimate(&visit(items(), true), 400, 50_000);
        assert!((drawn.first_content - (1.7 + 10.4 + 0.5)).abs() < 1e-9);
        assert!(drawn.everything >= drawn.first_content);
    }

    #[test]
    fn a_file_keeps_its_place_when_its_hash_changes() {
        assert_eq!(loose("/assets/index-DqXyZkLm.js"), "/assets/index-*.js");
        assert_eq!(
            loose("/static/main.3f9a8c21.chunk.js"),
            "/static/main.*.chunk.js"
        );
        assert_eq!(loose("/css/settings-page.css"), "/css/settings-page.css");
        // Names are not hashes, however they are written.
        assert_eq!(loose("/a/UserList-a1b2c3d4.js"), "/a/UserList-*.js");
        assert_eq!(loose("/a/DataGrid-e5f6a7b8.js"), "/a/DataGrid-*.js");
        assert_eq!(loose("/a/user-profiles.js"), "/a/user-profiles.js");
        assert_eq!(loose("/a/oauth2.js"), "/a/oauth2.js");
    }

    #[test]
    fn what_changed_since_the_last_look_is_said_file_by_file() {
        let mut script = item(FileKind::Script, "/assets/app-1a2b3c4d.js", 100_000);
        let first = report(
            &visit(
                vec![
                    item(FileKind::Page, "/", 2_000),
                    script.clone(),
                    item(FileKind::Style, "/old.css", 9_000),
                ],
                false,
            ),
            None,
        );
        let before = Baseline::read(&first).unwrap();
        script.spent.name = "https://app.example.com/assets/app-9f8e7d6c.js".to_owned();
        script.spent.bytes = 250_000;
        script.blocking = true;
        let second = report(
            &visit(
                vec![
                    item(FileKind::Page, "/", 2_010),
                    script,
                    item(FileKind::Image, "/hero.jpg", 400_000),
                ],
                false,
            ),
            Some(&before),
        );
        let changes = &second["changes"];
        assert_eq!(
            changes["added"],
            json!([{ "file": "/hero.jpg", "kb": 391 }])
        );
        assert_eq!(changes["removed"], json!([{ "file": "/old.css", "kb": 9 }]));
        assert_eq!(
            changes["grown"],
            json!([{ "file": "/assets/app-9f8e7d6c.js", "from_kb": 98, "to_kb": 245 }])
        );
        assert_eq!(
            changes["newly_blocking"],
            json!(["/assets/app-9f8e7d6c.js"])
        );
        assert!(changes.get("warning").is_none());
    }

    #[test]
    fn files_of_one_loose_name_keep_their_places_and_a_hostile_baseline_is_borne() {
        let chunk = |hash: &str, bytes| item(FileKind::Script, &format!("/chunk-{hash}.js"), bytes);
        let first = report(
            &visit(
                vec![chunk("1a2b3c4d", 300_000), chunk("2b3c4d5e", 11_000)],
                false,
            ),
            None,
        );
        let second = report(
            &visit(
                vec![chunk("9f8e7d6c", 300_000), chunk("8e7d6c5b", 11_000)],
                false,
            ),
            Baseline::read(&first).as_ref(),
        );
        assert_eq!(second["changes"]["grown"], json!([]));
        assert_eq!(second["changes"]["shrunk"], json!([]));
        let hostile = json!({ "page": "", "window_width": 390, "bytes": u64::MAX,
            "files": [["/chunk-1a2b3c4d.js", u64::MAX, 0]], "seconds": [0.0, 0.0] });
        report(
            &visit(vec![chunk("9f8e7d6c", 1)], false),
            Baseline::read(&hostile).as_ref(),
        );
    }
}
