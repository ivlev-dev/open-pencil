//! Maps document nodes onto `open-pencil-layout` and writes computed geometry back.

use std::collections::{HashMap, HashSet};

use open_pencil_graph::{
    Document, Node, NodeId, NodeKind, SizingMode, TextAutoResize, TextPayload, TextWrap,
    Transaction, Transform,
};
use open_pencil_layout::{
    AlignContent, AlignItems, AutoLength, Display, Edges, FlexDirection, FlexWrap, Gap,
    JustifyContent, LayoutDimension, LayoutLength, LayoutNode, LayoutNodeId, LayoutRequest,
    LayoutStyle, LayoutTree, NodeLayout, RepeatCount, TextContent, Track,
};
use open_pencil_text::{LineHeight, TextAlign as TextStyleAlign, TextEngine, TextStyle, WordBreak};

use crate::{ToolError, context::DEFAULT_MAX_TREE_NODES};

/// Summary of one layout pass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutApplyResult {
    /// Root node that was laid out.
    pub root: NodeId,
    /// Computed geometry of the root.
    pub root_layout: NodeLayout,
    /// Number of nodes included in the layout pass.
    pub node_count: usize,
    /// Number of nodes whose transform changed.
    pub updated: usize,
}

/// Computes auto layout for a node subtree and applies changes inside `transaction`.
///
/// The node must already have an active auto-layout mode. Only descendants of auto-layout
/// containers participate; a child without auto layout is treated as a fixed-size leaf.
pub fn apply_layout_in_transaction(
    transaction: &mut Transaction<'_>,
    root: NodeId,
    available_width: Option<f32>,
    available_height: Option<f32>,
    max_nodes: usize,
) -> Result<LayoutApplyResult, ToolError> {
    let (root_layout_id, mut tree, mapping) = {
        let document = transaction.document();
        let root_node = document
            .get(root)
            .ok_or_else(|| ToolError::NodeNotFound(root.to_string()))?;
        if root_node.layout.mode == open_pencil_graph::LayoutMode::None {
            return Err(ToolError::InvalidInput(
                "node has no auto layout; configure a layout mode first".to_owned(),
            ));
        }
        let max_nodes = max_nodes.clamp(1, DEFAULT_MAX_TREE_NODES);
        let mut builder = TreeBuilder {
            document,
            nodes: Vec::new(),
            mapping: Vec::new(),
            visited: HashSet::new(),
            max_depth: 512,
            max_nodes,
            root,
        };
        let root_layout_id = builder
            .visit(root, 0)?
            .ok_or_else(|| ToolError::NodeNotFound(root.to_string()))?;
        let tree = LayoutTree::from_nodes(&builder.nodes)?;
        (root_layout_id, tree, builder.mapping)
    };
    let root_width = transaction
        .document()
        .get(root)
        .map(|node| node.transform.width.max(1.0));
    let request = LayoutRequest {
        root: root_layout_id,
        available_width: available_width.or(root_width),
        available_height,
    };
    let mut text_engine = TextEngine::new();
    let result = tree.compute_layout(&request, &mut text_engine)?;
    let root_layout = result
        .root_layout()
        .ok_or_else(|| ToolError::InvalidInput("layout produced no root geometry".to_owned()))?;
    let by_layout: HashMap<LayoutNodeId, NodeId> = mapping.iter().copied().collect();
    let mut updates: Vec<(NodeId, Transform)> = Vec::new();
    for (layout_id, layout) in result.iter() {
        let Some(node_id) = by_layout.get(&layout_id).copied() else {
            continue;
        };
        let Some(existing) = transaction.document().get(node_id) else {
            continue;
        };
        let (local_x, local_y) = if node_id == root {
            (existing.transform.x, existing.transform.y)
        } else {
            let Some(parent) = transaction.document().parent(node_id) else {
                continue;
            };
            let parent_layout_id = encode_node_id(parent);
            let Some(parent_layout) = result.get(parent_layout_id) else {
                continue;
            };
            (layout.x - parent_layout.x, layout.y - parent_layout.y)
        };
        let next = Transform {
            x: local_x,
            y: local_y,
            width: layout.width.max(0.0),
            height: layout.height.max(0.0),
            rotation: existing.transform.rotation,
        };
        if next != existing.transform && next.is_valid() {
            updates.push((node_id, next));
        }
    }
    let updated = updates.len();
    for (node_id, transform) in updates {
        transaction.set_transform(node_id, transform)?;
    }
    Ok(LayoutApplyResult {
        root,
        root_layout,
        node_count: result.len(),
        updated,
    })
}

