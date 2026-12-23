//! Property-editing commands that mutate node appearance and content with undo history.

use std::sync::Arc;

use open_pencil_graph::{
    Color, CornerRadii, DocumentError, InlineObject, ListStyle, NodeId, Paint, Stroke, TextAlign,
    TextOnPath, TextPayload, TextRun, VerticalAlign,
};

use crate::{Editor, EditorError};

impl Editor {
    /// Sets opacity of one node in the `0.0..=1.0` range.
    pub fn set_node_opacity(&mut self, id: NodeId, opacity: f32) -> Result<(), EditorError> {
        validate_opacity(opacity)?;
        self.with_tx("Set opacity", None, |tx| {
            tx.set_opacity(id, opacity)?;
            Ok(((), None))
        })
    }

    /// Sets opacity of every top-level selected node.
    pub fn set_selection_opacity(&mut self, opacity: f32) -> Result<(), EditorError> {
        validate_opacity(opacity)?;
        let ids = self.selected_top_ids();
        if ids.is_empty() {
            return Ok(());
        }
        self.with_tx("Set opacity", None, |tx| {
            for id in &ids {
                if tx.document().contains(*id) {
                    tx.set_opacity(*id, opacity)?;
                }
            }
            Ok(((), None))
        })
    }

    /// Sets opacity of the current selection.
    pub fn set_opacity(&mut self, opacity: f32) -> Result<(), EditorError> {
        self.set_selection_opacity(opacity)
    }

    /// Replaces the fills of one node after validation.
    pub fn set_node_fills(&mut self, id: NodeId, fills: Vec<Paint>) -> Result<(), EditorError> {
        validate_fills(&fills)?;
        self.with_tx("Set fill", None, |tx| {
            tx.set_fills(id, fills)?;
            Ok(((), None))
        })
    }

    /// Sets one solid fill color on a node.
    pub fn set_node_fill(&mut self, id: NodeId, color: Color) -> Result<(), EditorError> {
        validate_color(color, "fill")?;
        self.with_tx("Set fill", None, |tx| {
            tx.set_fills(id, vec![Paint::solid(color)])?;
            Ok(((), None))
        })
    }

    /// Replaces the fills of every top-level selected node.
    pub fn set_selection_fills(&mut self, fills: &[Paint]) -> Result<(), EditorError> {
        validate_fills(fills)?;
        let ids = self.selected_top_ids();
        if ids.is_empty() {
            return Ok(());
        }
        self.with_tx("Set fill", None, |tx| {
            for id in &ids {
                if tx.document().contains(*id) {
                    tx.set_fills(*id, fills.to_vec())?;
                }
            }
            Ok(((), None))
        })
    }

    /// Sets one solid fill color on every top-level selected node.
    pub fn set_selection_fill(&mut self, color: Color) -> Result<(), EditorError> {
        validate_color(color, "fill")?;
        let ids = self.selected_top_ids();
        if ids.is_empty() {
            return Ok(());
        }
        self.with_tx("Set fill", None, |tx| {
            for id in &ids {
                if tx.document().contains(*id) {
                    tx.set_fills(*id, vec![Paint::solid(color)])?;
                }
            }
            Ok(((), None))
        })
    }

    /// Replaces the strokes of one node after validation.
    pub fn set_node_strokes(
        &mut self,
        id: NodeId,
        strokes: Vec<Stroke>,
    ) -> Result<(), EditorError> {
        validate_strokes(&strokes)?;
        self.with_tx("Set stroke", None, |tx| {
            tx.set_strokes(id, strokes)?;
            Ok(((), None))
        })
    }

    /// Sets a single solid stroke on a node.
    pub fn set_node_stroke(
        &mut self,
        id: NodeId,
        color: Color,
        weight: f32,
    ) -> Result<(), EditorError> {
        validate_color(color, "stroke")?;
        validate_stroke_weight(weight)?;
        self.with_tx("Set stroke", None, |tx| {
            tx.set_strokes(id, vec![Stroke::solid(color, weight)])?;
            Ok(((), None))
        })
    }

    /// Replaces the strokes of every top-level selected node.
    pub fn set_selection_strokes(&mut self, strokes: &[Stroke]) -> Result<(), EditorError> {
        validate_strokes(strokes)?;
        let ids = self.selected_top_ids();
        if ids.is_empty() {
            return Ok(());
        }
        self.with_tx("Set stroke", None, |tx| {
            for id in &ids {
                if tx.document().contains(*id) {
                    tx.set_strokes(*id, strokes.to_vec())?;
                }
            }
            Ok(((), None))
        })
    }

