//! Clipboard formats, system integration, and in-memory test backend.

use std::cell::RefCell;
use std::rc::Rc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use open_pencil_graph::{
    AutoLayout, BlendMode, CornerRadii, Document, Effect, ImageAdjustments, ImagePaint,
    ImageScaleMode, NodeId, NodeKind, Paint, PaintKind, Stroke, TextPayload, Transform,
    VectorNetwork,
};
use open_pencil_render::decode_image_bytes;
use serde::{Deserialize, Serialize};

/// Marker stored in copied JSON payloads.
pub const CLIPBOARD_FORMAT: &str = "open-pencil.clipboard";
/// Version of the JSON node clipboard payload.
pub const CLIPBOARD_VERSION: u32 = 1;
/// Offset applied to pasted root nodes when the document already has nodes.
pub const PASTE_OFFSET: f32 = 10.0;

/// Error returned by clipboard operations.
#[derive(Debug, thiserror::Error)]
pub enum ClipboardError {
    /// The operating system clipboard could not be accessed.
    #[error("clipboard unavailable: {0}")]
    Unavailable(String),
    /// The clipboard payload could not be decoded.
    #[error("invalid clipboard data: {0}")]
    InvalidData(String),
    /// The document graph rejected an insertion.
    #[error("document error: {0}")]
    Document(#[from] open_pencil_graph::DocumentError),
    /// The image payload could not be decoded.
    #[error("image error: {0}")]
    Image(String),
}

/// Multi-format clipboard payload.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipboardContent {
    /// Plain text representation.
    pub plain_text: Option<String>,
    /// Optional HTML representation.
    pub html: Option<String>,
    /// Optional SVG representation.
    pub svg: Option<String>,
    /// Optional PNG bytes.
    pub png: Option<Vec<u8>>,
    /// OpenPencil structured node JSON.
    pub nodes_json: Option<String>,
}

impl ClipboardContent {
    /// Whether no representation is present.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.plain_text.is_none()
            && self.html.is_none()
            && self.svg.is_none()
            && self.png.is_none()
            && self.nodes_json.is_none()
    }
}

/// Operating system clipboard backend.
pub trait ClipboardBackend {
    /// Stores a payload on the clipboard.
    fn write(&mut self, content: &ClipboardContent) -> Result<(), ClipboardError>;
    /// Reads the current clipboard payload.
    fn read(&mut self) -> Result<ClipboardContent, ClipboardError>;
}

/// In-memory clipboard backend used by tests and display-less fallback.
#[derive(Debug, Clone, Default)]
pub struct InMemoryClipboard {
    content: Rc<RefCell<Option<ClipboardContent>>>,
}

impl InMemoryClipboard {
    /// Creates an empty in-memory clipboard.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the stored payload, if any.
    #[must_use]
    pub fn content(&self) -> Option<ClipboardContent> {
        self.content.borrow().clone()
    }
}

impl ClipboardBackend for InMemoryClipboard {
    fn write(&mut self, content: &ClipboardContent) -> Result<(), ClipboardError> {
        *self.content.borrow_mut() = Some(content.clone());
        Ok(())
    }

    fn read(&mut self) -> Result<ClipboardContent, ClipboardError> {
        Ok(self.content.borrow().clone().unwrap_or_default())
    }
}

/// System clipboard backed by `arboard`, opened for each operation.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClipboard;

impl ClipboardBackend for SystemClipboard {
    fn write(&mut self, content: &ClipboardContent) -> Result<(), ClipboardError> {
        let mut clipboard = arboard::Clipboard::new()
            .map_err(|error| ClipboardError::Unavailable(error.to_string()))?;
        if let Some(png) = &content.png {
            match decode_image_bytes(png) {
                Ok(image) => {
                    let data = arboard::ImageData {
                        width: usize::try_from(image.width()).map_err(|_| {
                            ClipboardError::Image("image width does not fit usize".to_owned())
                        })?,
                        height: usize::try_from(image.height()).map_err(|_| {
                            ClipboardError::Image("image height does not fit usize".to_owned())
                        })?,
                        bytes: image.pixels().to_vec().into(),
                    };
                    clipboard
                        .set_image(data)
                        .map_err(|error| ClipboardError::Unavailable(error.to_string()))?;
                    return Ok(());
                }
                Err(error) => {
                    return Err(ClipboardError::Image(error.to_string()));
                }
            }
        }
        if let Some(html) = &content.html {
            clipboard
                .set_html(html.clone(), content.plain_text.clone())
                .map_err(|error| ClipboardError::Unavailable(error.to_string()))?;
            return Ok(());
        }
        let text = content
            .nodes_json
            .clone()
            .or_else(|| content.svg.clone())
            .or_else(|| content.plain_text.clone())
            .unwrap_or_default();
        if !text.is_empty() {
            clipboard
                .set_text(text)
                .map_err(|error| ClipboardError::Unavailable(error.to_string()))?;
        }
        Ok(())
    }

