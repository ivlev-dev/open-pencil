//! Text style model and validation.

use crate::error::TextError;

/// How line boxes are sized vertically.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum LineHeight {
    /// Use the font's preferred metrics (`line-height: normal`).
    #[default]
    Normal,
    /// A multiple of the font size (`line-height: 1.5`).
    Multiple(f32),
    /// An absolute height in logical pixels (`line-height: 24px`).
    Pixels(f32),
}

/// Paragraph alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TextAlign {
    /// Align to the start edge for the paragraph direction.
    #[default]
    Start,
    /// Align to the end edge for the paragraph direction.
    End,
    /// Align to the left edge.
    Left,
    /// Center each line.
    Center,
    /// Align to the right edge.
    Right,
    /// Justify non-final lines.
    Justify,
}

/// Word breaking strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WordBreak {
    /// Use the standard Unicode word breaking rules.
    #[default]
    Normal,
    /// Allow breaks between any two characters.
    BreakAll,
    /// Forbid breaks inside words.
    KeepAll,
}

/// Emergency line breaking strategy for words wider than the available width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OverflowWrap {
    /// Only break at normal break opportunities.
    Normal,
    /// Break anywhere when a word cannot fit on a line.
    Anywhere,
    /// Like [`OverflowWrap::Anywhere`], but treated as a last-resort break for intrinsic sizing.
    #[default]
    BreakWord,
}

/// An OpenType feature setting (`tag` value, for example `"liga" 0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FontFeatureSetting {
    /// Four-byte OpenType feature tag.
    pub tag: [u8; 4],
    /// Feature value.
    pub value: u16,
}

impl FontFeatureSetting {
    /// Creates a feature setting from a four-character ASCII tag.
    pub fn new(tag: &str, value: u16) -> Option<Self> {
        parse_tag(tag).map(|tag| Self { tag, value })
    }

    /// Creates a feature setting from an already validated four-byte tag.
    pub const fn from_bytes(tag: [u8; 4], value: u16) -> Self {
        Self { tag, value }
    }
}

/// An OpenType variation axis setting (`tag` value, for example `"wght" 650`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FontVariationSetting {
    /// Four-byte OpenType axis tag.
    pub tag: [u8; 4],
    /// Axis value.
    pub value: f32,
}

impl FontVariationSetting {
    /// Creates a variation setting from a four-character ASCII tag and a finite value.
    pub fn new(tag: &str, value: f32) -> Option<Self> {
        if !value.is_finite() {
            return None;
        }
        parse_tag(tag).map(|tag| Self { tag, value })
    }

    /// Creates a variation setting from an already validated four-byte tag.
    pub const fn from_bytes(tag: [u8; 4], value: f32) -> Self {
        Self { tag, value }
    }
}

/// Style of a single text paragraph.
#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    /// Primary font family name, or a generic family such as `sans-serif`.
    pub family: String,
    /// Additional fallback family names tried in order after [`Self::family`].
    pub fallbacks: Vec<String>,
    /// Font weight in the 1..=1000 range (400 is regular, 700 is bold).
    pub weight: u16,
    /// Select an italic or oblique face.
    pub italic: bool,
    /// Font size in logical pixels.
    pub size: f32,
    /// Vertical line sizing.
    pub line_height: LineHeight,
    /// Extra spacing between glyphs in logical pixels.
    pub letter_spacing: f32,
    /// Extra spacing between words in logical pixels.
    pub word_spacing: f32,
    /// Paragraph alignment.
    pub text_align: TextAlign,
    /// Maximum line width in logical pixels, or `None` for unbounded (auto) width.
    ///
    /// [`TextEngine::layout`](crate::TextEngine::layout) uses this value when no explicit
    /// width is passed, and an explicit argument takes precedence over it.
    pub max_width: Option<f32>,
    /// OpenType feature settings.
    pub features: Vec<FontFeatureSetting>,
    /// OpenType variation axis settings.
    pub variations: Vec<FontVariationSetting>,
    /// Word breaking strategy.
    pub word_break: WordBreak,
    /// Emergency wrapping strategy for long words.
    pub overflow_wrap: OverflowWrap,
    /// Draw an underline decoration.
    pub underline: bool,
    /// Draw a strikethrough decoration.
    pub strikethrough: bool,
    /// Maximum number of visible lines, or `None` for an unbounded line count.
    ///
    /// Lines past this count are dropped. A value of `Some(0)` hides all lines.
    pub max_lines: Option<usize>,
    /// Append a trailing ellipsis (U+2026) when text is truncated by [`Self::max_lines`].
    pub ellipsis: bool,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            family: String::from("Inter"),
            fallbacks: Vec::new(),
            weight: 400,
            italic: false,
            size: 16.0,
            line_height: LineHeight::Normal,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            text_align: TextAlign::Start,
            max_width: None,
            features: Vec::new(),
            variations: Vec::new(),
            word_break: WordBreak::Normal,
            overflow_wrap: OverflowWrap::BreakWord,
            underline: false,
            strikethrough: false,
            max_lines: None,
            ellipsis: false,
        }
    }
}

