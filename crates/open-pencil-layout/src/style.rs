//! Layout style model and conversion to Taffy styles.

use taffy::geometry::{Line, MinMax, Rect, Size};
use taffy::style::{
    AlignContent as TaffyAlignContent, AlignItems as TaffyAlignItems, AlignSelf as TaffyAlignSelf,
    Dimension as TaffyDimension, Display as TaffyDisplay, FlexDirection as TaffyFlexDirection,
    FlexWrap as TaffyFlexWrap, GridAutoFlow as TaffyGridAutoFlow,
    GridPlacement as TaffyGridPlacement, GridTemplateComponent, GridTemplateRepetition,
    LengthPercentage, LengthPercentageAuto, MaxTrackSizingFunction, MinTrackSizingFunction,
    Position as TaffyPosition, RepetitionCount as TaffyRepetitionCount, Style as TaffyStyle,
    TrackSizingFunction,
};
use taffy::style_helpers::{
    FromFr, FromLength, FromPercent, TaffyAuto, TaffyFitContent,
    TaffyGridLine as TaffyGridLineTrait, TaffyGridSpan as TaffyGridSpanTrait, TaffyMaxContent,
    TaffyMinContent,
};

use crate::error::LayoutError;

/// Four-sided edge values such as padding, border, margin, or insets.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Edges<T> {
    /// Top edge.
    pub top: T,
    /// Right edge.
    pub right: T,
    /// Bottom edge.
    pub bottom: T,
    /// Left edge.
    pub left: T,
}

impl<T: Copy> Edges<T> {
    /// Creates edges with the same value on every side.
    pub const fn all(value: T) -> Self {
        Self {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }
}

impl<T> Edges<T> {
    /// Creates edges in CSS order: top, right, bottom, left.
    pub const fn new(top: T, right: T, bottom: T, left: T) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }
}

/// Row and column gaps between flex or grid items.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Gap {
    /// Gap between rows (vertical gap).
    pub row: f32,
    /// Gap between columns (horizontal gap).
    pub column: f32,
}

impl Gap {
    /// Creates a gap from row and column values.
    pub const fn new(row: f32, column: f32) -> Self {
        Self { row, column }
    }
}

/// A non-negative length used by padding, borders, and gaps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LayoutLength {
    /// Absolute logical pixels.
    Px(f32),
    /// Percentage of the containing block's inline size, in CSS points (`50.0` is 50%).
    Percent(f32),
}

impl Default for LayoutLength {
    fn default() -> Self {
        Self::Px(0.0)
    }
}

/// A length that may also be `auto`, used by margins and insets.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum AutoLength {
    /// Automatic length (`margin: auto`, or an unset inset).
    #[default]
    Auto,
    /// Absolute logical pixels.
    Px(f32),
    /// Percentage of the containing block size, in CSS points (`50.0` is 50%).
    Percent(f32),
}

/// How a node's width, height, minimum, or maximum is sized.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum LayoutDimension {
    /// CSS `auto` sizing.
    #[default]
    Auto,
    /// Size to the node's content (design-editor "hug").
    Hug,
    /// Fill the remaining space of the parent (design-editor "fill").
    Fill,
    /// Fixed size in logical pixels.
    Fixed(f32),
    /// Percentage of the containing block size, in CSS points (`50.0` is 50%).
    Percent(f32),
}

/// Layout mode for a node's children.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Display {
    /// Flexbox layout.
    #[default]
    Flex,
    /// CSS grid layout.
    Grid,
    /// The node and its subtree are not laid out and take no space.
    None,
}

/// Main axis of a flex container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FlexDirection {
    /// Left to right.
    Row,
    /// Top to bottom (the default for design-editor frames).
    #[default]
    Column,
    /// Right to left.
    RowReverse,
    /// Bottom to top.
    ColumnReverse,
}

impl FlexDirection {
    fn is_row(self) -> bool {
        matches!(self, Self::Row | Self::RowReverse)
    }
}

