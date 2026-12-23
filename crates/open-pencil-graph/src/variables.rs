//! Variables, collections, modes, aliases, bindings, and resolution.
//!
//! Variables live in document-level tables beside the node arena. Nodes refer to them through
//! [`Node::bound_variables`](crate::Node::bound_variables) keys such as `"opacity"`,
//! `"fills.0.color"`, or `"cornerRadius"`, and may select collection modes through
//! [`Node::variable_modes`](crate::Node::variable_modes).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

use crate::{Color, CornerRadii, Document, DocumentError, NodeId, Paint, PaintKind, Stroke};

/// Identifier of a variable.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct VariableId(SmolStr);

impl VariableId {
    /// Creates an identifier from a string-like value.
    #[must_use]
    pub fn new(id: impl Into<SmolStr>) -> Self {
        Self(id.into())
    }

    /// Returns the identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for VariableId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for VariableId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

/// Identifier of a variable collection.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct VariableCollectionId(SmolStr);

impl VariableCollectionId {
    /// Creates an identifier from a string-like value.
    #[must_use]
    pub fn new(id: impl Into<SmolStr>) -> Self {
        Self(id.into())
    }

    /// Returns the identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for VariableCollectionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for VariableCollectionId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

/// Identifier of a mode within a variable collection.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ModeId(SmolStr);

impl ModeId {
    /// Creates an identifier from a string-like value.
    #[must_use]
    pub fn new(id: impl Into<SmolStr>) -> Self {
        Self(id.into())
    }

    /// Returns the identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ModeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for ModeId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

/// The value type of a variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VariableType {
    /// A color value.
    Color,
    /// A floating-point number.
    Float,
    /// A string value.
    String,
    /// A boolean value.
    Boolean,
}

impl VariableType {
    /// The default value used when a variable is created.
    #[must_use]
    pub fn default_value(self) -> VariableValue {
        match self {
            Self::Color => VariableValue::Color(Color::BLACK),
            Self::Float => VariableValue::Float(0.0),
            Self::String => VariableValue::String(SmolStr::default()),
            Self::Boolean => VariableValue::Boolean(false),
        }
    }
}

/// An alias pointing at another variable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariableAlias {
    /// The target variable.
    pub variable_id: VariableId,
}

/// A variable value for one mode, or an alias to another variable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum VariableValue {
    /// A color.
    Color(Color),
    /// A number.
    Float(f32),
    /// A string.
    String(SmolStr),
    /// A boolean.
    Boolean(bool),
    /// A reference to another variable.
    Alias(VariableAlias),
}

impl VariableValue {
    /// Returns whether the value matches the declared variable type.
    #[must_use]
    pub fn matches_type(&self, variable_type: VariableType) -> bool {
        match (self, variable_type) {
            (Self::Alias(_), _) => true,
            (Self::Color(color), VariableType::Color) => color.is_finite(),
            (Self::Float(value), VariableType::Float) => value.is_finite(),
            (Self::String(_), VariableType::String) | (Self::Boolean(_), VariableType::Boolean) => {
                true
            }
            _ => false,
        }
    }

    /// Returns the alias target when this value is an alias.
    #[must_use]
    pub const fn alias_target(&self) -> Option<&VariableId> {
        match self {
            Self::Alias(alias) => Some(&alias.variable_id),
            _ => None,
        }
    }

    /// Returns whether the value is an alias.
    #[must_use]
    pub const fn is_alias(&self) -> bool {
        matches!(self, Self::Alias(_))
    }
}

/// One mode of a variable collection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariableMode {
    /// Stable mode identifier.
    pub id: ModeId,
    /// Display name.
    pub name: SmolStr,
}

/// A named group of variables with one or more modes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariableCollection {
    /// Stable collection identifier.
    pub id: VariableCollectionId,
    /// Display name.
    pub name: SmolStr,
    /// Modes of this collection; never empty.
    pub modes: Vec<VariableMode>,
    /// Mode used when no explicit or active mode applies.
    pub default_mode: ModeId,
    /// Whether the collection comes from a remote library.
    #[serde(default)]
    pub remote: bool,
    /// Whether the collection is hidden in pickers.
    #[serde(default)]
    pub hidden: bool,
}

