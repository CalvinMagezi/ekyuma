//! The fonts a screenshot's page text is set in. They are compiled in, so it draws the same on
//! every machine. SVG images are the exception (`docs/techdebt/screenshot-limits.md`).
//!
//! Liberation has the letter widths of Arial, Times New Roman and Courier New, so a line breaks
//! where it does in other browsers. DejaVu stands behind them for the symbols and scripts they
//! lack, and behind that Noto for Chinese, Japanese, Korean and emoji. Those are kept packed and
//! read only for a page that has such a character.

use std::sync::{Arc, OnceLock};

use parley::FontContext;
use parley::fontique::{
    Blob, Collection, CollectionOptions, FallbackKey, FamilyId, FontInfoOverride, GenericFamily,
    Script, SourceCache,
};

/// The names pages ask for, and the face of the same widths that stands in for each. A page that
/// serves a font of its own under one of these names gets that one.
const SANS_NAMES: &[&str] = &["Arial", "Helvetica", "Helvetica Neue", "Liberation Sans"];
const SERIF_NAMES: &[&str] = &["Times New Roman", "Times", "Liberation Serif"];
const MONO_NAMES: &[&str] = &["Courier New", "Courier", "Liberation Mono"];

/// The scripts the compiled-in faces can draw some or all of. `Zyyy` is symbols and punctuation
/// that belong to no script of their own.
const SCRIPTS: &[&[u8; 4]] = &[
    b"Latn", b"Grek", b"Cyrl", b"Arab", b"Hebr", b"Armn", b"Geor", b"Zyyy", b"Zinh",
];

/// The scripts the packed CJK face draws.
const WIDE_SCRIPTS: &[&[u8; 4]] = &[b"Hani", b"Hira", b"Kana", b"Hang", b"Bopo"];

/// Packed by `build.rs`.
const CJK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/cjk.z"));
const EMOJI: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/emoji.z"));

/// Whether one of the packed faces draws `c`.
pub(crate) fn packed_draws(c: char) -> bool {
    ["NotoSansCJKsc-Fallback.otf", "NotoEmoji-Regular.ttf"]
        .iter()
        .filter_map(|file| zenith_fonts_fallback::fallback_face_by_file(file))
        .any(|face| face.covers(c))
}

/// A packed face, unpacked once for the life of the program.
fn unpacked(packed: &[u8], cell: &'static OnceLock<Vec<u8>>) -> &'static [u8] {
    // Our own bytes: they unpack, and an empty face would only leave the boxes' place blank.
    cell.get_or_init(|| miniz_oxide::inflate::decompress_to_vec(packed).unwrap_or_default())
}

/// The fonts to draw `page` with.
pub(crate) fn context(page: &str) -> FontContext {
    let mut ctx = FontContext {
        source_cache: SourceCache::new_shared(),
        collection: Collection::new(CollectionOptions {
            shared: false,
            system_fonts: false,
        }),
    };
    let sans = register(&mut ctx.collection, SANS_NAMES, &liberation("Sans"));
    let serif = register(&mut ctx.collection, SERIF_NAMES, &liberation("Serif"));
    let mono = register(&mut ctx.collection, MONO_NAMES, &liberation("Mono"));
    let dejavu = register(
        &mut ctx.collection,
        &["DejaVu Sans"],
        &[
            dejavu::sans::regular(),
            dejavu::sans::bold(),
            dejavu::sans::oblique(),
            dejavu::sans::bold_oblique(),
        ],
    );

    // Latin, Greek and the like never need the packed faces, so most pages do not pay for them.
    static FACES: [OnceLock<Vec<u8>>; 2] = [OnceLock::new(), OnceLock::new()];
    let (mut cjk, mut emoji) = (Vec::new(), Vec::new());
    if page.chars().any(|c| c >= '\u{2600}' && packed_draws(c)) {
        let faces = [unpacked(CJK, &FACES[0])];
        cjk = register(&mut ctx.collection, &["Noto Sans CJK SC"], &faces);
        let faces = [unpacked(EMOJI, &FACES[1])];
        emoji = register(&mut ctx.collection, &["Noto Emoji"], &faces);
        ctx.collection
            .append_generic_families(GenericFamily::Emoji, emoji.iter().copied());
    }

    for (generic, ids) in [
        (GenericFamily::SansSerif, &sans),
        (GenericFamily::SystemUi, &sans),
        (GenericFamily::UiSansSerif, &sans),
        (GenericFamily::UiRounded, &sans),
        (GenericFamily::Serif, &serif),
        (GenericFamily::UiSerif, &serif),
        (GenericFamily::Monospace, &mono),
        (GenericFamily::UiMonospace, &mono),
    ] {
        ctx.collection
            .append_generic_families(generic, ids.iter().copied());
    }
    for script in SCRIPTS {
        let key = FallbackKey::new(Script::from_bytes(**script), None);
        ctx.collection.set_fallbacks(
            key,
            sans.iter()
                .chain(&dejavu)
                .chain(&emoji)
                .chain(&cjk)
                .copied(),
        );
    }
    for script in WIDE_SCRIPTS {
        let key = FallbackKey::new(Script::from_bytes(**script), None);
        ctx.collection
            .set_fallbacks(key, cjk.iter().chain(&sans).copied());
    }
    ctx
}

/// The four faces of one Liberation family.
fn liberation(family: &str) -> Vec<&'static [u8]> {
    ["Regular", "Bold", "Italic", "BoldItalic"]
        .iter()
        .filter_map(|style| pdf_substitute_fonts::face(&format!("Liberation{family}-{style}.ttf")))
        .collect()
}

/// Register `faces` under every one of `names`, and say which families that made.
fn register(collection: &mut Collection, names: &[&str], faces: &[&'static [u8]]) -> Vec<FamilyId> {
    let blobs: Vec<_> = faces
        .iter()
        .map(|face| Blob::new(Arc::new(*face)))
        .collect();
    let mut ids = Vec::new();
    for name in names {
        for blob in &blobs {
            let named = FontInfoOverride {
                family_name: Some(name),
                ..FontInfoOverride::default()
            };
            for (id, _) in collection.register_fonts(blob.clone(), Some(named)) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
    }
    ids
}