/// Whether flex items wrap onto multiple lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FlexWrap {
    /// Keep all items on one line.
    #[default]
    NoWrap,
    /// Wrap onto new lines in the cross-axis direction.
    Wrap,
    /// Wrap and reverse the cross-axis line order.
    WrapReverse,
}

/// Distribution of free space between and around items along a flex or grid axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlignContent {
    /// Pack items at the start of the axis.
    Start,
    /// Pack items at the end of the axis.
    End,
    /// Pack items toward the flex-relative start.
    FlexStart,
    /// Pack items toward the flex-relative end.
    FlexEnd,
    /// Center items on the axis.
    Center,
    /// Stretch items to fill the axis.
    Stretch,
    /// Flush first and last items, distributing space between items.
    SpaceBetween,
    /// Distribute space with half-size gaps at the edges.
    SpaceAround,
    /// Distribute space with equal gaps everywhere.
    SpaceEvenly,
    /// Layout-mode default alignment.
    #[default]
    Normal,
}

/// Alignment of free space along the main axis of a flex container.
pub type JustifyContent = AlignContent;

/// Cross-axis or inline-axis alignment of a container's items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlignItems {
    /// Pack items at the start of the axis.
    Start,
    /// Pack items at the end of the axis.
    End,
    /// Pack items toward the flex-relative start.
    FlexStart,
    /// Pack items toward the flex-relative end.
    FlexEnd,
    /// Center items on the cross axis.
    Center,
    /// Align item first baselines.
    Baseline,
    /// Align item first baselines.
    FirstBaseline,
    /// Align item baselines; Taffy aligns first baselines, so this matches `FirstBaseline`.
    LastBaseline,
    /// Stretch items to fill the cross axis.
    #[default]
    Stretch,
    /// Layout-mode default alignment.
    Normal,
}

/// Auto-placement direction for grid items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GridAutoFlow {
    /// Fill rows in turn.
    #[default]
    Row,
    /// Fill columns in turn.
    Column,
    /// Fill rows with dense packing.
    RowDense,
    /// Fill columns with dense packing.
    ColumnDense,
}

/// Placement of a grid item along one axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GridPlacement {
    /// Use the grid auto-placement algorithm.
    #[default]
    Auto,
    /// Place the item at a 1-based grid line (negative counts from the end).
    Line(i16),
    /// Span the given number of tracks.
    Span(u16),
}

/// One end of a grid item's placement along an axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GridLine {
    /// Start line or span.
    pub start: GridPlacement,
    /// End line or span.
    pub end: GridPlacement,
}

/// CSS `position` values supported by the layout adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Position {
    /// Normal flow with inset offsets and acting as a containing block for absolute children.
    #[default]
    Relative,
    /// Take the node out of normal flow and position it against its containing block.
    Absolute,
}

/// Minimum sizing function of a min/max grid track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrackMin {
    /// Fixed length in pixels.
    Fixed(f32),
    /// Percentage of the grid container's size, in CSS points (`50.0` is 50%).
    Percent(f32),
    /// Automatic minimum.
    Auto,
    /// Minimum content size.
    MinContent,
    /// Maximum content size.
    MaxContent,
}

/// Maximum sizing function of a min/max grid track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrackMax {
    /// Fixed length in pixels.
    Fixed(f32),
    /// Percentage of the grid container's size, in CSS points (`50.0` is 50%).
    Percent(f32),
    /// Fraction of remaining free space (`fr`).
    Flex(f32),
    /// Automatic maximum.
    Auto,
    /// Minimum content size.
    MinContent,
    /// Maximum content size.
    MaxContent,
    /// Fit content clamped to the given pixel length.
    FitContent(f32),
}

/// Repetition count for a repeated grid track definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatCount {
    /// Exact number of repetitions.
    Count(u16),
    /// Repeat as many times as fit without overflowing.
    AutoFill,
    /// Repeat as many times as fit, collapsing empty tracks.
    AutoFit,
}