    fn read(&mut self) -> Result<ClipboardContent, ClipboardError> {
        let mut clipboard = arboard::Clipboard::new()
            .map_err(|error| ClipboardError::Unavailable(error.to_string()))?;
        let mut content = ClipboardContent::default();
        if let Ok(text) = clipboard.get().text()
            && !text.is_empty()
        {
            if parse_clipboard_document(&text).is_ok() {
                content.nodes_json = Some(text);
            } else if text.trim_start().starts_with("<svg") {
                content.svg = Some(text);
            } else {
                content.plain_text = Some(text);
            }
        }
        if content.is_empty()
            && let Ok(image) = clipboard.get().image()
        {
            let width = u32::try_from(image.width)
                .map_err(|_| ClipboardError::Image("image width is too large".to_owned()))?;
            let height = u32::try_from(image.height)
                .map_err(|_| ClipboardError::Image("image height is too large".to_owned()))?;
            let rgba =
                open_pencil_render::RgbaImage::from_pixels(width, height, image.bytes.into_owned())
                    .map_err(|error| ClipboardError::Image(error.to_string()))?;
            let png = rgba
                .to_png()
                .map_err(|error| ClipboardError::Image(error.to_string()))?;
            content.png = Some(png);
        }
        Ok(content)
    }
}

/// Clipboard backend that falls back to an in-memory clipboard when the OS clipboard is unavailable.
pub struct FallbackClipboard {
    primary: Box<dyn ClipboardBackend>,
    fallback: InMemoryClipboard,
}

impl Default for FallbackClipboard {
    fn default() -> Self {
        Self::new()
    }
}

impl FallbackClipboard {
    /// Creates a fallback clipboard over the system clipboard.
    #[must_use]
    pub fn new() -> Self {
        Self::with_primary(Box::new(SystemClipboard))
    }

    /// Creates a fallback clipboard over an explicit primary backend.
    #[must_use]
    pub fn with_primary(primary: Box<dyn ClipboardBackend>) -> Self {
        Self {
            primary,
            fallback: InMemoryClipboard::new(),
        }
    }
}

impl ClipboardBackend for FallbackClipboard {
    fn write(&mut self, content: &ClipboardContent) -> Result<(), ClipboardError> {
        if self.primary.write(content).is_ok() {
            return Ok(());
        }
        self.fallback.write(content)
    }

    fn read(&mut self) -> Result<ClipboardContent, ClipboardError> {
        match self.primary.read() {
            Ok(content) if !content.is_empty() => Ok(content),
            Ok(_) | Err(_) => self.fallback.read(),
        }
    }
}

/// One node in the OpenPencil node clipboard JSON format.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardNode {
    /// Payload discriminator (`node`).
    #[serde(rename = "type", default = "default_node_type")]
    pub node_type: String,
    /// Node kind.
    pub kind: NodeKind,
    /// Display name.
    pub name: String,
    /// Whether the node is visible.
    #[serde(default = "default_true")]
    pub visible: bool,
    /// Whether the node is locked.
    #[serde(default)]
    pub locked: bool,
    /// Geometry relative to its parent.
    pub transform: Transform,
    /// Layer opacity.
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    /// Blend mode.
    #[serde(default)]
    pub blend_mode: BlendMode,
    /// Corner radii.
    #[serde(default)]
    pub corner_radius: CornerRadii,
    /// Fill paints.
    #[serde(default)]
    pub fills: Vec<Paint>,
    /// Stroke paints.
    #[serde(default)]
    pub strokes: Vec<Stroke>,
    /// Visual effects.
    #[serde(default)]
    pub effects: Vec<Effect>,
    /// Text payload for text-capable nodes.
    #[serde(default)]
    pub text: Option<TextPayload>,
    /// Auto layout parameters.
    #[serde(default)]
    pub layout: AutoLayout,
    /// Clip flag.
    #[serde(default)]
    pub clip_content: bool,
    /// Vector network geometry.
    #[serde(default)]
    pub vector_network: Option<VectorNetwork>,
    /// Child nodes.
    #[serde(default)]
    pub children: Vec<Self>,
}