impl VariableCollection {
    /// Returns whether the collection contains a mode.
    #[must_use]
    pub fn contains_mode(&self, mode: &ModeId) -> bool {
        self.modes.iter().any(|candidate| candidate.id == *mode)
    }

    /// Returns a mode by identifier.
    #[must_use]
    pub fn mode(&self, mode: &ModeId) -> Option<&VariableMode> {
        self.modes.iter().find(|candidate| candidate.id == *mode)
    }

    /// Returns a mode's display name.
    #[must_use]
    pub fn mode_name(&self, mode: &ModeId) -> Option<&str> {
        self.mode(mode).map(|candidate| candidate.name.as_str())
    }
}

/// A document variable with a value in each collection mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Variable {
    /// Stable variable identifier.
    pub id: VariableId,
    /// Collection that owns the variable.
    pub collection_id: VariableCollectionId,
    /// Display name.
    pub name: SmolStr,
    /// Declared value type.
    #[serde(rename = "type", alias = "variable_type")]
    pub variable_type: VariableType,
    /// Values keyed by mode identifier.
    #[serde(default)]
    pub values_by_mode: BTreeMap<ModeId, VariableValue>,
    /// Optional description.
    #[serde(default)]
    pub description: SmolStr,
    /// Whether the variable is hidden in pickers.
    #[serde(default)]
    pub hidden: bool,
    /// Whether the variable comes from a remote library.
    #[serde(default)]
    pub remote: bool,
}

/// A binding from a node property to a variable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VariableBinding {
    /// Bound variable.
    pub variable_id: VariableId,
    /// Optional fallback used when the variable cannot be resolved.
    #[serde(default)]
    pub fallback: Option<VariableValue>,
}

/// Map from node property keys to bound variables.
pub type BoundVariables = BTreeMap<SmolStr, VariableId>;

/// Resolved node appearance after applying variable bindings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedNodeState {
    /// Resolved fills.
    pub fills: Vec<Paint>,
    /// Resolved strokes.
    pub strokes: Vec<Stroke>,
    /// Resolved layer opacity.
    pub opacity: f32,
    /// Resolved corner radii.
    pub corner_radius: CornerRadii,
    /// Resolved visibility.
    pub visible: bool,
    /// Resolved rotation in degrees.
    pub rotation: f32,
    /// Resolved width.
    pub width: f32,
    /// Resolved height.
    pub height: f32,
}

/// Binding key for node opacity.
pub const BINDING_OPACITY: &str = "opacity";
/// Binding key for node visibility.
pub const BINDING_VISIBLE: &str = "visible";
/// Binding key for uniform node corner radius.
pub const BINDING_CORNER_RADIUS: &str = "cornerRadius";
/// Binding key for node rotation.
pub const BINDING_ROTATION: &str = "rotation";
/// Binding key for node width.
pub const BINDING_WIDTH: &str = "width";
/// Binding key for node height.
pub const BINDING_HEIGHT: &str = "height";

/// Returns the binding key for a fill color (`fills.<index>.color`).
#[must_use]
pub fn fill_color_key(index: usize) -> String {
    format!("fills.{index}.color")
}

/// Returns the binding key for a fill opacity (`fills.<index>.opacity`).
#[must_use]
pub fn fill_opacity_key(index: usize) -> String {
    format!("fills.{index}.opacity")
}

/// Returns the binding key for a stroke color (`strokes.<index>.color`).
#[must_use]
pub fn stroke_color_key(index: usize) -> String {
    format!("strokes.{index}.color")
}

/// Returns the binding key for a stroke weight (`strokes.<index>.weight`).
#[must_use]
pub fn stroke_weight_key(index: usize) -> String {
    format!("strokes.{index}.weight")
}