/// A grid track sizing definition.
#[derive(Debug, Clone, PartialEq)]
pub enum Track {
    /// Fixed length in pixels.
    Fixed(f32),
    /// Percentage of the grid container's size, in CSS points (`50.0` is 50%).
    Percent(f32),
    /// Fraction of remaining free space (`fr`).
    Flex(f32),
    /// Automatic track sizing.
    Auto,
    /// Minimum content size.
    MinContent,
    /// Maximum content size.
    MaxContent,
    /// Fit content clamped to the given pixel length.
    FitContent(f32),
    /// Explicit min/max sizing functions.
    MinMax {
        /// Minimum track sizing function.
        min: TrackMin,
        /// Maximum track sizing function.
        max: TrackMax,
    },
    /// Repeat the inner tracks a number of times or as auto repetition.
    Repeat {
        /// Repetition count.
        count: RepeatCount,
        /// Tracks to repeat (must not contain nested repeats).
        tracks: Vec<Self>,
    },
}

/// A complete layout style for one node.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutStyle {
    /// Layout mode for children.
    pub display: Display,
    /// Main axis for flex layout.
    pub flex_direction: FlexDirection,
    /// Wrapping mode for flex layout.
    pub flex_wrap: FlexWrap,
    /// Main-axis free-space distribution for flex, or inline-axis distribution for grid.
    pub justify_content: JustifyContent,
    /// Cross-axis alignment for flex, or block-axis alignment for grid.
    pub align_items: AlignItems,
    /// Per-item cross-axis alignment override.
    pub align_self: Option<AlignItems>,
    /// Cross-axis distribution of flex lines or grid tracks.
    pub align_content: AlignContent,
    /// Inline-axis alignment of grid items.
    pub justify_items: Option<AlignItems>,
    /// Per-item inline-axis alignment override for grid items.
    pub justify_self: Option<AlignItems>,
    /// Row and column gaps.
    pub gap: Gap,
    /// Padding inside the border box.
    pub padding: Edges<LayoutLength>,
    /// Margin outside the border box.
    pub margin: Edges<AutoLength>,
    /// Border widths inside the border box.
    pub border: Edges<LayoutLength>,
    /// Preferred width.
    pub width: LayoutDimension,
    /// Preferred height.
    pub height: LayoutDimension,
    /// Minimum width.
    pub min_width: LayoutDimension,
    /// Minimum height.
    pub min_height: LayoutDimension,
    /// Maximum width.
    pub max_width: LayoutDimension,
    /// Maximum height.
    pub max_height: LayoutDimension,
    /// Flex grow factor.
    pub flex_grow: f32,
    /// Flex shrink factor.
    pub flex_shrink: f32,
    /// Initial main-axis size for flex items.
    pub flex_basis: LayoutDimension,
    /// Explicit grid column tracks.
    pub grid_template_columns: Vec<Track>,
    /// Explicit grid row tracks.
    pub grid_template_rows: Vec<Track>,
    /// Implicit grid column tracks.
    pub grid_auto_columns: Vec<Track>,
    /// Implicit grid row tracks.
    pub grid_auto_rows: Vec<Track>,
    /// Grid auto-placement direction.
    pub grid_auto_flow: GridAutoFlow,
    /// Grid column placement for this item.
    pub grid_column: GridLine,
    /// Grid row placement for this item.
    pub grid_row: GridLine,
    /// Preferred width divided by height.
    pub aspect_ratio: Option<f32>,
    /// Positioning scheme.
    pub position: Position,
    /// Insets for relative offsets and absolute placement.
    pub inset: Edges<AutoLength>,
}

