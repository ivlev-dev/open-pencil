//! Auto layout configuration and computation tool.

use open_pencil_graph::{CounterAxisAlign, LayoutMode, PrimaryAxisAlign, SizingMode};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::layout_engine::{LayoutApplyResult, apply_layout_in_transaction};
use crate::registry::{ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args};
use crate::values::parse_node_id;
use crate::{ToolContext, ToolError};

/// Layout mode override accepted by `apply_layout`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LayoutModeArg {
    /// Horizontal row.
    Horizontal,
    /// Vertical column.
    Vertical,
    /// Grid layout.
    Grid,
}

impl LayoutModeArg {
    pub(crate) const fn to_graph(self) -> LayoutMode {
        match self {
            Self::Horizontal => LayoutMode::Horizontal,
            Self::Vertical => LayoutMode::Vertical,
            Self::Grid => LayoutMode::Grid,
        }
    }
}

/// Primary-axis alignment override.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PrimaryAxisAlignArg {
    /// Pack at the start.
    Min,
    /// Center.
    Center,
    /// Pack at the end.
    Max,
    /// Distribute space between children.
    SpaceBetween,
}

impl PrimaryAxisAlignArg {
    pub(crate) const fn to_graph(self) -> PrimaryAxisAlign {
        match self {
            Self::Min => PrimaryAxisAlign::Min,
            Self::Center => PrimaryAxisAlign::Center,
            Self::Max => PrimaryAxisAlign::Max,
            Self::SpaceBetween => PrimaryAxisAlign::SpaceBetween,
        }
    }
}

/// Counter-axis alignment override.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CounterAxisAlignArg {
    /// Align at the start.
    Min,
    /// Center.
    Center,
    /// Align at the end.
    Max,
    /// Stretch children.
    Stretch,
}

impl CounterAxisAlignArg {
    pub(crate) const fn to_graph(self) -> CounterAxisAlign {
        match self {
            Self::Min => CounterAxisAlign::Min,
            Self::Center => CounterAxisAlign::Center,
            Self::Max => CounterAxisAlign::Max,
            Self::Stretch => CounterAxisAlign::Stretch,
        }
    }
}

/// Sizing mode override.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SizingArg {
    /// Fixed size.
    Fixed,
    /// Hug contents.
    Hug,
    /// Fill available space.
    Fill,
}

impl SizingArg {
    pub(crate) const fn to_graph(self) -> SizingMode {
        match self {
            Self::Fixed => SizingMode::Fixed,
            Self::Hug => SizingMode::Hug,
            Self::Fill => SizingMode::Fill,
        }
    }
}

/// Arguments for `apply_layout`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApplyLayoutArgs {
    /// Auto-layout container node; defaults to the selected node.
    pub node_id: Option<String>,
    /// Optional layout mode to configure before computing.
    pub mode: Option<LayoutModeArg>,
    /// Optional primary gap.
    pub gap: Option<f32>,
    /// Optional row gap.
    pub row_gap: Option<f32>,
    /// Optional column gap.
    pub column_gap: Option<f32>,
    /// Optional uniform padding.
    pub padding: Option<f32>,
    /// Optional top padding.
    pub padding_top: Option<f32>,
    /// Optional right padding.
    pub padding_right: Option<f32>,
    /// Optional bottom padding.
    pub padding_bottom: Option<f32>,
    /// Optional left padding.
    pub padding_left: Option<f32>,
    /// Optional primary-axis alignment.
    pub primary_align: Option<PrimaryAxisAlignArg>,
    /// Optional counter-axis alignment.
    pub counter_align: Option<CounterAxisAlignArg>,
    /// Optional wrap flag.
    pub wrap: Option<bool>,
    /// Optional horizontal sizing mode.
    pub horizontal_sizing: Option<SizingArg>,
    /// Optional vertical sizing mode.
    pub vertical_sizing: Option<SizingArg>,
    /// Optional grid column count.
    pub grid_columns: Option<u16>,
    /// Optional grid row count.
    pub grid_rows: Option<u16>,
    /// Optional available width for the layout root.
    pub available_width: Option<f32>,
    /// Optional available height for the layout root.
    pub available_height: Option<f32>,
}

/// Descriptor for the `apply_layout` tool.
#[must_use]
pub fn apply_layout_tool() -> ToolDef {
    ToolDef {
        info: make_info::<ApplyLayoutArgs>(
            "apply_layout",
            "Configure optional auto-layout properties and compute layout for a container and its children.",
            ToolCategory::Layout,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "root": {"type": "string"},
                    "node_count": {"type": "integer"},
                    "updated": {"type": "integer"},
                    "root_layout": {
                        "type": "object",
                        "properties": {
                            "x": {"type": "number"},
                            "y": {"type": "number"},
                            "width": {"type": "number"},
                            "height": {"type": "number"}
                        }
                    }
                }),
                &["root", "node_count", "updated", "root_layout"],
            ),
        ),
        handler: apply_layout,
    }
}