    /// Sets a single solid stroke on every top-level selected node.
    pub fn set_selection_stroke(&mut self, color: Color, weight: f32) -> Result<(), EditorError> {
        validate_color(color, "stroke")?;
        validate_stroke_weight(weight)?;
        let ids = self.selected_top_ids();
        if ids.is_empty() {
            return Ok(());
        }
        self.with_tx("Set stroke", None, |tx| {
            for id in &ids {
                if tx.document().contains(*id) {
                    tx.set_strokes(*id, vec![Stroke::solid(color, weight)])?;
                }
            }
            Ok(((), None))
        })
    }

    /// Sets rotation of one node in degrees clockwise.
    pub fn set_node_rotation(&mut self, id: NodeId, degrees: f32) -> Result<(), EditorError> {
        validate_rotation(degrees)?;
        self.with_tx("Set rotation", None, |tx| {
            tx.set_rotation(id, degrees)?;
            Ok(((), None))
        })
    }

    /// Sets rotation of every top-level selected node in degrees clockwise.
    pub fn set_selection_rotation(&mut self, degrees: f32) -> Result<(), EditorError> {
        validate_rotation(degrees)?;
        let ids = self.selected_top_ids();
        if ids.is_empty() {
            return Ok(());
        }
        self.with_tx("Set rotation", None, |tx| {
            for id in &ids {
                if tx.document().contains(*id) {
                    tx.set_rotation(*id, degrees)?;
                }
            }
            Ok(((), None))
        })
    }

    /// Sets a uniform corner radius on one node.
    pub fn set_node_corner_radius(&mut self, id: NodeId, radius: f32) -> Result<(), EditorError> {
        validate_radius(radius)?;
        self.with_tx("Set corner radius", None, |tx| {
            tx.set_corner_radius(id, CornerRadii::uniform(radius))?;
            Ok(((), None))
        })
    }

    /// Sets a uniform corner radius on every top-level selected node.
    pub fn set_selection_corner_radius(&mut self, radius: f32) -> Result<(), EditorError> {
        validate_radius(radius)?;
        let ids = self.selected_top_ids();
        if ids.is_empty() {
            return Ok(());
        }
        self.with_tx("Set corner radius", None, |tx| {
            for id in &ids {
                if tx.document().contains(*id) {
                    tx.set_corner_radius(*id, CornerRadii::uniform(radius))?;
                }
            }
            Ok(((), None))
        })
    }

    /// Replaces the text content of one text-capable node, preserving its style.
    pub fn set_node_text_content(
        &mut self,
        id: NodeId,
        content: impl Into<String>,
    ) -> Result<(), EditorError> {
        let content: String = content.into();
        self.with_tx("Set text", None, |tx| {
            tx.set_text_content(id, content)?;
            Ok(((), None))
        })
    }

    /// Replaces the text content of every top-level selected text-capable node.
    pub fn set_selection_text_content(
        &mut self,
        content: impl Into<String>,
    ) -> Result<(), EditorError> {
        let content: Arc<str> = Arc::from(content.into());
        let ids = self.selected_top_ids();
        if ids.is_empty() {
            return Ok(());
        }
        self.with_tx("Set text", None, |tx| {
            for id in &ids {
                if tx.document().contains(*id) {
                    tx.set_text_content(*id, Arc::clone(&content))?;
                }
            }
            Ok(((), None))
        })
    }

    /// Sets font size and weight of one text-capable node, preserving other fields.
    pub fn set_node_text_style(
        &mut self,
        id: NodeId,
        font_size: f32,
        font_weight: u16,
    ) -> Result<(), EditorError> {
        validate_text_style(font_size, font_weight)?;
        let mut payload = {
            let Some(node) = self.document.get(id) else {
                return Err(DocumentError::NodeNotFound(id).into());
            };
            if !node.kind.supports_text() {
                return Err(DocumentError::UnsupportedForKind {
                    node: id,
                    kind: node.kind,
                    operation: "text",
                }
                .into());
            }
            node.text.as_deref().cloned().unwrap_or_default()
        };
        payload.font_size = font_size;
        payload.font_weight = font_weight;
        self.with_tx("Set text style", None, |tx| {
            tx.set_text(id, payload)?;
            Ok(((), None))
        })
    }

    /// Sets font size and weight of every top-level selected text-capable node.
    pub fn set_selection_text_style(
        &mut self,
        font_size: f32,
        font_weight: u16,
    ) -> Result<(), EditorError> {
        validate_text_style(font_size, font_weight)?;
        let ids = self.selected_top_ids();
        if ids.is_empty() {
            return Ok(());
        }
        self.with_tx("Set text style", None, |tx| {
            for id in &ids {
                if !tx.document().contains(*id) {
                    continue;
                }
                let mut payload = tx
                    .document()
                    .get(*id)
                    .and_then(|node| node.text.as_deref().cloned())
                    .unwrap_or_default();
                payload.font_size = font_size;
                payload.font_weight = font_weight;
                tx.set_text(*id, payload)?;
            }
            Ok(((), None))
        })
    }

