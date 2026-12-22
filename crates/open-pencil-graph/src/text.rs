//! Text payload and typography enums.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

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
    }
}
