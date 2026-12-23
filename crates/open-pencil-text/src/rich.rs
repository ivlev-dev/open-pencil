//! Rich text options: styled runs, inline objects, lists, and path placement.

use std::ops::Range;

use crate::error::TextError;
use crate::path::TextPathSpec;
use crate::style::LineHeight;

/// Maximum number of runs accepted by a rich layout.
pub const MAX_LAYOUT_RUNS: usize = 256;
/// Maximum number of inline objects accepted by a rich layout.
pub const MAX_LAYOUT_INLINE_OBJECTS: usize = 64;

/// An sRGB color with finite channels in the `0.0..=1.0` range.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextColor {
    /// Red channel.
    pub r: f32,
    /// Green channel.
    pub g: f32,
    /// Blue channel.
    pub b: f32,
    /// Alpha channel.
    pub a: f32,
}

impl TextColor {
    /// Creates a color from sRGB channels.
    #[must_use]
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// Returns whether every channel is finite.
    #[must_use]
    pub fn is_finite(self) -> bool {
        self.r.is_finite() && self.g.is_finite() && self.b.is_finite() && self.a.is_finite()
    }
}

/// Text decoration drawn over a styled run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LetterCase {
    /// Leave text unchanged.
    #[default]
    None,
    /// Convert to uppercase.
    Uppercase,
    /// Convert to lowercase.
    Lowercase,
    /// Capitalize each word.
    Title,
}

/// Baseline shift applied to a styled run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BaselineShift {
    /// Normal baseline.
    #[default]
    None,
    /// Superscript shift.
    Superscript,
    /// Subscript shift.
    Subscript,
}

/// Style overrides for a byte range of the source text.
#[derive(Debug, Clone, PartialEq)]
pub struct StyleRun {
    /// Source text byte range.
    pub range: Range<usize>,
    /// Font family override.
    pub family: Option<String>,
    /// Font size override.
    pub size: Option<f32>,
    /// Font weight override.
    pub weight: Option<u16>,
    /// Italic override.
    pub italic: Option<bool>,
    /// Letter spacing override.
    pub letter_spacing: Option<f32>,
    /// Line height override.
    pub line_height: Option<LineHeight>,
    /// Run color override.
    pub color: Option<TextColor>,
    /// Decoration override.
    pub decoration: Option<TextDecoration>,
    /// Letter case transformation.
    pub letter_case: LetterCase,
    /// Baseline shift.
    pub baseline_shift: BaselineShift,
}

impl StyleRun {
    /// Creates a run with no style overrides.
    #[must_use]
    pub fn new(range: Range<usize>) -> Self {
        Self {
            range,
            family: None,
            size: None,
            weight: None,
            italic: None,
            letter_spacing: None,
            line_height: None,
            color: None,
            decoration: None,
            letter_case: LetterCase::None,
            baseline_shift: BaselineShift::None,
        }
    }

    /// Creates a run overriding the font size.
    #[must_use]
    pub fn with_size(mut self, size: f32) -> Self {
        self.size = Some(size);
        self
    }

    /// Creates a run overriding the font weight.
    #[must_use]
    pub fn with_weight(mut self, weight: u16) -> Self {
        self.weight = Some(weight);
        self
    }

    /// Creates a run overriding the font family.
    #[must_use]
    pub fn with_family(mut self, family: impl Into<String>) -> Self {
        self.family = Some(family.into());
        self
    }

    /// Creates a run overriding italic selection.
    #[must_use]
    pub fn with_italic(mut self, italic: bool) -> Self {
        self.italic = Some(italic);
        self
    }

    /// Creates a run overriding the color.
    #[must_use]
    pub fn with_color(mut self, color: TextColor) -> Self {
        self.color = Some(color);
        self
    }

    /// Creates a run overriding the decoration.
    #[must_use]
    pub fn with_decoration(mut self, decoration: TextDecoration) -> Self {
        self.decoration = Some(decoration);
        self
    }

    /// Creates a run with a letter case transformation.
    #[must_use]
    pub fn with_letter_case(mut self, letter_case: LetterCase) -> Self {
        self.letter_case = letter_case;
        self
    }

    /// Creates a run with a baseline shift.
    #[must_use]
    pub fn with_baseline_shift(mut self, baseline_shift: BaselineShift) -> Self {
        self.baseline_shift = baseline_shift;
        self
    }
}

/// An embedded inline object placed in the text flow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InlineObjectSpec {
    /// Source text byte offset where the object is anchored.
    pub offset: usize,
    /// Object width in logical pixels.
    pub width: f32,
    /// Object height in logical pixels.
    pub height: f32,
    /// Baseline offset from the top of the object.
    pub baseline: Option<f32>,
}

