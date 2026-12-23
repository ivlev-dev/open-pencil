//! Serializable document deltas and change sets.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

use crate::{
    AutoLayout, Behavior, BlendMode, BoundVariables, ComponentPropertyDefinition,
    ComponentPropertyId, ComponentPropertyValue, CornerRadii, Effect, InstanceOverrides, MaskType,
    ModeId, Node, NodeId, NodeKind, Paint, PluginData, SourceMetadata, Stroke, TextPayload,
    Transform, Variable, VariableCollection, VariableCollectionId, VariantPropertyDefinition,
    VectorNetwork,
};

/// A single mutable field of a node with its value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeField {
    /// Display name.
    Name(SmolStr),
    /// Visibility flag.
    Visible(bool),
    /// Lock flag.
    Locked(bool),
    /// Geometry.
    Transform(Transform),
    /// Layer opacity.
    Opacity(f32),
    /// Blend mode.
    BlendMode(BlendMode),
    /// Mask flag.
    IsMask(bool),
    /// Mask type.
    MaskType(MaskType),
    /// Corner radii.
    CornerRadius(CornerRadii),
    /// Fill paints.
    Fills(Vec<Paint>),
    /// Strokes.
    Strokes(Vec<Stroke>),
    /// Effects.
    Effects(Vec<Effect>),
    /// Vector network geometry.
    VectorNetwork(Option<VectorNetwork>),
    /// Text payload.
    Text(Option<Box<TextPayload>>),
    /// Auto layout parameters.
    Layout(AutoLayout),
    /// Clip content flag.
    ClipContent(bool),
    /// Main component reference.
    ComponentId(Option<NodeId>),
    /// Component set reference.
    ComponentSetId(Option<NodeId>),
    /// Plugin data map.
    PluginData(PluginData),
    /// Source metadata.
    Source(Option<Box<SourceMetadata>>),
    /// Node kind.
    Kind(NodeKind),
    /// Variable bindings of the node.
    BoundVariables(BoundVariables),
    /// Per-collection variable mode selections of the node.
    VariableModes(BTreeMap<VariableCollectionId, ModeId>),
    /// Source node reference for an instance child.
    SourceId(Option<NodeId>),
    /// Overrides stored on an instance root.
    InstanceOverrides(InstanceOverrides),
    /// Component property definitions on a component or component set.
    ComponentProperties(Vec<ComponentPropertyDefinition>),
    /// Component property values stored on an instance root.
    ComponentPropertyValues(BTreeMap<ComponentPropertyId, ComponentPropertyValue>),
    /// Variant property definitions on a component set.
    VariantDefinitions(Vec<VariantPropertyDefinition>),
    /// Variant property values on a component variant or instance selection.
    VariantProperties(BTreeMap<SmolStr, SmolStr>),
    /// Slot name of a container node.
    SlotName(Option<SmolStr>),
    /// Declarative behaviors attached to a component or instance.
    Behaviors(Vec<Behavior>),
}

impl NodeField {
    /// Returns whether the node currently holds this field value.
    #[must_use]
    pub fn matches(&self, node: &Node) -> bool {
        match self {
            Self::Name(value) => node.name == *value,
            Self::Visible(value) => node.visible == *value,
            Self::Locked(value) => node.locked == *value,
            Self::Transform(value) => node.transform == *value,
            Self::Opacity(value) => node.opacity == *value,
            Self::BlendMode(value) => node.blend_mode == *value,
            Self::IsMask(value) => node.is_mask == *value,
            Self::MaskType(value) => node.mask_type == *value,
            Self::CornerRadius(value) => node.corner_radius == *value,
            Self::Fills(value) => node.fills == *value,
            Self::Strokes(value) => node.strokes == *value,
            Self::Effects(value) => node.effects == *value,
            Self::VectorNetwork(value) => node.vector_network == *value,
            Self::Text(value) => node.text == *value,
            Self::Layout(value) => node.layout == *value,
            Self::ClipContent(value) => node.clip_content == *value,
            Self::ComponentId(value) => node.component_id == *value,
            Self::ComponentSetId(value) => node.component_set_id == *value,
            Self::PluginData(value) => node.plugin_data == *value,
            Self::Source(value) => node.source == *value,
            Self::Kind(value) => node.kind == *value,
            Self::BoundVariables(value) => node.bound_variables == *value,
            Self::VariableModes(value) => node.variable_modes == *value,
            Self::SourceId(value) => node.source_id == *value,
            Self::InstanceOverrides(value) => node.instance_overrides == *value,
            Self::ComponentProperties(value) => node.component_properties == *value,
            Self::ComponentPropertyValues(value) => node.component_property_values == *value,
            Self::VariantDefinitions(value) => node.variant_definitions == *value,
            Self::VariantProperties(value) => node.variant_properties == *value,
            Self::SlotName(value) => node.slot_name == *value,
            Self::Behaviors(value) => node.behaviors == *value,
        }
    }

