//! Components, instances, component sets, source links, and overrides.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

use crate::{
    AutoLayout, BoundVariables, Change, ChangeSet, ComponentPropertyId, ComponentPropertyValue,
    CornerRadii, Document, DocumentError, Effect, ModeId, Node, NodeField, NodeId, NodeKind, Paint,
    Point, Rect, Stroke, TextPayload, Transaction, Transform, VariableCollectionId, VectorNetwork,
};

/// A property override stored on an instance root for one source node.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct InstanceOverride {
    /// Overridden display name.
    #[serde(default)]
    pub name: Option<SmolStr>,
    /// Overridden visibility.
    #[serde(default)]
    pub visible: Option<bool>,
    /// Overridden lock state.
    #[serde(default)]
    pub locked: Option<bool>,
    /// Overridden geometry.
    #[serde(default)]
    pub transform: Option<Transform>,
    /// Overridden opacity.
    #[serde(default)]
    pub opacity: Option<f32>,
    /// Overridden corner radii.
    #[serde(default)]
    pub corner_radius: Option<CornerRadii>,
    /// Overridden fills.
    #[serde(default)]
    pub fills: Option<Vec<Paint>>,
    /// Overridden strokes.
    #[serde(default)]
    pub strokes: Option<Vec<Stroke>>,
    /// Overridden effects.
    #[serde(default)]
    pub effects: Option<Vec<Effect>>,
    /// Overridden vector network.
    #[serde(default)]
    pub vector_network: Option<VectorNetwork>,
    /// Overridden text payload.
    #[serde(default)]
    pub text: Option<Box<TextPayload>>,
    /// Overridden auto layout parameters.
    #[serde(default)]
    pub layout: Option<AutoLayout>,
    /// Overridden clip-content flag.
    #[serde(default)]
    pub clip_content: Option<bool>,
    /// Overridden variable bindings.
    #[serde(default)]
    pub bound_variables: Option<BoundVariables>,
    /// Overridden per-collection variable modes.
    #[serde(default)]
    pub variable_modes: Option<BTreeMap<VariableCollectionId, ModeId>>,
}

impl InstanceOverride {
    /// Returns whether no field is overridden.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.visible.is_none()
            && self.locked.is_none()
            && self.transform.is_none()
            && self.opacity.is_none()
            && self.corner_radius.is_none()
            && self.fills.is_none()
            && self.strokes.is_none()
            && self.effects.is_none()
            && self.vector_network.is_none()
            && self.text.is_none()
            && self.layout.is_none()
            && self.clip_content.is_none()
            && self.bound_variables.is_none()
            && self.variable_modes.is_none()
    }

    /// Returns whether stored values are valid.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.transform.is_none_or(Transform::is_valid)
            && self
                .opacity
                .is_none_or(|opacity| opacity.is_finite() && (0.0..=1.0).contains(&opacity))
            && self.corner_radius.is_none_or(CornerRadii::is_valid)
            && self
                .fills
                .as_ref()
                .is_none_or(|fills| fills.iter().all(Paint::is_valid))
            && self
                .strokes
                .as_ref()
                .is_none_or(|strokes| strokes.iter().all(Stroke::is_valid))
            && self
                .effects
                .as_ref()
                .is_none_or(|effects| effects.iter().all(|effect| effect.is_valid()))
            && self
                .vector_network
                .as_ref()
                .is_none_or(VectorNetwork::is_valid)
            && self.text.as_ref().is_none_or(|text| text.is_valid())
            && self.layout.is_none_or(|layout| layout.is_valid())
    }

    /// Applies overridden fields onto a node.
    pub fn apply_to_node(&self, node: &mut Node) {
        if let Some(name) = &self.name {
            node.name = name.clone();
        }
        if let Some(visible) = self.visible {
            node.visible = visible;
        }
        if let Some(locked) = self.locked {
            node.locked = locked;
        }
        if let Some(transform) = self.transform {
            node.transform = transform;
        }
        if let Some(opacity) = self.opacity {
            node.opacity = opacity;
        }
        if let Some(corner_radius) = self.corner_radius {
            node.corner_radius = corner_radius;
        }
        if let Some(fills) = &self.fills {
            node.fills = fills.clone();
        }
        if let Some(strokes) = &self.strokes {
            node.strokes = strokes.clone();
        }
        if let Some(effects) = &self.effects {
            node.effects = effects.clone();
        }
        if let Some(vector_network) = &self.vector_network {
            node.vector_network = Some(vector_network.clone());
        }
        if let Some(text) = &self.text {
            node.text = Some(text.clone());
        }
        if let Some(layout) = self.layout {
            node.layout = layout;
        }
        if let Some(clip_content) = self.clip_content {
            node.clip_content = clip_content;
        }
        if let Some(bound_variables) = &self.bound_variables {
            node.bound_variables = bound_variables.clone();
        }
        if let Some(variable_modes) = &self.variable_modes {
            node.variable_modes = variable_modes.clone();
        }
    }

    /// Writes one node field into the override.
    pub(crate) fn capture_field(&mut self, field: &NodeField) -> bool {
        match field {
            NodeField::Name(value) => replace_option(&mut self.name, value),
            NodeField::Visible(value) => replace_option(&mut self.visible, value),
            NodeField::Locked(value) => replace_option(&mut self.locked, value),
            NodeField::Transform(value) => replace_option(&mut self.transform, value),
            NodeField::Opacity(value) => replace_option(&mut self.opacity, value),
            NodeField::CornerRadius(value) => replace_option(&mut self.corner_radius, value),
            NodeField::Fills(value) => replace_option(&mut self.fills, value),
            NodeField::Strokes(value) => replace_option(&mut self.strokes, value),
            NodeField::Effects(value) => replace_option(&mut self.effects, value),
            NodeField::VectorNetwork(value) => {
                if self.vector_network.as_ref() == value.as_ref() {
                    false
                } else {
                    self.vector_network = value.clone();
                    true
                }
            }
            NodeField::Text(value) => {
                if self.text.as_deref() == value.as_deref() {
                    return false;
                }
                self.text = value.clone();
                true
            }
            NodeField::Layout(value) => replace_option(&mut self.layout, value),
            NodeField::ClipContent(value) => replace_option(&mut self.clip_content, value),
            NodeField::BoundVariables(value) => replace_option(&mut self.bound_variables, value),
            NodeField::VariableModes(value) => replace_option(&mut self.variable_modes, value),
            NodeField::Kind(_)
            | NodeField::BlendMode(_)
            | NodeField::IsMask(_)
            | NodeField::MaskType(_)
            | NodeField::ComponentId(_)
            | NodeField::ComponentSetId(_)
            | NodeField::SourceId(_)
            | NodeField::InstanceOverrides(_)
            | NodeField::ComponentProperties(_)
            | NodeField::ComponentPropertyValues(_)
            | NodeField::VariantDefinitions(_)
            | NodeField::VariantProperties(_)
            | NodeField::SlotName(_)
            | NodeField::Behaviors(_)
            | NodeField::PluginData(_)
            | NodeField::Source(_) => false,
        }
    }
}

