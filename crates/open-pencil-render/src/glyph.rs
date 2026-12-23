//! Glyph outline extraction and caching.
//!
//! Glyph outlines come from the font blobs captured in the scene's [`FontKey`] table. Outlines are
//! produced by `skrifa` in y-down pixel coordinates relative to the glyph baseline origin, which
//! makes them directly usable by both `tiny-skia` paths and the GPU glyph atlas rasterizer.
//!
//! Advances and line metrics come from Parley's shaping of the same font tables, while outline
//! bounds and rasterization use `skrifa` at the run's `font_size` and normalized coordinates.
//! Both paths are unhinted, so derived glyph metrics agree across backends apart from subpixel
//! rounding; synthetic bold is stroke expansion and never changes advances.

use std::collections::HashMap;
use std::sync::Arc;

use open_pencil_text::FontResource;
use skrifa::instance::{LocationRef, NormalizedCoord, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, GlyphId, MetadataProvider};
use tiny_skia::{Path, PathBuilder, PixmapMut, Transform};

use crate::scene::FontKey;

/// Builds a `tiny-skia` path from a font outline using `skrifa`'s outline pen.
struct PathPen {
    builder: PathBuilder,
    has_commands: bool,
}

impl PathPen {
    fn new() -> Self {
        Self {
            builder: PathBuilder::new(),
            has_commands: false,
        }
    }
}

impl OutlinePen for PathPen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.builder.move_to(x, -y);
        self.has_commands = true;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.builder.line_to(x, -y);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.builder.quad_to(cx, -cy, x, -y);
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.builder.cubic_to(cx0, -cy0, cx1, -cy1, x, -y);
    }

    fn close(&mut self) {
        self.builder.close();
    }
}

/// Computes the y-down outline path for a glyph at `font_size` logical pixels.
///
/// Returns `None` for blank glyphs, missing glyphs, malformed font data, or outline errors; the
/// renderer skips those glyphs instead of failing the frame.
#[must_use]
pub fn outline_glyph_path(
    font_bytes: &[u8],
    font_index: u32,
    glyph_id: u32,
    font_size: f32,
    normalized_coords: &[i16],
) -> Option<Arc<Path>> {
    if !font_size.is_finite() || font_size <= 0.0 {
        return None;
    }
    let font = FontRef::from_index(font_bytes, font_index).ok()?;
    let outlines = font.outline_glyphs();
    let glyph = outlines.get(GlyphId::new(glyph_id))?;
    let coords: Vec<NormalizedCoord> = normalized_coords
        .iter()
        .map(|bits| NormalizedCoord::from_bits(*bits))
        .collect();
    let location = if coords.is_empty() {
        LocationRef::default()
    } else {
        LocationRef::new(&coords)
    };
    let settings = DrawSettings::unhinted(Size::new(font_size), location);
    let mut pen = PathPen::new();
    if glyph.draw(settings, &mut pen).is_err() || !pen.has_commands {
        return None;
    }
    let path = pen.builder.finish()?;
    let bounds = path.bounds();
    if !bounds.width().is_finite() || !bounds.height().is_finite() {
        return None;
    }
    if bounds.width() <= 0.0 && bounds.height() <= 0.0 {
        return None;
    }
    Some(Arc::new(path))
}

/// Stroke width used to fake a bold face when a font has no bold variation.
#[must_use]
pub fn synthetic_bold_width(font_size: f32) -> f32 {
    (font_size * 0.03).max(0.5)
}

/// Cache key for an unscaled glyph outline at a given logical font size.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GlyphPathKey {
    /// Font face.
    pub font: FontKey,
    /// Glyph identifier.
    pub glyph_id: u32,
    /// Logical font size bits.
    pub size_bits: u32,
    /// Normalized variation coordinates.
    pub normalized_coords: Vec<i16>,
}