impl Default for LayoutStyle {
    fn default() -> Self {
        Self {
            display: Display::Flex,
            flex_direction: FlexDirection::Column,
            flex_wrap: FlexWrap::NoWrap,
            justify_content: JustifyContent::FlexStart,
            align_items: AlignItems::Stretch,
            align_self: None,
            align_content: AlignContent::Normal,
            justify_items: None,
            justify_self: None,
            gap: Gap::default(),
            padding: Edges::all(LayoutLength::Px(0.0)),
            margin: Edges::all(AutoLength::Px(0.0)),
            border: Edges::all(LayoutLength::Px(0.0)),
            width: LayoutDimension::Auto,
            height: LayoutDimension::Auto,
            min_width: LayoutDimension::Auto,
            min_height: LayoutDimension::Auto,
            max_width: LayoutDimension::Auto,
            max_height: LayoutDimension::Auto,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: LayoutDimension::Auto,
            grid_template_columns: Vec::new(),
            grid_template_rows: Vec::new(),
            grid_auto_columns: Vec::new(),
            grid_auto_rows: Vec::new(),
            grid_auto_flow: GridAutoFlow::Row,
            grid_column: GridLine::default(),
            grid_row: GridLine::default(),
            aspect_ratio: None,
            position: Position::Relative,
            inset: Edges::all(AutoLength::Auto),
        }
    }
}

/// Parent layout properties needed to resolve `Fill` and flex main/cross axes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ParentLayout {
    pub(crate) display: Display,
    pub(crate) flex_direction: FlexDirection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Axis {
    Width,
    Height,
}

impl LayoutStyle {
    pub(crate) fn to_taffy_style(
        &self,
        parent: Option<ParentLayout>,
    ) -> Result<TaffyStyle, LayoutError> {
        let display = match self.display {
            Display::Flex => TaffyDisplay::Flex,
            Display::Grid => TaffyDisplay::Grid,
            Display::None => TaffyDisplay::None,
        };
        let flex_direction = match self.flex_direction {
            FlexDirection::Row => TaffyFlexDirection::Row,
            FlexDirection::Column => TaffyFlexDirection::Column,
            FlexDirection::RowReverse => TaffyFlexDirection::RowReverse,
            FlexDirection::ColumnReverse => TaffyFlexDirection::ColumnReverse,
        };
        let flex_wrap = match self.flex_wrap {
            FlexWrap::NoWrap => TaffyFlexWrap::NoWrap,
            FlexWrap::Wrap => TaffyFlexWrap::Wrap,
            FlexWrap::WrapReverse => TaffyFlexWrap::WrapReverse,
        };
        let padding = map_padding(self.padding)?;
        let border = map_padding(self.border)?;
        let margin = map_auto_edges(self.margin)?;
        let inset = map_auto_edges(self.inset)?;
        let gap = Size {
            width: length_px(validate_non_negative(
                self.gap.column,
                "gap must be finite and non-negative",
            )?),
            height: length_px(validate_non_negative(
                self.gap.row,
                "gap must be finite and non-negative",
            )?),
        };

        let mut context = DimensionContext {
            flex_grow: validate_non_negative(
                self.flex_grow,
                "flex grow must be finite and non-negative",
            )?,
            flex_basis: self.flex_basis,
            align_self: self.align_self.map(map_align_items),
            parent_flex: parent
                .filter(|parent| parent.display == Display::Flex)
                .map(|parent| parent.flex_direction),
            parent_is_grid: parent.is_some_and(|parent| parent.display == Display::Grid),
        };
        let width = map_dimension(self.width, Axis::Width, "width", &mut context)?;
        let height = map_dimension(self.height, Axis::Height, "height", &mut context)?;
        let flex_basis = map_flex_basis(context.flex_basis)?;

        let aspect_ratio = match self.aspect_ratio {
            Some(ratio) if ratio.is_finite() && ratio > 0.0 => Some(ratio),
            Some(_) => {
                return Err(LayoutError::InvalidStyle(
                    "aspect ratio must be finite and positive",
                ));
            }
            None => None,
        };
        let position = match self.position {
            Position::Relative => TaffyPosition::Relative,
            Position::Absolute => TaffyPosition::Absolute,
        };
        Ok(TaffyStyle {
            display,
            flex_direction,
            flex_wrap,
            justify_content: map_align_content(self.justify_content),
            align_items: map_align_items(self.align_items),
            align_self: context.align_self,
            align_content: map_align_content(self.align_content),
            justify_items: self
                .justify_items
                .map_or(TaffyAlignItems::NORMAL, map_align_items),
            justify_self: self.justify_self.map(map_align_items),
            padding,
            border,
            margin,
            inset,
            gap,
            size: Size { width, height },
            flex_grow: context.flex_grow,
            flex_shrink: validate_non_negative(
                self.flex_shrink,
                "flex shrink must be finite and non-negative",
            )?,
            flex_basis,
            min_size: Size {
                width: map_min_max(self.min_width, "min width")?,
                height: map_min_max(self.min_height, "min height")?,
            },
            max_size: Size {
                width: map_min_max(self.max_width, "max width")?,
                height: map_min_max(self.max_height, "max height")?,
            },
            aspect_ratio,
            position,
            grid_template_columns: grid_template(&self.grid_template_columns)?,
            grid_template_rows: grid_template(&self.grid_template_rows)?,
            grid_auto_columns: grid_auto_tracks(&self.grid_auto_columns)?,
            grid_auto_rows: grid_auto_tracks(&self.grid_auto_rows)?,
            grid_auto_flow: match self.grid_auto_flow {
                GridAutoFlow::Row => TaffyGridAutoFlow::Row,
                GridAutoFlow::Column => TaffyGridAutoFlow::Column,
                GridAutoFlow::RowDense => TaffyGridAutoFlow::RowDense,
                GridAutoFlow::ColumnDense => TaffyGridAutoFlow::ColumnDense,
            },
            grid_column: Line {
                start: map_grid_placement(self.grid_column.start)?,
                end: map_grid_placement(self.grid_column.end)?,
            },
            grid_row: Line {
                start: map_grid_placement(self.grid_row.start)?,
                end: map_grid_placement(self.grid_row.end)?,
            },
            ..TaffyStyle::default()
        })
    }
}

