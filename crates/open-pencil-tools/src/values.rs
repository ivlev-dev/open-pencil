//! Argument helpers and JSON conversion for document nodes.

use open_pencil_graph::{Color, Document, Node, NodeId, NodeKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ToolError;

/// Node kind accepted by create and search tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolNodeKind {
    /// Frame container.
    Frame,
    /// Group container.
    Group,
    /// Section container.
    Section,
    /// Rectangle shape.
    Rectangle,
    /// Ellipse shape.
    Ellipse,
    /// Line shape.
    Line,
    /// Polygon shape.
    Polygon,
    /// Star shape.
    Star,
    /// Vector path.
    Vector,
    /// Text layer.
    Text,
    /// Component definition.
    Component,
    /// Component set.
    ComponentSet,
    /// Component instance.
    Instance,
    /// Boolean operation.
    BooleanOperation,
    /// Connector between nodes.
    Connector,
    /// Sticky note.
    Sticky,
    /// Presentation slide.
    Slide,
    /// Row of slides.
    SlideRow,
    /// Grid of slides.
    SlideGrid,
    /// Specification annotation.
    Spec,
    /// Shape with attached text.
    ShapeWithText,
}

impl ToolNodeKind {
    /// Converts to the graph node kind.
    #[must_use]
    pub const fn to_graph(self) -> NodeKind {
        match self {
            Self::Frame => NodeKind::Frame,
            Self::Group => NodeKind::Group,
            Self::Section => NodeKind::Section,
            Self::Rectangle => NodeKind::Rectangle,
            Self::Ellipse => NodeKind::Ellipse,
            Self::Line => NodeKind::Line,
            Self::Polygon => NodeKind::Polygon,
            Self::Star => NodeKind::Star,
            Self::Vector => NodeKind::Vector,
            Self::Text => NodeKind::Text,
            Self::Component => NodeKind::Component,
            Self::ComponentSet => NodeKind::ComponentSet,
            Self::Instance => NodeKind::Instance,
            Self::BooleanOperation => NodeKind::BooleanOperation,
            Self::Connector => NodeKind::Connector,
            Self::Sticky => NodeKind::Sticky,
            Self::Slide => NodeKind::Slide,
            Self::SlideRow => NodeKind::SlideRow,
            Self::SlideGrid => NodeKind::SlideGrid,
            Self::Spec => NodeKind::Spec,
            Self::ShapeWithText => NodeKind::ShapeWithText,
        }
    }

    /// Converts from a graph node kind; canvas has no matching variant.
    #[must_use]
    pub const fn from_graph(kind: NodeKind) -> Option<Self> {
        Some(match kind {
            NodeKind::Canvas => return None,
            NodeKind::Frame => Self::Frame,
            NodeKind::Group => Self::Group,
            NodeKind::Section => Self::Section,
            NodeKind::Rectangle => Self::Rectangle,
            NodeKind::Ellipse => Self::Ellipse,
            NodeKind::Line => Self::Line,
            NodeKind::Polygon => Self::Polygon,
            NodeKind::Star => Self::Star,
            NodeKind::Vector => Self::Vector,
            NodeKind::Text => Self::Text,
            NodeKind::Component => Self::Component,
            NodeKind::ComponentSet => Self::ComponentSet,
            NodeKind::Instance => Self::Instance,
            NodeKind::BooleanOperation => Self::BooleanOperation,
            NodeKind::Connector => Self::Connector,
            NodeKind::Sticky => Self::Sticky,
            NodeKind::Slide => Self::Slide,
            NodeKind::SlideRow => Self::SlideRow,
            NodeKind::SlideGrid => Self::SlideGrid,
            NodeKind::Spec => Self::Spec,
            NodeKind::ShapeWithText => Self::ShapeWithText,
        })
    }
}

/// Formats a node identifier in its canonical display form.
#[must_use]
pub fn format_node_id(id: NodeId) -> String {
    id.to_string()
}

/// Resolves a user-supplied node identifier against a document.
///
/// Accepted forms are the canonical `n{index}(g{generation})`, `{index}:{generation}`, and a bare
/// arena index when a live node occupies that slot.
pub fn parse_node_id(document: &Document, raw: &str) -> Result<NodeId, ToolError> {
    let text = raw.trim();
    if text.is_empty() {
        return Err(ToolError::InvalidInput("node id is empty".to_owned()));
    }
    if let Some(inner) = text.strip_prefix('n')
        && let Some((index_part, rest)) = inner.split_once("(g")
        && let Some(generation_part) = rest.strip_suffix(')')
        && let (Ok(index), Ok(generation)) =
            (index_part.parse::<u32>(), generation_part.parse::<u32>())
    {
        let id = NodeId::new(index, generation);
        if document.contains(id) {
            return Ok(id);
        }
        return Err(ToolError::NodeNotFound(text.to_owned()));
    }
    if let Some((index_part, generation_part)) = text.split_once(':')
        && let (Ok(index), Ok(generation)) =
            (index_part.parse::<u32>(), generation_part.parse::<u32>())
    {
        let id = NodeId::new(index, generation);
        if document.contains(id) {
            return Ok(id);
        }
        return Err(ToolError::NodeNotFound(text.to_owned()));
    }
    if let Ok(index) = text.parse::<u32>() {
        for node in document.nodes() {
            if node.id.index == index {
                return Ok(node.id);
            }
        }
        return Err(ToolError::NodeNotFound(text.to_owned()));
    }
    Err(ToolError::InvalidInput(format!("invalid node id: {raw}")))
}

