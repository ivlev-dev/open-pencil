//! Persistent layout tree, text measurement bridge, and layout computation.

use std::collections::{HashMap, HashSet};

use taffy::geometry::Size;
use taffy::style::{AvailableSpace, ExpandedLengthPercentage, LengthPercentage};
use taffy::tree::{Baselines, LayoutInput, LayoutOutput, NodeId as TaffyNodeId, TaffyTree};
use taffy::{Style as TaffyStyle, compute_leaf_layout};

use open_pencil_text::{TextEngine, TextError, TextStyle};

use crate::error::{LayoutError, MeasureError};
use crate::style::{LayoutStyle, ParentLayout};

/// Stable external identifier of a node in a [`LayoutTree`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LayoutNodeId(u64);

impl LayoutNodeId {
    /// Creates an identifier from a caller-chosen value.
    #[must_use]
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// Returns the underlying identifier value.
    #[must_use]
    pub const fn value(self) -> u64 {
        self.0
    }
}

impl From<u64> for LayoutNodeId {
    fn from(value: u64) -> Self {
        Self::new(value)
    }
}

/// Text content attached to a layout leaf node.
#[derive(Debug, Clone, PartialEq)]
pub struct TextContent {
    /// Source text.
    pub text: String,
    /// Paragraph style used to measure and render the text.
    pub style: TextStyle,
}

impl TextContent {
    /// Creates text content from a string and style.
    pub fn new(text: impl Into<String>, style: TextStyle) -> Self {
        Self {
            text: text.into(),
            style,
        }
    }
}

/// A node description used to build a [`LayoutTree`] from a list.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutNode {
    /// Stable node identifier.
    pub id: LayoutNodeId,
    /// Layout style of the node.
    pub style: LayoutStyle,
    /// Ordered child identifiers.
    pub children: Vec<LayoutNodeId>,
    /// Optional text measured when this node is a leaf.
    pub text: Option<TextContent>,
}

impl LayoutNode {
    /// Creates a leaf node without text.
    pub fn new(id: LayoutNodeId, style: LayoutStyle) -> Self {
        Self {
            id,
            style,
            children: Vec::new(),
            text: None,
        }
    }
}

/// Measurement returned by a [`TextMeasure`] implementation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextMeasurement {
    /// Measured width.
    pub width: f32,
    /// Measured height.
    pub height: f32,
    /// First baseline offset from the top, when available.
    pub baseline: Option<f32>,
}

impl Default for TextMeasurement {
    fn default() -> Self {
        Self {
            width: 0.0,
            height: 0.0,
            baseline: None,
        }
    }
}

/// A text measurement request from the layout engine.
#[derive(Debug, Clone, Copy)]
pub struct TextMeasureRequest<'a> {
    /// Text to measure.
    pub text: &'a str,
    /// Paragraph style.
    pub style: &'a TextStyle,
    /// Available line width, or `None` for unbounded (max-content) measurement.
    pub max_width: Option<f32>,
}

/// Bridge between Taffy's measure callback and a text measurement implementation.
pub trait TextMeasure {
    /// Measures a text request or returns an error that aborts layout computation.
    fn measure_text(
        &mut self,
        request: &TextMeasureRequest<'_>,
    ) -> Result<TextMeasurement, MeasureError>;
}

impl TextMeasure for TextEngine {
    fn measure_text(
        &mut self,
        request: &TextMeasureRequest<'_>,
    ) -> Result<TextMeasurement, MeasureError> {
        let metrics = self.measure(request.text, request.style, request.max_width)?;
        Ok(TextMeasurement {
            width: metrics.width,
            height: metrics.height,
            baseline: metrics.first_baseline,
        })
    }
}

/// Wrapper turning a closure into a [`TextMeasure`].
pub struct CallbackMeasurer<F>(pub F);

