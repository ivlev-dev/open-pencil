#![no_main]

use std::io::Cursor;

use libfuzzer_sys::fuzz_target;
use open_pencil_protocol::{JsonLimits, parse_json_bounded, parse_message, read_ndjson_line};

fuzz_target!(|data: &[u8]| {
    let limits = JsonLimits::default();
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = parse_json_bounded(text, &limits);
        let _ = parse_message(text, &limits);
    }
    let mut reader = Cursor::new(data);
    let _ = read_ndjson_line(&mut reader, 64 * 1024);
});