fn validate_finite(value: f32, field: &'static str) -> Result<f32, LayoutError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(LayoutError::InvalidStyle(field))
    }
}

fn validate_non_negative(value: f32, field: &'static str) -> Result<f32, LayoutError> {
    let value = validate_finite(value, field)?;
    if value < 0.0 {
        Err(LayoutError::InvalidStyle(field))
    } else {
        Ok(value)
    }
}

fn length_px(value: f32) -> LengthPercentage {
    <LengthPercentage as FromLength>::from_length(value)
}

fn length_percent(value: f32) -> LengthPercentage {
    <LengthPercentage as FromPercent>::from_percent(value * 0.01)
}

fn length_auto_px(value: f32) -> LengthPercentageAuto {
    <LengthPercentageAuto as FromLength>::from_length(value)
}

fn length_auto_percent(value: f32) -> LengthPercentageAuto {
    <LengthPercentageAuto as FromPercent>::from_percent(value * 0.01)
}

fn length_auto() -> LengthPercentageAuto {
    <LengthPercentageAuto as TaffyAuto>::AUTO
}

fn dimension_px(value: f32) -> TaffyDimension {
    <TaffyDimension as FromLength>::from_length(value)
}

fn dimension_percent(value: f32) -> TaffyDimension {
    <TaffyDimension as FromPercent>::from_percent(value * 0.01)
}

fn dimension_fraction(value: f32) -> TaffyDimension {
    <TaffyDimension as FromPercent>::from_percent(value)
}

fn dimension_auto() -> TaffyDimension {
    <TaffyDimension as TaffyAuto>::AUTO
}

fn map_padding(edges: Edges<LayoutLength>) -> Result<Rect<LengthPercentage>, LayoutError> {
    let map = |length: LayoutLength| -> Result<LengthPercentage, LayoutError> {
        match length {
            LayoutLength::Px(value) => Ok(length_px(validate_non_negative(
                value,
                "padding and border must be finite and non-negative",
            )?)),
            LayoutLength::Percent(value) => Ok(length_percent(validate_non_negative(
                value,
                "padding and border percentages must be finite and non-negative",
            )?)),
        }
    };
    Ok(Rect {
        left: map(edges.left)?,
        right: map(edges.right)?,
        top: map(edges.top)?,
        bottom: map(edges.bottom)?,
    })
}

