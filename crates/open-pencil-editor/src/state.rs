//! Editor state primitives: tools, viewport, selection context, events, and snapshots.

use open_pencil_graph::{DocumentSnapshot, NodeId, Point};
use serde::{Deserialize, Serialize};

/// Minimum allowed viewport zoom.
pub const MIN_ZOOM: f32 = 0.01;
/// Maximum allowed viewport zoom.
pub const MAX_ZOOM: f32 = 256.0;
/// Default zoom level.
pub const DEFAULT_ZOOM: f32 = 1.0;

/// The active editing tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    /// Selection and transform tool.
    #[default]
    Select,
    /// Scale tool.
    Scale,
    /// Frame tool.
    Frame,
    /// Section tool.
    Section,
    /// Rectangle tool.
    Rectangle,
    /// Ellipse tool.
    Ellipse,
    /// Line tool.
    Line,
    /// Polygon tool.
    Polygon,
    /// Star tool.
    Star,
    /// Text tool.
    Text,
    /// Sticky note tool.
    Sticky,
    /// Specification annotation tool.
    Spec,
    /// Shape with attached text tool.
    ShapeWithText,
    /// Connector tool.
    Connector,
    /// Pen tool.
    Pen,
    /// Pencil tool.
    Pencil,
    /// Hand pan tool.
    Hand,
    /// Comment tool.
    Comment,
    /// Eyedropper tool.
    Eyedropper,
    /// Zoom tool.
    Zoom,
}

impl Tool {
    /// All supported tools in toolbar order.
    pub const ALL: [Self; 20] = [
        Self::Select,
        Self::Scale,
        Self::Frame,
        Self::Section,
        Self::Rectangle,
        Self::Ellipse,
        Self::Line,
        Self::Polygon,
        Self::Star,
        Self::Text,
        Self::Sticky,
        Self::Spec,
        Self::ShapeWithText,
        Self::Connector,
        Self::Pen,
        Self::Pencil,
        Self::Hand,
        Self::Comment,
        Self::Eyedropper,
        Self::Zoom,
    ];

    /// Human-readable tool name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Select => "Select",
            Self::Scale => "Scale",
            Self::Frame => "Frame",
            Self::Section => "Section",
            Self::Rectangle => "Rectangle",
            Self::Ellipse => "Ellipse",
            Self::Line => "Line",
            Self::Polygon => "Polygon",
            Self::Star => "Star",
            Self::Text => "Text",
            Self::Sticky => "Sticky",
            Self::Spec => "Spec",
            Self::ShapeWithText => "Shape with text",
            Self::Connector => "Connector",
            Self::Pen => "Pen",
            Self::Pencil => "Pencil",
            Self::Hand => "Hand",
            Self::Comment => "Comment",
            Self::Eyedropper => "Eyedropper",
            Self::Zoom => "Zoom",
        }
    }
}

/// Canvas viewport with screen-space pan and zoom.
///
/// Screen coordinates are computed as `world * zoom + pan`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Viewport {
    /// Screen-space offset in logical pixels.
    pub pan: Point,
    /// Zoom factor.
    pub zoom: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            pan: Point::ZERO,
            zoom: DEFAULT_ZOOM,
        }
    }
}

impl Viewport {
    /// Creates a viewport, clamping zoom to the supported range.
    #[must_use]
    pub fn new(pan: Point, zoom: f32) -> Self {
        Self {
            pan,
            zoom: Self::clamp_zoom(zoom),
        }
    }

    /// Clamps a zoom value into the supported range, falling back to `1.0` for non-finite input.
    #[must_use]
    pub fn clamp_zoom(zoom: f32) -> f32 {
        if zoom.is_nan() {
            DEFAULT_ZOOM
        } else {
            zoom.clamp(MIN_ZOOM, MAX_ZOOM)
        }
    }

    /// Converts a world-space point to screen space.
    #[must_use]
    pub fn world_to_screen(&self, point: Point) -> Point {
        Point::new(
            point.x * self.zoom + self.pan.x,
            point.y * self.zoom + self.pan.y,
        )
    }

    /// Converts a screen-space point to world space.
    #[must_use]
    pub fn screen_to_world(&self, point: Point) -> Point {
        Point::new(
            (point.x - self.pan.x) / self.zoom,
            (point.y - self.pan.y) / self.zoom,
        )
    }
}

/// Selection and page context restored around undo/redo steps.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SelectionContext {
    /// Selected node identifiers.
    pub selection: Vec<NodeId>,
    /// Current page at the time of the edit.
    pub current_page: Option<NodeId>,
}

/// Editor state independent of the document graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditorState {
    /// Current page root.
    pub current_page: Option<NodeId>,
    /// Selected node identifiers in selection order.
    pub selection: Vec<NodeId>,
    /// Viewport pan and zoom.
    pub viewport: Viewport,
    /// Active tool.
    pub active_tool: Tool,
    /// Whether the document has unsaved edits.
    pub dirty: bool,
    /// Monotonic editor state version bumped on any change.
    pub version: u64,
    /// Document revision observed after the last edit.
    pub document_version: u64,
}

impl EditorState {
    /// Creates initial editor state for a document.
    #[must_use]
    pub fn new(current_page: Option<NodeId>, document_version: u64) -> Self {
        Self {
            current_page,
            selection: Vec::new(),
            viewport: Viewport::default(),
            active_tool: Tool::Select,
            dirty: false,
            version: 0,
            document_version,
        }
    }
}

/// Event emitted to editor observers after a state or document change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditorEvent {
    /// Document content changed.
    DocumentChanged {
        /// New document revision.
        revision: u64,
        /// Whether the document is dirty.
        dirty: bool,
    },
    /// Selection changed.
    SelectionChanged {
        /// New selection.
        selection: Vec<NodeId>,
    },
    /// Current page changed.
    PageChanged {
        /// New current page.
        page: NodeId,
    },
    /// Active tool changed.
    ToolChanged {
        /// New tool.
        tool: Tool,
    },
    /// Viewport changed.
    ViewportChanged {
        /// New pan.
        pan: Point,
        /// New zoom.
        zoom: f32,
    },
    /// Dirty flag changed.
    DirtyChanged {
        /// New dirty state.
        dirty: bool,
    },
}

/// Serializable editor snapshot combining the graph and editor state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditorSnapshot {
    /// Document snapshot.
    pub document: DocumentSnapshot,
    /// Editor state.
    pub state: EditorState,
}
