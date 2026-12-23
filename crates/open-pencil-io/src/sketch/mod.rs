mod archive;
mod convert;
mod model;

use open_pencil_graph::Document;

use crate::{IoError, IoLimits};

pub(crate) fn read_sketch(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    let archive = archive::read_archive(bytes, limits)?;
    convert::build_document(&archive, limits)
}