fn map_auto_edges(edges: Edges<AutoLength>) -> Result<Rect<LengthPercentageAuto>, LayoutError> {
    let map = |length: AutoLength| -> Result<LengthPercentageAuto, LayoutError> {
        match length {
            AutoLength::Auto => Ok(length_auto()),
            AutoLength::Px(value) => Ok(length_auto_px(validate_finite(
                value,
                "margin and inset lengths must be finite",
            )?)),
            AutoLength::Percent(value) => Ok(length_auto_percent(validate_finite(
                value,
                "margin and inset percentages must be finite",
            )?)),
        }
    };
    Ok(Rect {
        left: map(edges.left)?,
        right: map(edges.right)?,
        top: map(edges.top)?,
        bottom: map(edges.bottom)?,
    })
}

struct DimensionContext {
    flex_grow: f32,
    flex_basis: LayoutDimension,
    align_self: Option<TaffyAlignSelf>,
    parent_flex: Option<FlexDirection>,
    parent_is_grid: bool,
}

fn map_dimension(
    dimension: LayoutDimension,
    axis: Axis,
    field: &'static str,
    context: &mut DimensionContext,
) -> Result<TaffyDimension, LayoutError> {
    Ok(match dimension {
        LayoutDimension::Auto | LayoutDimension::Hug => dimension_auto(),
        LayoutDimension::Fixed(value) => dimension_px(validate_non_negative(value, field)?),
        LayoutDimension::Percent(value) => dimension_percent(validate_non_negative(value, field)?),
        LayoutDimension::Fill => match context.parent_flex {
            Some(direction) => {
                let is_main = match axis {
                    Axis::Width => direction.is_row(),
                    Axis::Height => !direction.is_row(),
                };
                if is_main {
                    if matches!(
                        context.flex_basis,
                        LayoutDimension::Auto | LayoutDimension::Hug | LayoutDimension::Fill
                    ) {
                        context.flex_basis = LayoutDimension::Fixed(0.0);
                    }
                    if context.flex_grow == 0.0 {
                        context.flex_grow = 1.0;
                    }
                    dimension_auto()
                } else {
                    if context.align_self.is_none() {
                        context.align_self = Some(TaffyAlignSelf::STRETCH);
                    }
                    dimension_auto()
                }
            }
            None if context.parent_is_grid => dimension_auto(),
            None => dimension_fraction(1.0),
        },
    })
}

fn map_flex_basis(basis: LayoutDimension) -> Result<TaffyDimension, LayoutError> {
    match basis {
        LayoutDimension::Auto | LayoutDimension::Hug | LayoutDimension::Fill => {
            Ok(dimension_auto())
        }
        LayoutDimension::Fixed(value) => Ok(dimension_px(validate_non_negative(
            value,
            "flex basis must be finite and non-negative",
        )?)),
        LayoutDimension::Percent(value) => Ok(dimension_percent(validate_non_negative(
            value,
            "flex basis percentage must be finite and non-negative",
        )?)),
    }
}

fn map_min_max(
    dimension: LayoutDimension,
    field: &'static str,
) -> Result<LengthPercentageAuto, LayoutError> {
    match dimension {
        LayoutDimension::Auto | LayoutDimension::Hug | LayoutDimension::Fill => Ok(length_auto()),
        LayoutDimension::Fixed(value) => Ok(length_auto_px(validate_non_negative(value, field)?)),
        LayoutDimension::Percent(value) => {
            Ok(length_auto_percent(validate_non_negative(value, field)?))
        }
    }
}