/// Kind of list marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    /// Bullet marker.
    Bullet,
    /// Ordered numeric marker.
    Ordered,
}

/// List formatting for a layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ListSpec {
    /// Marker kind.
    pub kind: ListKind,
    /// Indent in logical pixels.
    pub indent: f32,
    /// First ordered marker number.
    pub start: u32,
}

/// Options for rich text layout.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RichTextOptions {
    /// Styled runs.
    pub runs: Vec<StyleRun>,
    /// Inline objects.
    pub inline_objects: Vec<InlineObjectSpec>,
    /// List formatting.
    pub list: Option<ListSpec>,
    /// Placement along a path.
    pub on_path: Option<TextPathSpec>,
}

impl RichTextOptions {
    /// Validates rich options against the source text.
    pub fn validate(&self, text: &str) -> Result<(), TextError> {
        if self.runs.len() > MAX_LAYOUT_RUNS {
            return Err(TextError::InvalidRuns("too many style runs"));
        }
        for run in &self.runs {
            if run.range.start >= run.range.end
                || run.range.end > text.len()
                || !text.is_char_boundary(run.range.start)
                || !text.is_char_boundary(run.range.end)
            {
                return Err(TextError::InvalidRuns(
                    "run range must be a non-empty character-boundary range within the text",
                ));
            }
            if run
                .family
                .as_ref()
                .is_some_and(|family| family.trim().is_empty())
            {
                return Err(TextError::InvalidRuns("font family must not be empty"));
            }
            if run
                .size
                .is_some_and(|size| !size.is_finite() || size <= 0.0)
            {
                return Err(TextError::InvalidRuns(
                    "font size must be finite and positive",
                ));
            }
            if run
                .weight
                .is_some_and(|weight| !(1..=1000).contains(&weight))
            {
                return Err(TextError::InvalidRuns(
                    "font weight must be between 1 and 1000",
                ));
            }
            if run
                .letter_spacing
                .is_some_and(|spacing| !spacing.is_finite())
            {
                return Err(TextError::InvalidRuns("letter spacing must be finite"));
            }
            match run.line_height {
                Some(LineHeight::Normal) | None => {}
                Some(LineHeight::Multiple(value) | LineHeight::Pixels(value))
                    if !value.is_finite() || value <= 0.0 =>
                {
                    return Err(TextError::InvalidRuns(
                        "line height must be finite and positive",
                    ));
                }
                Some(LineHeight::Multiple(_) | LineHeight::Pixels(_)) => {}
            }
            if run.color.is_some_and(|color| !color.is_finite()) {
                return Err(TextError::InvalidRuns("run color must be finite"));
            }
        }
        let mut ordered = self.runs.clone();
        ordered.sort_by_key(|run| run.range.start);
        for pair in ordered.windows(2) {
            if pair[1].range.start < pair[0].range.end {
                return Err(TextError::InvalidRuns("style runs must not overlap"));
            }
        }
        if self.inline_objects.len() > MAX_LAYOUT_INLINE_OBJECTS {
            return Err(TextError::InvalidInlineObject("too many inline objects"));
        }
        let mut offsets = Vec::with_capacity(self.inline_objects.len());
        for object in &self.inline_objects {
            if object.offset > text.len() || !text.is_char_boundary(object.offset) {
                return Err(TextError::InvalidInlineObject(
                    "inline object offset must be a character boundary within the text",
                ));
            }
            if !object.width.is_finite()
                || object.width <= 0.0
                || !object.height.is_finite()
                || object.height <= 0.0
            {
                return Err(TextError::InvalidInlineObject(
                    "inline object size must be finite and positive",
                ));
            }
            if object
                .baseline
                .is_some_and(|baseline| !baseline.is_finite() || baseline < 0.0)
            {
                return Err(TextError::InvalidInlineObject(
                    "inline object baseline must be finite and non-negative",
                ));
            }
            if offsets.contains(&object.offset) {
                return Err(TextError::InvalidInlineObject(
                    "inline object offsets must be unique",
                ));
            }
            offsets.push(object.offset);
        }
        if let Some(list) = self.list
            && (!list.indent.is_finite() || !(0.0..=100_000.0).contains(&list.indent))
        {
            return Err(TextError::InvalidList(
                "list indent must be finite and non-negative",
            ));
        }
        if let Some(path) = &self.on_path {
            if !path.start_offset.is_finite() {
                return Err(TextError::InvalidPath("path start offset must be finite"));
            }
            if path.segments.len() > 4096 {
                return Err(TextError::InvalidPath("too many path segments"));
            }
            if path.segments.iter().any(|segment| !segment.is_finite()) {
                return Err(TextError::InvalidPath("path points must be finite"));
            }
        }
        Ok(())
    }
}
