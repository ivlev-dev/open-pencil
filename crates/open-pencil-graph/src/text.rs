//! Text payload and typography enums.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

use crate::{Color, NodeId, Point};

/// Maximum number of styled runs accepted on one text payload.
pub const MAX_TEXT_RUNS: usize = 256;
/// Maximum number of inline objects accepted on one text payload.
pub const MAX_TEXT_INLINE_OBJECTS: usize = 64;
/// Maximum number of path segments accepted by a text-on-path payload.
pub const MAX_TEXT_PATH_SEGMENTS: usize = 4096;

/// Horizontal text alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    /// Align to the left edge.
    #[default]
    Left,
    /// Center horizontally.
    Center,
    /// Align to the right edge.
    Right,
    /// Stretch lines to both edges.
    Justified,
}

/// Vertical text alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerticalAlign {
    /// Align to the top edge.
    #[default]
    Top,
    /// Center vertically.
    Center,
    /// Align to the bottom edge.
    Bottom,
}

/// How text wraps when it exceeds its box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextWrap {
    /// Wrap at word boundaries.
    #[default]
    Word,
    /// Wrap between characters.
    Character,
    /// Do not wrap.
    NoWrap,
}

/// How the text box resizes to fit its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAutoResize {
    /// Keep the box size fixed.
    #[default]
    None,
    /// Grow or shrink the height.
    Height,
    /// Grow or shrink width and height.
    WidthAndHeight,
}

/// Text decoration drawn over a styled run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextDecoration {
    /// No decoration.
    #[default]
    None,
    /// Draw an underline.
    Underline,
    /// Draw a strikethrough.
    Strikethrough,
}

/// Letter case transformation applied to a styled run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LetterCase {
    /// Leave the text as authored.
    #[default]
    None,
    /// Convert to uppercase.
    Uppercase,
    /// Convert to lowercase.
    Lowercase,
    /// Capitalize the first letter of each word.
    Title,
}

/// Baseline shift applied to a styled run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BaselineShift {
    /// Keep the run on the normal baseline.
    #[default]
    None,
    /// Raise the run like a superscript.
    Superscript,
    /// Lower the run like a subscript.
    Subscript,
}

/// Style overrides applied to a byte range of a text payload.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TextRun {
    /// Inclusive start byte offset in the payload content.
    pub start: usize,
    /// Exclusive end byte offset in the payload content.
    pub end: usize,
    /// Font family override.
    #[serde(default)]
    pub font_family: Option<SmolStr>,
    /// Font size override in logical pixels.
    #[serde(default)]
    pub font_size: Option<f32>,
    /// Font weight override (`1..=1000`).
    #[serde(default)]
    pub font_weight: Option<u16>,
    /// Italic override.
    #[serde(default)]
    pub italic: Option<bool>,
    /// Letter spacing override in logical pixels.
    #[serde(default)]
    pub letter_spacing: Option<f32>,
    /// Explicit line height override in logical pixels.
    #[serde(default)]
    pub line_height: Option<f32>,
    /// Run fill color override.
    #[serde(default)]
    pub color: Option<Color>,
    /// Text decoration override.
    #[serde(default)]
    pub decoration: Option<TextDecoration>,
    /// Letter case transformation.
    #[serde(default)]
    pub letter_case: LetterCase,
    /// Baseline shift.
    #[serde(default)]
    pub baseline_shift: BaselineShift,
}

impl TextRun {
    /// Returns whether the run overrides are valid for the given content.
    #[must_use]
    pub fn is_valid(&self, content: &str) -> bool {
        if self.start >= self.end
            || self.end > content.len()
            || !content.is_char_boundary(self.start)
            || !content.is_char_boundary(self.end)
        {
            return false;
        }
        self.font_family
            .as_ref()
            .is_none_or(|family| !family.trim().is_empty())
            && self
                .font_size
                .is_none_or(|size| size.is_finite() && size > 0.0)
            && self
                .font_weight
                .is_none_or(|weight| (1..=1000).contains(&weight))
            && self.letter_spacing.is_none_or(f32::is_finite)
            && self
                .line_height
                .is_none_or(|height| height.is_finite() && height > 0.0)
            && self.color.is_none_or(Color::is_finite)
    }
}

/// An embedded inline object occupying a position in the text flow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InlineObject {
    /// Byte offset in the payload content where the object is anchored.
    pub offset: usize,
    /// Object width in logical pixels.
    pub width: f32,
    /// Object height in logical pixels.
    pub height: f32,
    /// Baseline offset from the object's top edge in logical pixels.
    #[serde(default)]
    pub baseline: Option<f32>,
    /// Referenced document node drawn inside the object.
    #[serde(default)]
    pub node_id: Option<NodeId>,
    /// Referenced image or asset key.
    #[serde(default)]
    pub asset_ref: Option<SmolStr>,
}

impl InlineObject {
    /// Returns whether the object geometry is valid for the given content.
    #[must_use]
    pub fn is_valid(&self, content: &str) -> bool {
        self.offset <= content.len()
            && content.is_char_boundary(self.offset)
            && self.width.is_finite()
            && self.width > 0.0
            && self.height.is_finite()
            && self.height > 0.0
            && self.baseline.is_none_or(|baseline| {
                baseline.is_finite() && baseline >= 0.0 && baseline <= self.height
            })
            && self
                .asset_ref
                .as_ref()
                .is_none_or(|reference| !reference.trim().is_empty())
    }
}

/// Kind of list marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListKind {
    /// Bullet marker.
    #[default]
    Bullet,
    /// Ordered numeric marker.
    Ordered,
}

