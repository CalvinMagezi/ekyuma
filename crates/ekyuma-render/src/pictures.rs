//! Which file a browser would show for a picture. The drawing engine reads `src` and nothing else,
//! so `srcset`, `<picture>` and a video's poster are settled here, in the copy that is drawn.

use ekyuma_dom::{Document, NodeId};

use crate::stand_ins::add_style;

/// The picture types the drawing engine can read.
const READABLE: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/jpg",
    "image/gif",
    "image/webp",
    "image/svg+xml",
];

/// `width` is the window's, in CSS pixels, which is also the number of device pixels.
pub(crate) fn apply(doc: &mut Document, width: u32) {
    let width = f64::from(width);
    for img in doc.elements_by_tag("img") {
        let offered = from_picture(doc, img, width).or_else(|| {
            doc.attr(img, "srcset").map(|set| {
                let sizes = doc.attr(img, "sizes").map(str::to_owned);
                (set.to_owned(), sizes)
            })
        });
        let Some((set, sizes)) = offered else {
            continue;
        };
        let Some(chosen) = choose(&set, sizes.as_deref(), width) else {
            continue;
        };
        doc.set_attr(img, "src", &chosen.url);
        doc.remove_attr(img, "srcset");
        // A file picked by its width is shown at the width it was picked for.
        if let Some(shown) = chosen.shown
            && doc.attr(img, "width").is_none()
            && doc.attr(img, "height").is_none()
        {
            doc.set_attr(img, "width", &format!("{shown}"));
        }
    }
    posters(doc);
}

/// The `srcset` and `sizes` of the first `<source>` of an image's `<picture>` that suits.
fn from_picture(doc: &Document, img: NodeId, width: f64) -> Option<(String, Option<String>)> {
    let parent = doc.parent(img)?;
    if doc.tag(parent) != Some("picture") {
        return None;
    }
    doc.children(parent)
        .take_while(|child| *child != img)
        .filter(|child| doc.tag(*child) == Some("source"))
        .find_map(|source| {
            let kind = doc.attr(source, "type").unwrap_or_default().trim();
            let readable = kind.is_empty() || READABLE.iter().any(|r| kind.eq_ignore_ascii_case(r));
            let suits = doc
                .attr(source, "media")
                .is_none_or(|media| matches(media, width));
            let set = doc.attr(source, "srcset")?;
            (readable && suits).then(|| {
                let sizes = doc.attr(source, "sizes").map(str::to_owned);
                (set.to_owned(), sizes)
            })
        })
}

/// Whether a media query holds, for the few things pictures are chosen by. Anything else is taken
/// not to.
fn matches(media: &str, width: f64) -> bool {
    media.split(',').any(|query| {
        query.to_ascii_lowercase().split(" and ").all(|part| {
            let part = part.trim();
            match part {
                "" | "all" | "screen" | "only screen" | "(prefers-color-scheme: light)" => true,
                _ => {
                    let Some((name, value)) = part
                        .strip_prefix('(')
                        .and_then(|p| p.strip_suffix(')'))
                        .and_then(|p| p.split_once(':'))
                    else {
                        return false;
                    };
                    match (name.trim(), pixels(value.trim(), width)) {
                        ("min-width", Some(least)) => width >= least,
                        ("max-width", Some(most)) => width <= most,
                        _ => false,
                    }
                }
            }
        })
    })
}

/// A length in `px`, `em`, `rem` or `vw`.
fn pixels(length: &str, width: f64) -> Option<f64> {
    let (number, each) = if let Some(n) = length.strip_suffix("px") {
        (n, 1.0)
    } else if let Some(n) = length.strip_suffix("rem").or(length.strip_suffix("em")) {
        (n, 16.0)
    } else {
        (length.strip_suffix("vw")?, width / 100.0)
    };
    let pixels = number.trim().parse::<f64>().ok()? * each;
    (pixels.is_finite() && pixels >= 0.0).then_some(pixels)
}

struct Chosen {
    url: String,
    /// For a choice by width: the CSS pixels it was chosen for.
    shown: Option<u32>,
}

