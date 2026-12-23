use miniz_oxide::inflate::TINFLStatus;
use miniz_oxide::inflate::decompress_to_vec_with_limit;
use miniz_oxide::inflate::decompress_to_vec_zlib_with_limit;
use roxmltree::ParsingOptions;

use crate::{IoError, IoLimits};

const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const DRAWIO_KEYWORD: &str = "mxfile";

#[derive(Debug, Clone)]
pub(super) struct InflateBudget {
    remaining: usize,
    limit: usize,
}

impl InflateBudget {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            remaining: limit,
            limit,
        }
    }

    fn consume(&mut self, amount: usize) -> Result<(), IoError> {
        if amount > self.remaining {
            return Err(self.exceeded());
        }
        self.remaining = self.remaining.saturating_sub(amount);
        Ok(())
    }

    fn exceeded(&self) -> IoError {
        IoError::LimitExceeded {
            kind: "inflated bytes",
            limit: u64::try_from(self.limit).unwrap_or(u64::MAX),
            actual: u64::try_from(self.limit.saturating_add(1)).unwrap_or(u64::MAX),
        }
    }
}

pub(super) fn extract_drawio_xml(
    bytes: &[u8],
    limits: &IoLimits,
    budget: &mut InflateBudget,
) -> Result<String, IoError> {
    if bytes.starts_with(PNG_SIGNATURE) {
        return png_diagram(bytes, budget)?
            .ok_or(IoError::InvalidDrawio("PNG holds no draw.io diagram"));
    }
    let source =
        std::str::from_utf8(bytes).map_err(|_| IoError::InvalidDrawio("file is not UTF-8 XML"))?;
    let source = source.strip_prefix('\u{FEFF}').unwrap_or(source);
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: u32::try_from(limits.max_records.max(1)).unwrap_or(u32::MAX),
        entity_resolver: None,
    };
    let parsed =
        roxmltree::Document::parse_with_options(source, options).map_err(|error| match error {
            roxmltree::Error::DtdDetected
            | roxmltree::Error::UnknownEntityReference(..)
            | roxmltree::Error::EntityReferenceLoop(..) => {
                IoError::InvalidDrawio("DOCTYPE declarations and custom entities are not allowed")
            }
            roxmltree::Error::NodesLimitReached => IoError::LimitExceeded {
                kind: "XML nodes",
                limit: u64::try_from(limits.max_records).unwrap_or(u64::MAX),
                actual: u64::try_from(limits.max_records.saturating_add(1)).unwrap_or(u64::MAX),
            },
            _ => IoError::InvalidDrawio("malformed XML"),
        })?;
    let root = parsed.root_element();
    if root.tag_name().name() != "svg" {
        return Ok(source.to_owned());
    }
    let content = root
        .attribute("content")
        .ok_or(IoError::InvalidDrawio("SVG holds no draw.io diagram"))?;
    Ok(content.to_owned())
}

fn png_diagram(bytes: &[u8], budget: &mut InflateBudget) -> Result<Option<String>, IoError> {
    let mut offset = PNG_SIGNATURE.len();
    while let Some(header) = bytes.get(offset..offset.saturating_add(8)) {
        let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let chunk_type = &header[4..8];
        let start = offset.saturating_add(8);
        let data_end = start.saturating_add(usize::try_from(length).unwrap_or(usize::MAX));
        if data_end > bytes.len() {
            return Err(IoError::InvalidDrawio("PNG is cut short"));
        }
        if chunk_type == b"IEND" {
            return Ok(None);
        }
        if matches!(chunk_type, b"tEXt" | b"zTXt" | b"iTXt") {
            let data = bytes.get(start..data_end).unwrap_or_default();
            if let Some(diagram) = chunk_diagram(chunk_type, data, budget)? {
                return Ok(Some(diagram));
            }
        }
        let next = data_end.saturating_add(4);
        if next > bytes.len() {
            return Err(IoError::InvalidDrawio("PNG is cut short"));
        }
        offset = next;
    }
    Err(IoError::InvalidDrawio("PNG is cut short"))
}