/// Returns the expected variable type for a known binding key, or `None` for custom keys.
#[must_use]
pub fn binding_key_type(key: &str) -> Option<VariableType> {
    if key == BINDING_VISIBLE || key.ends_with(".visible") {
        return Some(VariableType::Boolean);
    }
    if key == "name" || key == "text.content" {
        return Some(VariableType::String);
    }
    if key.ends_with(".color") {
        return Some(VariableType::Color);
    }
    if matches!(
        key,
        BINDING_OPACITY
            | BINDING_CORNER_RADIUS
            | BINDING_ROTATION
            | BINDING_WIDTH
            | BINDING_HEIGHT
            | "x"
            | "y"
    ) || key.starts_with("cornerRadius.")
        || key.ends_with(".opacity")
        || key.ends_with(".weight")
        || key.ends_with(".position")
    {
        return Some(VariableType::Float);
    }
    None
}

impl Document {
    /// Returns all variable collections keyed by identifier.
    #[must_use]
    pub fn variable_collections(&self) -> &BTreeMap<VariableCollectionId, VariableCollection> {
        &self.variable_collections
    }

    /// Returns all variables keyed by identifier.
    #[must_use]
    pub fn variables(&self) -> &BTreeMap<VariableId, Variable> {
        &self.variables
    }

    /// Returns a variable collection by identifier.
    #[must_use]
    pub fn get_variable_collection(
        &self,
        id: &VariableCollectionId,
    ) -> Option<&VariableCollection> {
        self.variable_collections.get(id)
    }

    /// Returns a variable by identifier.
    #[must_use]
    pub fn get_variable(&self, id: &VariableId) -> Option<&Variable> {
        self.variables.get(id)
    }

    /// Returns variables belonging to a collection in identifier order.
    #[must_use]
    pub fn collection_variables(&self, collection: &VariableCollectionId) -> Vec<&Variable> {
        self.variables
            .values()
            .filter(|variable| variable.collection_id == *collection)
            .collect()
    }

    /// Returns the active document-level mode for a collection, if one is set.
    #[must_use]
    pub fn active_variable_mode(&self, collection: &VariableCollectionId) -> Option<&ModeId> {
        self.active_modes.get(collection)
    }

    /// Returns active document-level modes by collection.
    #[must_use]
    pub fn active_variable_modes(&self) -> &BTreeMap<VariableCollectionId, ModeId> {
        &self.active_modes
    }

    /// Resolves a variable's value in the given mode.
    ///
    /// When `mode` is `None` the node-independent resolution order is the document's active mode
    /// for the collection, then the collection's default mode. Alias chains follow the target
    /// variable's collection modes using the same order; explicit modes that do not belong to a
    /// collection are ignored once an alias crosses collections.
    pub fn resolve_variable(
        &self,
        id: VariableId,
        mode: Option<&ModeId>,
    ) -> Result<VariableValue, DocumentError> {
        if let Some(mode) = mode {
            let variable = self
                .variables
                .get(&id)
                .ok_or_else(|| DocumentError::VariableNotFound(id.clone()))?;
            let collection = self
                .variable_collections
                .get(&variable.collection_id)
                .ok_or_else(|| {
                    DocumentError::VariableCollectionNotFound(variable.collection_id.clone())
                })?;
            if !collection.contains_mode(mode) {
                return Err(DocumentError::VariableModeNotFound {
                    collection: collection.id.clone(),
                    mode: mode.clone(),
                });
            }
        }
        let mut stack = Vec::new();
        self.resolve_variable_inner(id, mode, None, &mut stack)
    }

    /// Resolves a variable's value in an explicit mode.
    pub fn resolve_variable_in_mode(
        &self,
        id: VariableId,
        mode: &ModeId,
    ) -> Result<VariableValue, DocumentError> {
        self.resolve_variable(id, Some(mode))
    }

    /// Resolves a variable's value in the document's active mode or collection default.
    pub fn resolve_variable_active(&self, id: VariableId) -> Result<VariableValue, DocumentError> {
        self.resolve_variable(id, None)
    }