fn replace_option<T: PartialEq + Clone>(slot: &mut Option<T>, value: &T) -> bool {
    if slot.as_ref() == Some(value) {
        return false;
    }
    *slot = Some(value.clone());
    true
}

pub(crate) fn captures_instance_field(field: &NodeField) -> bool {
    !matches!(
        field,
        NodeField::Kind(_)
            | NodeField::BlendMode(_)
            | NodeField::ComponentId(_)
            | NodeField::ComponentSetId(_)
            | NodeField::SourceId(_)
            | NodeField::InstanceOverrides(_)
            | NodeField::PluginData(_)
            | NodeField::Source(_)
    )
}

/// Overrides stored on an instance root, keyed by the source node id in the main component.
pub type InstanceOverrides = BTreeMap<NodeId, InstanceOverride>;

fn copy_root_props_from_component(target: &mut Node, component: &Node, preserve_position: bool) {
    let x = if preserve_position {
        target.transform.x
    } else {
        component.transform.x
    };
    let y = if preserve_position {
        target.transform.y
    } else {
        component.transform.y
    };
    target.name = component.name.clone();
    target.visible = component.visible;
    target.locked = component.locked;
    target.transform = Transform {
        x,
        y,
        width: component.transform.width,
        height: component.transform.height,
        rotation: component.transform.rotation,
    };
    target.opacity = component.opacity;
    target.blend_mode = component.blend_mode;
    target.corner_radius = component.corner_radius;
    target.fills = component.fills.clone();
    target.strokes = component.strokes.clone();
    target.effects = component.effects.clone();
    target.vector_network = component.vector_network.clone();
    target.text = component.text.clone();
    target.layout = component.layout;
    target.clip_content = component.clip_content;
    target.bound_variables = component.bound_variables.clone();
    target.variable_modes = component.variable_modes.clone();
    target.variant_properties = component.variant_properties.clone();
    target.slot_name = component.slot_name.clone();
    target.behaviors = component.behaviors.clone();
}

#[derive(Debug, Clone, Default)]
struct NestedInstanceState {
    overrides: InstanceOverrides,
    property_values: BTreeMap<ComponentPropertyId, ComponentPropertyValue>,
    variant_properties: BTreeMap<SmolStr, SmolStr>,
}

#[derive(Debug, Clone)]
struct SelectionExtent {
    bounds: Rect,
    parent_origin: (f32, f32),
    items: Vec<(NodeId, f32, f32)>,
}

fn top_level_ids(doc: &Document, ids: &[NodeId]) -> Vec<NodeId> {
    let selected: BTreeSet<NodeId> = ids.iter().copied().collect();
    let limit = doc.node_count();
    ids.iter()
        .copied()
        .filter(|id| {
            let mut current = doc.parent(*id);
            let mut steps = 0;
            while let Some(parent) = current {
                if selected.contains(&parent) {
                    return false;
                }
                if steps >= limit {
                    break;
                }
                steps += 1;
                current = doc.parent(parent);
            }
            true
        })
        .collect()
}

impl Document {
    /// Returns whether `component` is referenced by an instance inside its own subtree,
    /// directly or through another component.
    #[must_use]
    pub fn component_reaches(&self, component: NodeId, target: NodeId) -> bool {
        let mut visited = BTreeSet::new();
        self.component_reaches_inner(component, target, &mut visited)
    }

    fn component_reaches_inner(
        &self,
        component: NodeId,
        target: NodeId,
        visited: &mut BTreeSet<NodeId>,
    ) -> bool {
        if component == target {
            return true;
        }
        if !visited.insert(component) {
            return false;
        }
        let Some(node) = self.get(component) else {
            return false;
        };
        if node.kind != NodeKind::Component {
            return false;
        }
        for id in self.subtree_preorder(component) {
            let Some(current) = self.get(id) else {
                continue;
            };
            if current.kind == NodeKind::Instance
                && let Some(referenced) = current.component_id
            {
                if referenced == target {
                    return true;
                }
                if self.component_reaches_inner(referenced, target, visited) {
                    return true;
                }
            }
        }
        false
    }