    /// Writes this value into the node.
    pub fn apply(&self, node: &mut Node) {
        match self {
            Self::Name(value) => node.name = value.clone(),
            Self::Visible(value) => node.visible = *value,
            Self::Locked(value) => node.locked = *value,
            Self::Transform(value) => node.transform = *value,
            Self::Opacity(value) => node.opacity = *value,
            Self::BlendMode(value) => node.blend_mode = *value,
            Self::IsMask(value) => node.is_mask = *value,
            Self::MaskType(value) => node.mask_type = *value,
            Self::CornerRadius(value) => node.corner_radius = *value,
            Self::Fills(value) => node.fills = value.clone(),
            Self::Strokes(value) => node.strokes = value.clone(),
            Self::Effects(value) => node.effects = value.clone(),
            Self::VectorNetwork(value) => node.vector_network = value.clone(),
            Self::Text(value) => node.text = value.clone(),
            Self::Layout(value) => node.layout = *value,
            Self::ClipContent(value) => node.clip_content = *value,
            Self::ComponentId(value) => node.component_id = *value,
            Self::ComponentSetId(value) => node.component_set_id = *value,
            Self::PluginData(value) => node.plugin_data = value.clone(),
            Self::Source(value) => node.source = value.clone(),
            Self::Kind(value) => node.kind = *value,
            Self::BoundVariables(value) => node.bound_variables = value.clone(),
            Self::VariableModes(value) => node.variable_modes = value.clone(),
            Self::SourceId(value) => node.source_id = *value,
            Self::InstanceOverrides(value) => node.instance_overrides = value.clone(),
            Self::ComponentProperties(value) => node.component_properties = value.clone(),
            Self::ComponentPropertyValues(value) => node.component_property_values = value.clone(),
            Self::VariantDefinitions(value) => node.variant_definitions = value.clone(),
            Self::VariantProperties(value) => node.variant_properties = value.clone(),
            Self::SlotName(value) => node.slot_name = value.clone(),
            Self::Behaviors(value) => node.behaviors = value.clone(),
        }
    }

    /// Human-readable field name for diagnostics.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Name(_) => "name",
            Self::Visible(_) => "visible",
            Self::Locked(_) => "locked",
            Self::Transform(_) => "transform",
            Self::Opacity(_) => "opacity",
            Self::BlendMode(_) => "blend_mode",
            Self::IsMask(_) => "is_mask",
            Self::MaskType(_) => "mask_type",
            Self::CornerRadius(_) => "corner_radius",
            Self::Fills(_) => "fills",
            Self::Strokes(_) => "strokes",
            Self::Effects(_) => "effects",
            Self::VectorNetwork(_) => "vector_network",
            Self::Text(_) => "text",
            Self::Layout(_) => "layout",
            Self::ClipContent(_) => "clip_content",
            Self::ComponentId(_) => "component_id",
            Self::ComponentSetId(_) => "component_set_id",
            Self::PluginData(_) => "plugin_data",
            Self::Source(_) => "source",
            Self::Kind(_) => "kind",
            Self::BoundVariables(_) => "bound_variables",
            Self::VariableModes(_) => "variable_modes",
            Self::SourceId(_) => "source_id",
            Self::InstanceOverrides(_) => "instance_overrides",
            Self::ComponentProperties(_) => "component_properties",
            Self::ComponentPropertyValues(_) => "component_property_values",
            Self::VariantDefinitions(_) => "variant_definitions",
            Self::VariantProperties(_) => "variant_properties",
            Self::SlotName(_) => "slot_name",
            Self::Behaviors(_) => "behaviors",
        }
    }
}

/// A field update with its before and after values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldChange {
    /// The node that was updated.
    pub node: NodeId,
    /// Value before the change.
    pub before: NodeField,
    /// Value after the change.
    pub after: NodeField,
}