    /// Sets the font family of every top-level selected text-capable node.
    pub fn set_selection_text_family(
        &mut self,
        font_family: impl Into<String>,
    ) -> Result<(), EditorError> {
        let font_family = font_family.into();
        if font_family.trim().is_empty() {
            return Err(EditorError::InvalidValue {
                field: "text",
                reason: "font family must not be empty".to_owned(),
            });
        }
        self.update_selection_text("Set text family", |payload| {
            payload.font_family = font_family.trim().into();
        })
    }

    /// Sets italic styling on every top-level selected text-capable node.
    pub fn set_selection_text_italic(&mut self, italic: bool) -> Result<(), EditorError> {
        self.update_selection_text("Set text italic", |payload| {
            payload.italic = italic;
        })
    }

    /// Sets horizontal alignment on every top-level selected text-capable node.
    pub fn set_selection_text_align(&mut self, align: TextAlign) -> Result<(), EditorError> {
        self.update_selection_text("Set text alignment", |payload| {
            payload.align = align;
        })
    }

    /// Sets vertical alignment on every top-level selected text-capable node.
    pub fn set_selection_text_vertical_align(
        &mut self,
        vertical_align: VerticalAlign,
    ) -> Result<(), EditorError> {
        self.update_selection_text("Set text vertical alignment", |payload| {
            payload.vertical_align = vertical_align;
        })
    }

    /// Sets an explicit pixel line height, or `None` for automatic line height.
    pub fn set_selection_text_line_height(
        &mut self,
        line_height: Option<f32>,
    ) -> Result<(), EditorError> {
        if let Some(height) = line_height
            && (!height.is_finite() || height <= 0.0)
        {
            return Err(EditorError::InvalidValue {
                field: "text",
                reason: "line height must be finite and positive".to_owned(),
            });
        }
        self.update_selection_text("Set line height", |payload| {
            payload.line_height = line_height;
        })
    }

    /// Replaces styled runs on one text-capable node.
    pub fn set_node_text_runs(
        &mut self,
        id: NodeId,
        runs: Vec<TextRun>,
    ) -> Result<(), EditorError> {
        self.update_node_text(id, "Set text runs", |payload| payload.runs = runs)
    }

    /// Replaces styled runs on every top-level selected text node.
    pub fn set_selection_text_runs(&mut self, runs: &[TextRun]) -> Result<(), EditorError> {
        let ids = self.selected_top_ids();
        if ids.is_empty() {
            return Ok(());
        }
        self.with_tx("Set text runs", None, |tx| {
            for id in &ids {
                let Some(node) = tx.document().get(*id) else {
                    continue;
                };
                if !node.kind.supports_text() {
                    return Err(DocumentError::UnsupportedForKind {
                        node: *id,
                        kind: node.kind,
                        operation: "text",
                    }
                    .into());
                }
                let mut payload = node.text.as_deref().cloned().unwrap_or_default();
                payload.runs = runs.to_vec();
                tx.set_text(*id, payload)?;
            }
            Ok(((), None))
        })
    }

    /// Sets list formatting on one text-capable node.
    pub fn set_node_text_list(
        &mut self,
        id: NodeId,
        list: Option<ListStyle>,
    ) -> Result<(), EditorError> {
        self.update_node_text(id, "Set text list", |payload| payload.list = list)
    }

    /// Replaces inline objects on one text-capable node.
    pub fn set_node_text_inline_objects(
        &mut self,
        id: NodeId,
        inline_objects: Vec<InlineObject>,
    ) -> Result<(), EditorError> {
        self.update_node_text(id, "Set inline objects", |payload| {
            payload.inline_objects = inline_objects;
        })
    }

    /// Sets path placement on one text-capable node.
    pub fn set_node_text_on_path(
        &mut self,
        id: NodeId,
        on_path: Option<TextOnPath>,
    ) -> Result<(), EditorError> {
        self.update_node_text(id, "Set text on path", |payload| payload.on_path = on_path)
    }