fn encode_node_id(id: NodeId) -> LayoutNodeId {
    LayoutNodeId::new((u64::from(id.index()) << 32) | u64::from(id.generation()))
}

struct TreeBuilder<'a> {
    document: &'a Document,
    nodes: Vec<LayoutNode>,
    mapping: Vec<(LayoutNodeId, NodeId)>,
    visited: HashSet<NodeId>,
    max_depth: usize,
    max_nodes: usize,
    root: NodeId,
}

impl TreeBuilder<'_> {
    fn visit(&mut self, node_id: NodeId, depth: usize) -> Result<Option<LayoutNodeId>, ToolError> {
        if depth > self.max_depth {
            return Err(ToolError::LimitExceeded(format!(
                "layout subtree exceeds the {}-level depth limit",
                self.max_depth
            )));
        }
        if self.nodes.len() >= self.max_nodes {
            return Err(ToolError::LimitExceeded(format!(
                "layout subtree exceeds the {}-node limit",
                self.max_nodes
            )));
        }
        if !self.visited.insert(node_id) {
            return Ok(None);
        }
        let node = self
            .document
            .get(node_id)
            .ok_or_else(|| ToolError::NodeNotFound(node_id.to_string()))?
            .clone();
        let layout_id = encode_node_id(node_id);
        let is_root = node_id == self.root;
        let auto_layout_container = node.layout.mode != open_pencil_graph::LayoutMode::None
            && node.kind.can_have_children();
        let mut children = Vec::new();
        if is_root || auto_layout_container {
            for child in &node.children {
                if let Some(child_id) = self.visit(*child, depth.saturating_add(1))? {
                    children.push(child_id);
                }
            }
        }
        let style = style_for_node(&node);
        let text = text_content(&node);
        self.nodes.push(LayoutNode {
            id: layout_id,
            style,
            children,
            text,
        });
        self.mapping.push((layout_id, node_id));
        Ok(Some(layout_id))
    }
}

