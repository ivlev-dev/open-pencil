//! Shaped and positioned text layout representation.

use std::ops::Range;
use std::sync::Arc;

/// Font resource needed to resolve a glyph run: the font file bytes and the face index.
#[derive(Debug, Clone, PartialEq)]
pub struct FontResource {
    data: parley::FontData,
}

impl FontResource {
    pub(crate) fn from_parley(data: parley::FontData) -> Self {
        Self { data }
    }

    /// Raw font file bytes (a single font, collection, or variable font).
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        self.data.data.data()
    }

    /// Index of the face inside a font collection, or zero for a single font.
    #[must_use]
    pub fn index(&self) -> u32 {
        self.data.index
    }

    /// Stable identifier of the shared font blob, suitable for cache keys.
    #[must_use]
    pub fn blob_id(&self) -> u64 {
        self.data.data.id()
    }

    /// The underlying Parley font handle, for renderers that consume Parley directly.
    #[must_use]
    pub fn as_parley(&self) -> &parley::FontData {
        &self.data
    }
}

/// A single positioned glyph in layout coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PositionedGlyph {
    /// Glyph identifier in the font (not a Unicode codepoint).
    pub glyph_id: u32,
    /// Horizontal glyph origin in layout coordinates (already includes run and line offsets).
    pub x: f32,
    /// Vertical glyph origin (baseline plus any glyph offset) in layout coordinates.
    pub y: f32,
    /// Advance width of the glyph.
    pub advance: f32,
}

/// A sequence of positioned glyphs sharing one font and style.
#[derive(Debug, Clone, PartialEq)]
pub struct GlyphRun {
    /// Source text byte range covered by the run.
    pub range: Range<usize>,
    /// Font face that shaped the run.
    pub font: FontResource,
    /// Font size used for shaping.
    pub font_size: f32,
    /// Left edge of the run content in layout coordinates.
    pub x: f32,
    /// Baseline of the run in layout coordinates.
    pub y: f32,
    /// Total advance of the run.
    pub advance: f32,
    /// Whether the renderer should synthesize a bold face.
    pub synthetic_bold: bool,
    /// Skew angle in degrees suggested for synthetic italic, if any.
    pub synthetic_skew_degrees: Option<f32>,
    /// Normalized variation coordinates in font axis order (`F2Dot14` bits).
    pub normalized_coords: Vec<i16>,
    /// Underline decoration requested for this run.
    pub underline: bool,
    /// Strikethrough decoration requested for this run.
    pub strikethrough: bool,
    /// Positioned glyphs in visual left-to-right order.
    pub glyphs: Vec<PositionedGlyph>,
}

/// A grapheme cluster on a line, used for hit-testing and caret placement.
#[derive(Debug, Clone, PartialEq)]
pub struct GlyphCluster {
    /// Source text byte range covered by the cluster.
    pub range: Range<usize>,
    /// Left edge of the cluster in layout coordinates.
    pub x: f32,
    /// Advance width of the cluster.
    pub advance: f32,
    /// Whether the cluster belongs to a right-to-left run.
    pub rtl: bool,
}

/// One laid-out line box.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLine {
    /// Source text byte range of the line.
    pub range: Range<usize>,
    /// Horizontal offset of the line content from the layout's left edge.
    pub x: f32,
    /// Top of the line box in layout coordinates.
    pub y: f32,
    /// Advance width of the line content, excluding hanging whitespace.
    pub width: f32,
    /// Height of the line box (`block_max_coord - block_min_coord`).
    pub height: f32,
    /// Resolved line height used for vertical spacing.
    pub line_height: f32,
    /// Baseline coordinate relative to the top of the layout.
    pub baseline: f32,
    /// Content ascent above the baseline.
    pub ascent: f32,
    /// Content descent below the baseline.
    pub descent: f32,
    /// Trailing whitespace advance that hangs past the line end.
    pub hanging_advance: f32,
    /// Glyph clusters in visual left-to-right order.
    pub clusters: Vec<GlyphCluster>,
    /// Styled glyph runs in visual order.
    pub runs: Vec<GlyphRun>,
}

/// Summary measurements of a laid-out paragraph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextMetrics {
    /// Width of the layout excluding hanging whitespace.
    pub width: f32,
    /// Width of the layout including trailing whitespace.
    pub full_width: f32,
    /// Total height of the layout.
    pub height: f32,
    /// Baseline of the first line, if the layout has any lines.
    pub first_baseline: Option<f32>,
    /// Number of laid-out lines.
    pub line_count: usize,
}

/// Result of hit-testing a point against a layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextHit {
    /// Byte index in the source text closest to the tested point.
    pub byte_index: usize,
    /// Index of the hit line.
    pub line: usize,
    /// Caret x coordinate for the hit position.
    pub caret_x: f32,
}

/// Caret geometry for a byte index in the source text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CaretPosition {
    /// Byte index, snapped to a character boundary and clamped to the text length.
    pub byte_index: usize,
    /// Index of the line containing the byte index.
    pub line: usize,
    /// Caret x coordinate in layout coordinates.
    pub x: f32,
    /// Top of the line box in layout coordinates.
    pub y: f32,
    /// Height of the line box.
    pub height: f32,
    /// Baseline coordinate of the line.
    pub baseline: f32,
}

