#![no_main]

use libfuzzer_sys::fuzz_target;
use open_pencil_io::{DocumentFormat, read_document_with_format};

fuzz_target!(|data: &[u8]| {
    let _ = read_document_with_format(data, DocumentFormat::Svg);
});
