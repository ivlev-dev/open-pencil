mod convert;
mod embedded;
mod meta;
mod model;
mod write;

use open_pencil_graph::Document;

use crate::{IoError, IoLimits};

pub(crate) fn read_drawio(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    let mut budget = embedded::InflateBudget::new(limits.max_message_bytes);
    let xml = embedded::extract_drawio_xml(bytes, limits, &mut budget)?;
    let file = model::parse_drawio_file(&xml, limits, &mut budget)?;
    convert::build_document(&file, limits)
}

pub(crate) fn write_drawio(document: &Document, limits: &IoLimits) -> Result<Vec<u8>, IoError> {
    write::write_drawio(document, limits)
}
