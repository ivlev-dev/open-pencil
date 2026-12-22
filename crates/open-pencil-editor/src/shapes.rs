//! Shape creation with sensible default fills, strokes, and text payloads.

use open_pencil_graph::{
    Color, CornerRadii, NodeId, NodeKind, Paint, Rect, Stroke, TextPayload, Transform,
};

use crate::{Editor, EditorError};

/// Primary accent used for newly drawn shapes.
fn shape_fill() -> Color {
    Color::from_rgb8(0x60, 0xa5, 0xfa)
}

/// Dark text color used for newly created text nodes.
fn text_fill() -> Color {
    Color::from_rgb8(0x1f, 0x29, 0x37)
}

/// Soft yellow used for sticky notes.
fn sticky_fill() -> Color {
    Color::from_rgb8(0xfd, 0xe6, 0x8a)
}

/// Subtle outline used for frames and section-like containers.
fn container_stroke() -> Stroke {
    Stroke::solid(Color::from_rgb8(0xcb, 0xd5, 0xe1), 1.0)
}

/// Dark stroke used for lines and vectors.
fn line_stroke() -> Stroke {
    Stroke::solid(Color::from_rgb8(0x1f, 0x29, 0x37), 2.0)
}

/// Default fill for a newly created kind, if it has one.
#[must_use]
pub fn default_fill_for_kind(kind: NodeKind) -> Option<Color> {
    match kind {
        NodeKind::Rectangle | NodeKind::Ellipse | NodeKind::Polygon | NodeKind::Star => {
            Some(shape_fill())
        }
        NodeKind::Frame
        | NodeKind::Component
        | NodeKind::ComponentSet
        | NodeKind::Instance
        | NodeKind::Section
        | NodeKind::Slide
        | NodeKind::SlideRow
        | NodeKind::SlideGrid => Some(Color::WHITE),
        NodeKind::Text | NodeKind::Spec => Some(text_fill()),
        NodeKind::Sticky => Some(sticky_fill()),
        NodeKind::ShapeWithText => Some(Color::from_rgb8(0xe2, 0xe8, 0xf0)),
        NodeKind::Canvas
        | NodeKind::Group
        | NodeKind::Line
        | NodeKind::Vector
        | NodeKind::Connector
        | NodeKind::BooleanOperation => None,
    }
}

/// Default stroke for a newly created kind, if it has one.
#[must_use]
pub fn default_stroke_for_kind(kind: NodeKind) -> Option<Stroke> {
    match kind {
        NodeKind::Frame
        | NodeKind::Component
        | NodeKind::ComponentSet
        | NodeKind::Instance
        | NodeKind::Section
        | NodeKind::Slide
        | NodeKind::SlideRow
        | NodeKind::SlideGrid => Some(container_stroke()),
        NodeKind::Line | NodeKind::Vector | NodeKind::Connector => Some(line_stroke()),
        _ => None,
    }
}

/// Default text content for newly created text-capable kinds.
fn default_text_for_kind(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Text => "Text",
        NodeKind::Sticky => "Sticky note",
        NodeKind::ShapeWithText => "Label",
        NodeKind::Spec => "Spec",
        _ => "",
    }
}

impl Editor {
    /// Creates a shape on the current page at a world-space rectangle with default styling.
    pub fn add_shape(&mut self, kind: NodeKind, rect: Rect) -> Result<NodeId, EditorError> {
        let page = self.current_page()?;
        self.add_shape_in(page, kind, rect)
    }

    /// Creates a shape inside `parent` at a parent-relative rectangle with default styling.
    pub fn add_shape_in(
        &mut self,
        parent: NodeId,
        kind: NodeKind,
        rect: Rect,
    ) -> Result<NodeId, EditorError> {
        if kind.is_page() {
            return Err(EditorError::InvalidOperation(
                "cannot create a page as a shape".to_owned(),
            ));
        }
        validate_rect(rect)?;
        self.with_tx("Create shape", None, |tx| {
            let id = tx.create_node(Some(parent), kind, kind.default_name())?;
            tx.set_transform(id, Transform::new(rect.x, rect.y, rect.width, rect.height))?;
            if let Some(fill) = default_fill_for_kind(kind) {
                tx.set_fills(id, vec![Paint::solid(fill)])?;
            }
            if let Some(stroke) = default_stroke_for_kind(kind) {
                tx.set_strokes(id, vec![stroke])?;
            }
            if kind.supports_text() {
                tx.set_text(id, TextPayload::with_content(default_text_for_kind(kind)))?;
            }
            if kind == NodeKind::Sticky {
                tx.set_corner_radius(id, CornerRadii::uniform(4.0))?;
            }
            Ok((id, Some(vec![id])))
        })
    }

    /// Creates a node of `kind` on the current page at the origin with its default size/styling.
    pub fn create_node_with_defaults(&mut self, kind: NodeKind) -> Result<NodeId, EditorError> {
        let size = kind.default_size();
        self.add_shape(kind, Rect::new(0.0, 0.0, size.width, size.height))
    }
}

fn validate_rect(rect: Rect) -> Result<(), EditorError> {
    if !rect.x.is_finite()
        || !rect.y.is_finite()
        || !rect.width.is_finite()
        || !rect.height.is_finite()
        || rect.width < 0.0
        || rect.height < 0.0
    {
        return Err(EditorError::InvalidValue {
            field: "rect",
            reason: "shape rectangle must have finite coordinates and non-negative size".to_owned(),
        });
    }
    Ok(())
}
