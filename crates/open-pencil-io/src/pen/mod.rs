mod convert;
mod model;

use open_pencil_graph::Document;
use serde_json::Value;

use crate::{IoError, IoLimits};

pub(crate) fn read_pen(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    let root: Value =
        serde_json::from_slice(bytes).map_err(|_| IoError::InvalidPen("malformed JSON"))?;
    convert::build_document(&root, limits)
}
