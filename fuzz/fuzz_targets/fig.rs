#![no_main]

use libfuzzer_sys::fuzz_target;
use open_pencil_fig::{Document, FigArchive, Limits};

fn exercise(document: &Document) {
    let _ = document.page_manifest();
    for page in 0..document.index.pages.len() {
        let Some(expansion) = document.expand_page(page) else {
            continue;
        };
        if let Ok(values) = document.properties(&expansion) {
            for layer in expansion.occurrences.keys() {
                let _ = values.of(layer);
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default();
    if let Ok(archive) = FigArchive::read_with_limits(data, &limits)
        && let Ok(document) = archive.document()
    {
        exercise(&document);
    }
    if let Ok(document) = Document::open_with_limits(data, &limits) {
        exercise(&document);
    }
});