fn chunk_diagram(
    chunk_type: &[u8],
    data: &[u8],
    budget: &mut InflateBudget,
) -> Result<Option<String>, IoError> {
    let keyword_end = data
        .iter()
        .position(|byte| *byte == 0)
        .ok_or(IoError::InvalidDrawio("malformed PNG text chunk"))?;
    let keyword = latin1(&data[..keyword_end]);
    if keyword != DRAWIO_KEYWORD {
        return Ok(None);
    }
    let text_start = keyword_end.saturating_add(1);
    let text = match chunk_type {
        b"tEXt" => {
            let raw = data
                .get(text_start..)
                .ok_or(IoError::InvalidDrawio("malformed PNG text chunk"))?;
            Some(percent_decode(&latin1(raw)))
        }
        b"zTXt" => {
            let method = *data
                .get(text_start)
                .ok_or(IoError::InvalidDrawio("malformed PNG text chunk"))?;
            if method != 0 {
                return Err(IoError::InvalidDrawio("unsupported PNG compression method"));
            }
            let compressed = data
                .get(text_start.saturating_add(1)..)
                .ok_or(IoError::InvalidDrawio("malformed PNG text chunk"))?;
            let inflated = inflate_zlib_bounded(compressed, budget)?;
            Some(percent_decode(&latin1(&inflated)))
        }
        b"iTXt" => {
            let flag = *data
                .get(text_start)
                .ok_or(IoError::InvalidDrawio("malformed PNG text chunk"))?;
            let method = *data
                .get(text_start.saturating_add(1))
                .ok_or(IoError::InvalidDrawio("malformed PNG text chunk"))?;
            if flag > 1 || method != 0 {
                return Err(IoError::InvalidDrawio("malformed PNG text chunk"));
            }
            let language_end = field_end(data, text_start.saturating_add(2))
                .ok_or(IoError::InvalidDrawio("malformed PNG text chunk"))?;
            let translated_end = field_end(data, language_end.saturating_add(1))
                .ok_or(IoError::InvalidDrawio("malformed PNG text chunk"))?;
            let raw = data
                .get(translated_end.saturating_add(1)..)
                .ok_or(IoError::InvalidDrawio("malformed PNG text chunk"))?;
            let decoded = if flag == 1 {
                inflate_zlib_bounded(raw, budget)?
            } else {
                raw.to_vec()
            };
            let decoded = String::from_utf8_lossy(&decoded);
            Some(percent_decode(&decoded))
        }
        _ => None,
    };
    Ok(text)
}

fn field_end(data: &[u8], from: usize) -> Option<usize> {
    data.get(from..)?
        .iter()
        .position(|byte| *byte == 0)
        .map(|position| from.saturating_add(position))
}

fn latin1(data: &[u8]) -> String {
    data.iter().map(|byte| char::from(*byte)).collect()
}

pub(super) fn inflate_raw_bounded(
    data: &[u8],
    budget: &mut InflateBudget,
) -> Result<Vec<u8>, IoError> {
    inflate_bounded(data, budget, false)
}

fn inflate_zlib_bounded(data: &[u8], budget: &mut InflateBudget) -> Result<Vec<u8>, IoError> {
    inflate_bounded(data, budget, true)
}

fn inflate_bounded(
    data: &[u8],
    budget: &mut InflateBudget,
    zlib: bool,
) -> Result<Vec<u8>, IoError> {
    if budget.remaining == 0 {
        return Err(budget.exceeded());
    }
    let max_size = budget.remaining.saturating_add(1);
    let result = if zlib {
        decompress_to_vec_zlib_with_limit(data, max_size)
    } else {
        decompress_to_vec_with_limit(data, max_size)
    };
    match result {
        Ok(output) => {
            if output.len() > budget.remaining {
                return Err(budget.exceeded());
            }
            budget.consume(output.len())?;
            Ok(output)
        }
        Err(error) if error.status == TINFLStatus::HasMoreOutput => Err(budget.exceeded()),
        Err(_) => Err(IoError::InvalidDrawio("malformed compressed data")),
    }
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub(super) fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes.get(index) == Some(&b'%')
            && let (Some(high), Some(low)) = (
                bytes
                    .get(index.saturating_add(1))
                    .copied()
                    .and_then(hex_value),
                bytes
                    .get(index.saturating_add(2))
                    .copied()
                    .and_then(hex_value),
            )
        {
            output.push((high << 4) | low);
            index = index.saturating_add(3);
            continue;
        }
        output.push(*bytes.get(index).unwrap_or(&0));
        index = index.saturating_add(1);
    }
    match String::from_utf8(output) {
        Ok(decoded) => decoded,
        Err(_) => percent_decode_runs(text),
    }
}

fn percent_decode_runs(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut output = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes.get(index) == Some(&b'%')
            && bytes
                .get(index.saturating_add(1))
                .copied()
                .and_then(hex_value)
                .is_some()
            && bytes
                .get(index.saturating_add(2))
                .copied()
                .and_then(hex_value)
                .is_some()
        {
            let start = index;
            let mut run = Vec::new();
            while index < bytes.len()
                && bytes.get(index) == Some(&b'%')
                && let (Some(high), Some(low)) = (
                    bytes
                        .get(index.saturating_add(1))
                        .copied()
                        .and_then(hex_value),
                    bytes
                        .get(index.saturating_add(2))
                        .copied()
                        .and_then(hex_value),
                )
            {
                run.push((high << 4) | low);
                index = index.saturating_add(3);
            }
            match std::str::from_utf8(&run) {
                Ok(decoded) => output.push_str(decoded),
                Err(_) => output.push_str(&text[start..index]),
            }
            continue;
        }
        let Some(character) = text.get(index..).and_then(|rest| rest.chars().next()) else {
            break;
        };
        output.push(character);
        index = index.saturating_add(character.len_utf8());
    }
    output
}