/// List formatting applied to a text payload.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ListStyle {
    /// Marker kind.
    pub kind: ListKind,
    /// Indent from the left edge in logical pixels.
    #[serde(default = "default_list_indent")]
    pub indent: f32,
    /// First ordered marker number.
    #[serde(default = "default_list_start")]
    pub start: u32,
}

const fn default_list_indent() -> f32 {
    24.0
}

const fn default_list_start() -> u32 {
    1
}

impl Default for ListStyle {
    fn default() -> Self {
        Self {
            kind: ListKind::Bullet,
            indent: default_list_indent(),
            start: default_list_start(),
        }
    }
}

impl ListStyle {
    /// Returns whether the list parameters are valid.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.indent.is_finite() && (0.0..=100_000.0).contains(&self.indent)
    }
}

/// A segment of the baseline path used by text-on-path layout.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextPathSegment {
    /// A straight segment.
    Linear {
        /// Segment start.
        from: Point,
        /// Segment end.
        to: Point,
    },
    /// A cubic Bézier segment.
    Cubic {
        /// Segment start.
        from: Point,
        /// First control point.
        c1: Point,
        /// Second control point.
        c2: Point,
        /// Segment end.
        to: Point,
    },
}

impl TextPathSegment {
    /// Returns whether all points on the segment are finite.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        match *self {
            Self::Linear { from, to } => from.is_finite() && to.is_finite(),
            Self::Cubic { from, c1, c2, to } => {
                from.is_finite() && c1.is_finite() && c2.is_finite() && to.is_finite()
            }
        }
    }
}

/// Placement of a text payload along a path.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TextOnPath {
    /// Reference to a vector node whose SVG path provides the baseline.
    #[serde(default)]
    pub node_id: Option<NodeId>,
    /// Inline copy of the path segments, taking precedence over [`Self::node_id`].
    #[serde(default)]
    pub path: Vec<TextPathSegment>,
    /// Distance along the path where the first glyph starts.
    #[serde(default)]
    pub start_offset: f32,
}

impl TextOnPath {
    /// Returns whether the path placement is valid.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.start_offset.is_finite()
            && self.path.len() <= MAX_TEXT_PATH_SEGMENTS
            && self.path.iter().all(TextPathSegment::is_valid)
    }
}

/// The kind-specific payload of a text node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextPayload {
    /// Text content.
    pub content: Arc<str>,
    /// Font family name.
    pub font_family: SmolStr,
    /// Font size in logical pixels.
    pub font_size: f32,
    /// Font weight (`100..=900`).
    pub font_weight: u16,
    /// Italic style flag.
    pub italic: bool,
    /// Letter spacing in logical pixels.
    pub letter_spacing: f32,
    /// Explicit line height in logical pixels.
    pub line_height: Option<f32>,
    /// Horizontal alignment.
    pub align: TextAlign,
    /// Vertical alignment.
    pub vertical_align: VerticalAlign,
    /// Line wrapping mode.
    pub wrap: TextWrap,
    /// Auto-resize mode.
    pub auto_resize: TextAutoResize,
    /// Styled byte-range runs.
    #[serde(default)]
    pub runs: Vec<TextRun>,
    /// Embedded inline objects.
    #[serde(default)]
    pub inline_objects: Vec<InlineObject>,
    /// List formatting.
    #[serde(default)]
    pub list: Option<ListStyle>,
    /// Text placement along a path.
    #[serde(default)]
    pub on_path: Option<TextOnPath>,
}

impl Default for TextPayload {
    fn default() -> Self {
        Self {
            content: Arc::from(""),
            font_family: SmolStr::new("Inter"),
            font_size: 16.0,
            font_weight: 400,
            italic: false,
            letter_spacing: 0.0,
            line_height: None,
            align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            wrap: TextWrap::Word,
            auto_resize: TextAutoResize::None,
            runs: Vec::new(),
            inline_objects: Vec::new(),
            list: None,
            on_path: None,
        }
    }
}

impl TextPayload {
    /// Creates a payload with the given content and default style.
    #[must_use]
    pub fn with_content(content: impl Into<Arc<str>>) -> Self {
        Self {
            content: content.into(),
            ..Self::default()
        }
    }

    /// Returns whether the payload values are valid.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.font_size.is_finite()
            && self.font_size > 0.0
            && self.letter_spacing.is_finite()
            && self
                .line_height
                .is_none_or(|height| height.is_finite() && height > 0.0)
            && self.font_weight >= 1
            && self.font_weight <= 1000
            && self.runs.len() <= MAX_TEXT_RUNS
            && self.inline_objects.len() <= MAX_TEXT_INLINE_OBJECTS
            && self.runs_is_valid()
            && self.inline_objects_is_valid()
            && self.list.is_none_or(|list| list.is_valid())
            && self.on_path.as_ref().is_none_or(TextOnPath::is_valid)
    }

    fn runs_is_valid(&self) -> bool {
        for (index, run) in self.runs.iter().enumerate() {
            if !run.is_valid(&self.content) {
                return false;
            }
            for other in &self.runs[..index] {
                if run.start < other.end && other.start < run.end {
                    return false;
                }
            }
        }
        true
    }

    fn inline_objects_is_valid(&self) -> bool {
        for (index, object) in self.inline_objects.iter().enumerate() {
            if !object.is_valid(&self.content) {
                return false;
            }
            for other in &self.inline_objects[..index] {
                if object.offset == other.offset {
                    return false;
                }
            }
        }
        true
    }
}