fn map_align_items(items: AlignItems) -> TaffyAlignItems {
    match items {
        AlignItems::Start => TaffyAlignItems::START,
        AlignItems::End => TaffyAlignItems::END,
        AlignItems::FlexStart => TaffyAlignItems::FLEX_START,
        AlignItems::FlexEnd => TaffyAlignItems::FLEX_END,
        AlignItems::Center => TaffyAlignItems::CENTER,
        AlignItems::Baseline | AlignItems::FirstBaseline | AlignItems::LastBaseline => {
            TaffyAlignItems::BASELINE
        }
        AlignItems::Stretch => TaffyAlignItems::STRETCH,
        AlignItems::Normal => TaffyAlignItems::NORMAL,
    }
}

fn map_align_content(content: AlignContent) -> TaffyAlignContent {
    match content {
        AlignContent::Start => TaffyAlignContent::START,
        AlignContent::End => TaffyAlignContent::END,
        AlignContent::FlexStart => TaffyAlignContent::FLEX_START,
        AlignContent::FlexEnd => TaffyAlignContent::FLEX_END,
        AlignContent::Center => TaffyAlignContent::CENTER,
        AlignContent::Stretch => TaffyAlignContent::STRETCH,
        AlignContent::SpaceBetween => TaffyAlignContent::SPACE_BETWEEN,
        AlignContent::SpaceAround => TaffyAlignContent::SPACE_AROUND,
        AlignContent::SpaceEvenly => TaffyAlignContent::SPACE_EVENLY,
        AlignContent::Normal => TaffyAlignContent::NORMAL,
    }
}

fn map_grid_placement(placement: GridPlacement) -> Result<TaffyGridPlacement<String>, LayoutError> {
    match placement {
        GridPlacement::Auto => Ok(TaffyGridPlacement::Auto),
        GridPlacement::Line(index) => {
            if index == 0 {
                return Err(LayoutError::InvalidStyle("grid line index 0 is invalid"));
            }
            Ok(<TaffyGridPlacement<String> as TaffyGridLineTrait>::from_line_index(index))
        }
        GridPlacement::Span(span) => {
            if span == 0 {
                return Err(LayoutError::InvalidStyle("grid span must be at least 1"));
            }
            Ok(<TaffyGridPlacement<String> as TaffyGridSpanTrait>::from_span(span))
        }
    }
}

fn grid_template(tracks: &[Track]) -> Result<Vec<GridTemplateComponent<String>>, LayoutError> {
    let mut output = Vec::with_capacity(tracks.len());
    for track in tracks {
        match track {
            Track::Repeat {
                count,
                tracks: repeated,
            } => {
                if repeated.is_empty() {
                    return Err(LayoutError::InvalidStyle(
                        "grid repeat must contain at least one track",
                    ));
                }
                let mut taffy_tracks = Vec::with_capacity(repeated.len());
                for repeated_track in repeated {
                    if matches!(repeated_track, Track::Repeat { .. }) {
                        return Err(LayoutError::InvalidStyle(
                            "nested grid repeats are not supported",
                        ));
                    }
                    taffy_tracks.push(single_track(repeated_track)?);
                }
                let count = match count {
                    RepeatCount::Count(value) => {
                        if *value == 0 {
                            return Err(LayoutError::InvalidStyle(
                                "grid repeat count must be at least 1",
                            ));
                        }
                        TaffyRepetitionCount::Count(*value)
                    }
                    RepeatCount::AutoFill => TaffyRepetitionCount::AutoFill,
                    RepeatCount::AutoFit => TaffyRepetitionCount::AutoFit,
                };
                output.push(GridTemplateComponent::Repeat(GridTemplateRepetition {
                    count,
                    tracks: taffy_tracks,
                    line_names: Vec::new(),
                }));
            }
            _ => output.push(GridTemplateComponent::Single(single_track(track)?)),
        }
    }
    Ok(output)
}

fn grid_auto_tracks(tracks: &[Track]) -> Result<Vec<TrackSizingFunction>, LayoutError> {
    let mut output = Vec::with_capacity(tracks.len());
    for track in tracks {
        output.push(single_track(track)?);
    }
    Ok(output)
}