const fn default_node_type() -> String {
    String::new()
}

const fn default_true() -> bool {
    true
}

const fn default_opacity() -> f32 {
    1.0
}

/// Structured clipboard document envelope.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardDocument {
    /// Format marker.
    pub format: String,
    /// Format version.
    pub version: u32,
    /// Root nodes.
    pub nodes: Vec<ClipboardNode>,
}

/// Result of applying a clipboard payload to a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasteOutcome {
    /// Nodes inserted from structured JSON or SVG.
    Nodes(Vec<NodeId>),
    /// Image node created from PNG bytes.
    Image(NodeId),
    /// Text node created from plain text.
    Text(NodeId),
}

impl PasteOutcome {
    /// Created node identifiers.
    #[must_use]
    pub fn ids(&self) -> Vec<NodeId> {
        match self {
            Self::Nodes(ids) => ids.clone(),
            Self::Image(id) | Self::Text(id) => vec![*id],
        }
    }
}

/// Captures selected top-level nodes into the clipboard JSON format.
pub fn encode_selection(
    document: &Document,
    selection: &[NodeId],
) -> Result<Option<String>, ClipboardError> {
    let mut roots = Vec::new();
    for id in selection {
        if roots.contains(id) || !document.contains(*id) || document.is_page(*id) {
            continue;
        }
        let covered = selection
            .iter()
            .any(|other| *other != *id && document.is_ancestor(*other, *id));
        if !covered {
            roots.push(*id);
        }
    }
    if roots.is_empty() {
        return Ok(None);
    }
    let nodes = roots
        .iter()
        .map(|id| capture_node(document, *id))
        .collect::<Result<Vec<_>, _>>()?;
    let payload = ClipboardDocument {
        format: CLIPBOARD_FORMAT.to_owned(),
        version: CLIPBOARD_VERSION,
        nodes,
    };
    serde_json::to_string(&payload)
        .map(Some)
        .map_err(|error| ClipboardError::InvalidData(error.to_string()))
}

/// Parses and validates the structured node clipboard JSON.
pub fn parse_clipboard_document(text: &str) -> Result<ClipboardDocument, ClipboardError> {
    if text.len() > 64 * 1024 * 1024 {
        return Err(ClipboardError::InvalidData(
            "clipboard payload is too large".to_owned(),
        ));
    }
    let document: ClipboardDocument = serde_json::from_str(text)
        .map_err(|error| ClipboardError::InvalidData(error.to_string()))?;
    if document.format != CLIPBOARD_FORMAT {
        return Err(ClipboardError::InvalidData(format!(
            "unexpected clipboard format: {}",
            document.format
        )));
    }
    if document.version != CLIPBOARD_VERSION {
        return Err(ClipboardError::InvalidData(format!(
            "unsupported clipboard version: {}",
            document.version
        )));
    }
    if document.nodes.is_empty() {
        return Err(ClipboardError::InvalidData(
            "clipboard contains no nodes".to_owned(),
        ));
    }
    Ok(document)
}