    /// Resolves a variable's value using a node's mode overrides, then document active modes.
    pub fn resolve_variable_for_node(
        &self,
        id: VariableId,
        node: NodeId,
    ) -> Result<VariableValue, DocumentError> {
        let target = self.get(node).ok_or(DocumentError::NodeNotFound(node))?;
        let mut stack = Vec::new();
        self.resolve_variable_inner(id, None, Some(&target.variable_modes), &mut stack)
    }

    /// Resolves a variable as a color.
    pub fn resolve_color(
        &self,
        id: VariableId,
        mode: Option<&ModeId>,
    ) -> Result<Color, DocumentError> {
        match self.resolve_variable(id.clone(), mode)? {
            VariableValue::Color(color) => Ok(color),
            other => Err(DocumentError::VariableTypeMismatch {
                variable: id,
                expected: VariableType::Color,
                actual: value_type_name(&other),
            }),
        }
    }

    /// Resolves a variable as a float.
    pub fn resolve_float(
        &self,
        id: VariableId,
        mode: Option<&ModeId>,
    ) -> Result<f32, DocumentError> {
        match self.resolve_variable(id.clone(), mode)? {
            VariableValue::Float(value) => Ok(value),
            other => Err(DocumentError::VariableTypeMismatch {
                variable: id,
                expected: VariableType::Float,
                actual: value_type_name(&other),
            }),
        }
    }

    /// Resolves a variable as a boolean.
    pub fn resolve_boolean(
        &self,
        id: VariableId,
        mode: Option<&ModeId>,
    ) -> Result<bool, DocumentError> {
        match self.resolve_variable(id.clone(), mode)? {
            VariableValue::Boolean(value) => Ok(value),
            other => Err(DocumentError::VariableTypeMismatch {
                variable: id,
                expected: VariableType::Boolean,
                actual: value_type_name(&other),
            }),
        }
    }

    /// Resolves a variable as a string.
    pub fn resolve_string(
        &self,
        id: VariableId,
        mode: Option<&ModeId>,
    ) -> Result<SmolStr, DocumentError> {
        match self.resolve_variable(id.clone(), mode)? {
            VariableValue::String(value) => Ok(value),
            other => Err(DocumentError::VariableTypeMismatch {
                variable: id,
                expected: VariableType::String,
                actual: value_type_name(&other),
            }),
        }
    }

    /// Returns the resolved layer opacity for a node, applying its `opacity` binding.
    pub fn resolved_opacity(&self, node: NodeId) -> Result<f32, DocumentError> {
        let current = self.get(node).ok_or(DocumentError::NodeNotFound(node))?;
        let Some(variable) = current.bound_variables.get(BINDING_OPACITY) else {
            return Ok(current.opacity);
        };
        let value = self.resolve_node_binding(variable, node)?;
        match value {
            VariableValue::Float(value) if value.is_finite() => Ok(value.clamp(0.0, 1.0)),
            other => Err(DocumentError::VariableTypeMismatch {
                variable: variable.clone(),
                expected: VariableType::Float,
                actual: value_type_name(&other),
            }),
        }
    }

    /// Returns the resolved visibility for a node, applying its `visible` binding.
    pub fn resolved_visible(&self, node: NodeId) -> Result<bool, DocumentError> {
        let current = self.get(node).ok_or(DocumentError::NodeNotFound(node))?;
        let Some(variable) = current.bound_variables.get(BINDING_VISIBLE) else {
            return Ok(current.visible);
        };
        match self.resolve_node_binding(variable, node)? {
            VariableValue::Boolean(value) => Ok(value),
            other => Err(DocumentError::VariableTypeMismatch {
                variable: variable.clone(),
                expected: VariableType::Boolean,
                actual: value_type_name(&other),
            }),
        }
    }