/// Resolves a page reference: page id, zero-based page index, or exact page name.
pub fn parse_page_ref(document: &Document, raw: &str) -> Result<NodeId, ToolError> {
    let text = raw.trim();
    if text.is_empty() {
        return Err(ToolError::InvalidInput(
            "page reference is empty".to_owned(),
        ));
    }
    if let Ok(id) = parse_node_id(document, text)
        && document.is_page(id)
    {
        return Ok(id);
    }
    if let Ok(index) = text.parse::<usize>()
        && let Some(id) = document.pages().get(index).copied()
    {
        return Ok(id);
    }
    let matches: Vec<NodeId> = document
        .pages()
        .iter()
        .copied()
        .filter(|page| {
            document
                .get(*page)
                .is_some_and(|node| node.name.as_str() == text)
        })
        .collect();
    match matches.as_slice() {
        [single] => Ok(*single),
        [] => Err(ToolError::PageNotFound(text.to_owned())),
        _ => Err(ToolError::InvalidInput(format!(
            "page name is ambiguous: {text}"
        ))),
    }
}

/// Resolves an optional page reference, falling back to the context page.
pub fn resolve_page_arg(
    document: &Document,
    fallback: Option<NodeId>,
    raw: Option<&str>,
) -> Result<NodeId, ToolError> {
    match raw {
        Some(text) => parse_page_ref(document, text),
        None => fallback
            .filter(|page| document.is_page(*page))
            .or_else(|| document.default_page())
            .ok_or_else(|| ToolError::PageNotFound("current page".to_owned())),
    }
}

/// Parses a hex color (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`) or `transparent`.
pub fn parse_color(text: &str) -> Result<Color, ToolError> {
    let trimmed = text.trim();
    if trimmed.eq_ignore_ascii_case("transparent") {
        return Ok(Color::TRANSPARENT);
    }
    let Some(hex) = trimmed.strip_prefix('#') else {
        return Err(ToolError::InvalidInput(format!(
            "invalid color (expected #rrggbb, #rrggbbaa, or transparent): {text}"
        )));
    };
    let bytes = hex.as_bytes();
    let (r, g, b, a) = match bytes.len() {
        3 | 4 => {
            let mut channels = [0u8, 0, 0, 255];
            for (index, byte) in bytes.iter().enumerate() {
                let nibble = hex_nibble(*byte)
                    .ok_or_else(|| ToolError::InvalidInput(format!("invalid hex color: {text}")))?;
                if let Some(slot) = channels.get_mut(index) {
                    *slot = nibble * 17;
                }
            }
            (channels[0], channels[1], channels[2], channels[3])
        }
        6 | 8 => {
            let mut channels = [0u8, 0, 0, 255];
            for (index, pair) in bytes.as_chunks::<2>().0.iter().enumerate() {
                let high = hex_nibble(pair[0])
                    .ok_or_else(|| ToolError::InvalidInput(format!("invalid hex color: {text}")))?;
                let low = hex_nibble(pair[1])
                    .ok_or_else(|| ToolError::InvalidInput(format!("invalid hex color: {text}")))?;
                if let Some(slot) = channels.get_mut(index) {
                    *slot = (high << 4) | low;
                }
            }
            (channels[0], channels[1], channels[2], channels[3])
        }
        _ => {
            return Err(ToolError::InvalidInput(format!(
                "invalid hex color length: {text}"
            )));
        }
    };
    Ok(Color::from_rgba8(r, g, b, a))
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Formats a color as `#rrggbbaa`.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the channel is clamped to 0.0..=1.0 and multiplied by 255 before the cast"
)]
pub fn format_color(color: Color) -> String {
    let channel = |value: f32| -> u8 {
        if value.is_finite() {
            (value.clamp(0.0, 1.0) * 255.0).round() as u8
        } else {
            0
        }
    };
    format!(
        "#{:02x}{:02x}{:02x}{:02x}",
        channel(color.r),
        channel(color.g),
        channel(color.b),
        channel(color.a)
    )
}

