//! The fonts mail is set in: the ones installed, and stand-ins for the ones senders assume.

use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use blitz_dom::{BULLET_FONT, FontContext};
use parley::{
    GenericFamily,
    fontique::{Blob, Collection, CollectionOptions, FontInfoOverride, SourceCache},
};

/// Families that mail names as if every computer had them, with free families of the same
/// character widths. Browsers get these from the desktop's font configuration; Blitz only
/// looks for the exact name, and would set `font-family: Arial` in a serif font.
const STAND_INS: &[(&[&str], &[&str], GenericFamily)] = &[
    (
        &["Arial", "Helvetica", "Helvetica Neue"],
        &[
            "Arial",
            "Liberation Sans",
            "Arimo",
            "Nimbus Sans",
            "TeX Gyre Heros",
        ],
        GenericFamily::SansSerif,
    ),
    (
        &["Verdana", "Tahoma"],
        &["Verdana", "DejaVu Sans"],
        GenericFamily::SansSerif,
    ),
    (&["Calibri"], &["Carlito"], GenericFamily::SansSerif),
    (
        &["Times New Roman", "Times"],
        &[
            "Times New Roman",
            "Liberation Serif",
            "Tinos",
            "Nimbus Roman",
        ],
        GenericFamily::Serif,
    ),
    (
        &["Courier New", "Courier"],
        &[
            "Courier New",
            "Liberation Mono",
            "Cousine",
            "Nimbus Mono PS",
        ],
        GenericFamily::Monospace,
    ),
];

/// Finding the installed fonts takes longer than drawing most mail, so it happens once.
static FONTS: LazyLock<Mutex<FontContext>> = LazyLock::new(|| Mutex::new(discover()));

/// A document's own view of the shared fonts.
pub fn context() -> FontContext {
    FONTS.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

fn discover() -> FontContext {
    let mut fonts = FontContext {
        source_cache: SourceCache::new_shared(),
        collection: Collection::new(CollectionOptions {
            shared: false,
            system_fonts: true,
        }),
    };
    fonts
        .collection
        .register_fonts(Blob::new(Arc::new(BULLET_FONT)), None);
    for (names, candidates, generic) in STAND_INS {
        let installed = candidates
            .iter()
            .find_map(|name| fonts.collection.family_by_name(name))
            .or_else(|| {
                let family = fonts.collection.generic_families(*generic).next()?;
                fonts.collection.family(family)
            });
        let Some(installed) = installed else {
            continue;
        };
        for name in *names {
            if fonts.collection.family_by_name(name).is_some() {
                continue;
            }
            for face in installed.fonts() {
                // A collection file would register all its families under this one name.
                if face.index() == 0
                    && let Some(data) = face.load(Some(&mut fonts.source_cache))
                {
                    fonts.collection.register_fonts(
                        data,
                        Some(FontInfoOverride {
                            family_name: Some(name),
                            ..FontInfoOverride::default()
                        }),
                    );
                }
            }
        }
    }
    fonts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_that_mail_takes_for_granted_are_always_there() {
        let mut fonts = context();
        for (names, _, generic) in STAND_INS {
            if fonts.collection.generic_families(*generic).next().is_none() {
                continue; // No fonts at all, as in a bare build sandbox.
            }
            for name in *names {
                let family = fonts.collection.family_by_name(name);
                assert!(family.is_some_and(|family| !family.fonts().is_empty()));
            }
        }
    }
}
