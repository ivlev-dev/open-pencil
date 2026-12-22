//! Serializable document deltas and change sets.

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

use crate::{
    AutoLayout, BlendMode, CornerRadii, Effect, Node, NodeId, Paint, PluginData, SourceMetadata,
    Stroke, TextPayload, Transform,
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
    /// Corner radii.
    CornerRadius(CornerRadii),
    /// Fill paints.
    Fills(Vec<Paint>),
    /// Strokes.
    Strokes(Vec<Stroke>),
    /// Effects.
    Effects(Vec<Effect>),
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
            Self::CornerRadius(value) => node.corner_radius == *value,
            Self::Fills(value) => node.fills == *value,
            Self::Strokes(value) => node.strokes == *value,
            Self::Effects(value) => node.effects == *value,
            Self::Text(value) => node.text == *value,
            Self::Layout(value) => node.layout == *value,
            Self::ClipContent(value) => node.clip_content == *value,
            Self::ComponentId(value) => node.component_id == *value,
            Self::ComponentSetId(value) => node.component_set_id == *value,
            Self::PluginData(value) => node.plugin_data == *value,
            Self::Source(value) => node.source == *value,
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
            Self::CornerRadius(value) => node.corner_radius = *value,
            Self::Fills(value) => node.fills = value.clone(),
            Self::Strokes(value) => node.strokes = value.clone(),
            Self::Effects(value) => node.effects = value.clone(),
            Self::Text(value) => node.text = value.clone(),
            Self::Layout(value) => node.layout = *value,
            Self::ClipContent(value) => node.clip_content = *value,
            Self::ComponentId(value) => node.component_id = *value,
            Self::ComponentSetId(value) => node.component_set_id = *value,
            Self::PluginData(value) => node.plugin_data = value.clone(),
            Self::Source(value) => node.source = value.clone(),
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
            Self::CornerRadius(_) => "corner_radius",
            Self::Fills(_) => "fills",
            Self::Strokes(_) => "strokes",
            Self::Effects(_) => "effects",
            Self::Text(_) => "text",
            Self::Layout(_) => "layout",
            Self::ClipContent(_) => "clip_content",
            Self::ComponentId(_) => "component_id",
            Self::ComponentSetId(_) => "component_set_id",
            Self::PluginData(_) => "plugin_data",
            Self::Source(_) => "source",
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
        let mut nodes = Vec::new();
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
            }
        }
        nodes.sort_unstable();
        nodes.dedup();
        nodes
    }
}
