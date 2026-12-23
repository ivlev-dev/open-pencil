//! Transaction property setters for node fields.

use std::sync::Arc;

use smol_str::SmolStr;

use crate::{
    AutoLayout, BlendMode, CornerRadii, DocumentError, Effect, MaskType, NodeField, NodeId,
    NodeKind, Paint, PluginData, SourceMetadata, Stroke, TextPayload, Transaction, Transform,
};

impl Transaction<'_> {
    /// Renames a node.
    pub fn rename(&mut self, id: NodeId, name: impl Into<SmolStr>) -> Result<(), DocumentError> {
        self.set_name(id, name)
    }

    /// Renames a node.
    pub fn set_name(&mut self, id: NodeId, name: impl Into<SmolStr>) -> Result<(), DocumentError> {
        let name = name.into();
        let before = self.node(id)?.name.clone();
        if before == name {
            return Ok(());
        }
        self.doc.node_mut(id)?.name = name.clone();
        self.record_field(id, NodeField::Name(before), NodeField::Name(name))
    }

    /// Sets node visibility.
    pub fn set_visible(&mut self, id: NodeId, visible: bool) -> Result<(), DocumentError> {
        let before = self.node(id)?.visible;
        if before == visible {
            return Ok(());
        }
        self.doc.node_mut(id)?.visible = visible;
        self.record_field(id, NodeField::Visible(before), NodeField::Visible(visible))
    }

    /// Sets node lock state.
    pub fn set_locked(&mut self, id: NodeId, locked: bool) -> Result<(), DocumentError> {
        let before = self.node(id)?.locked;
        if before == locked {
            return Ok(());
        }
        self.doc.node_mut(id)?.locked = locked;
        self.record_field(id, NodeField::Locked(before), NodeField::Locked(locked))
    }

    /// Sets the full transform after validation.
    pub fn set_transform(&mut self, id: NodeId, transform: Transform) -> Result<(), DocumentError> {
        if !transform.is_valid() {
            return Err(DocumentError::InvalidValue {
                field: "transform",
                reason: "coordinates, size, and rotation must be finite and size non-negative"
                    .to_owned(),
            });
        }
        let before = self.node(id)?.transform;
        if before == transform {
            return Ok(());
        }
        self.doc.node_mut(id)?.transform = transform;
        self.record_field(
            id,
            NodeField::Transform(before),
            NodeField::Transform(transform),
        )
    }

    /// Moves a node by a delta.
    pub fn move_by(&mut self, id: NodeId, dx: f32, dy: f32) -> Result<(), DocumentError> {
        if !dx.is_finite() || !dy.is_finite() {
            return Err(DocumentError::InvalidValue {
                field: "transform",
                reason: "movement delta must be finite".to_owned(),
            });
        }
        let current = self.node(id)?.transform;
        self.set_transform(id, current.translated(dx, dy))
    }

    /// Moves a node to an absolute position relative to its parent.
    pub fn move_to(&mut self, id: NodeId, x: f32, y: f32) -> Result<(), DocumentError> {
        let current = self.node(id)?.transform;
        self.set_transform(id, current.positioned(x, y))
    }

    /// Resizes a node.
    pub fn resize(&mut self, id: NodeId, width: f32, height: f32) -> Result<(), DocumentError> {
        let current = self.node(id)?.transform;
        self.set_transform(id, current.resized(width, height))
    }

    /// Sets node rotation in degrees.
    pub fn set_rotation(&mut self, id: NodeId, rotation: f32) -> Result<(), DocumentError> {
        let current = self.node(id)?.transform;
        self.set_transform(id, current.with_rotation(rotation))
    }

    /// Sets layer opacity.
    pub fn set_opacity(&mut self, id: NodeId, opacity: f32) -> Result<(), DocumentError> {
        if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
            return Err(DocumentError::InvalidValue {
                field: "opacity",
                reason: "opacity must be finite and within 0.0..=1.0".to_owned(),
            });
        }
        let before = self.node(id)?.opacity;
        if before == opacity {
            return Ok(());
        }
        self.doc.node_mut(id)?.opacity = opacity;
        self.record_field(id, NodeField::Opacity(before), NodeField::Opacity(opacity))
    }

    /// Sets the blend mode.
    pub fn set_blend_mode(&mut self, id: NodeId, mode: BlendMode) -> Result<(), DocumentError> {
        let before = self.node(id)?.blend_mode;
        if before == mode {
            return Ok(());
        }
        self.doc.node_mut(id)?.blend_mode = mode;
        self.record_field(id, NodeField::BlendMode(before), NodeField::BlendMode(mode))
    }

    /// Sets whether the node masks its following siblings.
    pub fn set_is_mask(&mut self, id: NodeId, is_mask: bool) -> Result<(), DocumentError> {
        let before = self.node(id)?.is_mask;
        if before == is_mask {
            return Ok(());
        }
        self.doc.node_mut(id)?.is_mask = is_mask;
        self.record_field(id, NodeField::IsMask(before), NodeField::IsMask(is_mask))
    }

    /// Sets how the node masks its following siblings.
    pub fn set_mask_type(&mut self, id: NodeId, mask_type: MaskType) -> Result<(), DocumentError> {
        let before = self.node(id)?.mask_type;
        if before == mask_type {
            return Ok(());
        }
        self.doc.node_mut(id)?.mask_type = mask_type;
        self.record_field(
            id,
            NodeField::MaskType(before),
            NodeField::MaskType(mask_type),
        )
    }

    /// Sets corner radii.
    pub fn set_corner_radius(
        &mut self,
        id: NodeId,
        radius: CornerRadii,
    ) -> Result<(), DocumentError> {
        if !radius.is_valid() {
            return Err(DocumentError::InvalidValue {
                field: "corner_radius",
                reason: "radii must be finite and non-negative".to_owned(),
            });
        }
        let before = self.node(id)?.corner_radius;
        if before == radius {
            return Ok(());
        }
        self.doc.node_mut(id)?.corner_radius = radius;
        self.record_field(
            id,
            NodeField::CornerRadius(before),
            NodeField::CornerRadius(radius),
        )
    }

    /// Replaces fills.
    pub fn set_fills(&mut self, id: NodeId, fills: Vec<Paint>) -> Result<(), DocumentError> {
        if !fills.iter().all(Paint::is_valid) {
            return Err(DocumentError::InvalidValue {
                field: "fills",
                reason: "paint values must be finite and within valid ranges".to_owned(),
            });
        }
        let (before, after) = {
            let node = self.doc.node_mut(id)?;
            if node.fills == fills {
                return Ok(());
            }
            let before = std::mem::replace(&mut node.fills, fills);
            let after = node.fills.clone();
            (before, after)
        };
        self.record_field(id, NodeField::Fills(before), NodeField::Fills(after))
    }

    /// Replaces strokes.
    pub fn set_strokes(&mut self, id: NodeId, strokes: Vec<Stroke>) -> Result<(), DocumentError> {
        if !strokes.iter().all(Stroke::is_valid) {
            return Err(DocumentError::InvalidValue {
                field: "strokes",
                reason: "stroke values must be finite and within valid ranges".to_owned(),
            });
        }
        let (before, after) = {
            let node = self.doc.node_mut(id)?;
            if node.strokes == strokes {
                return Ok(());
            }
            let before = std::mem::replace(&mut node.strokes, strokes);
            let after = node.strokes.clone();
            (before, after)
        };
        self.record_field(id, NodeField::Strokes(before), NodeField::Strokes(after))
    }

    /// Replaces effects.
    pub fn set_effects(&mut self, id: NodeId, effects: Vec<Effect>) -> Result<(), DocumentError> {
        if !effects.iter().all(|effect| effect.is_valid()) {
            return Err(DocumentError::InvalidValue {
                field: "effects",
                reason: "effect values must be finite and within valid ranges".to_owned(),
            });
        }
        let (before, after) = {
            let node = self.doc.node_mut(id)?;
            if node.effects == effects {
                return Ok(());
            }
            let before = std::mem::replace(&mut node.effects, effects);
            let after = node.effects.clone();
            (before, after)
        };
        self.record_field(id, NodeField::Effects(before), NodeField::Effects(after))
    }

    /// Sets the text payload on a text-capable node.
    pub fn set_text(&mut self, id: NodeId, text: TextPayload) -> Result<(), DocumentError> {
        if !text.is_valid() {
            return Err(DocumentError::InvalidValue {
                field: "text",
                reason: "font size and weight must be valid".to_owned(),
            });
        }
        let kind = self.node(id)?.kind;
        if !kind.supports_text() {
            return Err(DocumentError::UnsupportedForKind {
                node: id,
                kind,
                operation: "text",
            });
        }
        if self.node(id)?.text.as_deref() == Some(&text) {
            return Ok(());
        }
        let (before, after) = {
            let node = self.doc.node_mut(id)?;
            let before = node.text.take();
            node.text = Some(Box::new(text));
            let after = node.text.clone();
            (before, after)
        };
        self.record_field(id, NodeField::Text(before), NodeField::Text(after))
    }

    /// Replaces the content of a text-capable node while preserving its style.
    pub fn set_text_content(
        &mut self,
        id: NodeId,
        content: impl Into<Arc<str>>,
    ) -> Result<(), DocumentError> {
        let kind = self.node(id)?.kind;
        if !kind.supports_text() {
            return Err(DocumentError::UnsupportedForKind {
                node: id,
                kind,
                operation: "text",
            });
        }
        let mut payload = self.node(id)?.text.as_deref().cloned().unwrap_or_default();
        payload.content = content.into();
        if !payload.is_valid() {
            return Err(DocumentError::InvalidValue {
                field: "text",
                reason: "font size and weight must be valid".to_owned(),
            });
        }
        if self.node(id)?.text.as_deref() == Some(&payload) {
            return Ok(());
        }
        let (before, after) = {
            let node = self.doc.node_mut(id)?;
            let before = node.text.take();
            node.text = Some(Box::new(payload));
            let after = node.text.clone();
            (before, after)
        };
        self.record_field(id, NodeField::Text(before), NodeField::Text(after))
    }

    /// Sets auto layout parameters.
    pub fn set_layout(&mut self, id: NodeId, layout: AutoLayout) -> Result<(), DocumentError> {
        if !layout.is_valid() {
            return Err(DocumentError::InvalidValue {
                field: "layout",
                reason: "gaps and padding must be finite and non-negative".to_owned(),
            });
        }
        let before = self.node(id)?.layout;
        if before == layout {
            return Ok(());
        }
        self.doc.node_mut(id)?.layout = layout;
        self.record_field(id, NodeField::Layout(before), NodeField::Layout(layout))
    }

    /// Sets whether children are clipped to the node bounds.
    pub fn set_clip_content(&mut self, id: NodeId, clip: bool) -> Result<(), DocumentError> {
        let before = self.node(id)?.clip_content;
        if before == clip {
            return Ok(());
        }
        self.doc.node_mut(id)?.clip_content = clip;
        self.record_field(
            id,
            NodeField::ClipContent(before),
            NodeField::ClipContent(clip),
        )
    }

    /// Sets the main component reference of an instance.
    pub fn set_component_id(
        &mut self,
        id: NodeId,
        component: Option<NodeId>,
    ) -> Result<(), DocumentError> {
        if let Some(component_id) = component {
            if component_id == id {
                return Err(DocumentError::InvalidValue {
                    field: "component_id",
                    reason: "a node cannot reference itself as a component".to_owned(),
                });
            }
            let target = self.node(component_id)?;
            if target.kind != NodeKind::Component {
                return Err(DocumentError::UnsupportedForKind {
                    node: component_id,
                    kind: target.kind,
                    operation: "component reference",
                });
            }
            self.doc.check_instance_cycle(component_id, Some(id))?;
        }
        let before = self.node(id)?.component_id;
        if before == component {
            return Ok(());
        }
        self.doc.node_mut(id)?.component_id = component;
        self.record_field(
            id,
            NodeField::ComponentId(before),
            NodeField::ComponentId(component),
        )
    }

    /// Sets the component set reference of a component.
    pub fn set_component_set_id(
        &mut self,
        id: NodeId,
        component_set: Option<NodeId>,
    ) -> Result<(), DocumentError> {
        if let Some(set_id) = component_set {
            if set_id == id {
                return Err(DocumentError::InvalidValue {
                    field: "component_set_id",
                    reason: "a node cannot reference itself as a component set".to_owned(),
                });
            }
            let target = self.node(set_id)?;
            if target.kind != NodeKind::ComponentSet {
                return Err(DocumentError::UnsupportedForKind {
                    node: set_id,
                    kind: target.kind,
                    operation: "component set reference",
                });
            }
        }
        let before = self.node(id)?.component_set_id;
        if before == component_set {
            return Ok(());
        }
        self.doc.node_mut(id)?.component_set_id = component_set;
        self.record_field(
            id,
            NodeField::ComponentSetId(before),
            NodeField::ComponentSetId(component_set),
        )
    }

    /// Replaces the plugin data map.
    pub fn set_plugin_data(&mut self, id: NodeId, data: PluginData) -> Result<(), DocumentError> {
        let (before, after) = {
            let node = self.doc.node_mut(id)?;
            if node.plugin_data == data {
                return Ok(());
            }
            let before = std::mem::replace(&mut node.plugin_data, data);
            let after = node.plugin_data.clone();
            (before, after)
        };
        self.record_field(
            id,
            NodeField::PluginData(before),
            NodeField::PluginData(after),
        )
    }

    /// Sets one plugin data key.
    pub fn set_plugin_value(
        &mut self,
        id: NodeId,
        key: impl Into<SmolStr>,
        value: crate::DataValue,
    ) -> Result<(), DocumentError> {
        let key = key.into();
        if self.node(id)?.plugin_data.get(&key) == Some(&value) {
            return Ok(());
        }
        let (before, after) = {
            let node = self.doc.node_mut(id)?;
            let before = node.plugin_data.clone();
            node.plugin_data.insert(key, value);
            let after = node.plugin_data.clone();
            (before, after)
        };
        self.record_field(
            id,
            NodeField::PluginData(before),
            NodeField::PluginData(after),
        )
    }

    /// Removes one plugin data key.
    pub fn remove_plugin_value(&mut self, id: NodeId, key: &str) -> Result<(), DocumentError> {
        if !self.node(id)?.plugin_data.contains_key(key) {
            return Ok(());
        }
        let (before, after) = {
            let node = self.doc.node_mut(id)?;
            let before = node.plugin_data.clone();
            let key = SmolStr::new(key);
            node.plugin_data.remove(&key);
            let after = node.plugin_data.clone();
            (before, after)
        };
        self.record_field(
            id,
            NodeField::PluginData(before),
            NodeField::PluginData(after),
        )
    }

    /// Replaces opaque source metadata.
    pub fn set_source(
        &mut self,
        id: NodeId,
        source: Option<SourceMetadata>,
    ) -> Result<(), DocumentError> {
        let (before, after) = {
            let node = self.doc.node_mut(id)?;
            let same = match (&node.source, &source) {
                (Some(current), Some(next)) => current.as_ref() == next,
                (None, None) => true,
                _ => false,
            };
            if same {
                return Ok(());
            }
            let before = node.source.take();
            node.source = source.map(Box::new);
            let after = node.source.clone();
            (before, after)
        };
        self.record_field(id, NodeField::Source(before), NodeField::Source(after))
    }
}