    /// Returns component ancestors of a placement parent or node.
    fn enclosing_component_roots(&self, mut node: Option<NodeId>) -> Vec<NodeId> {
        let mut roots = Vec::new();
        let mut steps = 0usize;
        while let Some(id) = node {
            if steps > self.node_count() {
                break;
            }
            let Some(current) = self.get(id) else {
                break;
            };
            if current.kind == NodeKind::Component {
                roots.push(id);
            }
            node = current.parent;
            steps += 1;
        }
        roots
    }

    pub(crate) fn has_instance_ancestor(&self, mut node: Option<NodeId>) -> bool {
        let mut steps = 0usize;
        let limit = self.node_count();
        while let Some(id) = node {
            let Some(current) = self.get(id) else {
                return false;
            };
            if current.kind == NodeKind::Instance {
                return true;
            }
            node = current.parent;
            steps += 1;
            if steps > limit {
                break;
            }
        }
        false
    }

    pub(crate) fn check_instance_cycle(
        &self,
        component: NodeId,
        location: Option<NodeId>,
    ) -> Result<(), DocumentError> {
        for root in self.enclosing_component_roots(location) {
            if root == component || self.component_reaches(component, root) {
                return Err(DocumentError::ComponentCycle { component });
            }
        }
        Ok(())
    }

    pub(crate) fn validate_instances(&self) -> Result<(), DocumentError> {
        for node in self.nodes() {
            if let Some(component) = node.component_id {
                if component == node.id {
                    return Err(DocumentError::Invariant {
                        reason: format!("node {} references itself as component", node.id),
                    });
                }
                let Some(target) = self.get(component) else {
                    return Err(DocumentError::Invariant {
                        reason: format!(
                            "node {} references missing component {component}",
                            node.id
                        ),
                    });
                };
                if target.kind != NodeKind::Component {
                    return Err(DocumentError::Invariant {
                        reason: format!(
                            "node {} references {component} of kind {:?} as component",
                            node.id, target.kind
                        ),
                    });
                }
            }
            if let Some(set) = node.component_set_id {
                if set == node.id {
                    return Err(DocumentError::Invariant {
                        reason: format!("node {} references itself as component set", node.id),
                    });
                }
                let Some(target) = self.get(set) else {
                    return Err(DocumentError::Invariant {
                        reason: format!("node {} references missing component set {set}", node.id),
                    });
                };
                if target.kind != NodeKind::ComponentSet {
                    return Err(DocumentError::Invariant {
                        reason: format!(
                            "node {} references {set} of kind {:?} as component set",
                            node.id, target.kind
                        ),
                    });
                }
            }
        }
        let mut edges: BTreeMap<NodeId, BTreeSet<NodeId>> = BTreeMap::new();
        for node in self.nodes().filter(|node| node.kind == NodeKind::Component) {
            let mut refs = BTreeSet::new();
            for id in self.subtree_preorder(node.id).skip(1) {
                if let Some(current) = self.get(id)
                    && current.kind == NodeKind::Instance
                    && let Some(component) = current.component_id
                {
                    refs.insert(component);
                }
            }
            edges.insert(node.id, refs);
        }
        let mut state: BTreeMap<NodeId, u8> = BTreeMap::new();
        for component in edges.keys().copied() {
            if self.component_dfs(component, &edges, &mut state) {
                return Err(DocumentError::Invariant {
                    reason: format!("component reference cycle through {component}"),
                });
            }
        }
        Ok(())
    }

    fn component_dfs(
        &self,
        component: NodeId,
        edges: &BTreeMap<NodeId, BTreeSet<NodeId>>,
        state: &mut BTreeMap<NodeId, u8>,
    ) -> bool {
        match state.get(&component).copied() {
            Some(1) => return true,
            Some(2) => return false,
            _ => {}
        }
        state.insert(component, 1);
        if let Some(refs) = edges.get(&component) {
            for next in refs {
                if self.component_dfs(*next, edges, state) {
                    return true;
                }
            }
        }
        state.insert(component, 2);
        false
    }
}