    fn update_node_text(
        &mut self,
        id: NodeId,
        label: &'static str,
        mutate: impl FnOnce(&mut TextPayload),
    ) -> Result<(), EditorError> {
        let mut payload = {
            let Some(node) = self.document.get(id) else {
                return Err(DocumentError::NodeNotFound(id).into());
            };
            if !node.kind.supports_text() {
                return Err(DocumentError::UnsupportedForKind {
                    node: id,
                    kind: node.kind,
                    operation: "text",
                }
                .into());
            }
            node.text.as_deref().cloned().unwrap_or_default()
        };
        let before = payload.clone();
        mutate(&mut payload);
        if payload == before {
            return Ok(());
        }
        self.with_tx(label, None, |tx| {
            tx.set_text(id, payload)?;
            Ok(((), None))
        })
    }

    /// Sets letter spacing in logical pixels on every top-level selected text node.
    pub fn set_selection_text_letter_spacing(
        &mut self,
        letter_spacing: f32,
    ) -> Result<(), EditorError> {
        if !letter_spacing.is_finite() {
            return Err(EditorError::InvalidValue {
                field: "text",
                reason: "letter spacing must be finite".to_owned(),
            });
        }
        self.update_selection_text("Set letter spacing", |payload| {
            payload.letter_spacing = letter_spacing;
        })
    }

    fn update_selection_text(
        &mut self,
        label: &'static str,
        mutate: impl Fn(&mut TextPayload),
    ) -> Result<(), EditorError> {
        let ids = self.selected_top_ids();
        if ids.is_empty() {
            return Ok(());
        }
        self.with_tx(label, None, |tx| {
            for id in &ids {
                if !tx.document().contains(*id) {
                    continue;
                }
                let Some(node) = tx.document().get(*id) else {
                    continue;
                };
                if !node.kind.supports_text() {
                    return Err(DocumentError::UnsupportedForKind {
                        node: *id,
                        kind: node.kind,
                        operation: "text",
                    }
                    .into());
                }
                let mut payload = node.text.as_deref().cloned().unwrap_or_default();
                let before = payload.clone();
                mutate(&mut payload);
                if payload != before {
                    tx.set_text(*id, payload)?;
                }
            }
            Ok(((), None))
        })
    }

    pub(crate) fn selected_top_ids(&self) -> Vec<NodeId> {
        self.top_level_ids(&self.state().selection)
    }
}

fn validate_opacity(opacity: f32) -> Result<(), EditorError> {
    if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
        return Err(EditorError::InvalidValue {
            field: "opacity",
            reason: "opacity must be finite and within 0.0..=1.0".to_owned(),
        });
    }
    Ok(())
}

fn validate_color(color: Color, field: &'static str) -> Result<(), EditorError> {
    if !color.is_finite() {
        return Err(EditorError::InvalidValue {
            field,
            reason: "color channels must be finite".to_owned(),
        });
    }
    Ok(())
}

fn validate_fills(fills: &[Paint]) -> Result<(), EditorError> {
    if !fills.iter().all(Paint::is_valid) {
        return Err(EditorError::InvalidValue {
            field: "fills",
            reason: "paint values must be finite and within valid ranges".to_owned(),
        });
    }
    Ok(())
}

fn validate_strokes(strokes: &[Stroke]) -> Result<(), EditorError> {
    if !strokes.iter().all(Stroke::is_valid) {
        return Err(EditorError::InvalidValue {
            field: "strokes",
            reason: "stroke values must be finite and within valid ranges".to_owned(),
        });
    }
    Ok(())
}

fn validate_stroke_weight(weight: f32) -> Result<(), EditorError> {
    if !weight.is_finite() || weight < 0.0 {
        return Err(EditorError::InvalidValue {
            field: "stroke",
            reason: "stroke weight must be finite and non-negative".to_owned(),
        });
    }
    Ok(())
}

fn validate_rotation(degrees: f32) -> Result<(), EditorError> {
    if !degrees.is_finite() {
        return Err(EditorError::InvalidValue {
            field: "rotation",
            reason: "rotation must be finite".to_owned(),
        });
    }
    Ok(())
}

fn validate_radius(radius: f32) -> Result<(), EditorError> {
    if !radius.is_finite() || radius < 0.0 {
        return Err(EditorError::InvalidValue {
            field: "corner_radius",
            reason: "corner radius must be finite and non-negative".to_owned(),
        });
    }
    Ok(())
}

fn validate_text_style(font_size: f32, font_weight: u16) -> Result<(), EditorError> {
    if !font_size.is_finite() || font_size <= 0.0 {
        return Err(EditorError::InvalidValue {
            field: "text",
            reason: "font size must be finite and positive".to_owned(),
        });
    }
    if !(1..=1000).contains(&font_weight) {
        return Err(EditorError::InvalidValue {
            field: "text",
            reason: "font weight must be within 1..=1000".to_owned(),
        });
    }
    Ok(())
}