/// Result of shaping, line breaking, and aligning a paragraph.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLayout {
    text: Arc<str>,
    /// Width of the layout excluding hanging whitespace.
    pub width: f32,
    /// Width of the layout including trailing whitespace.
    pub full_width: f32,
    /// Total height of the layout.
    pub height: f32,
    /// Baseline of the first line in layout coordinates, if any.
    pub first_baseline: Option<f32>,
    /// Whether the dominant text direction of the paragraph is right-to-left.
    pub is_rtl: bool,
    /// Laid-out lines in top-to-bottom order.
    pub lines: Vec<TextLine>,
}

impl TextLayout {
    pub(crate) fn new(
        text: Arc<str>,
        width: f32,
        full_width: f32,
        height: f32,
        first_baseline: Option<f32>,
        is_rtl: bool,
        lines: Vec<TextLine>,
    ) -> Self {
        Self {
            text,
            width,
            full_width,
            height,
            first_baseline,
            is_rtl,
            lines,
        }
    }

    /// Source text of the layout.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Laid-out lines.
    #[must_use]
    pub fn lines(&self) -> &[TextLine] {
        &self.lines
    }

    /// Number of laid-out lines.
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Iterates over all glyph runs in visual order, line by line.
    pub fn glyph_runs(&self) -> impl Iterator<Item = &GlyphRun> {
        self.lines.iter().flat_map(|line| line.runs.iter())
    }

    /// Summary measurements of the layout.
    #[must_use]
    pub fn metrics(&self) -> TextMetrics {
        TextMetrics {
            width: self.width,
            full_width: self.full_width,
            height: self.height,
            first_baseline: self.first_baseline,
            line_count: self.lines.len(),
        }
    }

    /// Approximate memory weight used by the cache.
    pub(crate) fn cache_weight(&self) -> usize {
        let mut weight = self.text.len().saturating_add(256);
        for line in &self.lines {
            weight = weight.saturating_add(160);
            weight = weight.saturating_add(line.clusters.len().saturating_mul(32));
            for run in &line.runs {
                weight = weight.saturating_add(160);
                weight = weight.saturating_add(run.glyphs.len().saturating_mul(20));
                weight = weight.saturating_add(run.normalized_coords.len().saturating_mul(2));
            }
        }
        weight
    }

    /// Finds the text position closest to a point in layout coordinates.
    ///
    /// Coordinates outside the layout are clamped to the nearest line and edge.
    #[must_use]
    pub fn hit_test(&self, x: f32, y: f32) -> Option<TextHit> {
        if self.lines.is_empty() {
            return None;
        }
        let line_index = self.line_index_for_y(y);
        let line = self.lines.get(line_index)?;
        let x = if x.is_finite() { x } else { 0.0 };
        let mut byte_index = line.range.end;
        let mut caret_x = line.x;
        for (index, cluster) in line.clusters.iter().enumerate() {
            let cluster_end = cluster.x + cluster.advance;
            let is_last = index + 1 == line.clusters.len();
            if x < cluster_end || is_last {
                let mid = cluster.x + cluster.advance * 0.5;
                if cluster.rtl {
                    if x < mid {
                        byte_index = cluster.range.end;
                        caret_x = cluster.x;
                    } else {
                        byte_index = cluster.range.start;
                        caret_x = cluster_end;
                    }
                } else if x < mid {
                    byte_index = cluster.range.start;
                    caret_x = cluster.x;
                } else {
                    byte_index = cluster.range.end;
                    caret_x = cluster_end;
                }
                break;
            }
        }
        Some(TextHit {
            byte_index: clamp_char_boundary(&self.text, byte_index),
            line: line_index,
            caret_x,
        })
    }

    /// Computes caret geometry for a byte index in the source text.
    #[must_use]
    pub fn caret_position(&self, byte_index: usize) -> Option<CaretPosition> {
        if self.lines.is_empty() {
            return None;
        }
        let byte_index = clamp_char_boundary(&self.text, byte_index);
        let line_index = self.line_index_for_byte(byte_index);
        let line = self.lines.get(line_index)?;
        let mut x = line.x;
        let mut found = false;
        for cluster in &line.clusters {
            let logical_start_x = if cluster.rtl {
                cluster.x + cluster.advance
            } else {
                cluster.x
            };
            let logical_end_x = if cluster.rtl {
                cluster.x
            } else {
                cluster.x + cluster.advance
            };
            if byte_index < cluster.range.start {
                x = logical_start_x;
                found = true;
                break;
            }
            if byte_index <= cluster.range.end {
                x = if byte_index <= cluster.range.start {
                    logical_start_x
                } else {
                    logical_end_x
                };
                found = true;
                break;
            }
            x = logical_end_x;
        }
        if !found && line.clusters.is_empty() {
            x = line.x;
        }
        Some(CaretPosition {
            byte_index,
            line: line_index,
            x,
            y: line.y,
            height: line.height,
            baseline: line.baseline,
        })
    }

    fn line_index_for_y(&self, y: f32) -> usize {
        let y = if y.is_finite() { y } else { 0.0 };
        for (index, line) in self.lines.iter().enumerate() {
            let bottom = line.y + line.height;
            if y < bottom {
                return index;
            }
        }
        self.lines.len().saturating_sub(1)
    }

    fn line_index_for_byte(&self, byte_index: usize) -> usize {
        for (index, line) in self.lines.iter().enumerate() {
            if byte_index < line.range.end {
                return index;
            }
        }
        self.lines.len().saturating_sub(1)
    }
}

fn clamp_char_boundary(text: &str, index: usize) -> usize {
    let mut clamped = index.min(text.len());
    while clamped > 0 && !text.is_char_boundary(clamped) {
        clamped -= 1;
    }
    clamped
}
