//! The fonts a screenshot's page text is set in. They are compiled in, so it draws the same on
//! every machine. SVG images are the exception (`docs/techdebt/screenshot-limits.md`).
//!
//! Liberation has the letter widths of Arial, Times New Roman and Courier New, so a line breaks
//! where it does in other browsers. DejaVu stands behind them for the symbols and scripts they
//! lack.

use std::sync::Arc;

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

pub(crate) fn context() -> FontContext {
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
        ctx.collection
            .set_fallbacks(key, sans.iter().chain(&dejavu).copied());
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
