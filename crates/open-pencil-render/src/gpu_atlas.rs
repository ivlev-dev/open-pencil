//! Per-frame glyph atlas rasterized on the CPU for the GPU text pass.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use tiny_skia as sk;

use crate::glyph::{
    GlyphPathCache, GlyphPathKey, glyph_path_hash, rasterize_glyph, synthetic_bold_width,
};
use crate::scene::{DrawOp, FrameScene, TextDraw};

const ATLAS_WIDTH: u32 = 1024;
const MAX_ATLAS_HEIGHT: u32 = 2048;
const ATLAS_PADDING: u32 = 1;

/// Key for a unique rasterized glyph image in the atlas.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct GlyphRasterKey {
    pub path_key: GlyphPathKey,
    pub bold: bool,
}

impl GlyphRasterKey {
    fn matches(
        &self,
        font: crate::scene::FontKey,
        glyph_id: u32,
        size_bits: u32,
        normalized_coords: &[i16],
        bold: bool,
    ) -> bool {
        self.bold == bold
            && self.path_key.font == font
            && self.path_key.glyph_id == glyph_id
            && self.path_key.size_bits == size_bits
            && self.path_key.normalized_coords.as_slice() == normalized_coords
    }
}

fn glyph_raster_hash(
    font: crate::scene::FontKey,
    glyph_id: u32,
    size_bits: u32,
    normalized_coords: &[i16],
    bold: bool,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    glyph_path_hash(font, glyph_id, size_bits, normalized_coords).hash(&mut hasher);
    bold.hash(&mut hasher);
    hasher.finish()
}

fn glyph_key_hash(key: &GlyphRasterKey) -> u64 {
    glyph_raster_hash(
        key.path_key.font,
        key.path_key.glyph_id,
        key.path_key.size_bits,
        &key.path_key.normalized_coords,
        key.bold,
    )
}

/// Placement and pixel dimensions of a glyph in the atlas texture.
#[derive(Debug, Clone)]
pub(crate) struct AtlasTile {
    pub uv: [f32; 4],
    pub bounds: sk::Rect,
    pub width_px: u32,
    pub height_px: u32,
}

/// A rasterized glyph atlas page ready to upload to a GPU texture.
#[derive(Debug, Clone)]
pub(crate) struct GlyphAtlas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    tiles: HashMap<u64, Vec<(GlyphRasterKey, AtlasTile)>>,
}

impl GlyphAtlas {
    fn empty() -> Self {
        Self {
            width: 1,
            height: 1,
            pixels: vec![0, 0, 0, 0],
            tiles: HashMap::new(),
        }
    }

    pub fn tile(
        &self,
        font: crate::scene::FontKey,
        glyph_id: u32,
        font_size: f32,
        normalized_coords: &[i16],
        bold: bool,
    ) -> Option<&AtlasTile> {
        let hash = glyph_raster_hash(font, glyph_id, font_size.to_bits(), normalized_coords, bold);
        self.tiles.get(&hash).and_then(|bucket| {
            bucket
                .iter()
                .find(|(key, _)| {
                    key.matches(font, glyph_id, font_size.to_bits(), normalized_coords, bold)
                })
                .map(|(_, tile)| tile)
        })
    }
}

/// Cross-frame glyph atlas cache keyed by the scene's glyph set and scale.
#[derive(Debug)]
pub(crate) struct GlyphAtlasCache {
    path_cache: GlyphPathCache,
    key: Option<(u32, u64, usize)>,
    atlas: GlyphAtlas,
}

impl Default for GlyphAtlasCache {
    fn default() -> Self {
        Self {
            path_cache: GlyphPathCache::new(),
            key: None,
            atlas: GlyphAtlas::empty(),
        }
    }
}

impl GlyphAtlasCache {
    pub fn prepare(&mut self, scene: &FrameScene) -> bool {
        let key = atlas_scene_key(scene);
        if self.key == Some(key) {
            return false;
        }
        self.atlas = build_glyph_atlas(scene, &mut self.path_cache);
        self.key = Some(key);
        true
    }

