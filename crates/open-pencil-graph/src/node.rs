//! Node kinds and the node record stored in the document arena.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

use crate::{
    AutoLayout, Behavior, BlendMode, BoundVariables, Color, ComponentPropertyDefinition,
    ComponentPropertyId, ComponentPropertyValue, Effect, InstanceOverride, InstanceOverrides,
    MaskType, ModeId, NodeId, Paint, Point, Size, Stroke, TextPayload, Transform,
    VariableCollectionId, VariantPropertyDefinition, VectorNetwork,
};

/// The kind of a node in the document graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    /// A page canvas; only valid as a document root.
    Canvas,
    /// A frame container.
    Frame,
    /// A group container.
    Group,
    /// A section container for organizing the canvas.
    Section,
    /// A rectangle shape.
    Rectangle,
    /// An ellipse shape.
    Ellipse,
    /// A line.
    Line,
    /// A polygon.
    Polygon,
    /// A star.
    Star,
    /// A vector path.
    Vector,
    /// A text layer.
    Text,
    /// A reusable component definition.
    Component,
    /// A set of component variants.
    ComponentSet,
    /// An instance of a component.
    Instance,
    /// A boolean operation container.
    BooleanOperation,
    /// A connector between nodes.
    Connector,
    /// A sticky note.
    Sticky,
    /// A presentation slide.
    Slide,
    /// A row of slides.
    SlideRow,
    /// A grid of slides.
    SlideGrid,
    /// A spec or annotation layer that carries text.
    Spec,
    /// A shape with an attached text label.
    ShapeWithText,
}

impl NodeKind {
    /// Human-readable default name used when creating a node of this kind.
    #[must_use]
    pub const fn default_name(self) -> &'static str {
        match self {
            Self::Canvas => "Page",
            Self::Frame => "Frame",
            Self::Group => "Group",
            Self::Section => "Section",
            Self::Rectangle => "Rectangle",
            Self::Ellipse => "Ellipse",
            Self::Line => "Line",
            Self::Polygon => "Polygon",
            Self::Star => "Star",
            Self::Vector => "Vector",
            Self::Text => "Text",
            Self::Component => "Component",
            Self::ComponentSet => "Component Set",
            Self::Instance => "Instance",
            Self::BooleanOperation => "Boolean Operation",
            Self::Connector => "Connector",
            Self::Sticky => "Sticky",
            Self::Slide => "Slide",
            Self::SlideRow => "Slide Row",
            Self::SlideGrid => "Slide Grid",
            Self::Spec => "Spec",
            Self::ShapeWithText => "Shape with Text",
        }
    }

    /// Returns whether a node of this kind may contain children.
    #[must_use]
    pub const fn can_have_children(self) -> bool {
        matches!(
            self,
            Self::Canvas
                | Self::Frame
                | Self::Group
                | Self::Section
                | Self::Component
                | Self::ComponentSet
                | Self::Instance
                | Self::BooleanOperation
                | Self::Slide
                | Self::SlideRow
                | Self::SlideGrid
        )
    }

    /// Returns whether the kind carries a text payload.
    #[must_use]
    pub const fn supports_text(self) -> bool {
        matches!(
            self,
            Self::Text | Self::Sticky | Self::ShapeWithText | Self::Spec
        )
    }

    /// Default size for a newly created node of this kind.
    #[must_use]
    pub const fn default_size(self) -> Size {
        match self {
            Self::Canvas => Size::new(0.0, 0.0),
            Self::Text => Size::new(100.0, 24.0),
            Self::Line | Self::Connector => Size::new(100.0, 0.0),
            Self::Sticky => Size::new(160.0, 120.0),
            Self::Slide => Size::new(1280.0, 720.0),
            Self::SlideRow | Self::SlideGrid => Size::new(1280.0, 720.0),
            Self::Section => Size::new(300.0, 200.0),
            Self::Spec => Size::new(320.0, 240.0),
            Self::ShapeWithText => Size::new(160.0, 80.0),
            _ => Size::new(100.0, 100.0),
        }
    }

    /// Returns whether this kind is a page canvas.
    #[must_use]
    pub const fn is_page(self) -> bool {
        matches!(self, Self::Canvas)
    }
}

