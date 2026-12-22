//! Auto layout parameters.

use serde::{Deserialize, Serialize};

/// Layout mode of a container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutMode {
    /// Free positioning.
    #[default]
    None,
    /// Horizontal flex layout.
    Horizontal,
    /// Vertical flex layout.
    Vertical,
    /// Grid layout.
    Grid,
}

/// Alignment along the primary axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrimaryAxisAlign {
    /// Pack at the start.
    #[default]
    Min,
    /// Center.
    Center,
    /// Pack at the end.
    Max,
    /// Distribute space between children.
    SpaceBetween,
}

/// Alignment along the counter axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CounterAxisAlign {
    /// Align at the start.
    #[default]
    Min,
    /// Center.
    Center,
    /// Align at the end.
    Max,
    /// Stretch children across the counter axis.
    Stretch,
}

/// Sizing behavior along one axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SizingMode {
    /// Fixed size.
    #[default]
    Fixed,
    /// Size to fit content.
    Hug,
    /// Fill available space.
    Fill,
}

/// Padding around the content of a container.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Padding {
    /// Top padding.
    pub top: f32,
    /// Right padding.
    pub right: f32,
    /// Bottom padding.
    pub bottom: f32,
    /// Left padding.
    pub left: f32,
}

impl Padding {
    /// Uniform padding on all sides.
    #[must_use]
    pub const fn uniform(value: f32) -> Self {
        Self {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }

    /// Returns whether all sides are finite and non-negative.
    #[must_use]
    pub fn is_valid(self) -> bool {
        [self.top, self.right, self.bottom, self.left]
            .iter()
            .all(|value| value.is_finite() && *value >= 0.0)
    }
}

/// Maximum supported grid track count to keep layout bounded.
pub const MAX_GRID_TRACKS: u16 = 10_000;

/// Auto layout parameters for a container.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AutoLayout {
    /// Layout mode.
    pub mode: LayoutMode,
    /// Gap between children along the primary axis.
    pub gap: f32,
    /// Row gap for grid layouts.
    pub row_gap: f32,
    /// Column gap for grid layouts.
    pub column_gap: f32,
    /// Inner padding.
    pub padding: Padding,
    /// Primary axis alignment.
    pub primary_align: PrimaryAxisAlign,
    /// Counter axis alignment.
    pub counter_align: CounterAxisAlign,
    /// Whether flex children wrap.
    pub wrap: bool,
    /// Horizontal sizing.
    pub horizontal_sizing: SizingMode,
    /// Vertical sizing.
    pub vertical_sizing: SizingMode,
    /// Number of grid columns.
    pub grid_columns: u16,
    /// Number of grid rows.
    pub grid_rows: u16,
}

impl Default for AutoLayout {
    fn default() -> Self {
        Self {
            mode: LayoutMode::None,
            gap: 0.0,
            row_gap: 0.0,
            column_gap: 0.0,
            padding: Padding::default(),
            primary_align: PrimaryAxisAlign::Min,
            counter_align: CounterAxisAlign::Min,
            wrap: false,
            horizontal_sizing: SizingMode::Fixed,
            vertical_sizing: SizingMode::Fixed,
            grid_columns: 1,
            grid_rows: 1,
        }
    }
}

impl AutoLayout {
    /// Returns whether the layout parameters are valid.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.gap.is_finite()
            && self.gap >= 0.0
            && self.row_gap.is_finite()
            && self.row_gap >= 0.0
            && self.column_gap.is_finite()
            && self.column_gap >= 0.0
            && self.padding.is_valid()
            && self.grid_columns >= 1
            && self.grid_columns <= MAX_GRID_TRACKS
            && self.grid_rows >= 1
            && self.grid_rows <= MAX_GRID_TRACKS
    }
}