impl GlyphPathKey {
    /// Creates a key from a text run and glyph id.
    #[must_use]
    pub fn new(font: FontKey, glyph_id: u32, font_size: f32, normalized_coords: &[i16]) -> Self {
        Self {
            font,
            glyph_id,
            size_bits: font_size.to_bits(),
            normalized_coords: normalized_coords.to_vec(),
        }
    }
}

/// Per-frame cache of glyph outlines shared by all text draws.
#[derive(Debug, Default)]
pub struct GlyphPathCache {
    entries: HashMap<GlyphPathKey, Option<Arc<Path>>>,
}

impl GlyphPathCache {
    /// Creates an empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the outline path for a glyph, computing and caching it on first use.
    pub fn get(
        &mut self,
        fonts: &HashMap<FontKey, Arc<[u8]>>,
        font: FontKey,
        glyph_id: u32,
        font_size: f32,
        normalized_coords: &[i16],
    ) -> Option<Arc<Path>> {
        let key = GlyphPathKey::new(font, glyph_id, font_size, normalized_coords);
        if let Some(cached) = self.entries.get(&key) {
            return cached.clone();
        }
        let path = fonts.get(&font).and_then(|bytes| {
            outline_glyph_path(
                bytes.as_ref(),
                font.index,
                glyph_id,
                font_size,
                normalized_coords,
            )
        });
        self.entries.insert(key, path.clone());
        path
    }

    /// Number of cached outline entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether the cache is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Rasterizes a glyph outline into a premultiplied white alpha mask on `pixmap`.
///
/// The glyph path is in logical font coordinates (y-down, origin at the baseline). The caller
/// supplies `scale` (device pixels per logical unit) and the destination top-left in `pixmap`
/// pixels. The glyph's bounding box is placed at `(dest_x, dest_y)`.
pub fn rasterize_glyph(
    path: &Path,
    pixmap: &mut PixmapMut<'_>,
    scale: f32,
    dest_x: f32,
    dest_y: f32,
    bold_width: Option<f32>,
) {
    if !scale.is_finite() || scale <= 0.0 {
        return;
    }
    let bounds = path.bounds();
    let transform = Transform::from_row(
        scale,
        0.0,
        0.0,
        scale,
        dest_x - bounds.x() * scale,
        dest_y - bounds.y() * scale,
    );
    let mut paint = tiny_skia::Paint {
        anti_alias: true,
        ..tiny_skia::Paint::default()
    };
    paint.shader = tiny_skia::Shader::SolidColor(tiny_skia::Color::WHITE);
    pixmap.fill_path(path, &paint, tiny_skia::FillRule::Winding, transform, None);
    if let Some(width) = bold_width {
        let stroke = tiny_skia::Stroke {
            width,
            ..tiny_skia::Stroke::default()
        };
        pixmap.stroke_path(path, &paint, &stroke, transform, None);
    }
}

/// Converts a `FontResource` run header into a scene [`FontKey`].
#[must_use]
pub fn font_key_from_resource(resource: &FontResource) -> FontKey {
    FontKey {
        blob_id: resource.blob_id(),
        index: resource.index(),
    }
}

/// Convenience re-export for callers building an empty pixmap from a glyph size.
#[must_use]
pub fn glyph_pixel_size(path: &Path, scale: f32) -> Option<(u32, u32)> {
    let bounds = path.bounds();
    if !bounds.width().is_finite() || !bounds.height().is_finite() {
        return None;
    }
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let width = (bounds.width() * scale).ceil();
    let height = (bounds.height() * scale).ceil();
    if width < 0.0 || height < 0.0 {
        return None;
    }
    let width = pixel_extent(width)?;
    let height = pixel_extent(height)?;
    Some((width, height))
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is finite and non-negative after the ceiling check"
)]
fn pixel_extent(value: f32) -> Option<u32> {
    if !value.is_finite() || value < 0.0 || value > 16_384.0 {
        return None;
    }
    Some(value as u32)
}