impl<F> TextMeasure for CallbackMeasurer<F>
where
    F: FnMut(&TextMeasureRequest<'_>) -> Result<TextMeasurement, MeasureError>,
{
    fn measure_text(
        &mut self,
        request: &TextMeasureRequest<'_>,
    ) -> Result<TextMeasurement, MeasureError> {
        (self.0)(request)
    }
}

/// Measurer that reports zero size for every text leaf.
#[derive(Debug, Clone, Copy, Default)]
pub struct ZeroMeasurer;

impl TextMeasure for ZeroMeasurer {
    fn measure_text(
        &mut self,
        _request: &TextMeasureRequest<'_>,
    ) -> Result<TextMeasurement, MeasureError> {
        Ok(TextMeasurement::default())
    }
}

/// Input to [`LayoutTree::compute_layout`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutRequest {
    /// Root node to lay out.
    pub root: LayoutNodeId,
    /// Available width; `None` means max-content.
    pub available_width: Option<f32>,
    /// Available height; `None` means max-content.
    pub available_height: Option<f32>,
}

impl LayoutRequest {
    /// Creates a request for the given root with unbounded height and the supplied width.
    pub const fn new(root: LayoutNodeId, available_width: Option<f32>) -> Self {
        Self {
            root,
            available_width,
            available_height: None,
        }
    }
}

/// Computed geometry of one node, in coordinates relative to the layout root.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NodeLayout {
    /// Stable node identifier.
    pub id: LayoutNodeId,
    /// Absolute x coordinate relative to the root's origin.
    pub x: f32,
    /// Absolute y coordinate relative to the root's origin.
    pub y: f32,
    /// Computed border-box width.
    pub width: f32,
    /// Computed border-box height.
    pub height: f32,
    /// Paint order assigned by Taffy.
    pub order: u32,
}

/// Computed geometry for every node reachable from the layout root.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutResult {
    root: LayoutNodeId,
    nodes: Vec<(LayoutNodeId, NodeLayout)>,
}

impl LayoutResult {
    /// Root node identifier of the computation.
    #[must_use]
    pub fn root(&self) -> LayoutNodeId {
        self.root
    }

    /// Returns the geometry of a node, if it was part of the computed subtree.
    #[must_use]
    pub fn get(&self, id: LayoutNodeId) -> Option<NodeLayout> {
        self.nodes
            .binary_search_by_key(&id, |(node_id, _)| *node_id)
            .ok()
            .and_then(|index| self.nodes.get(index).map(|(_, layout)| *layout))
    }

    /// Returns the geometry of the root node.
    #[must_use]
    pub fn root_layout(&self) -> Option<NodeLayout> {
        self.get(self.root)
    }

    /// Number of laid-out nodes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether the result contains no nodes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Iterates over node geometry in deterministic identifier order.
    pub fn iter(&self) -> impl Iterator<Item = (LayoutNodeId, NodeLayout)> + '_ {
        self.nodes.iter().map(|(id, layout)| (*id, *layout))
    }
}

#[derive(Debug, Clone)]
struct LeafContext {
    text: Option<TextContent>,
}

/// Persistent Taffy tree keyed by stable [`LayoutNodeId`] values.
#[derive(Clone)]
pub struct LayoutTree {
    taffy: TaffyTree<LeafContext>,
    ids: HashMap<LayoutNodeId, TaffyNodeId>,
    reverse: HashMap<TaffyNodeId, LayoutNodeId>,
    styles: HashMap<LayoutNodeId, LayoutStyle>,
}

impl Default for LayoutTree {
    fn default() -> Self {
        Self::new()
    }
}

impl LayoutTree {
    /// Creates an empty layout tree.
    #[must_use]
    pub fn new() -> Self {
        Self::with_capacity(0)
    }

    fn with_capacity(capacity: usize) -> Self {
        Self {
            taffy: TaffyTree::new(),
            ids: HashMap::with_capacity(capacity),
            reverse: HashMap::with_capacity(capacity),
            styles: HashMap::with_capacity(capacity),
        }
    }

    /// Number of nodes in the tree.
    #[must_use]
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Whether the tree has no nodes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Whether a node with this identifier exists.
    #[must_use]
    pub fn contains(&self, id: LayoutNodeId) -> bool {
        self.ids.contains_key(&id)
    }

    /// Inserts a new leaf node without text.
    pub fn insert_node(&mut self, id: LayoutNodeId, style: LayoutStyle) -> Result<(), LayoutError> {
        self.insert_leaf(id, style, None)
    }