fn apply_layout(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: ApplyLayoutArgs = parse_args("apply_layout", arguments)?;
    let limits = context.limits().clone();
    let node = match &args.node_id {
        Some(raw) => parse_node_id(context.document(), raw)?,
        None => context.selection().last().copied().ok_or_else(|| {
            ToolError::InvalidInput("node_id or a selected node is required".to_owned())
        })?,
    };
    let node_data = context
        .document()
        .get(node)
        .ok_or_else(|| ToolError::NodeNotFound(node.to_string()))?;
    if !node_data.kind.can_have_children() {
        return Err(ToolError::InvalidInput(
            "apply_layout requires a container node".to_owned(),
        ));
    }
    let existing_layout = node_data.layout;
    let mut layout = existing_layout;
    if let Some(mode) = args.mode {
        layout.mode = mode.to_graph();
    }
    if let Some(gap) = args.gap {
        validate_non_negative("gap", gap)?;
        layout.gap = gap;
    }
    if let Some(row_gap) = args.row_gap {
        validate_non_negative("row_gap", row_gap)?;
        layout.row_gap = row_gap;
    }
    if let Some(column_gap) = args.column_gap {
        validate_non_negative("column_gap", column_gap)?;
        layout.column_gap = column_gap;
    }
    if let Some(padding) = args.padding {
        validate_non_negative("padding", padding)?;
        layout.padding = open_pencil_graph::Padding::uniform(padding);
    }
    if let Some(value) = args.padding_top {
        validate_non_negative("padding_top", value)?;
        layout.padding.top = value;
    }
    if let Some(value) = args.padding_right {
        validate_non_negative("padding_right", value)?;
        layout.padding.right = value;
    }
    if let Some(value) = args.padding_bottom {
        validate_non_negative("padding_bottom", value)?;
        layout.padding.bottom = value;
    }
    if let Some(value) = args.padding_left {
        validate_non_negative("padding_left", value)?;
        layout.padding.left = value;
    }
    if let Some(align) = args.primary_align {
        layout.primary_align = align.to_graph();
    }
    if let Some(align) = args.counter_align {
        layout.counter_align = align.to_graph();
    }
    if let Some(wrap) = args.wrap {
        layout.wrap = wrap;
    }
    if let Some(sizing) = args.horizontal_sizing {
        layout.horizontal_sizing = sizing.to_graph();
    }
    if let Some(sizing) = args.vertical_sizing {
        layout.vertical_sizing = sizing.to_graph();
    }
    if let Some(columns) = args.grid_columns {
        if columns == 0 || columns > open_pencil_graph::MAX_GRID_TRACKS {
            return Err(ToolError::InvalidInput(
                "grid_columns must be between 1 and the grid track limit".to_owned(),
            ));
        }
        layout.grid_columns = columns;
    }
    if let Some(rows) = args.grid_rows {
        if rows == 0 || rows > open_pencil_graph::MAX_GRID_TRACKS {
            return Err(ToolError::InvalidInput(
                "grid_rows must be between 1 and the grid track limit".to_owned(),
            ));
        }
        layout.grid_rows = rows;
    }
    if !layout.is_valid() {
        return Err(ToolError::InvalidInput(
            "layout parameters are outside valid ranges".to_owned(),
        ));
    }
    for (field, value) in [
        ("available_width", args.available_width),
        ("available_height", args.available_height),
    ] {
        if let Some(value) = value
            && (!value.is_finite() || value <= 0.0)
        {
            return Err(ToolError::InvalidInput(format!(
                "{field} must be finite and positive"
            )));
        }
    }
    let available_width = args.available_width;
    let available_height = args.available_height;
    let max_nodes = limits.max_tree_nodes;
    let result = context.transact("Apply layout", |transaction| {
        if layout != existing_layout {
            transaction.set_layout(node, layout)?;
        }
        apply_layout_in_transaction(
            transaction,
            node,
            available_width,
            available_height,
            max_nodes,
        )
    })?;
    Ok(layout_result_json(result))
}

fn layout_result_json(result: LayoutApplyResult) -> Value {
    json!({
        "root": result.root.to_string(),
        "node_count": result.node_count,
        "updated": result.updated,
        "root_layout": {
            "x": result.root_layout.x,
            "y": result.root_layout.y,
            "width": result.root_layout.width,
            "height": result.root_layout.height,
            "order": result.root_layout.order,
        },
    })
}

fn validate_non_negative(field: &str, value: f32) -> Result<(), ToolError> {
    if !value.is_finite() || value < 0.0 {
        Err(ToolError::InvalidInput(format!(
            "{field} must be finite and non-negative"
        )))
    } else {
        Ok(())
    }
}