/// A single reversible structural or field change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    /// A node was created as a child of `parent` at `index`.
    ///
    /// `parent == None` means the node is a page root inserted into the document's page list.
    Created {
        /// Snapshot of the created node with empty children.
        node: Box<Node>,
        /// Parent node, or `None` for a page root.
        parent: Option<NodeId>,
        /// Position in the parent's children or the document's pages.
        index: u32,
    },
    /// A subtree was deleted.
    DeletedSubtree {
        /// Identifier of the deleted root.
        root: NodeId,
        /// Parent node, or `None` for a deleted page root.
        parent: Option<NodeId>,
        /// Position of the root in its parent's children or the document's pages.
        index: u32,
        /// Snapshots of all deleted nodes in the subtree.
        nodes: Vec<Node>,
    },
    /// A single node field changed.
    Field(FieldChange),
    /// A node moved to a new parent or position.
    Reparented {
        /// The moved node.
        node: NodeId,
        /// Parent before the move.
        before_parent: NodeId,
        /// Child index before the move.
        before_index: u32,
        /// Parent after the move.
        after_parent: NodeId,
        /// Child index after the move.
        after_index: u32,
    },
    /// A page root moved to a new position in the page list.
    PageReordered {
        /// The moved page root.
        page: NodeId,
        /// Page index before the move.
        before_index: u32,
        /// Page index after the move.
        after_index: u32,
    },
    /// A variable collection was created.
    VariableCollectionCreated {
        /// Snapshot of the created collection.
        collection: Box<VariableCollection>,
    },
    /// A variable collection and its variables were deleted.
    VariableCollectionDeleted {
        /// Snapshot of the deleted collection.
        collection: Box<VariableCollection>,
        /// Snapshots of the variables that belonged to the collection.
        variables: Vec<Variable>,
    },
    /// A variable collection was modified.
    VariableCollectionUpdated {
        /// Collection before the change.
        before: Box<VariableCollection>,
        /// Collection after the change.
        after: Box<VariableCollection>,
    },
    /// A variable was created.
    VariableCreated {
        /// Snapshot of the created variable.
        variable: Box<Variable>,
    },
    /// A variable was deleted.
    VariableDeleted {
        /// Snapshot of the deleted variable.
        variable: Box<Variable>,
    },
    /// A variable was modified.
    VariableUpdated {
        /// Variable before the change.
        before: Box<Variable>,
        /// Variable after the change.
        after: Box<Variable>,
    },
    /// Document-level active variable modes changed.
    ActiveModesChanged {
        /// Active modes before the change.
        before: BTreeMap<VariableCollectionId, ModeId>,
        /// Active modes after the change.
        after: BTreeMap<VariableCollectionId, ModeId>,
    },
}

/// A serializable list of deltas produced by a transaction or by an undo/redo step.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ChangeSet {
    /// Ordered changes that should be applied in sequence.
    pub changes: Vec<Change>,
}

/// Alias used by callers that refer to deltas as patches.
pub type Patch = ChangeSet;

impl ChangeSet {
    /// Creates an empty change set.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            changes: Vec::new(),
        }
    }

    /// Creates a change set from changes.
    #[must_use]
    pub const fn from_changes(changes: Vec<Change>) -> Self {
        Self { changes }
    }

    /// Number of changes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.changes.len()
    }

    /// Whether the change set contains no changes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Iterates over changes in order.
    pub fn iter(&self) -> impl Iterator<Item = &Change> {
        self.changes.iter()
    }

    /// Appends another change set, keeping application order.
    pub fn extend(&mut self, other: Self) {
        self.changes.extend(other.changes);
    }

    /// Returns the unique nodes affected by this change set, sorted by identifier.
    ///
    /// This is the input for index and render cache invalidation in later layers.
    #[must_use]
    pub fn affected_nodes(&self) -> Vec<NodeId> {
        let mut nodes = Vec::with_capacity(self.changes.len().saturating_mul(2));
        for change in &self.changes {
            match change {
                Change::Created { node, parent, .. } => {
                    nodes.push(node.id);
                    if let Some(parent) = parent {
                        nodes.push(*parent);
                    }
                }
                Change::DeletedSubtree {
                    root,
                    parent,
                    nodes: deleted,
                    ..
                } => {
                    nodes.push(*root);
                    if let Some(parent) = parent {
                        nodes.push(*parent);
                    }
                    nodes.extend(deleted.iter().map(|node| node.id));
                }
                Change::Field(field) => nodes.push(field.node),
                Change::Reparented {
                    node,
                    before_parent,
                    after_parent,
                    ..
                } => {
                    nodes.push(*node);
                    nodes.push(*before_parent);
                    nodes.push(*after_parent);
                }
                Change::PageReordered { page, .. } => nodes.push(*page),
                Change::VariableCollectionCreated { .. }
                | Change::VariableCollectionDeleted { .. }
                | Change::VariableCollectionUpdated { .. }
                | Change::VariableCreated { .. }
                | Change::VariableDeleted { .. }
                | Change::VariableUpdated { .. }
                | Change::ActiveModesChanged { .. } => {}
            }
        }
        nodes.sort_unstable();
        nodes.dedup();
        nodes
    }
}