    /// Returns resolved corner radii for a node, applying uniform and per-corner bindings.
    pub fn resolved_corner_radius(&self, node: NodeId) -> Result<CornerRadii, DocumentError> {
        let current = self.get(node).ok_or(DocumentError::NodeNotFound(node))?;
        let mut radii = current.corner_radius;
        if let Some(variable) = current.bound_variables.get(BINDING_CORNER_RADIUS) {
            let radius = self.resolve_node_float(variable, node)?;
            let radius = radius.max(0.0);
            radii = CornerRadii::uniform(radius);
        }
        for (key, field) in [
            ("cornerRadius.topLeft", &mut radii.top_left),
            ("cornerRadius.topRight", &mut radii.top_right),
            ("cornerRadius.bottomRight", &mut radii.bottom_right),
            ("cornerRadius.bottomLeft", &mut radii.bottom_left),
        ] {
            if let Some(variable) = current.bound_variables.get(key) {
                *field = self.resolve_node_float(variable, node)?.max(0.0);
            }
        }
        Ok(radii)
    }

    /// Returns resolved fills for a node, applying fill bindings per paint.
    pub fn resolve_node_fills(&self, node: NodeId) -> Result<Vec<Paint>, DocumentError> {
        let current = self.get(node).ok_or(DocumentError::NodeNotFound(node))?;
        let mut fills = current.fills.clone();
        if current.bound_variables.is_empty() {
            return Ok(fills);
        }
        for (index, paint) in fills.iter_mut().enumerate() {
            self.apply_paint_bindings(node, "fills", index, paint)?;
        }
        Ok(fills)
    }

    /// Resolves one fill paint of a node, applying its bindings.
    pub fn resolve_node_paint(
        &self,
        node: NodeId,
        index: usize,
    ) -> Result<Option<Paint>, DocumentError> {
        let fills = self.resolve_node_fills(node)?;
        Ok(fills.into_iter().nth(index))
    }

    /// Returns resolved strokes for a node, applying stroke bindings per stroke.
    pub fn resolve_node_strokes(&self, node: NodeId) -> Result<Vec<Stroke>, DocumentError> {
        let current = self.get(node).ok_or(DocumentError::NodeNotFound(node))?;
        let mut strokes = current.strokes.clone();
        if current.bound_variables.is_empty() {
            return Ok(strokes);
        }
        for (index, stroke) in strokes.iter_mut().enumerate() {
            let prefix = format!("strokes.{index}");
            if let Some(variable) = current
                .bound_variables
                .get(format!("{prefix}.color").as_str())
            {
                let color = self.resolve_node_color(variable, node)?;
                apply_paint_color(&mut stroke.paint, color);
            }
            if let Some(variable) = current
                .bound_variables
                .get(format!("{prefix}.opacity").as_str())
            {
                stroke.paint.opacity = self.resolve_node_float(variable, node)?.clamp(0.0, 1.0);
            }
            if let Some(variable) = current
                .bound_variables
                .get(format!("{prefix}.visible").as_str())
            {
                stroke.visible = self.resolve_node_bool(variable, node)?;
            }
            if let Some(variable) = current
                .bound_variables
                .get(format!("{prefix}.weight").as_str())
            {
                stroke.weight = self.resolve_node_float(variable, node)?.max(0.0);
            }
        }
        Ok(strokes)
    }

    /// Resolves all common node appearance fields in one pass for renderers and inspectors.
    pub fn resolve_node(&self, node: NodeId) -> Result<ResolvedNodeState, DocumentError> {
        let current = self.get(node).ok_or(DocumentError::NodeNotFound(node))?;
        let opacity = self.resolved_opacity(node)?;
        let corner_radius = self.resolved_corner_radius(node)?;
        let visible = self.resolved_visible(node)?;
        let fills = self.resolve_node_fills(node)?;
        let strokes = self.resolve_node_strokes(node)?;
        let width = match current.bound_variables.get(BINDING_WIDTH) {
            Some(variable) => self.resolve_node_float(variable, node)?.max(0.0),
            None => current.transform.width,
        };
        let height = match current.bound_variables.get(BINDING_HEIGHT) {
            Some(variable) => self.resolve_node_float(variable, node)?.max(0.0),
            None => current.transform.height,
        };
        let rotation = match current.bound_variables.get(BINDING_ROTATION) {
            Some(variable) => self.resolve_node_float(variable, node)?,
            None => current.transform.rotation,
        };
        Ok(ResolvedNodeState {
            fills,
            strokes,
            opacity,
            corner_radius,
            visible,
            rotation,
            width,
            height,
        })
    }