    fn insert_leaf(
        &mut self,
        id: LayoutNodeId,
        style: LayoutStyle,
        text: Option<TextContent>,
    ) -> Result<(), LayoutError> {
        if self.ids.contains_key(&id) {
            return Err(LayoutError::DuplicateNode(id));
        }
        let taffy_style = style.to_taffy_style(None)?;
        let context = LeafContext { text };
        let taffy_id = self.taffy.new_leaf_with_context(taffy_style, context)?;
        self.ids.insert(id, taffy_id);
        self.reverse.insert(taffy_id, id);
        self.styles.insert(id, style);
        Ok(())
    }

    /// Inserts a node and attaches the given existing children to it.
    pub fn insert_with_children(
        &mut self,
        id: LayoutNodeId,
        style: LayoutStyle,
        children: &[LayoutNodeId],
    ) -> Result<(), LayoutError> {
        self.insert_node(id, style)?;
        let result = self.set_children(id, children);
        if result.is_err() {
            self.remove_node(id)?;
        }
        result
    }

    /// Builds a tree from a flat list of node descriptions.
    ///
    /// All nodes are inserted first, then children are attached in list order.
    pub fn from_nodes(nodes: &[LayoutNode]) -> Result<Self, LayoutError> {
        let mut tree = Self::with_capacity(nodes.len());
        for node in nodes {
            tree.insert_leaf(node.id, node.style.clone(), node.text.clone())?;
        }
        for node in nodes {
            tree.set_children(node.id, &node.children)?;
        }
        Ok(tree)
    }

    /// Replaces the layout style of an existing node.
    pub fn set_style(&mut self, id: LayoutNodeId, style: LayoutStyle) -> Result<(), LayoutError> {
        let taffy_id = self.taffy_id(id)?;
        let parent = self.parent_layout(taffy_id);
        let next_taffy_style = style.to_taffy_style(parent)?;
        let child_parent = ParentLayout {
            display: style.display,
            flex_direction: style.flex_direction,
        };
        let mut child_styles = Vec::new();
        let mut index = 0;
        while let Ok(child) = self.taffy.child_at_index(taffy_id, index) {
            if let Some(child_id) = self.reverse.get(&child).copied() {
                let child_style = self
                    .styles
                    .get(&child_id)
                    .ok_or(LayoutError::UnknownNode(child_id))?;
                child_styles.push((child_id, child_style.to_taffy_style(Some(child_parent))?));
            }
            index += 1;
        }
        if self.taffy.style(taffy_id)? != &next_taffy_style {
            self.taffy.set_style(taffy_id, next_taffy_style)?;
        }
        for (child, child_style) in child_styles {
            let child_taffy = self.taffy_id(child)?;
            if self.taffy.style(child_taffy)? != &child_style {
                self.taffy.set_style(child_taffy, child_style)?;
            }
        }
        self.styles.insert(id, style);
        Ok(())
    }

    /// Updates a node's layout style in place through a mutating callback.
    pub fn update_style(
        &mut self,
        id: LayoutNodeId,
        update: impl FnOnce(&mut LayoutStyle),
    ) -> Result<(), LayoutError> {
        let mut style = self
            .styles
            .get(&id)
            .ok_or(LayoutError::UnknownNode(id))?
            .clone();
        update(&mut style);
        self.set_style(id, style)
    }

    /// Marks a node and its ancestors dirty so the next layout pass recomputes them.
    pub fn invalidate_node(&mut self, id: LayoutNodeId) -> Result<(), LayoutError> {
        let taffy_id = self.taffy_id(id)?;
        self.taffy.mark_dirty(taffy_id)?;
        Ok(())
    }

    /// Marks a node and all of its descendants dirty without removing them.
    pub fn invalidate_subtree(&mut self, id: LayoutNodeId) -> Result<(), LayoutError> {
        let root_taffy = self.taffy_id(id)?;
        let mut stack = vec![root_taffy];
        let mut nodes = Vec::new();
        while let Some(node) = stack.pop() {
            nodes.push(node);
            let mut index = 0;
            while let Ok(child) = self.taffy.child_at_index(node, index) {
                stack.push(child);
                index += 1;
            }
        }
        for node in nodes {
            self.taffy.mark_dirty(node)?;
        }
        Ok(())
    }

