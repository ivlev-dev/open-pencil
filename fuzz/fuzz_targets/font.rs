#![no_main]

use libfuzzer_sys::fuzz_target;
use open_pencil_text::TextEngine;

fuzz_target!(|data: &[u8]| {
    let mut engine = TextEngine::new_without_system_fonts();
    let _ = engine.register_font_bytes(data, None);
});