/// Corner radii for the four corners of a node.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct CornerRadii {
    /// Top-left radius.
    pub top_left: f32,
    /// Top-right radius.
    pub top_right: f32,
    /// Bottom-right radius.
    pub bottom_right: f32,
    /// Bottom-left radius.
    pub bottom_left: f32,
}

impl CornerRadii {
    /// Uniform radius on all corners.
    #[must_use]
    pub const fn uniform(radius: f32) -> Self {
        Self {
            top_left: radius,
            top_right: radius,
            bottom_right: radius,
            bottom_left: radius,
        }
    }

    /// Returns whether all radii are finite and non-negative.
    #[must_use]
    pub fn is_valid(self) -> bool {
        [
            self.top_left,
            self.top_right,
            self.bottom_right,
            self.bottom_left,
        ]
        .iter()
        .all(|radius| radius.is_finite() && *radius >= 0.0)
    }
}

/// A JSON-like value used for plugin data and opaque source metadata.
///
/// The representation is a tagged enum so it round-trips through both `serde_json` and `postcard`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataValue {
    /// Null.
    Null,
    /// Boolean.
    Bool(bool),
    /// Floating-point number.
    Number(f64),
    /// String.
    String(String),
    /// Array.
    Array(Vec<Self>),
    /// Object with stable key order.
    Object(BTreeMap<SmolStr, Self>),
}

/// A map of plugin keys to opaque values.
pub type PluginData = BTreeMap<SmolStr, DataValue>;

/// Opaque source metadata preserved for format round-tripping.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SourceMetadata {
    /// Source format identifier, for example `fig`.
    pub format: SmolStr,
    /// Original identifier in the source format.
    pub external_id: Option<SmolStr>,
    /// Unknown or not-yet-typed source fields.
    pub raw: Option<Box<DataValue>>,
}

/// A node in the document graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    /// Stable identifier of this node.
    pub id: NodeId,
    /// Kind of the node.
    pub kind: NodeKind,
    /// Display name.
    pub name: SmolStr,
    /// Parent node; `None` only for page roots.
    pub parent: Option<NodeId>,
    /// Ordered child identifiers.
    pub children: Vec<NodeId>,
    /// Whether the node is visible.
    pub visible: bool,
    /// Whether the node is locked.
    pub locked: bool,
    /// Geometry relative to the parent.
    pub transform: Transform,
    /// Layer opacity in the `0.0..=1.0` range.
    pub opacity: f32,
    /// Compositing blend mode.
    pub blend_mode: BlendMode,
    /// Whether this layer masks its following siblings.
    #[serde(default)]
    pub is_mask: bool,
    /// How this layer masks its following siblings.
    #[serde(default)]
    pub mask_type: MaskType,
    /// Corner radii.
    pub corner_radius: CornerRadii,
    /// Fill paints.
    pub fills: Vec<Paint>,
    /// Strokes.
    pub strokes: Vec<Stroke>,
    /// Visual effects.
    pub effects: Vec<Effect>,
    /// Vector network geometry for vector nodes.
    #[serde(default)]
    pub vector_network: Option<VectorNetwork>,
    /// Kind-specific text payload.
    pub text: Option<Box<TextPayload>>,
    /// Auto layout parameters.
    pub layout: AutoLayout,
    /// Whether children are clipped to the node bounds.
    pub clip_content: bool,
    /// Main component referenced by an instance.
    pub component_id: Option<NodeId>,
    /// Component set that owns a component.
    pub component_set_id: Option<NodeId>,
    /// Variable bindings keyed by property path such as `opacity` or `fills.0.color`.
    #[serde(default)]
    pub bound_variables: BoundVariables,
    /// Per-collection mode selections applied when resolving this node's bindings.
    #[serde(default)]
    pub variable_modes: BTreeMap<VariableCollectionId, ModeId>,
    /// Source node in the main component for a node cloned into an instance.
    #[serde(default)]
    pub source_id: Option<NodeId>,
    /// Property overrides stored on an instance root, keyed by source node id.
    #[serde(default)]
    pub instance_overrides: InstanceOverrides,
    /// Component property definitions on a component or component set.
    #[serde(default)]
    pub component_properties: Vec<ComponentPropertyDefinition>,
    /// Component property values stored on an instance root.
    #[serde(default)]
    pub component_property_values: BTreeMap<ComponentPropertyId, ComponentPropertyValue>,
    /// Variant property definitions on a component set.
    #[serde(default)]
    pub variant_definitions: Vec<VariantPropertyDefinition>,
    /// Variant property values on a component variant or instance selection.
    #[serde(default)]
    pub variant_properties: BTreeMap<SmolStr, SmolStr>,
    /// Slot name when this container accepts content from instances.
    #[serde(default)]
    pub slot_name: Option<SmolStr>,
    /// Declarative behaviors attached to a component or instance.
    #[serde(default)]
    pub behaviors: Vec<Behavior>,
    /// Plugin-owned opaque data.
    pub plugin_data: PluginData,
    /// Opaque source metadata for round-tripping.
    pub source: Option<Box<SourceMetadata>>,
}