/// Converts a node into a detailed JSON object.
pub fn node_to_json(document: &Document, node: &Node) -> Result<Value, ToolError> {
    let transform = serde_json::to_value(node.transform)
        .map_err(|error| ToolError::Serialization(error.to_string()))?;
    let corner_radius = serde_json::to_value(node.corner_radius)
        .map_err(|error| ToolError::Serialization(error.to_string()))?;
    let fills = serde_json::to_value(&node.fills)
        .map_err(|error| ToolError::Serialization(error.to_string()))?;
    let strokes = serde_json::to_value(&node.strokes)
        .map_err(|error| ToolError::Serialization(error.to_string()))?;
    let effects = serde_json::to_value(&node.effects)
        .map_err(|error| ToolError::Serialization(error.to_string()))?;
    let text = match node.text.as_deref() {
        Some(payload) => serde_json::to_value(payload)
            .map_err(|error| ToolError::Serialization(error.to_string()))?,
        None => Value::Null,
    };
    let layout = serde_json::to_value(node.layout)
        .map_err(|error| ToolError::Serialization(error.to_string()))?;
    let vector_network = match node.vector_network.as_ref() {
        Some(network) => serde_json::to_value(network)
            .map_err(|error| ToolError::Serialization(error.to_string()))?,
        None => Value::Null,
    };
    let absolute = document.absolute_transform(node.id);
    let absolute_bounds = absolute.map(|transform| {
        json!({
            "x": transform.x,
            "y": transform.y,
            "width": transform.width,
            "height": transform.height,
            "rotation": transform.rotation,
        })
    });
    let parent = node.parent.map(format_node_id);
    let children: Vec<String> = node.children.iter().map(|id| format_node_id(*id)).collect();
    let source = node.source.as_deref().map(|source| {
        json!({
            "format": source.format,
            "external_id": source.external_id,
            "has_raw": source.raw.is_some(),
        })
    });
    Ok(json!({
        "id": format_node_id(node.id),
        "index": node.id.index(),
        "generation": node.id.generation(),
        "kind": node.kind,
        "name": node.name,
        "parent": parent,
        "children": children,
        "visible": node.visible,
        "locked": node.locked,
        "transform": transform,
        "absolute_bounds": absolute_bounds,
        "opacity": node.opacity,
        "blend_mode": node.blend_mode,
        "corner_radius": corner_radius,
        "fills": fills,
        "strokes": strokes,
        "effects": effects,
        "text": text,
        "layout": layout,
        "vector_network": vector_network,
        "clip_content": node.clip_content,
        "component_id": node.component_id.map(format_node_id),
        "component_set_id": node.component_set_id.map(format_node_id),
        "source": source,
        "plugin_data_count": node.plugin_data.len(),
        "is_page": document.is_page(node.id),
    }))
}

/// Converts a node into a compact JSON summary used by tree and search results.
#[must_use]
pub fn node_summary(node: &Node) -> Value {
    json!({
        "id": format_node_id(node.id),
        "kind": node.kind,
        "name": node.name,
        "parent": node.parent.map(format_node_id),
        "visible": node.visible,
        "locked": node.locked,
        "x": node.transform.x,
        "y": node.transform.y,
        "width": node.transform.width,
        "height": node.transform.height,
        "child_count": node.children.len(),
    })
}

/// Validates a client-provided name or text length.
pub fn validate_string(field: &str, value: &str, max_bytes: usize) -> Result<(), ToolError> {
    if value.len() > max_bytes {
        return Err(ToolError::InvalidInput(format!(
            "{field} exceeds the {max_bytes}-byte limit"
        )));
    }
    if value.contains('\0') {
        return Err(ToolError::InvalidInput(format!(
            "{field} must not contain NUL bytes"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_colors() {
        assert_eq!(parse_color("#fff").unwrap(), Color::WHITE);
        assert_eq!(
            parse_color("#ff0000").unwrap(),
            Color::new(1.0, 0.0, 0.0, 1.0)
        );
        assert_eq!(parse_color("#00000080").unwrap().a, 128.0 / 255.0);
        assert_eq!(parse_color("transparent").unwrap(), Color::TRANSPARENT);
        assert!(parse_color("red").is_err());
        assert!(parse_color("#gggggg").is_err());
    }

    #[test]
    fn formats_and_parses_node_ids() {
        let doc = Document::new(open_pencil_graph::DocumentKind::Design);
        let page = doc.default_page().unwrap();
        assert_eq!(parse_node_id(&doc, &page.to_string()).unwrap(), page);
        assert_eq!(
            parse_node_id(&doc, &format!("{}:{}", page.index(), page.generation())).unwrap(),
            page
        );
        assert_eq!(
            parse_node_id(&doc, &page.index().to_string()).unwrap(),
            page
        );
        assert!(parse_node_id(&doc, "missing").is_err());
    }
}
