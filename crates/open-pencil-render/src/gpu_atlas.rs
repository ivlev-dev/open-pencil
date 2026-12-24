//! Per-frame glyph atlas rasterized on the CPU for the GPU text pass.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use tiny_skia as sk;

use crate::glyph::{
    GlyphPathCache, GlyphPathKey, glyph_path_hash, rasterize_glyph, synthetic_bold_width,
};
use crate::scene::{DrawOp, FontKey, FrameScene, TextDraw};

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
        font: FontKey,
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
    font: FontKey,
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
    rect: TileRect,
}

#[derive(Debug, Clone, Copy)]
struct TileRect {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

/// Pixel rectangle in the atlas that changed since the last GPU upload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AtlasRegion {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl AtlasRegion {
    fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = self
            .x
            .saturating_add(self.width)
            .max(other.x.saturating_add(other.width));
        let bottom = self
            .y
            .saturating_add(self.height)
            .max(other.y.saturating_add(other.height));
        Self {
            x,
            y,
            width: right.saturating_sub(x),
            height: bottom.saturating_sub(y),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct AtlasLayout {
    cursor_x: u32,
    cursor_y: u32,
    row_height: u32,
    used_height: u32,
}

impl AtlasLayout {
    fn allocate(&mut self, width: u32, height: u32) -> Option<(u32, u32)> {
        let mut x = self.cursor_x;
        let mut y = self.cursor_y;
        let mut row_height = self.row_height;
        if x.saturating_add(width) > ATLAS_WIDTH {
            x = 0;
            y = y.saturating_add(row_height);
            row_height = 0;
        }
        if y.saturating_add(height) > MAX_ATLAS_HEIGHT {
            return None;
        }
        self.cursor_x = x.saturating_add(width);
        self.cursor_y = y;
        self.row_height = row_height.max(height);
        self.used_height = self.used_height.max(y.saturating_add(height));
        Some((x, y))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GlyphInsert {
    Added,
    Skipped,
    Full,
}

/// A rasterized glyph atlas page ready to upload to a GPU texture.
#[derive(Debug, Clone)]
pub(crate) struct GlyphAtlas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    tiles: HashMap<u64, Vec<(GlyphRasterKey, AtlasTile)>>,
    layout: AtlasLayout,
    scale_bits: Option<u32>,
    dirty: Option<AtlasRegion>,
    needs_full_upload: bool,
    generation: u64,
}

impl GlyphAtlas {
    fn empty() -> Self {
        Self {
            width: 1,
            height: 1,
            pixels: vec![0, 0, 0, 0],
            tiles: HashMap::new(),
            layout: AtlasLayout::default(),
            scale_bits: None,
            dirty: None,
            needs_full_upload: false,
            generation: 0,
        }
    }

    fn reset(&mut self, scale_bits: Option<u32>) {
        self.width = 1;
        self.height = 1;
        self.pixels.clear();
        self.pixels.resize(4, 0);
        self.tiles.clear();
        self.layout = AtlasLayout::default();
        self.scale_bits = scale_bits;
        self.dirty = None;
        self.needs_full_upload = true;
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn tile(
        &self,
        font: FontKey,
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

    #[must_use]
    pub const fn dirty_region(&self) -> Option<AtlasRegion> {
        self.dirty
    }

    #[must_use]
    pub const fn needs_full_upload(&self) -> bool {
        self.needs_full_upload
    }

    pub fn mark_uploaded(&mut self) {
        self.dirty = None;
        self.needs_full_upload = false;
    }

    fn prepare(&mut self, scene: &FrameScene, path_cache: &mut GlyphPathCache) -> bool {
        let scale = scene.viewport.scale;
        if !scale.is_finite() || scale <= 0.0 {
            let has_content = self.width != 1
                || self.height != 1
                || !self.tiles.is_empty()
                || self.scale_bits.is_some();
            if has_content {
                self.reset(None);
                return true;
            }
            return false;
        }
        let scale_bits = scale.to_bits();
        let mut changed = false;
        if self.scale_bits != Some(scale_bits) {
            self.reset(Some(scale_bits));
            changed = true;
        }
        let before = self.generation;
        let mut retried = false;
        loop {
            let allow_skip = retried;
            match ensure_scene_glyphs(
                self,
                path_cache,
                &scene.fonts,
                &scene.ops,
                scale,
                allow_skip,
            ) {
                Ok(()) => break,
                Err(()) if !retried => {
                    self.reset(Some(scale_bits));
                    changed = true;
                    retried = true;
                }
                Err(()) => break,
            }
        }
        changed || self.generation != before
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "glyph insertion needs the raster key, outline cache, and target scale"
    )]
    fn insert_glyph(
        &mut self,
        path_cache: &mut GlyphPathCache,
        fonts: &HashMap<FontKey, Arc<[u8]>>,
        font: FontKey,
        glyph_id: u32,
        font_size: f32,
        normalized_coords: &[i16],
        bold: bool,
        scale: f32,
    ) -> GlyphInsert {
        let Some(path) = path_cache.get(fonts, font, glyph_id, font_size, normalized_coords) else {
            return GlyphInsert::Skipped;
        };
        let bounds = path.bounds();
        if !bounds.width().is_finite() || !bounds.height().is_finite() {
            return GlyphInsert::Skipped;
        }
        let Some(width_px) = scaled_extent(bounds.width(), scale) else {
            return GlyphInsert::Skipped;
        };
        let Some(height_px) = scaled_extent(bounds.height(), scale) else {
            return GlyphInsert::Skipped;
        };
        if width_px == 0 || height_px == 0 {
            return GlyphInsert::Skipped;
        }
        let padded_width = width_px.saturating_add(ATLAS_PADDING * 2);
        let padded_height = height_px.saturating_add(ATLAS_PADDING * 2);
        if padded_width > ATLAS_WIDTH || padded_height > MAX_ATLAS_HEIGHT {
            return GlyphInsert::Skipped;
        }
        let Some(mut pixmap) = sk::Pixmap::new(padded_width, padded_height) else {
            return GlyphInsert::Skipped;
        };
        let bold_width = bold.then(|| synthetic_bold_width(font_size));
        let padding = u32_to_f32(ATLAS_PADDING);
        rasterize_glyph(
            &path,
            &mut pixmap.as_mut(),
            scale,
            padding,
            padding,
            bold_width,
        );
        let tile_pixels = pixmap.take_demultiplied();
        let Some((x, y)) = self.layout.allocate(padded_width, padded_height) else {
            return GlyphInsert::Full;
        };
        let used_height = self.layout.used_height;
        let atlas_height = used_height.next_power_of_two().clamp(1, MAX_ATLAS_HEIGHT);
        self.ensure_dimensions(atlas_height);
        if !self.copy_tile_pixels(x, y, padded_width, padded_height, &tile_pixels) {
            return GlyphInsert::Skipped;
        }
        let key = GlyphRasterKey {
            path_key: GlyphPathKey::new(font, glyph_id, font_size, normalized_coords),
            bold,
        };
        let region = AtlasRegion {
            x,
            y,
            width: padded_width,
            height: padded_height,
        };
        self.dirty = Some(match self.dirty {
            Some(existing) => existing.union(region),
            None => region,
        });
        let rect = TileRect {
            x,
            y,
            width: padded_width,
            height: padded_height,
        };
        let tile = AtlasTile {
            uv: self.tile_uv(rect),
            bounds,
            width_px,
            height_px,
            rect,
        };
        let hash = glyph_key_hash(&key);
        self.tiles.entry(hash).or_default().push((key, tile));
        self.generation = self.generation.wrapping_add(1);
        GlyphInsert::Added
    }

    fn ensure_dimensions(&mut self, atlas_height: u32) {
        let width = ATLAS_WIDTH;
        let height = atlas_height.clamp(1, MAX_ATLAS_HEIGHT);
        if self.width == width && self.height == height {
            return;
        }
        let resized = pixel_buffer_len(width, height);
        if self.tiles.is_empty() && self.width == 1 && self.height == 1 {
            self.width = width;
            self.height = height;
            self.pixels = vec![0; resized];
            return;
        }
        if self.width == width && height > self.height {
            self.pixels.resize(resized, 0);
            self.height = height;
            let width_f = u32_to_f32(self.width);
            let height_f = u32_to_f32(self.height);
            for bucket in self.tiles.values_mut() {
                for (_, tile) in bucket.iter_mut() {
                    tile.uv = tile_uv_for(tile.rect, width_f, height_f);
                }
            }
        }
    }

    fn copy_tile_pixels(&mut self, x: u32, y: u32, width: u32, height: u32, source: &[u8]) -> bool {
        let atlas_width = usize::try_from(self.width).unwrap_or(0);
        let row_bytes = usize::try_from(width).unwrap_or(0).saturating_mul(4);
        if row_bytes == 0 {
            return false;
        }
        let x_usize = usize::try_from(x).unwrap_or(0);
        let y_usize = usize::try_from(y).unwrap_or(0);
        let rows = usize::try_from(height).unwrap_or(0);
        if source.len() < row_bytes.saturating_mul(rows) {
            return false;
        }
        for row in 0..rows {
            let src_start = row.saturating_mul(row_bytes);
            let dst_start = (y_usize.saturating_add(row))
                .saturating_mul(atlas_width)
                .saturating_add(x_usize)
                .saturating_mul(4);
            let Some(destination) = self
                .pixels
                .get_mut(dst_start..dst_start.saturating_add(row_bytes))
            else {
                return false;
            };
            let Some(chunk) = source.get(src_start..src_start.saturating_add(row_bytes)) else {
                return false;
            };
            destination.copy_from_slice(chunk);
        }
        true
    }

    fn tile_uv(&self, rect: TileRect) -> [f32; 4] {
        tile_uv_for(rect, u32_to_f32(self.width), u32_to_f32(self.height))
    }
}

fn tile_uv_for(rect: TileRect, width: f32, height: f32) -> [f32; 4] {
    [
        u32_to_f32(rect.x) / width,
        u32_to_f32(rect.y) / height,
        u32_to_f32(rect.width) / width,
        u32_to_f32(rect.height) / height,
    ]
}

fn ensure_scene_glyphs(
    atlas: &mut GlyphAtlas,
    path_cache: &mut GlyphPathCache,
    fonts: &HashMap<FontKey, Arc<[u8]>>,
    ops: &[DrawOp],
    scale: f32,
    allow_skip: bool,
) -> Result<(), ()> {
    for op in ops {
        match op {
            DrawOp::Shape(_) => {}
            DrawOp::Text(draw) => {
                ensure_text_glyphs(atlas, path_cache, fonts, draw, scale, allow_skip)?;
            }
            DrawOp::Group(group) => {
                ensure_scene_glyphs(atlas, path_cache, fonts, &group.children, scale, allow_skip)?;
            }
            DrawOp::Mask(mask) => {
                ensure_scene_glyphs(atlas, path_cache, fonts, &mask.masks, scale, allow_skip)?;
                ensure_scene_glyphs(atlas, path_cache, fonts, &mask.children, scale, allow_skip)?;
            }
        }
    }
    Ok(())
}

fn ensure_text_glyphs(
    atlas: &mut GlyphAtlas,
    path_cache: &mut GlyphPathCache,
    fonts: &HashMap<FontKey, Arc<[u8]>>,
    draw: &TextDraw,
    scale: f32,
    allow_skip: bool,
) -> Result<(), ()> {
    for run in &draw.runs {
        for glyph in &run.glyphs {
            if atlas
                .tile(
                    run.font,
                    glyph.glyph_id,
                    run.font_size,
                    &run.normalized_coords,
                    run.synthetic_bold,
                )
                .is_some()
            {
                continue;
            }
            match atlas.insert_glyph(
                path_cache,
                fonts,
                run.font,
                glyph.glyph_id,
                run.font_size,
                &run.normalized_coords,
                run.synthetic_bold,
                scale,
            ) {
                GlyphInsert::Added | GlyphInsert::Skipped => {}
                GlyphInsert::Full if allow_skip => {}
                GlyphInsert::Full => return Err(()),
            }
        }
    }
    Ok(())
}

fn pixel_buffer_len(width: u32, height: u32) -> usize {
    usize::try_from(width)
        .ok()
        .and_then(|width| {
            usize::try_from(height)
                .ok()
                .and_then(|height| width.checked_mul(height))
        })
        .and_then(|pixels| pixels.checked_mul(4))
        .unwrap_or(0)
}

/// Cross-frame glyph atlas cache keyed by the scene's glyph set and scale.
#[derive(Debug)]
pub(crate) struct GlyphAtlasCache {
    path_cache: GlyphPathCache,
    atlas: GlyphAtlas,
}

impl Default for GlyphAtlasCache {
    fn default() -> Self {
        Self {
            path_cache: GlyphPathCache::new(),
            atlas: GlyphAtlas::empty(),
        }
    }
}

impl GlyphAtlasCache {
    pub fn prepare(&mut self, scene: &FrameScene) -> bool {
        let Self { path_cache, atlas } = self;
        atlas.prepare(scene, path_cache)
    }

    pub fn atlas(&self) -> &GlyphAtlas {
        &self.atlas
    }

    pub fn atlas_mut(&mut self) -> &mut GlyphAtlas {
        &mut self.atlas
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use open_pencil_graph::{BlendMode, Color};
    use skrifa::{FontRef, MetadataProvider};

    use crate::geometry::{Affine2D, Viewport};
    use crate::scene::{GlyphPlacement, PaintSpec, TextRun};

    const INTER: &[u8] = include_bytes!("../../../packages/core/assets/Inter-SemiBold.ttf");

    const FONT: FontKey = FontKey {
        blob_id: 7,
        index: 0,
    };

    fn glyph_id(character: char) -> u32 {
        let font = FontRef::from_index(INTER, 0).expect("valid test font");
        let id = font.charmap().map(character).expect("mapped glyph");
        u32::from(id)
    }

    fn text_scene(scale: f32, characters: &[char]) -> FrameScene {
        let mut scene = FrameScene::new(Viewport::from_origin(100.0, 80.0, scale), Color::WHITE);
        let mut fonts = HashMap::new();
        fonts.insert(FONT, Arc::<[u8]>::from(INTER));
        scene.fonts = fonts;
        let glyphs = characters
            .iter()
            .enumerate()
            .map(|(index, character)| GlyphPlacement {
                glyph_id: glyph_id(*character),
                x: index as f32 * 12.0,
                y: 30.0,
                advance: 12.0,
                rotation_degrees: 0.0,
            })
            .collect();
        let run = TextRun {
            font: FONT,
            font_size: 24.0,
            normalized_coords: Vec::new(),
            synthetic_bold: false,
            synthetic_skew_degrees: None,
            x: 0.0,
            y: 30.0,
            advance: 12.0,
            underline: false,
            strikethrough: false,
            color: None,
            glyphs,
        };
        scene.ops.push(DrawOp::Text(TextDraw {
            node: None,
            transform: Affine2D::IDENTITY,
            clip: None,
            clip_polygons: Vec::new(),
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            paint: PaintSpec::Solid(Color::BLACK),
            runs: vec![run],
            inline_objects: Vec::new(),
        }));
        scene
    }

    #[test]
    fn persistent_atlas_keeps_existing_glyphs_and_adds_new_ones() {
        let mut cache = GlyphAtlasCache::default();
        let first = text_scene(1.0, &['H']);
        assert!(cache.prepare(&first));
        assert!(cache.atlas().needs_full_upload());
        let h_id = glyph_id('H');
        let h_uv = cache
            .atlas()
            .tile(FONT, h_id, 24.0, &[], false)
            .expect("H tile")
            .uv;
        cache.atlas_mut().mark_uploaded();
        let generation = cache.atlas().generation;

        let second = text_scene(1.0, &['H', 'i']);
        assert!(cache.prepare(&second));
        assert!(!cache.atlas().needs_full_upload());
        assert_eq!(
            cache
                .atlas()
                .tile(FONT, h_id, 24.0, &[], false)
                .expect("H tile")
                .uv,
            h_uv
        );
        assert!(
            cache
                .atlas()
                .tile(FONT, glyph_id('i'), 24.0, &[], false)
                .is_some()
        );
        assert!(cache.atlas().generation > generation);
        assert!(cache.atlas().dirty_region().is_some());

        cache.atlas_mut().mark_uploaded();
        assert!(cache.atlas().dirty_region().is_none());
        let generation = cache.atlas().generation;
        let repeated = text_scene(1.0, &['H']);
        assert!(!cache.prepare(&repeated));
        assert_eq!(cache.atlas().generation, generation);
        assert!(
            cache
                .atlas()
                .tile(FONT, glyph_id('i'), 24.0, &[], false)
                .is_some()
        );
    }

    #[test]
    fn atlas_resets_on_scale_change_and_requires_full_upload() {
        let mut cache = GlyphAtlasCache::default();
        let first = text_scene(1.0, &['H']);
        assert!(cache.prepare(&first));
        cache.atlas_mut().mark_uploaded();
        let h_id = glyph_id('H');
        let first_tile = cache
            .atlas()
            .tile(FONT, h_id, 24.0, &[], false)
            .expect("H tile at scale 1")
            .clone();

        let scaled = text_scene(2.0, &['H']);
        assert!(cache.prepare(&scaled));
        assert!(cache.atlas().needs_full_upload());
        let scaled_tile = cache
            .atlas()
            .tile(FONT, h_id, 24.0, &[], false)
            .expect("H tile at scale 2");
        assert!(scaled_tile.width_px > first_tile.width_px);
        assert!(scaled_tile.height_px > first_tile.height_px);
        assert_ne!(scaled_tile.uv, first_tile.uv);
    }

    #[test]
    fn empty_and_invalid_scale_scenes_do_not_churn_the_atlas() {
        let mut cache = GlyphAtlasCache::default();
        let empty = FrameScene::new(Viewport::from_origin(100.0, 80.0, 1.0), Color::WHITE);
        assert!(cache.prepare(&empty));
        cache.atlas_mut().mark_uploaded();
        let generation = cache.atlas().generation;
        assert!(!cache.prepare(&empty));
        assert_eq!(cache.atlas().generation, generation);
        let invalid = FrameScene::new(Viewport::from_origin(100.0, 80.0, 0.0), Color::WHITE);
        assert!(cache.prepare(&invalid));
        assert!(!cache.prepare(&invalid));
        assert_eq!((cache.atlas().width, cache.atlas().height), (1, 1));
        assert!(cache.atlas().tiles.is_empty());
        assert!(cache.atlas().pixels.iter().all(|byte| *byte == 0));
        assert!(cache.atlas().needs_full_upload());
    }
}