/// The candidate of a `srcset` for a screen with one device pixel to a CSS pixel.
fn choose(set: &str, sizes: Option<&str>, width: f64) -> Option<Chosen> {
    let candidates = candidates(set);
    // How many times the pixels needed each file has: 1 is just right.
    let by_width = candidates.iter().any(|(_, d)| d.ends_with('w'));
    let slot = by_width.then(|| slot(sizes, width));
    let scale = |descriptor: &str| -> Option<f64> {
        let (number, unit) = match slot {
            Some(slot) => (descriptor.strip_suffix('w')?, slot),
            None if descriptor.is_empty() => return Some(1.0),
            None => (descriptor.strip_suffix('x')?, 1.0),
        };
        let number = number.parse::<f64>().ok()?;
        (number > 0.0 && number.is_finite()).then(|| number / unit)
    };
    let scaled: Vec<(f64, &str)> = candidates
        .iter()
        .filter_map(|(url, d)| Some((scale(d)?, *url)))
        .collect();
    let enough = scaled
        .iter()
        .filter(|(scale, _)| *scale >= 1.0)
        .min_by(|a, b| a.0.total_cmp(&b.0));
    let (_, url) = enough.or_else(|| scaled.iter().max_by(|a, b| a.0.total_cmp(&b.0)))?;
    Some(Chosen {
        url: (*url).to_owned(),
        shown: slot.map(|s| s.round().max(1.0) as u32),
    })
}

/// How wide the page says the picture will be: the first of `sizes` whose query holds, and the
/// window's width when there is none that can be read.
fn slot(sizes: Option<&str>, width: f64) -> f64 {
    sizes
        .into_iter()
        .flat_map(|sizes| sizes.split(','))
        .find_map(|entry| {
            let entry = entry.trim();
            let (query, length) = match entry.rfind(' ') {
                Some(at) => (&entry[..at], &entry[at + 1..]),
                None => ("", entry),
            };
            matches(query, width).then(|| pixels(length, width))?
        })
        .filter(|slot| *slot > 0.0)
        .unwrap_or(width)
}

/// Each address of a `srcset` with its descriptor. An address may hold commas, so they end a
/// candidate only after a space or at the end of an address.
fn candidates(set: &str) -> Vec<(&str, &str)> {
    const MOST: usize = 100;
    let mut found = Vec::new();
    let mut rest = set;
    while found.len() < MOST {
        rest = rest.trim_start_matches(|c: char| c == ',' || c.is_ascii_whitespace());
        if rest.is_empty() {
            break;
        }
        let end = rest
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(rest.len());
        let (url, after) = rest.split_at(end);
        if url.ends_with(',') {
            found.push((url.trim_end_matches(','), ""));
            rest = after;
        } else {
            let (descriptor, after) = after.split_once(',').unwrap_or((after, ""));
            found.push((url, descriptor.trim()));
            rest = after;
        }
    }
    found
}

/// A video is not played, but its poster is what a browser shows until it is.
fn posters(doc: &mut Document) {
    for video in doc.elements_by_tag("video") {
        let Some(poster) = doc.attr(video, "poster").map(str::trim) else {
            continue;
        };
        // It goes into a style, so nothing that could end the string it is written in.
        if poster.is_empty() || poster.contains(|c: char| c == '"' || c == '\\' || c.is_control()) {
            continue;
        }
        let style = format!(
            "background-image:url(\"{poster}\");background-size:contain;\
             background-position:center;background-repeat:no-repeat"
        );
        add_style(doc, video, &style);
    }
}

#[cfg(test)]
mod tests {
    use super::{candidates, choose, matches};

    fn url(set: &str, sizes: Option<&str>, width: f64) -> String {
        choose(set, sizes, width).map(|c| c.url).unwrap_or_default()
    }

    #[test]
    fn an_address_with_commas_is_read_whole() {
        assert_eq!(
            candidates("/i/w_1,h_2/a.png 1x, /b.png,/c.png 2x"),
            [("/i/w_1,h_2/a.png", "1x"), ("/b.png,/c.png", "2x"),]
        );
        assert_eq!(candidates(" a.png, b.png "), [("a.png", ""), ("b.png", "")]);
    }

    #[test]
    fn the_file_for_one_pixel_to_a_pixel_is_taken() {
        assert_eq!(url("a 2x, b 1x, c 3x", None, 1280.0), "b");
        assert_eq!(url("a 2x, c 3x", None, 1280.0), "a");
        assert_eq!(url("s 400w, m 800w, l 1600w", None, 390.0), "s");
        assert_eq!(url("s 400w, m 800w, l 1600w", None, 1280.0), "l");
        assert_eq!(url("s 400w, m 800w", Some("200px"), 1280.0), "s");
        let half = Some("(max-width: 600px) 100vw, 50vw");
        assert_eq!(url("s 400w, m 700w, l 1600w", half, 1280.0), "m");
        assert_eq!(url("", None, 1280.0), "");
    }

    #[test]
    fn queries_that_cannot_be_read_do_not_hold() {
        assert!(matches("(max-width: 600px)", 390.0));
        assert!(!matches("(max-width: 600px)", 1280.0));
        assert!(matches("screen and (min-width: 40em)", 1280.0));
        assert!(matches(
            "(orientation: portrait), (min-width: 10px)",
            1280.0
        ));
        assert!(!matches("(prefers-color-scheme: dark)", 1280.0));
        assert!(!matches("not screen", 1280.0));
    }
}