    fn apply_paint_bindings(
        &self,
        node: NodeId,
        prefix: &str,
        index: usize,
        paint: &mut Paint,
    ) -> Result<(), DocumentError> {
        let current = self.get(node).ok_or(DocumentError::NodeNotFound(node))?;
        let base = format!("{prefix}.{index}");
        if let Some(variable) = current
            .bound_variables
            .get(format!("{base}.color").as_str())
        {
            let color = self.resolve_node_color(variable, node)?;
            apply_paint_color(paint, color);
        }
        if let Some(variable) = current
            .bound_variables
            .get(format!("{base}.opacity").as_str())
        {
            paint.opacity = self.resolve_node_float(variable, node)?.clamp(0.0, 1.0);
        }
        if let Some(variable) = current
            .bound_variables
            .get(format!("{base}.visible").as_str())
        {
            paint.visible = self.resolve_node_bool(variable, node)?;
        }
        match &mut paint.kind {
            PaintKind::LinearGradient { stops, .. } | PaintKind::RadialGradient { stops, .. } => {
                for (stop_index, stop) in stops.iter_mut().enumerate() {
                    if let Some(variable) = current
                        .bound_variables
                        .get(format!("{base}.stops.{stop_index}.color").as_str())
                    {
                        stop.color = self.resolve_node_color(variable, node)?;
                    }
                    if let Some(variable) = current
                        .bound_variables
                        .get(format!("{base}.stops.{stop_index}.position").as_str())
                    {
                        stop.position = self.resolve_node_float(variable, node)?.clamp(0.0, 1.0);
                    }
                }
            }
            PaintKind::Solid(_)
            | PaintKind::Image(_)
            | PaintKind::MeshGradient(_)
            | PaintKind::Shader(_) => {}
        }
        Ok(())
    }

    fn resolve_node_binding(
        &self,
        variable: &VariableId,
        node: NodeId,
    ) -> Result<VariableValue, DocumentError> {
        self.resolve_variable_for_node(variable.clone(), node)
    }

    fn resolve_node_float(
        &self,
        variable: &VariableId,
        node: NodeId,
    ) -> Result<f32, DocumentError> {
        match self.resolve_node_binding(variable, node)? {
            VariableValue::Float(value) if value.is_finite() => Ok(value),
            other => Err(DocumentError::VariableTypeMismatch {
                variable: variable.clone(),
                expected: VariableType::Float,
                actual: value_type_name(&other),
            }),
        }
    }

    fn resolve_node_bool(
        &self,
        variable: &VariableId,
        node: NodeId,
    ) -> Result<bool, DocumentError> {
        match self.resolve_node_binding(variable, node)? {
            VariableValue::Boolean(value) => Ok(value),
            other => Err(DocumentError::VariableTypeMismatch {
                variable: variable.clone(),
                expected: VariableType::Boolean,
                actual: value_type_name(&other),
            }),
        }
    }

    fn resolve_node_color(
        &self,
        variable: &VariableId,
        node: NodeId,
    ) -> Result<Color, DocumentError> {
        match self.resolve_node_binding(variable, node)? {
            VariableValue::Color(color) => Ok(color),
            other => Err(DocumentError::VariableTypeMismatch {
                variable: variable.clone(),
                expected: VariableType::Color,
                actual: value_type_name(&other),
            }),
        }
    }

