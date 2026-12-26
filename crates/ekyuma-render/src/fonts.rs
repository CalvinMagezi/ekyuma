//! The fonts a screenshot's page text is set in. They are compiled in, so it draws the same on
//! every machine. SVG images are the exception (`docs/techdebt/screenshot-limits.md`).

use std::sync::Arc;

use parley::FontContext;
use parley::fontique::{Blob, Collection, CollectionOptions, GenericFamily, SourceCache};

pub(crate) fn context() -> FontContext {
    let mut ctx = FontContext {
        source_cache: SourceCache::new_shared(),
        collection: Collection::new(CollectionOptions {
            shared: false,
            system_fonts: false,
        }),
    };
    let mut family = |faces: &[&'static [u8]]| {
        let mut ids = Vec::new();
        for face in faces {
            for (id, _) in ctx
                .collection
                .register_fonts(Blob::new(Arc::new(*face)), None)
            {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        ids
    };
    let sans = family(&[
        dejavu::sans::regular(),
        dejavu::sans::bold(),
        dejavu::sans::oblique(),
        dejavu::sans::bold_oblique(),
    ]);
    let serif = family(&[dejavu::serif::regular(), dejavu::serif::bold()]);
    let mono = family(&[dejavu::sans_mono::regular(), dejavu::sans_mono::bold()]);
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
    ctx
}