fn style_for_node(node: &Node) -> LayoutStyle {
    let mut style = LayoutStyle::default();
    let layout = node.layout;
    let active = layout.mode != open_pencil_graph::LayoutMode::None;
    style.display = match layout.mode {
        open_pencil_graph::LayoutMode::Grid => Display::Grid,
        _ => Display::Flex,
    };
    style.flex_direction = match layout.mode {
        open_pencil_graph::LayoutMode::Horizontal => FlexDirection::Row,
        _ => FlexDirection::Column,
    };
    if active {
        style.flex_wrap = if layout.wrap {
            FlexWrap::Wrap
        } else {
            FlexWrap::NoWrap
        };
        style.justify_content = match layout.primary_align {
            open_pencil_graph::PrimaryAxisAlign::Min => JustifyContent::FlexStart,
            open_pencil_graph::PrimaryAxisAlign::Center => JustifyContent::Center,
            open_pencil_graph::PrimaryAxisAlign::Max => JustifyContent::FlexEnd,
            open_pencil_graph::PrimaryAxisAlign::SpaceBetween => JustifyContent::SpaceBetween,
        };
        style.align_items = match layout.counter_align {
            open_pencil_graph::CounterAxisAlign::Min => AlignItems::FlexStart,
            open_pencil_graph::CounterAxisAlign::Center => AlignItems::Center,
            open_pencil_graph::CounterAxisAlign::Max => AlignItems::FlexEnd,
            open_pencil_graph::CounterAxisAlign::Stretch => AlignItems::Stretch,
        };
        style.align_content = AlignContent::Normal;
        let row_gap = if layout.row_gap > 0.0 {
            layout.row_gap
        } else {
            layout.gap
        };
        let column_gap = if layout.column_gap > 0.0 {
            layout.column_gap
        } else {
            layout.gap
        };
        style.gap = Gap::new(row_gap, column_gap);
        style.padding = Edges::new(
            LayoutLength::Px(layout.padding.top),
            LayoutLength::Px(layout.padding.right),
            LayoutLength::Px(layout.padding.bottom),
            LayoutLength::Px(layout.padding.left),
        );
        style.width = sizing_dimension(layout.horizontal_sizing, node.transform.width);
        style.height = sizing_dimension(layout.vertical_sizing, node.transform.height);
        if layout.mode == open_pencil_graph::LayoutMode::Grid {
            style.grid_template_columns = vec![Track::Repeat {
                count: RepeatCount::Count(layout.grid_columns.max(1)),
                tracks: vec![Track::Flex(1.0)],
            }];
            style.grid_auto_rows = vec![Track::Auto];
        }
    } else {
        style.width = LayoutDimension::Fixed(node.transform.width.max(0.0));
        style.height = LayoutDimension::Fixed(node.transform.height.max(0.0));
        style.margin = Edges::all(AutoLength::Px(0.0));
        style.padding = Edges::all(LayoutLength::Px(0.0));
        style.gap = Gap::default();
    }
    if matches!(node.kind, NodeKind::Text | NodeKind::Spec)
        && let Some(payload) = node.text.as_deref()
    {
        let wrap = payload.wrap;
        let auto_resize = payload.auto_resize;
        let width = node.transform.width.max(0.0);
        let height = node.transform.height.max(0.0);
        style.width = match (wrap, auto_resize) {
            (TextWrap::NoWrap, _) | (_, TextAutoResize::WidthAndHeight) => LayoutDimension::Auto,
            _ => LayoutDimension::Fixed(width),
        };
        style.height = match auto_resize {
            TextAutoResize::Height | TextAutoResize::WidthAndHeight => LayoutDimension::Auto,
            TextAutoResize::None => LayoutDimension::Fixed(height),
        };
    }
    style
}

fn sizing_dimension(sizing: SizingMode, fixed: f32) -> LayoutDimension {
    match sizing {
        SizingMode::Fixed => LayoutDimension::Fixed(fixed.max(0.0)),
        SizingMode::Hug => LayoutDimension::Hug,
        SizingMode::Fill => LayoutDimension::Fill,
    }
}

fn text_content(node: &Node) -> Option<TextContent> {
    if !matches!(
        node.kind,
        NodeKind::Text | NodeKind::Spec | NodeKind::Sticky | NodeKind::ShapeWithText
    ) {
        return None;
    }
    let payload = node.text.as_deref()?;
    if payload.content.is_empty() {
        return None;
    }
    Some(TextContent::new(
        payload.content.to_string(),
        text_style(payload, node.transform.width),
    ))
}

fn text_style(payload: &TextPayload, width: f32) -> TextStyle {
    let family = if payload.font_family.trim().is_empty() {
        String::from("Inter")
    } else {
        payload.font_family.to_string()
    };
    let align = match payload.align {
        open_pencil_graph::TextAlign::Left => TextStyleAlign::Left,
        open_pencil_graph::TextAlign::Center => TextStyleAlign::Center,
        open_pencil_graph::TextAlign::Right => TextStyleAlign::Right,
        open_pencil_graph::TextAlign::Justified => TextStyleAlign::Justify,
    };
    let mut style = TextStyle::default()
        .with_family(family)
        .with_size(payload.font_size)
        .with_weight(payload.font_weight.clamp(1, 1000))
        .with_italic(payload.italic)
        .with_letter_spacing(payload.letter_spacing)
        .with_align(align);
    style.line_height = match payload.line_height {
        Some(px) if px.is_finite() && px > 0.0 => LineHeight::Pixels(px),
        _ => LineHeight::Normal,
    };
    style.word_break = match payload.wrap {
        TextWrap::Character => WordBreak::BreakAll,
        TextWrap::Word | TextWrap::NoWrap => WordBreak::Normal,
    };
    if payload.wrap != TextWrap::NoWrap && width > 0.0 {
        style.max_width = Some(width);
    }
    style
}