/// Builds the multi-format clipboard payload for the current selection.
pub fn build_clipboard_content(
    document: &Document,
    selection: &[NodeId],
    png: Option<Vec<u8>>,
    svg: Option<String>,
) -> Result<ClipboardContent, ClipboardError> {
    let nodes_json = encode_selection(document, selection)?;
    let mut text_parts = Vec::new();
    let mut html_parts = Vec::new();
    for id in selection {
        let Some(node) = document.get(*id) else {
            continue;
        };
        let text = node.text.as_deref().map_or_else(
            || node.name.to_string(),
            |payload| payload.content.to_string(),
        );
        if !text.is_empty() {
            text_parts.push(text.clone());
            html_parts.push(format!("<p>{}</p>", escape_html(&text)));
        }
    }
    let plain_text = if text_parts.is_empty() {
        None
    } else {
        Some(text_parts.join("\n"))
    };
    let html = if html_parts.is_empty() {
        None
    } else {
        Some(html_parts.join(""))
    };
    if plain_text.is_none() && nodes_json.is_none() && png.is_none() && svg.is_none() {
        return Ok(ClipboardContent::default());
    }
    Ok(ClipboardContent {
        plain_text,
        html,
        svg,
        png,
        nodes_json,
    })
}

/// Exports one page as SVG for the clipboard.
pub fn selection_svg(document: &Document, page: NodeId) -> Result<String, ClipboardError> {
    let options = open_pencil_io::SvgExportOptions {
        page: Some(open_pencil_io::SvgPageSelector::Id(page)),
        ..open_pencil_io::SvgExportOptions::default()
    };
    open_pencil_io::export_svg(document, &options)
        .map_err(|error| ClipboardError::InvalidData(error.to_string()))
}

/// Applies clipboard content to a document page and returns the created nodes.
pub fn paste_content(
    document: &mut Document,
    page: NodeId,
    content: &ClipboardContent,
) -> Result<PasteOutcome, ClipboardError> {
    if let Some(json) = &content.nodes_json
        && let Ok(parsed) = parse_clipboard_document(json)
    {
        let mut transaction = document.transaction();
        let ids = insert_clipboard_nodes(&mut transaction, page, &parsed.nodes, PASTE_OFFSET)?;
        transaction.commit()?;
        return Ok(PasteOutcome::Nodes(ids));
    }
    if let Some(svg) = content.svg.clone().or_else(|| {
        content
            .plain_text
            .as_ref()
            .filter(|text| text.trim_start().starts_with("<svg"))
            .cloned()
    }) {
        return paste_svg(document, page, &svg);
    }
    if let Some(png) = &content.png {
        let id = insert_image_node(document, page, png)?;
        return Ok(PasteOutcome::Image(id));
    }
    if let Some(text) = &content.plain_text
        && !text.is_empty()
    {
        let id = insert_text_node(document, page, text)?;
        return Ok(PasteOutcome::Text(id));
    }
    Err(ClipboardError::InvalidData(
        "clipboard has no supported content".to_owned(),
    ))
}

/// Imports SVG markup and inserts its nodes onto the page.
pub fn paste_svg(
    document: &mut Document,
    page: NodeId,
    svg: &str,
) -> Result<PasteOutcome, ClipboardError> {
    let imported = open_pencil_io::read_document_with_format(
        svg.as_bytes(),
        open_pencil_io::DocumentFormat::Svg,
    )
    .map_err(|error| ClipboardError::InvalidData(error.to_string()))?;
    let imported_page = imported
        .default_page()
        .ok_or_else(|| ClipboardError::InvalidData("SVG has no page".to_owned()))?;
    let nodes = imported
        .children(imported_page)
        .unwrap_or_default()
        .iter()
        .map(|id| capture_node(&imported, *id))
        .collect::<Result<Vec<_>, _>>()?;
    let mut transaction = document.transaction();
    let ids = insert_clipboard_nodes(&mut transaction, page, &nodes, PASTE_OFFSET)?;
    transaction.commit()?;
    Ok(PasteOutcome::Nodes(ids))
}

/// Inserts a PNG image as a rectangle with an image paint.
pub fn insert_image_node(
    document: &mut Document,
    page: NodeId,
    png: &[u8],
) -> Result<NodeId, ClipboardError> {
    let image =
        decode_image_bytes(png).map_err(|error| ClipboardError::Image(error.to_string()))?;
    let data_url = format!("data:image/png;base64,{}", STANDARD.encode(png));
    let width = (image.width() as f32).clamp(1.0, 16_384.0);
    let height = (image.height() as f32).clamp(1.0, 16_384.0);
    let mut transaction = document.transaction();
    let id = transaction.create_node(Some(page), NodeKind::Rectangle, "Image")?;
    transaction.set_transform(
        id,
        Transform::new(PASTE_OFFSET, PASTE_OFFSET, width, height),
    )?;
    transaction.set_fills(
        id,
        vec![Paint {
            kind: PaintKind::Image(ImagePaint {
                image_ref: data_url.into(),
                scale_mode: ImageScaleMode::Fill,
                adjustments: ImageAdjustments::IDENTITY,
            }),
            opacity: 1.0,
            visible: true,
        }],
    )?;
    transaction.commit()?;
    Ok(id)
}