impl Transaction<'_> {
    fn insert_prepared_child(
        &mut self,
        mut node: Node,
        parent: NodeId,
        index: Option<usize>,
    ) -> Result<NodeId, DocumentError> {
        node.parent = Some(parent);
        node.children.clear();
        let id = self.doc.arena.insert(node);
        let snapshot = self
            .doc
            .arena
            .get(id)
            .ok_or(DocumentError::NodeNotFound(id))?
            .clone();
        let index = {
            let parent_node = self.doc.node_mut(parent)?;
            let target = index.unwrap_or(parent_node.children.len());
            if target > parent_node.children.len() {
                return Err(DocumentError::InvalidChildIndex {
                    parent,
                    index: target,
                    len: parent_node.children.len(),
                });
            }
            parent_node.children.insert(target, id);
            Document::u32_from_usize(target)?
        };
        self.changes.push(Change::Created {
            node: Box::new(snapshot),
            parent: Some(parent),
            index,
        });
        self.mark_component_ancestors_dirty(parent);
        Ok(id)
    }

    fn clone_component_children(
        &mut self,
        source_parent: NodeId,
        target_parent: NodeId,
        overrides: &InstanceOverrides,
        nested: &BTreeMap<NodeId, NestedInstanceState>,
    ) -> Result<(), DocumentError> {
        let source_child_count = self
            .doc
            .get(source_parent)
            .ok_or(DocumentError::NodeNotFound(source_parent))?
            .children
            .len();
        for child_index in 0..source_child_count {
            let source_child = self
                .doc
                .get(source_parent)
                .ok_or(DocumentError::NodeNotFound(source_parent))?
                .children[child_index];
            let mut clone = self
                .doc
                .get(source_child)
                .ok_or(DocumentError::NodeNotFound(source_child))?
                .clone();
            let source_kind = clone.kind;
            let source_source_id = clone.source_id;
            clone.source_id = if source_kind == NodeKind::Instance {
                Some(source_child)
            } else {
                source_source_id.or(Some(source_child))
            };
            if let Some(state) = nested.get(&source_child) {
                clone.instance_overrides = state.overrides.clone();
                clone.component_property_values = state.property_values.clone();
                clone.variant_properties = state.variant_properties.clone();
            }
            let canonical = if source_kind == NodeKind::Instance {
                source_child
            } else {
                source_source_id.unwrap_or(source_child)
            };
            if let Some(override_value) = overrides.get(&canonical) {
                override_value.apply_to_node(&mut clone);
            }
            let new_id = self.insert_prepared_child(clone, target_parent, None)?;
            if source_kind == NodeKind::Instance {
                let child_overrides = self
                    .doc
                    .get(new_id)
                    .map_or_else(InstanceOverrides::new, |node| {
                        node.instance_overrides.clone()
                    });
                self.clone_component_children(source_child, new_id, &child_overrides, nested)?;
            } else {
                self.clone_component_children(source_child, new_id, overrides, nested)?;
            }
        }
        Ok(())
    }

    fn collect_nested_instance_states(
        &self,
        instance_id: NodeId,
    ) -> BTreeMap<NodeId, NestedInstanceState> {
        let mut states = BTreeMap::new();
        for id in self.doc.subtree_preorder(instance_id).skip(1) {
            let Some(node) = self.doc.get(id) else {
                continue;
            };
            if node.kind != NodeKind::Instance {
                continue;
            }
            let Some(source) = node.source_id else {
                continue;
            };
            if node.instance_overrides.is_empty()
                && node.component_property_values.is_empty()
                && node.variant_properties.is_empty()
            {
                continue;
            }
            states.insert(
                source,
                NestedInstanceState {
                    overrides: node.instance_overrides.clone(),
                    property_values: node.component_property_values.clone(),
                    variant_properties: node.variant_properties.clone(),
                },
            );
        }
        states
    }

    fn desired_instance_root(
        &self,
        instance_id: NodeId,
        overrides: &InstanceOverrides,
    ) -> Result<Node, DocumentError> {
        let instance = self
            .doc
            .get(instance_id)
            .ok_or(DocumentError::NodeNotFound(instance_id))?;
        if instance.kind != NodeKind::Instance {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {instance_id} is not an instance"),
            });
        }
        let component_id =
            instance
                .component_id
                .ok_or_else(|| DocumentError::InvalidInstanceOperation {
                    reason: format!("instance {instance_id} has no main component"),
                })?;
        let component =
            self.doc
                .get(component_id)
                .ok_or_else(|| DocumentError::InvalidInstanceOperation {
                    reason: format!("component {component_id} does not exist"),
                })?;
        if component.kind != NodeKind::Component {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {component_id} is not a component"),
            });
        }
        let mut desired = instance.clone();
        desired.kind = NodeKind::Instance;
        desired.component_id = Some(component_id);
        desired.source_id = Some(component_id);
        if desired.instance_overrides != *overrides {
            desired.instance_overrides = overrides.clone();
        }
        copy_root_props_from_component(&mut desired, component, true);
        if let Some(override_value) = overrides.get(&component_id) {
            override_value.apply_to_node(&mut desired);
        }
        Ok(desired)
    }

    fn apply_root_sync_fields(
        &mut self,
        instance_id: NodeId,
        desired: &Node,
    ) -> Result<(), DocumentError> {
        let current = self
            .doc
            .get(instance_id)
            .ok_or(DocumentError::NodeNotFound(instance_id))?;
        let mut changes = Vec::new();
        if current.name != desired.name {
            changes.push((
                NodeField::Name(current.name.clone()),
                NodeField::Name(desired.name.clone()),
            ));
        }
        if current.visible != desired.visible {
            changes.push((
                NodeField::Visible(current.visible),
                NodeField::Visible(desired.visible),
            ));
        }
        if current.locked != desired.locked {
            changes.push((
                NodeField::Locked(current.locked),
                NodeField::Locked(desired.locked),
            ));
        }
        if current.transform != desired.transform {
            changes.push((
                NodeField::Transform(current.transform),
                NodeField::Transform(desired.transform),
            ));
        }
        if current.opacity != desired.opacity {
            changes.push((
                NodeField::Opacity(current.opacity),
                NodeField::Opacity(desired.opacity),
            ));
        }
        if current.blend_mode != desired.blend_mode {
            changes.push((
                NodeField::BlendMode(current.blend_mode),
                NodeField::BlendMode(desired.blend_mode),
            ));
        }
        if current.is_mask != desired.is_mask {
            changes.push((
                NodeField::IsMask(current.is_mask),
                NodeField::IsMask(desired.is_mask),
            ));
        }
        if current.mask_type != desired.mask_type {
            changes.push((
                NodeField::MaskType(current.mask_type),
                NodeField::MaskType(desired.mask_type),
            ));
        }
        if current.corner_radius != desired.corner_radius {
            changes.push((
                NodeField::CornerRadius(current.corner_radius),
                NodeField::CornerRadius(desired.corner_radius),
            ));
        }
        if current.fills != desired.fills {
            changes.push((
                NodeField::Fills(current.fills.clone()),
                NodeField::Fills(desired.fills.clone()),
            ));
        }
        if current.strokes != desired.strokes {
            changes.push((
                NodeField::Strokes(current.strokes.clone()),
                NodeField::Strokes(desired.strokes.clone()),
            ));
        }
        if current.effects != desired.effects {
            changes.push((
                NodeField::Effects(current.effects.clone()),
                NodeField::Effects(desired.effects.clone()),
            ));
        }
        if current.vector_network != desired.vector_network {
            changes.push((
                NodeField::VectorNetwork(current.vector_network.clone()),
                NodeField::VectorNetwork(desired.vector_network.clone()),
            ));
        }
        if current.text != desired.text {
            changes.push((
                NodeField::Text(current.text.clone()),
                NodeField::Text(desired.text.clone()),
            ));
        }
        if current.layout != desired.layout {
            changes.push((
                NodeField::Layout(current.layout),
                NodeField::Layout(desired.layout),
            ));
        }
        if current.clip_content != desired.clip_content {
            changes.push((
                NodeField::ClipContent(current.clip_content),
                NodeField::ClipContent(desired.clip_content),
            ));
        }
        if current.bound_variables != desired.bound_variables {
            changes.push((
                NodeField::BoundVariables(current.bound_variables.clone()),
                NodeField::BoundVariables(desired.bound_variables.clone()),
            ));
        }
        if current.variable_modes != desired.variable_modes {
            changes.push((
                NodeField::VariableModes(current.variable_modes.clone()),
                NodeField::VariableModes(desired.variable_modes.clone()),
            ));
        }
        if current.variant_properties != desired.variant_properties {
            changes.push((
                NodeField::VariantProperties(current.variant_properties.clone()),
                NodeField::VariantProperties(desired.variant_properties.clone()),
            ));
        }
        if current.slot_name != desired.slot_name {
            changes.push((
                NodeField::SlotName(current.slot_name.clone()),
                NodeField::SlotName(desired.slot_name.clone()),
            ));
        }
        if current.behaviors != desired.behaviors {
            changes.push((
                NodeField::Behaviors(current.behaviors.clone()),
                NodeField::Behaviors(desired.behaviors.clone()),
            ));
        }
        for (before, after) in changes {
            after.apply(self.doc.node_mut(instance_id)?);
            self.record_raw_field(instance_id, before, after)?;
        }
        Ok(())
    }

    pub(crate) fn rebuild_instance(&mut self, instance_id: NodeId) -> Result<(), DocumentError> {
        let overrides = self
            .doc
            .get(instance_id)
            .ok_or(DocumentError::NodeNotFound(instance_id))?
            .instance_overrides
            .clone();
        let desired = self.desired_instance_root(instance_id, &overrides)?;
        let component_id =
            desired
                .component_id
                .ok_or_else(|| DocumentError::InvalidInstanceOperation {
                    reason: format!("instance {instance_id} has no main component"),
                })?;
        self.apply_root_sync_fields(instance_id, &desired)?;
        let nested_states = self.collect_nested_instance_states(instance_id);
        let slot_content = self.doc.collect_instance_slot_content(instance_id);
        let temp_parent = self.doc.parent(instance_id);
        if let Some(temp_parent) = temp_parent {
            for entry in &slot_content {
                for root in &entry.roots {
                    if self.doc.contains(*root) && self.doc.parent(*root) != Some(temp_parent) {
                        let index = self.doc.children(temp_parent).map_or(0, <[NodeId]>::len);
                        self.reparent(*root, temp_parent, index)?;
                    }
                }
            }
        }
        let children: Vec<NodeId> = self
            .doc
            .get(instance_id)
            .ok_or(DocumentError::NodeNotFound(instance_id))?
            .children
            .clone();
        for child in children {
            if self.doc.contains(child) {
                self.delete_subtree(child)?;
            }
        }
        self.clone_component_children(component_id, instance_id, &overrides, &nested_states)?;
        if let Some(temp_parent) = temp_parent {
            for entry in &slot_content {
                let slot = self
                    .doc
                    .find_instance_slot(instance_id, entry.slot_name.as_str());
                if let Some(slot_id) = slot {
                    for root in &entry.roots {
                        if self.doc.contains(*root) && self.doc.parent(*root) != Some(slot_id) {
                            let index = self.node(slot_id)?.children.len();
                            self.reparent(*root, slot_id, index)?;
                        }
                    }
                } else {
                    for root in &entry.roots {
                        if self.doc.contains(*root) && self.doc.parent(*root) == Some(temp_parent) {
                            self.delete_subtree(*root)?;
                        }
                    }
                }
            }
        }
        self.apply_instance_component_properties(instance_id)?;
        Ok(())
    }

    /// Creates an instance of a component under `parent` at `position`.
    pub fn create_instance(
        &mut self,
        component_id: NodeId,
        parent: NodeId,
        position: Point,
    ) -> Result<NodeId, DocumentError> {
        if !position.is_finite() {
            return Err(DocumentError::InvalidValue {
                field: "position",
                reason: "instance position must be finite".to_owned(),
            });
        }
        let component = self
            .doc
            .get(component_id)
            .ok_or(DocumentError::NodeNotFound(component_id))?;
        if component.kind != NodeKind::Component {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {component_id} is not a component"),
            });
        }
        let parent_node = self
            .doc
            .get(parent)
            .ok_or(DocumentError::NodeNotFound(parent))?;
        if !parent_node.kind.can_have_children() {
            return Err(DocumentError::NotAContainer {
                node: parent,
                kind: parent_node.kind,
            });
        }
        self.doc.check_instance_cycle(component_id, Some(parent))?;
        let mut root = Node::new(
            NodeId::new(0, 0),
            NodeKind::Instance,
            component.name.clone(),
        );
        copy_root_props_from_component(&mut root, component, false);
        root.transform.x = position.x;
        root.transform.y = position.y;
        root.component_id = Some(component_id);
        root.source_id = Some(component_id);
        root.instance_overrides = InstanceOverrides::new();
        let instance_id = self.insert_prepared_child(root, parent, None)?;
        let no_overrides = InstanceOverrides::new();
        let no_nested = BTreeMap::new();
        self.clone_component_children(component_id, instance_id, &no_overrides, &no_nested)?;
        self.apply_instance_component_properties(instance_id)?;
        Ok(instance_id)
    }

    /// Converts one node in place into a component.
    pub fn mark_as_component(&mut self, id: NodeId) -> Result<(), DocumentError> {
        let (kind, parent) = {
            let node = self.node(id)?;
            (node.kind, node.parent)
        };
        if kind.is_page() {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: "a page cannot be a component".to_owned(),
            });
        }
        if kind == NodeKind::Component {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {id} is already a component"),
            });
        }
        if kind == NodeKind::Instance || kind == NodeKind::ComponentSet {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {id} of kind {kind:?} cannot become a component"),
            });
        }
        if !self.doc.enclosing_component_roots(parent).is_empty()
            || self.doc.has_instance_ancestor(parent)
        {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: "cannot create a component inside an instance".to_owned(),
            });
        }
        self.doc.node_mut(id)?.kind = NodeKind::Component;
        self.record_raw_field(
            id,
            NodeField::Kind(kind),
            NodeField::Kind(NodeKind::Component),
        )
    }

    /// Creates a component from one node (converted in place) or wraps several nodes in a new
    /// component container.
    pub fn create_component_from_ids(&mut self, ids: &[NodeId]) -> Result<NodeId, DocumentError> {
        let mut unique = Vec::with_capacity(ids.len());
        let mut seen = BTreeSet::new();
        for id in ids {
            if !self.doc.contains(*id) {
                return Err(DocumentError::NodeNotFound(*id));
            }
            if self.doc.is_page(*id) {
                return Err(DocumentError::InvalidInstanceOperation {
                    reason: "a page cannot become a component".to_owned(),
                });
            }
            if seen.insert(*id) {
                unique.push(*id);
            }
        }
        if unique.is_empty() {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: "creating a component requires at least one node".to_owned(),
            });
        }
        let top = top_level_ids(self.doc, &unique);
        if top.len() == 1 {
            let id = top[0];
            self.mark_as_component(id)?;
            return Ok(id);
        }
        let first_parent =
            self.doc
                .parent(top[0])
                .ok_or(DocumentError::InvalidInstanceOperation {
                    reason: "cannot create a component from page roots".to_owned(),
                })?;
        let mut common = first_parent;
        while !top
            .iter()
            .all(|id| common == *id || self.doc.is_ancestor(common, *id))
        {
            common =
                self.doc
                    .parent(common)
                    .ok_or_else(|| DocumentError::InvalidInstanceOperation {
                        reason: "cannot combine nodes from different pages".to_owned(),
                    })?;
        }
        if self.doc.is_page(common) {
            // The common parent is the page; that is allowed as the container parent.
        }
        if self.doc.has_instance_ancestor(Some(common)) {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: "cannot create a component inside an instance".to_owned(),
            });
        }
        let extent = self.selection_bounds(&top, common)?;
        let (bounds, parent_origin, ordered) = (extent.bounds, extent.parent_origin, extent.items);
        let component = self.create_node(Some(common), NodeKind::Component, "Component")?;
        let transform = Transform::new(
            bounds.x - parent_origin.0,
            bounds.y - parent_origin.1,
            bounds.width,
            bounds.height,
        );
        let before_transform = self.node(component)?.transform;
        self.doc.node_mut(component)?.transform = transform;
        self.record_raw_field(
            component,
            NodeField::Transform(before_transform),
            NodeField::Transform(transform),
        )?;
        for (id, abs_x, abs_y) in &ordered {
            let index = self.doc.children(component).map_or(0, <[NodeId]>::len);
            self.reparent(*id, component, index)?;
            self.move_to(*id, *abs_x - bounds.x, *abs_y - bounds.y)?;
        }
        Ok(component)
    }

    fn selection_bounds(
        &self,
        ids: &[NodeId],
        common: NodeId,
    ) -> Result<SelectionExtent, DocumentError> {
        let wanted: BTreeSet<NodeId> = ids.iter().copied().collect();
        let ranks: HashMap<NodeId, usize> = self
            .doc
            .subtree_preorder(common)
            .enumerate()
            .filter(|(_, id)| wanted.contains(id))
            .map(|(rank, id)| (id, rank))
            .collect();
        let mut ordered: Vec<NodeId> = ids.to_vec();
        ordered.sort_by_key(|id| ranks.get(id).copied().unwrap_or(usize::MAX));
        let parent_transform = self
            .doc
            .absolute_transform(common)
            .ok_or(DocumentError::NodeNotFound(common))?;
        let mut union: Option<Rect> = None;
        let mut items = Vec::with_capacity(ordered.len());
        for id in ordered {
            let transform = self
                .doc
                .absolute_transform(id)
                .ok_or(DocumentError::NodeNotFound(id))?;
            let rect = transform.bounds();
            union = Some(match union {
                Some(existing) => existing.union(rect),
                None => rect,
            });
            items.push((id, transform.x, transform.y));
        }
        let bounds = union.ok_or(DocumentError::InvalidInstanceOperation {
            reason: "selection has no bounds".to_owned(),
        })?;
        Ok(SelectionExtent {
            bounds,
            parent_origin: (parent_transform.x, parent_transform.y),
            items,
        })
    }

    /// Creates a component set containing the given component nodes.
    pub fn create_component_set_from_ids(
        &mut self,
        ids: &[NodeId],
    ) -> Result<NodeId, DocumentError> {
        let mut unique = Vec::with_capacity(ids.len());
        let mut seen = BTreeSet::new();
        for id in ids {
            let node = self.doc.get(*id).ok_or(DocumentError::NodeNotFound(*id))?;
            if node.kind != NodeKind::Component {
                return Err(DocumentError::InvalidInstanceOperation {
                    reason: format!("node {id} is not a component"),
                });
            }
            if seen.insert(*id) {
                unique.push(*id);
            }
        }
        if unique.is_empty() {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: "creating a component set requires at least one component".to_owned(),
            });
        }
        let top = top_level_ids(self.doc, &unique);
        let first_parent =
            self.doc
                .parent(top[0])
                .ok_or(DocumentError::InvalidInstanceOperation {
                    reason: "cannot create a component set from page roots".to_owned(),
                })?;
        let mut common = first_parent;
        while !top
            .iter()
            .all(|id| common == *id || self.doc.is_ancestor(common, *id))
        {
            common =
                self.doc
                    .parent(common)
                    .ok_or_else(|| DocumentError::InvalidInstanceOperation {
                        reason: "cannot combine components from different pages".to_owned(),
                    })?;
        }
        let extent = self.selection_bounds(&top, common)?;
        let (bounds, parent_origin, ordered) = (extent.bounds, extent.parent_origin, extent.items);
        if self.doc.has_instance_ancestor(Some(common)) {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: "cannot create a component set inside an instance".to_owned(),
            });
        }
        let set_id = self.create_node(Some(common), NodeKind::ComponentSet, "Component Set")?;
        let transform = Transform::new(
            bounds.x - parent_origin.0,
            bounds.y - parent_origin.1,
            bounds.width,
            bounds.height,
        );
        let before_transform = self.node(set_id)?.transform;
        self.doc.node_mut(set_id)?.transform = transform;
        self.record_raw_field(
            set_id,
            NodeField::Transform(before_transform),
            NodeField::Transform(transform),
        )?;
        for (id, abs_x, abs_y) in &ordered {
            let index = self.doc.children(set_id).map_or(0, <[NodeId]>::len);
            self.reparent(*id, set_id, index)?;
            self.move_to(*id, *abs_x - bounds.x, *abs_y - bounds.y)?;
            let before = self.node(*id)?.component_set_id;
            if before != Some(set_id) {
                self.doc.node_mut(*id)?.component_set_id = Some(set_id);
                self.record_raw_field(
                    *id,
                    NodeField::ComponentSetId(before),
                    NodeField::ComponentSetId(Some(set_id)),
                )?;
            }
        }
        self.refresh_component_set_variant_definitions(set_id)?;
        Ok(set_id)
    }

    /// Rebuilds an instance from its main component and reapplies its overrides.
    pub fn sync_instance(&mut self, instance_id: NodeId) -> Result<(), DocumentError> {
        let node = self.node(instance_id)?;
        if node.kind != NodeKind::Instance {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {instance_id} is not an instance"),
            });
        }
        self.rebuild_instance(instance_id)
    }

    /// Clears all overrides of an instance and rebuilds it from its main component.
    pub fn reset_instance_overrides(&mut self, instance_id: NodeId) -> Result<(), DocumentError> {
        if self.node(instance_id)?.kind != NodeKind::Instance {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {instance_id} is not an instance"),
            });
        }
        if !self
            .doc
            .get(instance_id)
            .is_some_and(|node| node.instance_overrides.is_empty())
        {
            let before = self.take_instance_overrides(instance_id)?;
            self.record_raw_field(
                instance_id,
                NodeField::InstanceOverrides(before),
                NodeField::InstanceOverrides(InstanceOverrides::new()),
            )?;
        }
        self.rebuild_instance(instance_id)
    }

    /// Swaps an instance to a different main component and rebuilds its children.
    pub fn swap_instance(
        &mut self,
        instance_id: NodeId,
        new_component_id: NodeId,
    ) -> Result<(), DocumentError> {
        let node = self.node(instance_id)?;
        if node.kind != NodeKind::Instance {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {instance_id} is not an instance"),
            });
        }
        let component_id_before = node.component_id;
        let source_before = node.source_id;
        let component = self
            .doc
            .get(new_component_id)
            .ok_or(DocumentError::NodeNotFound(new_component_id))?;
        if component.kind != NodeKind::Component {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {new_component_id} is not a component"),
            });
        }
        self.doc
            .check_instance_cycle(new_component_id, Some(instance_id))?;
        if component_id_before != Some(new_component_id) {
            self.doc.node_mut(instance_id)?.component_id = Some(new_component_id);
            self.record_raw_field(
                instance_id,
                NodeField::ComponentId(component_id_before),
                NodeField::ComponentId(Some(new_component_id)),
            )?;
        }
        let preserve_source =
            source_before.is_some_and(|source| component_id_before != Some(source));
        if !preserve_source && source_before != Some(new_component_id) {
            self.doc.node_mut(instance_id)?.source_id = Some(new_component_id);
            self.record_raw_field(
                instance_id,
                NodeField::SourceId(source_before),
                NodeField::SourceId(Some(new_component_id)),
            )?;
        }
        if !self
            .doc
            .get(instance_id)
            .is_some_and(|node| node.instance_overrides.is_empty())
        {
            let current_overrides = self.take_instance_overrides(instance_id)?;
            self.record_raw_field(
                instance_id,
                NodeField::InstanceOverrides(current_overrides),
                NodeField::InstanceOverrides(InstanceOverrides::new()),
            )?;
        }
        self.rebuild_instance(instance_id)
    }

    /// Detaches an instance, turning it and its descendants into ordinary nodes.
    pub fn detach_instance(&mut self, instance_id: NodeId) -> Result<(), DocumentError> {
        if self.node(instance_id)?.kind != NodeKind::Instance {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {instance_id} is not an instance"),
            });
        }
        let ids = self.doc.subtree_ids(instance_id);
        for id in ids {
            let (kind, component_id, source_id) = {
                let current = self.doc.get(id).ok_or(DocumentError::NodeNotFound(id))?;
                (current.kind, current.component_id, current.source_id)
            };
            if kind == NodeKind::Instance {
                self.doc.node_mut(id)?.kind = NodeKind::Frame;
                self.record_raw_field(
                    id,
                    NodeField::Kind(NodeKind::Instance),
                    NodeField::Kind(NodeKind::Frame),
                )?;
            }
            if let Some(component) = component_id {
                self.doc.node_mut(id)?.component_id = None;
                self.record_raw_field(
                    id,
                    NodeField::ComponentId(Some(component)),
                    NodeField::ComponentId(None),
                )?;
            }
            if let Some(source) = source_id {
                self.doc.node_mut(id)?.source_id = None;
                self.record_raw_field(
                    id,
                    NodeField::SourceId(Some(source)),
                    NodeField::SourceId(None),
                )?;
            }
            if !self
                .doc
                .get(id)
                .is_some_and(|node| node.instance_overrides.is_empty())
            {
                let before = self.take_instance_overrides(id)?;
                self.record_raw_field(
                    id,
                    NodeField::InstanceOverrides(before),
                    NodeField::InstanceOverrides(InstanceOverrides::new()),
                )?;
            }
        }
        Ok(())
    }

    /// Sets one field override on an instance for a source node.
    pub fn update_instance_override(
        &mut self,
        instance_id: NodeId,
        source: NodeId,
        field: &NodeField,
    ) -> Result<(), DocumentError> {
        if self.node(instance_id)?.kind != NodeKind::Instance {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {instance_id} is not an instance"),
            });
        }
        let before = self.node(instance_id)?.instance_overrides.clone();
        let mut after = before.clone();
        let entry = after.entry(source).or_default();
        if !entry.capture_field(field) || after == before {
            return Ok(());
        }
        self.doc.node_mut(instance_id)?.instance_overrides = after.clone();
        self.record_raw_field(
            instance_id,
            NodeField::InstanceOverrides(before),
            NodeField::InstanceOverrides(after),
        )
    }

    /// Clears all overrides on an instance without rebuilding it.
    pub fn clear_instance_overrides(&mut self, instance_id: NodeId) -> Result<(), DocumentError> {
        if self.node(instance_id)?.kind != NodeKind::Instance {
            return Err(DocumentError::InvalidInstanceOperation {
                reason: format!("node {instance_id} is not an instance"),
            });
        }
        if self
            .doc
            .get(instance_id)
            .is_some_and(|node| node.instance_overrides.is_empty())
        {
            return Ok(());
        }
        let before = self.take_instance_overrides(instance_id)?;
        self.record_raw_field(
            instance_id,
            NodeField::InstanceOverrides(before),
            NodeField::InstanceOverrides(InstanceOverrides::new()),
        )
    }

    fn take_instance_overrides(
        &mut self,
        instance_id: NodeId,
    ) -> Result<InstanceOverrides, DocumentError> {
        let node = self.doc.node_mut(instance_id)?;
        Ok(std::mem::take(&mut node.instance_overrides))
    }
}