impl Node {
    /// Creates a node with default fields for its kind.
    #[must_use]
    pub fn new(id: NodeId, kind: NodeKind, name: impl Into<SmolStr>) -> Self {
        let size = kind.default_size();
        let text = if kind == NodeKind::Text {
            Some(Box::new(TextPayload::default()))
        } else {
            None
        };
        Self {
            id,
            kind,
            name: name.into(),
            parent: None,
            children: Vec::new(),
            visible: true,
            locked: false,
            transform: Transform::new(0.0, 0.0, size.width, size.height),
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            is_mask: false,
            mask_type: MaskType::Alpha,
            corner_radius: CornerRadii::default(),
            fills: Vec::new(),
            strokes: Vec::new(),
            effects: Vec::new(),
            vector_network: None,
            text,
            layout: AutoLayout::default(),
            clip_content: false,
            component_id: None,
            component_set_id: None,
            bound_variables: BoundVariables::new(),
            variable_modes: BTreeMap::new(),
            source_id: None,
            instance_overrides: InstanceOverrides::new(),
            component_properties: Vec::new(),
            component_property_values: BTreeMap::new(),
            variant_definitions: Vec::new(),
            variant_properties: BTreeMap::new(),
            slot_name: None,
            behaviors: Vec::new(),
            plugin_data: PluginData::new(),
            source: None,
        }
    }

    /// Returns the ordered children slice.
    #[must_use]
    pub fn children(&self) -> &[NodeId] {
        &self.children
    }

    /// Returns whether the node is a page root.
    #[must_use]
    pub fn is_page(&self) -> bool {
        self.kind.is_page() && self.parent.is_none()
    }

    /// Returns whether the scalar fields of the node are within valid ranges.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.transform.is_valid()
            && self.opacity.is_finite()
            && (0.0..=1.0).contains(&self.opacity)
            && self.corner_radius.is_valid()
            && self.fills.iter().all(Paint::is_valid)
            && self.strokes.iter().all(Stroke::is_valid)
            && self.effects.iter().all(|effect| effect.is_valid())
            && self
                .vector_network
                .as_ref()
                .is_none_or(VectorNetwork::is_valid)
            && self.text.as_ref().is_none_or(|text| text.is_valid())
            && self.layout.is_valid()
            && self
                .instance_overrides
                .values()
                .all(InstanceOverride::is_valid)
            && self.behaviors.iter().all(Behavior::is_valid)
    }

    /// Convenience helper to set a solid fill.
    #[must_use]
    pub fn with_solid_fill(mut self, color: Color) -> Self {
        self.fills.push(Paint::solid(color));
        self
    }

    /// Convenience helper to position the node.
    #[must_use]
    pub const fn with_position(mut self, x: f32, y: f32) -> Self {
        self.transform.x = x;
        self.transform.y = y;
        self
    }

    /// Convenience helper to set the node position from a point.
    #[must_use]
    pub fn at(mut self, point: Point) -> Self {
        self.transform.x = point.x;
        self.transform.y = point.y;
        self
    }
}