/// Inserts plain text as a new text node.
pub fn insert_text_node(
    document: &mut Document,
    page: NodeId,
    text: &str,
) -> Result<NodeId, ClipboardError> {
    let mut transaction = document.transaction();
    let id = transaction.create_node(Some(page), NodeKind::Text, "Text")?;
    let mut payload = TextPayload::with_content(text);
    payload.font_size = 16.0;
    transaction.set_text(id, payload)?;
    transaction.set_transform(id, Transform::new(PASTE_OFFSET, PASTE_OFFSET, 240.0, 32.0))?;
    transaction.commit()?;
    Ok(id)
}

fn capture_node(document: &Document, id: NodeId) -> Result<ClipboardNode, ClipboardError> {
    let node = document
        .get(id)
        .ok_or_else(|| ClipboardError::InvalidData(format!("node {id} is missing")))?;
    let children = node
        .children
        .iter()
        .map(|child| capture_node(document, *child))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ClipboardNode {
        node_type: "node".to_owned(),
        kind: node.kind,
        name: node.name.to_string(),
        visible: node.visible,
        locked: node.locked,
        transform: node.transform,
        opacity: node.opacity,
        blend_mode: node.blend_mode,
        corner_radius: node.corner_radius,
        fills: node.fills.clone(),
        strokes: node.strokes.clone(),
        effects: node.effects.clone(),
        text: node.text.as_deref().cloned(),
        layout: node.layout,
        clip_content: node.clip_content,
        vector_network: node.vector_network.clone(),
        children,
    })
}

fn insert_clipboard_nodes(
    transaction: &mut open_pencil_graph::Transaction<'_>,
    parent: NodeId,
    nodes: &[ClipboardNode],
    offset: f32,
) -> Result<Vec<NodeId>, ClipboardError> {
    let mut roots = Vec::new();
    for node in nodes {
        let id = insert_clipboard_node(transaction, parent, node, offset)?;
        roots.push(id);
    }
    Ok(roots)
}

fn insert_clipboard_node(
    transaction: &mut open_pencil_graph::Transaction<'_>,
    parent: NodeId,
    node: &ClipboardNode,
    offset: f32,
) -> Result<NodeId, ClipboardError> {
    let id = transaction.create_node(Some(parent), node.kind, node.name.as_str())?;
    transaction.set_transform(id, node.transform.translated(offset, offset))?;
    transaction.set_visible(id, node.visible)?;
    transaction.set_locked(id, node.locked)?;
    transaction.set_opacity(id, node.opacity.clamp(0.0, 1.0))?;
    transaction.set_blend_mode(id, node.blend_mode)?;
    transaction.set_corner_radius(id, node.corner_radius)?;
    transaction.set_fills(id, node.fills.clone())?;
    transaction.set_strokes(id, node.strokes.clone())?;
    transaction.set_effects(id, node.effects.clone())?;
    transaction.set_layout(id, node.layout)?;
    transaction.set_clip_content(id, node.clip_content)?;
    if let Some(text) = &node.text {
        transaction.set_text(id, text.clone())?;
    }
    if let Some(network) = &node.vector_network {
        transaction.set_vector_network(id, Some(network.clone()))?;
    }
    for child in &node.children {
        let _child_id = insert_clipboard_node(transaction, id, child, 0.0)?;
    }
    Ok(id)
}