fn single_track(track: &Track) -> Result<TrackSizingFunction, LayoutError> {
    match track {
        Track::Fixed(value) => {
            let value =
                validate_non_negative(*value, "grid track length must be finite and non-negative")?;
            Ok(MinMax {
                min: <MinTrackSizingFunction as FromLength>::from_length(value),
                max: <MaxTrackSizingFunction as FromLength>::from_length(value),
            })
        }
        Track::Percent(value) => {
            let value = validate_non_negative(
                *value,
                "grid track percentage must be finite and non-negative",
            )?;
            Ok(MinMax {
                min: <MinTrackSizingFunction as FromPercent>::from_percent(value * 0.01),
                max: <MaxTrackSizingFunction as FromPercent>::from_percent(value * 0.01),
            })
        }
        Track::Flex(value) => {
            let value =
                validate_non_negative(*value, "grid flex track must be finite and non-negative")?;
            Ok(MinMax {
                min: <MinTrackSizingFunction as TaffyAuto>::AUTO,
                max: <MaxTrackSizingFunction as FromFr>::from_fr(value),
            })
        }
        Track::Auto => Ok(<TrackSizingFunction as TaffyAuto>::AUTO),
        Track::MinContent => Ok(<TrackSizingFunction as TaffyMinContent>::MIN_CONTENT),
        Track::MaxContent => Ok(<TrackSizingFunction as TaffyMaxContent>::MAX_CONTENT),
        Track::FitContent(value) => {
            let value =
                validate_non_negative(*value, "fit-content limit must be finite and non-negative")?;
            Ok(<TrackSizingFunction as TaffyFitContent>::fit_content(
                length_px(value),
            ))
        }
        Track::MinMax { min, max } => Ok(MinMax {
            min: map_min_track(*min)?,
            max: map_max_track(*max)?,
        }),
        Track::Repeat { .. } => Err(LayoutError::InvalidStyle(
            "grid repeat is only valid in template rows or columns",
        )),
    }
}

fn map_min_track(track: TrackMin) -> Result<MinTrackSizingFunction, LayoutError> {
    Ok(match track {
        TrackMin::Fixed(value) => {
            <MinTrackSizingFunction as FromLength>::from_length(validate_non_negative(
                value,
                "grid track min length must be finite and non-negative",
            )?)
        }
        TrackMin::Percent(value) => <MinTrackSizingFunction as FromPercent>::from_percent(
            validate_non_negative(
                value,
                "grid track min percentage must be finite and non-negative",
            )? * 0.01,
        ),
        TrackMin::Auto => <MinTrackSizingFunction as TaffyAuto>::AUTO,
        TrackMin::MinContent => <MinTrackSizingFunction as TaffyMinContent>::MIN_CONTENT,
        TrackMin::MaxContent => <MinTrackSizingFunction as TaffyMaxContent>::MAX_CONTENT,
    })
}

fn map_max_track(track: TrackMax) -> Result<MaxTrackSizingFunction, LayoutError> {
    Ok(match track {
        TrackMax::Fixed(value) => {
            <MaxTrackSizingFunction as FromLength>::from_length(validate_non_negative(
                value,
                "grid track max length must be finite and non-negative",
            )?)
        }
        TrackMax::Percent(value) => <MaxTrackSizingFunction as FromPercent>::from_percent(
            validate_non_negative(
                value,
                "grid track max percentage must be finite and non-negative",
            )? * 0.01,
        ),
        TrackMax::Flex(value) => <MaxTrackSizingFunction as FromFr>::from_fr(
            validate_non_negative(value, "grid flex track must be finite and non-negative")?,
        ),
        TrackMax::Auto => <MaxTrackSizingFunction as TaffyAuto>::AUTO,
        TrackMax::MinContent => <MaxTrackSizingFunction as TaffyMinContent>::MIN_CONTENT,
        TrackMax::MaxContent => <MaxTrackSizingFunction as TaffyMaxContent>::MAX_CONTENT,
        TrackMax::FitContent(value) => {
            <MaxTrackSizingFunction as TaffyFitContent>::fit_content(length_px(
                validate_non_negative(value, "fit-content limit must be finite and non-negative")?,
            ))
        }
    })
}