impl TextStyle {
    /// Returns a copy with the given primary font family.
    #[must_use]
    pub fn with_family(mut self, family: impl Into<String>) -> Self {
        self.family = family.into();
        self
    }

    /// Returns a copy with the given fallback families.
    #[must_use]
    pub fn with_fallbacks<I, S>(mut self, fallbacks: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.fallbacks = fallbacks.into_iter().map(Into::into).collect();
        self
    }

    /// Returns a copy with the given font size.
    #[must_use]
    pub fn with_size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    /// Returns a copy with the given font weight.
    #[must_use]
    pub fn with_weight(mut self, weight: u16) -> Self {
        self.weight = weight;
        self
    }

    /// Returns a copy with italic selection enabled or disabled.
    #[must_use]
    pub fn with_italic(mut self, italic: bool) -> Self {
        self.italic = italic;
        self
    }

    /// Returns a copy with the given line height.
    #[must_use]
    pub fn with_line_height(mut self, line_height: LineHeight) -> Self {
        self.line_height = line_height;
        self
    }

    /// Returns a copy with the given letter spacing.
    #[must_use]
    pub fn with_letter_spacing(mut self, letter_spacing: f32) -> Self {
        self.letter_spacing = letter_spacing;
        self
    }

    /// Returns a copy with the given paragraph alignment.
    #[must_use]
    pub fn with_align(mut self, text_align: TextAlign) -> Self {
        self.text_align = text_align;
        self
    }

    /// Returns a copy with the given maximum line width.
    #[must_use]
    pub fn with_max_width(mut self, max_width: Option<f32>) -> Self {
        self.max_width = max_width;
        self
    }

    /// Returns a copy with the given OpenType feature settings.
    #[must_use]
    pub fn with_features(mut self, features: Vec<FontFeatureSetting>) -> Self {
        self.features = features;
        self
    }

    /// Returns a copy with the given OpenType variation settings.
    #[must_use]
    pub fn with_variations(mut self, variations: Vec<FontVariationSetting>) -> Self {
        self.variations = variations;
        self
    }

    /// Returns a copy with the given maximum number of visible lines.
    #[must_use]
    pub fn with_max_lines(mut self, max_lines: Option<usize>) -> Self {
        self.max_lines = max_lines;
        self
    }

    /// Returns a copy with trailing ellipsis enabled or disabled.
    #[must_use]
    pub fn with_ellipsis(mut self, ellipsis: bool) -> Self {
        self.ellipsis = ellipsis;
        self
    }

    /// Validates style values and the requested available width.
    pub(crate) fn validate(&self, max_width: Option<f32>) -> Result<(), TextError> {
        if !self.size.is_finite() || self.size <= 0.0 {
            return Err(TextError::InvalidStyle(
                "font size must be finite and positive",
            ));
        }
        if !(1..=1000).contains(&self.weight) {
            return Err(TextError::InvalidStyle(
                "font weight must be between 1 and 1000",
            ));
        }
        match self.line_height {
            LineHeight::Normal => {}
            LineHeight::Multiple(value) | LineHeight::Pixels(value) => {
                if !value.is_finite() || value <= 0.0 {
                    return Err(TextError::InvalidStyle(
                        "line height must be finite and positive",
                    ));
                }
            }
        }
        if !self.letter_spacing.is_finite() {
            return Err(TextError::InvalidStyle("letter spacing must be finite"));
        }
        if !self.word_spacing.is_finite() {
            return Err(TextError::InvalidStyle("word spacing must be finite"));
        }
        if self
            .variations
            .iter()
            .any(|variation| !variation.value.is_finite())
        {
            return Err(TextError::InvalidStyle(
                "font variation values must be finite",
            ));
        }
        if let Some(width) = max_width
            && (!width.is_finite() || width < 0.0)
        {
            return Err(TextError::InvalidWidth(
                "max width must be finite and non-negative",
            ));
        }
        if let Some(width) = self.max_width
            && (!width.is_finite() || width < 0.0)
        {
            return Err(TextError::InvalidWidth(
                "style max width must be finite and non-negative",
            ));
        }
        Ok(())
    }
}

/// Parses a four-character ASCII tag, rejecting shorter, longer, or non-graphic input.
fn parse_tag(tag: &str) -> Option<[u8; 4]> {
    let bytes = tag.as_bytes();
    let array: [u8; 4] = bytes.try_into().ok()?;
    if array
        .iter()
        .all(|byte| byte.is_ascii_graphic() || *byte == b' ')
    {
        Some(array)
    } else {
        None
    }
}