fn escape_html(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            other => escaped.push(other),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_pencil_graph::{Color, DocumentKind, NodeKind};

    fn sample_document() -> (Document, NodeId) {
        let mut document = Document::new_named(DocumentKind::Design, "Test");
        let page = document.default_page().unwrap();
        let mut tx = document.transaction();
        let node = tx
            .create_node(Some(page), NodeKind::Rectangle, "Card")
            .unwrap();
        tx.set_transform(node, Transform::new(12.0, 16.0, 100.0, 50.0))
            .unwrap();
        tx.set_fills(node, vec![Paint::solid(Color::from_rgb8(10, 20, 30))])
            .unwrap();
        tx.commit().unwrap();
        (document, page)
    }

    #[test]
    fn clipboard_content_round_trips_all_representations() {
        let (mut document, page) = sample_document();
        let node = document.children(page).unwrap()[0];
        let content = build_clipboard_content(
            &document,
            &[node],
            Some(vec![1, 2, 3]),
            Some("<svg></svg>".to_owned()),
        )
        .unwrap();
        assert_eq!(content.plain_text.as_deref(), Some("Card"));
        assert_eq!(content.png.as_deref(), Some([1, 2, 3].as_slice()));
        assert!(content.nodes_json.is_some());
        assert!(content.html.is_some());

        let mut memory = InMemoryClipboard::new();
        memory.write(&content).unwrap();
        let read = memory.read().unwrap();
        assert_eq!(read, content);
        let outcome = paste_content(&mut document, page, &read).unwrap();
        let ids = outcome.ids();
        assert_eq!(ids.len(), 1);
        let pasted = document.get(ids[0]).unwrap();
        assert_eq!(pasted.name.as_str(), "Card");
        assert_eq!(pasted.transform.x, 22.0);
        assert_eq!(pasted.kind, NodeKind::Rectangle);
    }

    #[test]
    fn pasting_plain_text_creates_a_text_node() {
        let (mut document, page) = sample_document();
        let content = ClipboardContent {
            plain_text: Some("Hello clipboard".to_owned()),
            ..ClipboardContent::default()
        };
        let outcome = paste_content(&mut document, page, &content).unwrap();
        let id = outcome.ids()[0];
        let node = document.get(id).unwrap();
        assert_eq!(node.kind, NodeKind::Text);
        assert_eq!(
            node.text.as_deref().unwrap().content.as_ref(),
            "Hello clipboard"
        );
    }

    #[test]
    fn pasting_png_creates_an_image_node() {
        let (mut document, page) = sample_document();
        let image = open_pencil_render::RgbaImage::from_pixels(2, 2, vec![255; 16]).unwrap();
        let png = image.to_png().unwrap();
        let content = ClipboardContent {
            png: Some(png),
            ..ClipboardContent::default()
        };
        let outcome = paste_content(&mut document, page, &content).unwrap();
        let id = outcome.ids()[0];
        let node = document.get(id).unwrap();
        assert_eq!(node.kind, NodeKind::Rectangle);
        assert!(matches!(node.fills[0].kind, PaintKind::Image(_)));
        assert_eq!(node.transform.width, 2.0);
    }

    #[test]
    fn pasting_svg_imports_vector_nodes() {
        let (mut document, page) = sample_document();
        let content = ClipboardContent {
            svg: Some(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#ff0000"/></svg>"##
                    .to_owned(),
            ),
            ..ClipboardContent::default()
        };
        let outcome = paste_content(&mut document, page, &content).unwrap();
        let ids = outcome.ids();
        assert!(!ids.is_empty());
        assert!(document.get(ids[0]).is_some());
    }

    #[test]
    fn rejects_foreign_or_empty_payloads() {
        assert!(parse_clipboard_document("not json").is_err());
        assert!(parse_clipboard_document(r#"{"format":"other","version":1,"nodes":[]}"#).is_err());
    }

    struct UnavailableClipboard;

    impl ClipboardBackend for UnavailableClipboard {
        fn write(&mut self, _content: &ClipboardContent) -> Result<(), ClipboardError> {
            Err(ClipboardError::Unavailable("no display".to_owned()))
        }

        fn read(&mut self) -> Result<ClipboardContent, ClipboardError> {
            Err(ClipboardError::Unavailable("no display".to_owned()))
        }
    }

    #[test]
    fn fallback_clipboard_uses_memory_when_system_is_unavailable() {
        let mut clipboard = FallbackClipboard::with_primary(Box::new(UnavailableClipboard));
        let content = ClipboardContent {
            plain_text: Some("fallback".to_owned()),
            ..ClipboardContent::default()
        };
        clipboard.write(&content).unwrap();
        assert_eq!(clipboard.read().unwrap(), content);
    }
}
