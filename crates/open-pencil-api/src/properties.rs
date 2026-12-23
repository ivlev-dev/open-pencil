//! Node appearance and text property commands.

use open_pencil_graph::{Color, NodeId, Paint, Stroke};
use serde::{Deserialize, Serialize};

use crate::{ApiError, OpenPencilApi};

/// Font size and weight applied together to a text-capable node.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    /// Font size in logical pixels.
    pub font_size: f32,
    /// Font weight in `1..=1000`.
    pub font_weight: u16,
}

impl TextStyle {
    /// Creates a text style.
    #[must_use]
    pub const fn new(font_size: f32, font_weight: u16) -> Self {
        Self {
            font_size,
            font_weight,
        }
    }
}

impl OpenPencilApi {
    /// Sets one node's opacity in `0.0..=1.0`.
    pub fn set_opacity(&mut self, id: NodeId, opacity: f32) -> Result<(), ApiError> {
        Ok(self.editor.set_node_opacity(id, opacity)?)
    }

    /// Replaces one node's fills.
    pub fn set_fills(&mut self, id: NodeId, fills: Vec<Paint>) -> Result<(), ApiError> {
        Ok(self.editor.set_node_fills(id, fills)?)
    }

    /// Sets one solid fill color on a node.
    pub fn set_fill(&mut self, id: NodeId, color: Color) -> Result<(), ApiError> {
        Ok(self.editor.set_node_fill(id, color)?)
    }

    /// Replaces one node's strokes.
    pub fn set_strokes(&mut self, id: NodeId, strokes: Vec<Stroke>) -> Result<(), ApiError> {
        Ok(self.editor.set_node_strokes(id, strokes)?)
    }

    /// Sets one solid stroke on a node.
    pub fn set_stroke(&mut self, id: NodeId, color: Color, weight: f32) -> Result<(), ApiError> {
        Ok(self.editor.set_node_stroke(id, color, weight)?)
    }

    /// Sets one node's rotation in degrees clockwise.
    pub fn set_rotation(&mut self, id: NodeId, degrees: f32) -> Result<(), ApiError> {
        Ok(self.editor.set_node_rotation(id, degrees)?)
    }

    /// Sets one node's uniform corner radius.
    pub fn set_corner_radius(&mut self, id: NodeId, radius: f32) -> Result<(), ApiError> {
        Ok(self.editor.set_node_corner_radius(id, radius)?)
    }

    /// Sets one node's visibility.
    pub fn set_visible(&mut self, id: NodeId, visible: bool) -> Result<(), ApiError> {
        Ok(self.editor.set_node_visible(id, visible)?)
    }

    /// Sets one node's lock state.
    pub fn set_locked(&mut self, id: NodeId, locked: bool) -> Result<(), ApiError> {
        Ok(self.editor.set_node_locked(id, locked)?)
    }

    /// Replaces one text-capable node's content.
    pub fn set_text_content(
        &mut self,
        id: NodeId,
        content: impl Into<String>,
    ) -> Result<(), ApiError> {
        Ok(self.editor.set_node_text_content(id, content.into())?)
    }

    /// Sets one text-capable node's font size and weight.
    pub fn set_text_style(&mut self, id: NodeId, style: TextStyle) -> Result<(), ApiError> {
        Ok(self
            .editor
            .set_node_text_style(id, style.font_size, style.font_weight)?)
    }

    /// Sets the opacity of every top-level selected node.
    pub fn set_selection_opacity(&mut self, opacity: f32) -> Result<(), ApiError> {
        Ok(self.editor.set_selection_opacity(opacity)?)
    }

    /// Sets one solid fill on every top-level selected node.
    pub fn set_selection_fill(&mut self, color: Color) -> Result<(), ApiError> {
        Ok(self.editor.set_selection_fill(color)?)
    }

    /// Sets one solid stroke on every top-level selected node.
    pub fn set_selection_stroke(&mut self, color: Color, weight: f32) -> Result<(), ApiError> {
        Ok(self.editor.set_selection_stroke(color, weight)?)
    }
}