    /// Whether a node's cached layout is dirty and will be recomputed.
    pub fn is_dirty(&self, id: LayoutNodeId) -> Result<bool, LayoutError> {
        let taffy_id = self.taffy_id(id)?;
        Ok(self.taffy.dirty(taffy_id)?)
    }

    /// Returns the configured layout style of a node.
    #[must_use]
    pub fn style(&self, id: LayoutNodeId) -> Option<&LayoutStyle> {
        self.styles.get(&id)
    }

    /// Replaces the ordered children of a node.
    pub fn set_children(
        &mut self,
        id: LayoutNodeId,
        children: &[LayoutNodeId],
    ) -> Result<(), LayoutError> {
        let parent_taffy = self.taffy_id(id)?;
        let mut seen = HashSet::with_capacity(children.len());
        let mut child_taffy = Vec::with_capacity(children.len());
        for child in children {
            if !seen.insert(*child) {
                return Err(LayoutError::DuplicateChild(*child));
            }
            let child_id = self.taffy_id(*child)?;
            if *child == id {
                return Err(LayoutError::Cycle {
                    parent: id,
                    child: *child,
                });
            }
            if self.is_ancestor(*child, id) {
                return Err(LayoutError::Cycle {
                    parent: id,
                    child: *child,
                });
            }
            child_taffy.push(child_id);
        }
        self.taffy.set_children(parent_taffy, &child_taffy)?;
        for child in children {
            self.apply_style(*child)?;
        }
        Ok(())
    }

    /// Inserts an existing child node at the given index under a parent.
    pub fn insert_child(
        &mut self,
        parent: LayoutNodeId,
        index: usize,
        child: LayoutNodeId,
    ) -> Result<(), LayoutError> {
        let mut children = self.children(parent)?;
        if index > children.len() {
            return Err(LayoutError::ChildIndexOutOfBounds {
                parent,
                index,
                len: children.len(),
            });
        }
        if children.contains(&child) {
            return Err(LayoutError::DuplicateChild(child));
        }
        children.insert(index, child);
        self.set_children(parent, &children)
    }

    /// Appends an existing child node to the end of a parent's children.
    pub fn append_child(
        &mut self,
        parent: LayoutNodeId,
        child: LayoutNodeId,
    ) -> Result<(), LayoutError> {
        let len = self.children(parent)?.len();
        self.insert_child(parent, len, child)
    }

    /// Detaches a child node from a parent without removing the child subtree.
    pub fn remove_child(
        &mut self,
        parent: LayoutNodeId,
        child: LayoutNodeId,
    ) -> Result<(), LayoutError> {
        let mut children = self.children(parent)?;
        let Some(index) = children.iter().position(|candidate| *candidate == child) else {
            return Err(LayoutError::ChildNotFound { parent, child });
        };
        children.remove(index);
        self.set_children(parent, &children)
    }

    /// Returns the direct children of a node in order.
    pub fn children(&self, id: LayoutNodeId) -> Result<Vec<LayoutNodeId>, LayoutError> {
        let taffy_id = self.taffy_id(id)?;
        let mut children = Vec::new();
        let mut index = 0;
        while let Ok(child) = self.taffy.child_at_index(taffy_id, index) {
            if let Some(child_id) = self.reverse.get(&child).copied() {
                children.push(child_id);
            }
            index += 1;
        }
        Ok(children)
    }

    /// Removes a node and all of its descendants from the tree.
    pub fn remove_node(&mut self, id: LayoutNodeId) -> Result<(), LayoutError> {
        let taffy_id = self.taffy_id(id)?;
        let mut stack = vec![taffy_id];
        let mut nodes = Vec::new();
        while let Some(node) = stack.pop() {
            nodes.push(node);
            let mut index = 0;
            while let Ok(child) = self.taffy.child_at_index(node, index) {
                stack.push(child);
                index += 1;
            }
        }
        for node in nodes {
            if let Some(mapped) = self.reverse.remove(&node) {
                self.ids.remove(&mapped);
                self.styles.remove(&mapped);
            }
            self.taffy.remove(node)?;
        }
        Ok(())
    }

