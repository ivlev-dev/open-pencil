mod convert;
mod flowchart;
mod model;
mod preprocess;
mod sequence;
mod shapes;
mod style;

use open_pencil_graph::Document;

use crate::{IoError, IoLimits};
use model::{DiagramKind, ParsedDiagram};

pub(crate) fn detect_bytes(bytes: &[u8]) -> bool {
    preprocess::detect_bytes(bytes)
}

pub(crate) fn read_mermaid(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| IoError::InvalidMermaid("Mermaid source is not UTF-8"))?;
    let prepared = preprocess::prepare_source(text);
    let kind = preprocess::prepared_kind(&prepared.code).ok_or(IoError::InvalidMermaid(
        "expected a Mermaid flowchart or sequenceDiagram",
    ))?;
    let diagram = match kind {
        DiagramKind::Flowchart => {
            ParsedDiagram::Flowchart(flowchart::parse(&prepared.code, prepared.title)?)
        }
        DiagramKind::Sequence => {
            ParsedDiagram::Sequence(sequence::parse(&prepared.code, prepared.title)?)
        }
    };
    convert::build_document(diagram, limits)
}