impl Document {
    /// Creates an instance and commits the transaction.
    pub fn create_instance(
        &mut self,
        component_id: NodeId,
        parent: NodeId,
        position: Point,
    ) -> Result<(NodeId, ChangeSet), DocumentError> {
        let mut tx = self.transaction();
        let id = tx.create_instance(component_id, parent, position)?;
        let changes = tx.commit()?;
        Ok((id, changes))
    }

    /// Creates a component from nodes and commits the transaction.
    pub fn create_component_from_ids(
        &mut self,
        ids: &[NodeId],
    ) -> Result<(NodeId, ChangeSet), DocumentError> {
        let mut tx = self.transaction();
        let id = tx.create_component_from_ids(ids)?;
        let changes = tx.commit()?;
        Ok((id, changes))
    }

    /// Creates a component set from components and commits the transaction.
    pub fn create_component_set_from_ids(
        &mut self,
        ids: &[NodeId],
    ) -> Result<(NodeId, ChangeSet), DocumentError> {
        let mut tx = self.transaction();
        let id = tx.create_component_set_from_ids(ids)?;
        let changes = tx.commit()?;
        Ok((id, changes))
    }

    /// Syncs an instance from its main component and commits the transaction.
    pub fn sync_instance(&mut self, instance_id: NodeId) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.sync_instance(instance_id)?;
        tx.commit()
    }

    /// Resets an instance's overrides and commits the transaction.
    pub fn reset_instance_overrides(
        &mut self,
        instance_id: NodeId,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.reset_instance_overrides(instance_id)?;
        tx.commit()
    }

    /// Swaps an instance's main component and commits the transaction.
    pub fn swap_instance(
        &mut self,
        instance_id: NodeId,
        new_component_id: NodeId,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.swap_instance(instance_id, new_component_id)?;
        tx.commit()
    }

    /// Detaches an instance and commits the transaction.
    pub fn detach_instance(&mut self, instance_id: NodeId) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.detach_instance(instance_id)?;
        tx.commit()
    }
}