    /// Attaches or clears text content for a node.
    pub fn set_text(
        &mut self,
        id: LayoutNodeId,
        text: Option<TextContent>,
    ) -> Result<(), LayoutError> {
        let taffy_id = self.taffy_id(id)?;
        let context = LeafContext { text };
        self.taffy.set_node_context(taffy_id, Some(context))?;
        self.taffy.mark_dirty(taffy_id)?;
        Ok(())
    }

    /// Returns the text content attached to a node, if any.
    #[must_use]
    pub fn text(&self, id: LayoutNodeId) -> Option<&TextContent> {
        let taffy_id = self.ids.get(&id)?;
        self.taffy
            .get_node_context(*taffy_id)
            .and_then(|context| context.text.as_ref())
    }

    /// Computes layout for the requested root using the supplied text measurer.
    pub fn compute_layout(
        &mut self,
        request: &LayoutRequest,
        measurer: &mut impl TextMeasure,
    ) -> Result<LayoutResult, LayoutError> {
        let root_taffy = self.taffy_id(request.root)?;
        let available_space = Size {
            width: map_available(request.available_width, "available width")?,
            height: map_available(request.available_height, "available height")?,
        };
        let mut measure_error: Option<LayoutError> = None;
        {
            let mut measure_function = |inputs: LayoutInput,
                                        _node_id: TaffyNodeId,
                                        context: Option<&mut LeafContext>,
                                        style: &TaffyStyle|
             -> LayoutOutput {
                let text_content = context.and_then(|context| context.text.as_ref());
                let mut text_baseline: Option<f32> = None;
                let mut output = compute_leaf_layout(
                    inputs,
                    style,
                    |_, _| 0.0,
                    |known_dimensions, available_space| {
                        let Some(content) = text_content else {
                            return Size::ZERO;
                        };
                        let max_width = match available_space.width {
                            AvailableSpace::Definite(width) => Some(width.max(0.0)),
                            AvailableSpace::MinContent => Some(0.0),
                            AvailableSpace::MaxContent => None,
                        };
                        let text_request = TextMeasureRequest {
                            text: &content.text,
                            style: &content.style,
                            max_width,
                        };
                        match measurer.measure_text(&text_request) {
                            Ok(measurement) => {
                                let width = measurement.width;
                                let height = measurement.height;
                                if !width.is_finite()
                                    || width < 0.0
                                    || !height.is_finite()
                                    || height < 0.0
                                {
                                    if measure_error.is_none() {
                                        measure_error = Some(LayoutError::InvalidMeasurement(
                                            "measurer returned a non-finite or negative size",
                                        ));
                                    }
                                    return Size::ZERO;
                                }
                                if let Some(baseline) = measurement.baseline {
                                    if !baseline.is_finite() || baseline < 0.0 {
                                        if measure_error.is_none() {
                                            measure_error = Some(LayoutError::InvalidMeasurement(
                                                "measurer returned a non-finite or negative baseline",
                                            ));
                                        }
                                        return Size::ZERO;
                                    }
                                    text_baseline = Some(baseline);
                                }
                                Size {
                                    width: known_dimensions.width.unwrap_or(width),
                                    height: known_dimensions.height.unwrap_or(height),
                                }
                            }
                            Err(error) => {
                                if measure_error.is_none() {
                                    measure_error = Some(LayoutError::Measure(error));
                                }
                                Size::ZERO
                            }
                        }
                    },
                );
                if let Some(baseline) = text_baseline {
                    let top_inset = resolve_inset_top(style.padding.top, inputs.parent_size.width)
                        + resolve_inset_top(style.border.top, inputs.parent_size.width);
                    let baseline = baseline + top_inset;
                    output.baselines = Baselines::new(Some(baseline), Some(baseline));
                }
                output
            };
            self.taffy.compute_layout_with_measure(
                root_taffy,
                available_space,
                &mut measure_function,
            )?;
        }
        if let Some(error) = measure_error {
            // A failed measure callback leaves zero-sized entries in Taffy's cache; invalidate
            // every node so the next computation measures again.
            let node_ids: Vec<TaffyNodeId> = self.ids.values().copied().collect();
            for node_id in node_ids {
                self.taffy.mark_dirty(node_id)?;
            }
            return Err(error);
        }
        collect_layout(&self.taffy, &self.reverse, request.root, root_taffy)
    }