    pub fn atlas(&self) -> &GlyphAtlas {
        &self.atlas
    }
}

fn atlas_scene_key(scene: &FrameScene) -> (u32, u64, usize) {
    let scale_bits = scene.viewport.scale.to_bits();
    let mut hasher = DefaultHasher::new();
    scale_bits.hash(&mut hasher);
    let mut glyph_count = 0usize;
    let mut text_draws = Vec::new();
    collect_text_draws(&scene.ops, &mut text_draws);
    for draw in text_draws {
        for run in &draw.runs {
            for glyph in &run.glyphs {
                glyph_count = glyph_count.saturating_add(1);
                glyph_raster_hash(
                    run.font,
                    glyph.glyph_id,
                    run.font_size.to_bits(),
                    &run.normalized_coords,
                    run.synthetic_bold,
                )
                .hash(&mut hasher);
            }
        }
    }
    (scale_bits, hasher.finish(), glyph_count)
}

struct PlacedGlyph {
    key: GlyphRasterKey,
    path: Arc<sk::Path>,
    bounds: sk::Rect,
    x: u32,
    y: u32,
    width_px: u32,
    height_px: u32,
    bold: bool,
    font_size: f32,
}

/// Rasterizes every glyph referenced by the scene's text operations into one RGBA atlas page.
fn build_glyph_atlas(scene: &FrameScene, path_cache: &mut GlyphPathCache) -> GlyphAtlas {
    let scale = scene.viewport.scale;
    if !scale.is_finite() || scale <= 0.0 {
        return GlyphAtlas::empty();
    }
    let mut attempted: HashMap<u64, Vec<GlyphRasterKey>> = HashMap::new();
    let mut placed: Vec<PlacedGlyph> = Vec::new();
    let mut cursor_x = 0_u32;
    let mut cursor_y = 0_u32;
    let mut row_height = 0_u32;
    let mut used_height = 0_u32;

    let mut text_draws = Vec::new();
    collect_text_draws(&scene.ops, &mut text_draws);
    for draw in text_draws {
        for run in &draw.runs {
            for glyph in &run.glyphs {
                let hash = glyph_raster_hash(
                    run.font,
                    glyph.glyph_id,
                    run.font_size.to_bits(),
                    &run.normalized_coords,
                    run.synthetic_bold,
                );
                if attempted.get(&hash).is_some_and(|bucket| {
                    bucket.iter().any(|key| {
                        key.matches(
                            run.font,
                            glyph.glyph_id,
                            run.font_size.to_bits(),
                            &run.normalized_coords,
                            run.synthetic_bold,
                        )
                    })
                }) {
                    continue;
                }
                let key = GlyphRasterKey {
                    path_key: GlyphPathKey::new(
                        run.font,
                        glyph.glyph_id,
                        run.font_size,
                        &run.normalized_coords,
                    ),
                    bold: run.synthetic_bold,
                };
                attempted.entry(hash).or_default().push(key.clone());
                let Some(path) = path_cache.get(
                    &scene.fonts,
                    run.font,
                    glyph.glyph_id,
                    run.font_size,
                    &run.normalized_coords,
                ) else {
                    continue;
                };
                let bounds = path.bounds();
                if !bounds.width().is_finite() || !bounds.height().is_finite() {
                    continue;
                }
                let Some(width_px) = scaled_extent(bounds.width(), scale) else {
                    continue;
                };
                let Some(height_px) = scaled_extent(bounds.height(), scale) else {
                    continue;
                };
                if width_px == 0 || height_px == 0 {
                    continue;
                }
                let padded_width = width_px.saturating_add(ATLAS_PADDING * 2);
                let padded_height = height_px.saturating_add(ATLAS_PADDING * 2);
                if padded_width > ATLAS_WIDTH || padded_height > MAX_ATLAS_HEIGHT {
                    continue;
                }
                if cursor_x.saturating_add(padded_width) > ATLAS_WIDTH {
                    cursor_x = 0;
                    cursor_y = cursor_y.saturating_add(row_height);
                    row_height = 0;
                }
                if cursor_y.saturating_add(padded_height) > MAX_ATLAS_HEIGHT {
                    continue;
                }
                let x = cursor_x;
                let y = cursor_y;
                cursor_x = cursor_x.saturating_add(padded_width);
                row_height = row_height.max(padded_height);
                used_height = used_height.max(y.saturating_add(padded_height));
                placed.push(PlacedGlyph {
                    key,
                    path,
                    bounds,
                    x,
                    y,
                    width_px,
                    height_px,
                    bold: run.synthetic_bold,
                    font_size: run.font_size,
                });
            }
        }
    }

    if placed.is_empty() || used_height == 0 {
        return GlyphAtlas::empty();
    }
    let atlas_height = used_height.next_power_of_two().clamp(1, MAX_ATLAS_HEIGHT);
    let Some(mut pixmap) = sk::Pixmap::new(ATLAS_WIDTH, atlas_height) else {
        return GlyphAtlas::empty();
    };
    for glyph in &placed {
        let bold_width = glyph.bold.then(|| synthetic_bold_width(glyph.font_size));
        let dest_x = u32_to_f32(glyph.x.saturating_add(ATLAS_PADDING));
        let dest_y = u32_to_f32(glyph.y.saturating_add(ATLAS_PADDING));
        rasterize_glyph(
            &glyph.path,
            &mut pixmap.as_mut(),
            scale,
            dest_x,
            dest_y,
            bold_width,
        );
    }
    let pixels = pixmap.take_demultiplied();
    let mut tiles: HashMap<u64, Vec<(GlyphRasterKey, AtlasTile)>> =
        HashMap::with_capacity(placed.len());
    for glyph in placed {
        let tile_width = glyph.width_px.saturating_add(ATLAS_PADDING * 2);
        let tile_height = glyph.height_px.saturating_add(ATLAS_PADDING * 2);
        let uv = [
            u32_to_f32(glyph.x) / u32_to_f32(ATLAS_WIDTH),
            u32_to_f32(glyph.y) / u32_to_f32(atlas_height),
            u32_to_f32(tile_width) / u32_to_f32(ATLAS_WIDTH),
            u32_to_f32(tile_height) / u32_to_f32(atlas_height),
        ];
        let tile = AtlasTile {
            uv,
            bounds: glyph.bounds,
            width_px: glyph.width_px,
            height_px: glyph.height_px,
        };
        let hash = glyph_key_hash(&glyph.key);
        tiles.entry(hash).or_default().push((glyph.key, tile));
    }
    GlyphAtlas {
        width: ATLAS_WIDTH,
        height: atlas_height,
        pixels,
        tiles,
    }
}

fn collect_text_draws<'a>(ops: &'a [DrawOp], out: &mut Vec<&'a TextDraw>) {
    for op in ops {
        match op {
            DrawOp::Text(draw) => out.push(draw),
            DrawOp::Group(group) => collect_text_draws(&group.children, out),
            DrawOp::Mask(mask) => {
                collect_text_draws(&mask.masks, out);
                collect_text_draws(&mask.children, out);
            }
            DrawOp::Shape(_) => {}
        }
    }
}

fn scaled_extent(logical: f32, scale: f32) -> Option<u32> {
    let value = (logical * scale).ceil();
    if !value.is_finite() || value <= 0.0 || value > 4096.0 {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the value is finite and positive after the bounds check"
    )]
    let result = value as u32;
    Some(result)
}

#[expect(
    clippy::cast_precision_loss,
    reason = "atlas coordinates are small integers that are exactly representable as f32"
)]
fn u32_to_f32(value: u32) -> f32 {
    value as f32
}