    pub(crate) fn resolve_variable_inner(
        &self,
        id: VariableId,
        explicit_mode: Option<&ModeId>,
        node_modes: Option<&BTreeMap<VariableCollectionId, ModeId>>,
        stack: &mut Vec<VariableId>,
    ) -> Result<VariableValue, DocumentError> {
        let variable = self
            .variables
            .get(&id)
            .ok_or_else(|| DocumentError::VariableNotFound(id.clone()))?;
        let collection = self
            .variable_collections
            .get(&variable.collection_id)
            .ok_or_else(|| {
                DocumentError::VariableCollectionNotFound(variable.collection_id.clone())
            })?;
        let mode = explicit_mode
            .filter(|mode| collection.contains_mode(mode))
            .or_else(|| {
                node_modes
                    .and_then(|modes| modes.get(&collection.id))
                    .filter(|mode| collection.contains_mode(mode))
            })
            .or_else(|| {
                self.active_modes
                    .get(&collection.id)
                    .filter(|mode| collection.contains_mode(mode))
            })
            .unwrap_or(&collection.default_mode);
        let value = variable
            .values_by_mode
            .get(mode)
            .or_else(|| variable.values_by_mode.get(&collection.default_mode))
            .or_else(|| variable.values_by_mode.values().next())
            .ok_or_else(|| DocumentError::VariableValueMissing {
                variable: id.clone(),
                mode: mode.clone(),
            })?;
        if let VariableValue::Alias(alias) = value {
            if stack.contains(&id) || alias.variable_id == id {
                return Err(DocumentError::VariableAliasCycle { variable: id });
            }
            stack.push(id.clone());
            let resolved = self.resolve_variable_inner(
                alias.variable_id.clone(),
                explicit_mode,
                node_modes,
                stack,
            );
            stack.pop();
            let resolved = resolved?;
            if !resolved.matches_type(variable.variable_type) {
                return Err(DocumentError::VariableTypeMismatch {
                    variable: id,
                    expected: variable.variable_type,
                    actual: value_type_name(&resolved),
                });
            }
            return Ok(resolved);
        }
        Ok(value.clone())
    }

    fn check_alias_cycle(
        &self,
        id: &VariableId,
        path: &mut Vec<VariableId>,
        done: &mut BTreeSet<VariableId>,
    ) -> Result<(), DocumentError> {
        if done.contains(id) {
            return Ok(());
        }
        if path.contains(id) {
            return Err(DocumentError::Invariant {
                reason: format!("variable alias cycle through {id}"),
            });
        }
        path.push(id.clone());
        if let Some(variable) = self.variables.get(id) {
            for value in variable.values_by_mode.values() {
                if let VariableValue::Alias(alias) = value {
                    if alias.variable_id == *id {
                        return Err(DocumentError::Invariant {
                            reason: format!("variable {id} aliases itself"),
                        });
                    }
                    self.check_alias_cycle(&alias.variable_id, path, done)?;
                }
            }
        }
        path.pop();
        done.insert(id.clone());
        Ok(())
    }