    /// Computes layout treating every text leaf as zero-sized.
    pub fn compute_layout_without_text(
        &mut self,
        request: &LayoutRequest,
    ) -> Result<LayoutResult, LayoutError> {
        self.compute_layout(request, &mut ZeroMeasurer)
    }

    fn taffy_id(&self, id: LayoutNodeId) -> Result<TaffyNodeId, LayoutError> {
        self.ids
            .get(&id)
            .copied()
            .ok_or(LayoutError::UnknownNode(id))
    }

    fn parent_layout(&self, taffy_id: TaffyNodeId) -> Option<ParentLayout> {
        let parent_taffy = self.taffy.parent(taffy_id)?;
        let parent_id = self.reverse.get(&parent_taffy)?;
        let style = self.styles.get(parent_id)?;
        Some(ParentLayout {
            display: style.display,
            flex_direction: style.flex_direction,
        })
    }

    fn apply_style(&mut self, id: LayoutNodeId) -> Result<(), LayoutError> {
        let taffy_id = self.taffy_id(id)?;
        let parent = self.parent_layout(taffy_id);
        let taffy_style = self
            .styles
            .get(&id)
            .ok_or(LayoutError::UnknownNode(id))?
            .to_taffy_style(parent)?;
        self.taffy.set_style(taffy_id, taffy_style)?;
        Ok(())
    }

    fn is_ancestor(&self, candidate: LayoutNodeId, of: LayoutNodeId) -> bool {
        let Ok(mut current) = self.taffy_id(of) else {
            return false;
        };
        while let Some(parent) = self.taffy.parent(current) {
            if self.reverse.get(&parent).copied() == Some(candidate) {
                return true;
            }
            current = parent;
        }
        false
    }
}

fn resolve_inset_top(length: LengthPercentage, basis: Option<f32>) -> f32 {
    match length.expand() {
        ExpandedLengthPercentage::Length(value) => value,
        ExpandedLengthPercentage::Percent(percent) => basis.unwrap_or(0.0) * percent,
        ExpandedLengthPercentage::Calc(_) => 0.0,
    }
}

fn map_available(
    available: Option<f32>,
    field: &'static str,
) -> Result<AvailableSpace, LayoutError> {
    match available {
        None => Ok(AvailableSpace::MaxContent),
        Some(value) if value.is_finite() && value >= 0.0 => Ok(AvailableSpace::Definite(value)),
        Some(_) => Err(LayoutError::InvalidAvailableSpace(field)),
    }
}

fn collect_layout(
    taffy: &TaffyTree<LeafContext>,
    reverse: &HashMap<TaffyNodeId, LayoutNodeId>,
    root: LayoutNodeId,
    root_taffy: TaffyNodeId,
) -> Result<LayoutResult, LayoutError> {
    let mut nodes: Vec<(LayoutNodeId, NodeLayout)> = Vec::new();
    let mut stack = vec![(root_taffy, 0.0_f32, 0.0_f32)];
    while let Some((node, parent_x, parent_y)) = stack.pop() {
        let layout = taffy.layout(node)?;
        let x = parent_x + layout.location.x;
        let y = parent_y + layout.location.y;
        if let Some(id) = reverse.get(&node).copied() {
            nodes.push((
                id,
                NodeLayout {
                    id,
                    x,
                    y,
                    width: layout.size.width,
                    height: layout.size.height,
                    order: layout.order,
                },
            ));
        }
        let mut index = 0;
        while let Ok(child) = taffy.child_at_index(node, index) {
            let is_out_of_flow = taffy
                .style(child)
                .is_ok_and(|style| style.position.is_out_of_flow());
            if !is_out_of_flow {
                stack.push((child, x, y));
            }
            index += 1;
        }
        for hoisted in taffy.hoisted_children(node)? {
            stack.push((*hoisted, x, y));
        }
    }
    nodes.sort_unstable_by_key(|(id, _)| *id);
    Ok(LayoutResult { root, nodes })
}

// Re-export TextError so layout users can match measurer errors without another import.
impl From<TextError> for LayoutError {
    fn from(error: TextError) -> Self {
        Self::Measure(MeasureError::Text(error))
    }
}