    pub(crate) fn validate_variables(&self) -> Result<(), DocumentError> {
        for (id, collection) in &self.variable_collections {
            if collection.id != *id {
                return Err(DocumentError::Invariant {
                    reason: format!("variable collection metadata id does not match key {id}"),
                });
            }
            if collection.modes.is_empty() {
                return Err(DocumentError::Invariant {
                    reason: format!("variable collection {id} has no modes"),
                });
            }
            let mut seen_modes = BTreeSet::new();
            for mode in &collection.modes {
                if !seen_modes.insert(mode.id.clone()) {
                    return Err(DocumentError::Invariant {
                        reason: format!("variable collection {id} has duplicate mode {}", mode.id),
                    });
                }
            }
            if !collection.contains_mode(&collection.default_mode) {
                return Err(DocumentError::Invariant {
                    reason: format!(
                        "variable collection {id} default mode {} does not exist",
                        collection.default_mode
                    ),
                });
            }
        }
        for (collection, mode) in &self.active_modes {
            if let Some(collection) = self.variable_collections.get(collection) {
                if !collection.contains_mode(mode) {
                    return Err(DocumentError::Invariant {
                        reason: format!(
                            "active mode {mode} does not belong to collection {}",
                            collection.id
                        ),
                    });
                }
            } else {
                return Err(DocumentError::Invariant {
                    reason: format!("active mode references missing collection {collection}"),
                });
            }
        }
        for (id, variable) in &self.variables {
            if variable.id != *id {
                return Err(DocumentError::Invariant {
                    reason: format!("variable {id} is stored under mismatched key"),
                });
            }
            if !self
                .variable_collections
                .contains_key(&variable.collection_id)
            {
                return Err(DocumentError::Invariant {
                    reason: format!(
                        "variable {id} references missing collection {}",
                        variable.collection_id
                    ),
                });
            }
            let collection = self
                .variable_collections
                .get(&variable.collection_id)
                .ok_or_else(|| DocumentError::Invariant {
                    reason: format!("variable {id} references missing collection"),
                })?;
            for (mode, value) in &variable.values_by_mode {
                if !collection.contains_mode(mode) {
                    return Err(DocumentError::Invariant {
                        reason: format!("variable {id} has value for unknown mode {mode}"),
                    });
                }
                if let VariableValue::Alias(alias) = value {
                    let target = self.variables.get(&alias.variable_id).ok_or_else(|| {
                        DocumentError::Invariant {
                            reason: format!(
                                "variable {id} aliases missing variable {}",
                                alias.variable_id
                            ),
                        }
                    })?;
                    if target.variable_type != variable.variable_type {
                        return Err(DocumentError::Invariant {
                            reason: format!(
                                "variable {id} aliases {} with a different type",
                                alias.variable_id
                            ),
                        });
                    }
                } else if !value.matches_type(variable.variable_type) {
                    return Err(DocumentError::Invariant {
                        reason: format!(
                            "variable {id} value in mode {mode} does not match its type"
                        ),
                    });
                }
            }
        }
        let mut done = BTreeSet::new();
        for id in self.variables.keys() {
            let mut path = Vec::new();
            self.check_alias_cycle(id, &mut path, &mut done)?;
        }
        for id in self.variables.keys() {
            let mut stack = Vec::new();
            self.resolve_variable_inner(id.clone(), None, None, &mut stack)
                .map_err(|error| DocumentError::Invariant {
                    reason: format!("variable {id} cannot resolve: {error}"),
                })?;
        }
        for node in self.nodes() {
            for (key, variable_id) in &node.bound_variables {
                if key.is_empty() {
                    return Err(DocumentError::Invariant {
                        reason: format!("node {} has an empty variable binding key", node.id),
                    });
                }
                let variable =
                    self.variables
                        .get(variable_id)
                        .ok_or_else(|| DocumentError::Invariant {
                            reason: format!(
                                "node {} binds {key} to missing variable {variable_id}",
                                node.id
                            ),
                        })?;
                if let Some(expected) = binding_key_type(key)
                    && variable.variable_type != expected
                {
                    return Err(DocumentError::Invariant {
                        reason: format!(
                            "node {} binds {key} ({expected:?}) to variable {variable_id} of type {:?}",
                            node.id, variable.variable_type
                        ),
                    });
                }
            }
            for (collection_id, mode_id) in &node.variable_modes {
                let collection = self
                    .variable_collections
                    .get(collection_id)
                    .ok_or_else(|| DocumentError::Invariant {
                        reason: format!(
                            "node {} selects mode {mode_id} of missing collection {collection_id}",
                            node.id
                        ),
                    })?;
                if !collection.contains_mode(mode_id) {
                    return Err(DocumentError::Invariant {
                        reason: format!(
                            "node {} selects unknown mode {mode_id} of collection {collection_id}",
                            node.id
                        ),
                    });
                }
            }
        }
        Ok(())
    }
}

pub(crate) fn value_type_name(value: &VariableValue) -> &'static str {
    match value {
        VariableValue::Color(_) => "color",
        VariableValue::Float(_) => "float",
        VariableValue::String(_) => "string",
        VariableValue::Boolean(_) => "boolean",
        VariableValue::Alias(_) => "alias",
    }
}

fn apply_paint_color(paint: &mut Paint, color: Color) {
    if let PaintKind::Solid(existing) = &mut paint.kind {
        *existing = color;
    }
}
