//! The text engine: font registration, shaping, line breaking, and layout caching.

use std::borrow::Cow;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Arc;

use parley::{
    Alignment, AlignmentOptions, FontFamily, FontFamilyName, FontStyle, FontWeight, GenericFamily,
    LineHeight as ParleyLineHeight, PositionedLayoutItem, StyleProperty,
};

use crate::cache::{CacheStats, LayoutCache};
use crate::error::TextError;
use crate::layout::{
    FontResource, GlyphCluster, GlyphRun, PositionedGlyph, TextLayout, TextLine, TextMetrics,
};
use crate::style::{
    FontFeatureSetting, FontVariationSetting, LineHeight, OverflowWrap, TextAlign, TextStyle,
    WordBreak,
};

const DEFAULT_MAX_CACHE_ENTRIES: usize = 512;
const DEFAULT_MAX_CACHE_BYTES: usize = 8 * 1024 * 1024;

/// Scripts that receive the engine-level fallback family queue.
const FALLBACK_SCRIPTS: &[&[u8; 4]] = &[
    b"Latn", b"Cyrl", b"Grek", b"Arab", b"Hebr", b"Deva", b"Hani", b"Hang", b"Hira", b"Kana",
    b"Thai", b"Zyyy",
];

/// Optional metadata override used when registering a font from bytes or a file (`@font-face`).
#[derive(Debug, Clone, Default)]
pub struct FontRegistration {
    /// Family name to expose instead of the name stored in the font.
    pub family_name: Option<String>,
    /// Weight to assign to the face instead of its stored weight.
    pub weight: Option<u16>,
    /// Italic flag to assign to the face instead of its stored style.
    pub italic: Option<bool>,
}

/// A family that was registered by a font loading call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredFamily {
    /// Family name exposed by the font collection.
    pub name: String,
    /// Number of faces added to the family.
    pub faces: usize,
}

/// Cache key for a shaped layout.
#[derive(Debug)]
pub(crate) struct LayoutKey {
    text: Arc<str>,
    family: String,
    fallbacks: Vec<String>,
    weight: u16,
    italic: bool,
    size: u32,
    line_height_kind: u8,
    line_height_value: u32,
    letter_spacing: u32,
    word_spacing: u32,
    text_align: TextAlign,
    max_width: Option<u32>,
    features: Vec<([u8; 4], u16)>,
    variations: Vec<([u8; 4], u32)>,
    word_break: WordBreak,
    overflow_wrap: OverflowWrap,
    underline: bool,
    strikethrough: bool,
    font_generation: u64,
}

/// Borrowed cache lookup key that mirrors [`LayoutKey`] without allocating.
pub(crate) struct LayoutLookup<'a> {
    text: &'a str,
    family: &'a str,
    fallbacks: &'a [String],
    weight: u16,
    italic: bool,
    size: u32,
    line_height_kind: u8,
    line_height_value: u32,
    letter_spacing: u32,
    word_spacing: u32,
    text_align: TextAlign,
    max_width: Option<u32>,
    features: &'a [FontFeatureSetting],
    variations: &'a [FontVariationSetting],
    word_break: WordBreak,
    overflow_wrap: OverflowWrap,
    underline: bool,
    strikethrough: bool,
    font_generation: u64,
}

struct HashFields<'a> {
    text: &'a str,
    family: &'a str,
    fallbacks: &'a [String],
    weight: u16,
    italic: bool,
    size: u32,
    line_height_kind: u8,
    line_height_value: u32,
    letter_spacing: u32,
    word_spacing: u32,
    text_align: TextAlign,
    max_width: Option<u32>,
    word_break: WordBreak,
    overflow_wrap: OverflowWrap,
    underline: bool,
    strikethrough: bool,
    font_generation: u64,
}

fn hash_prefix<H: Hasher>(state: &mut H, fields: &HashFields<'_>) {
    fields.text.hash(state);
    fields.family.hash(state);
    fields.fallbacks.hash(state);
    fields.weight.hash(state);
    fields.italic.hash(state);
    fields.size.hash(state);
    fields.line_height_kind.hash(state);
    fields.line_height_value.hash(state);
    fields.letter_spacing.hash(state);
    fields.word_spacing.hash(state);
    fields.text_align.hash(state);
    fields.max_width.hash(state);
}

fn hash_suffix<H: Hasher>(state: &mut H, fields: &HashFields<'_>) {
    fields.word_break.hash(state);
    fields.overflow_wrap.hash(state);
    fields.underline.hash(state);
    fields.strikethrough.hash(state);
    fields.font_generation.hash(state);
}

fn line_height_fields(line_height: LineHeight) -> (u8, u32) {
    match line_height {
        LineHeight::Normal => (0, 0),
        LineHeight::Multiple(value) => (1, f32_bits(value)),
        LineHeight::Pixels(value) => (2, f32_bits(value)),
    }
}

impl Hash for LayoutKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        let fields = HashFields {
            text: self.text.as_ref(),
            family: &self.family,
            fallbacks: &self.fallbacks,
            weight: self.weight,
            italic: self.italic,
            size: self.size,
            line_height_kind: self.line_height_kind,
            line_height_value: self.line_height_value,
            letter_spacing: self.letter_spacing,
            word_spacing: self.word_spacing,
            text_align: self.text_align,
            max_width: self.max_width,
            word_break: self.word_break,
            overflow_wrap: self.overflow_wrap,
            underline: self.underline,
            strikethrough: self.strikethrough,
            font_generation: self.font_generation,
        };
        hash_prefix(state, &fields);
        self.features.len().hash(state);
        for (tag, value) in &self.features {
            tag.hash(state);
            value.hash(state);
        }
        self.variations.len().hash(state);
        for (tag, bits) in &self.variations {
            tag.hash(state);
            bits.hash(state);
        }
        hash_suffix(state, &fields);
    }
}

impl Hash for LayoutLookup<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        let fields = HashFields {
            text: self.text,
            family: self.family,
            fallbacks: self.fallbacks,
            weight: self.weight,
            italic: self.italic,
            size: self.size,
            line_height_kind: self.line_height_kind,
            line_height_value: self.line_height_value,
            letter_spacing: self.letter_spacing,
            word_spacing: self.word_spacing,
            text_align: self.text_align,
            max_width: self.max_width,
            word_break: self.word_break,
            overflow_wrap: self.overflow_wrap,
            underline: self.underline,
            strikethrough: self.strikethrough,
            font_generation: self.font_generation,
        };
        hash_prefix(state, &fields);
        self.features.len().hash(state);
        for feature in self.features {
            feature.tag.hash(state);
            feature.value.hash(state);
        }
        self.variations.len().hash(state);
        for variation in self.variations {
            variation.tag.hash(state);
            f32_bits(variation.value).hash(state);
        }
        hash_suffix(state, &fields);
    }
}

impl LayoutKey {
    fn new(
        text: Arc<str>,
        style: &TextStyle,
        max_width: Option<u32>,
        font_generation: u64,
    ) -> Self {
        let (line_height_kind, line_height_value) = line_height_fields(style.line_height);
        Self {
            text,
            family: style.family.clone(),
            fallbacks: style.fallbacks.clone(),
            weight: style.weight,
            italic: style.italic,
            size: f32_bits(style.size),
            line_height_kind,
            line_height_value,
            letter_spacing: f32_bits(style.letter_spacing),
            word_spacing: f32_bits(style.word_spacing),
            text_align: style.text_align,
            max_width,
            features: style
                .features
                .iter()
                .map(|feature| (feature.tag, feature.value))
                .collect(),
            variations: style
                .variations
                .iter()
                .map(|variation| (variation.tag, f32_bits(variation.value)))
                .collect(),
            word_break: style.word_break,
            overflow_wrap: style.overflow_wrap,
            underline: style.underline,
            strikethrough: style.strikethrough,
            font_generation,
        }
    }

    pub(crate) fn matches(&self, lookup: &LayoutLookup<'_>) -> bool {
        self.text.as_ref() == lookup.text
            && self.family == lookup.family
            && self.fallbacks.as_slice() == lookup.fallbacks
            && self.weight == lookup.weight
            && self.italic == lookup.italic
            && self.size == lookup.size
            && self.line_height_kind == lookup.line_height_kind
            && self.line_height_value == lookup.line_height_value
            && self.letter_spacing == lookup.letter_spacing
            && self.word_spacing == lookup.word_spacing
            && self.text_align == lookup.text_align
            && self.max_width == lookup.max_width
            && self.features.len() == lookup.features.len()
            && self
                .features
                .iter()
                .zip(lookup.features)
                .all(|((tag, value), feature)| *tag == feature.tag && *value == feature.value)
            && self.variations.len() == lookup.variations.len()
            && self
                .variations
                .iter()
                .zip(lookup.variations)
                .all(|((tag, bits), variation)| {
                    *tag == variation.tag && *bits == f32_bits(variation.value)
                })
            && self.word_break == lookup.word_break
            && self.overflow_wrap == lookup.overflow_wrap
            && self.underline == lookup.underline
            && self.strikethrough == lookup.strikethrough
            && self.font_generation == lookup.font_generation
    }

    pub(crate) fn matches_key(&self, key: &Self) -> bool {
        self.text == key.text
            && self.family == key.family
            && self.fallbacks == key.fallbacks
            && self.weight == key.weight
            && self.italic == key.italic
            && self.size == key.size
            && self.line_height_kind == key.line_height_kind
            && self.line_height_value == key.line_height_value
            && self.letter_spacing == key.letter_spacing
            && self.word_spacing == key.word_spacing
            && self.text_align == key.text_align
            && self.max_width == key.max_width
            && self.features == key.features
            && self.variations == key.variations
            && self.word_break == key.word_break
            && self.overflow_wrap == key.overflow_wrap
            && self.underline == key.underline
            && self.strikethrough == key.strikethrough
            && self.font_generation == key.font_generation
    }
}

impl<'a> LayoutLookup<'a> {
    fn new(
        text: &'a str,
        style: &'a TextStyle,
        max_width: Option<u32>,
        font_generation: u64,
    ) -> Self {
        let (line_height_kind, line_height_value) = line_height_fields(style.line_height);
        Self {
            text,
            family: &style.family,
            fallbacks: &style.fallbacks,
            weight: style.weight,
            italic: style.italic,
            size: f32_bits(style.size),
            line_height_kind,
            line_height_value,
            letter_spacing: f32_bits(style.letter_spacing),
            word_spacing: f32_bits(style.word_spacing),
            text_align: style.text_align,
            max_width,
            features: &style.features,
            variations: &style.variations,
            word_break: style.word_break,
            overflow_wrap: style.overflow_wrap,
            underline: style.underline,
            strikethrough: style.strikethrough,
            font_generation,
        }
    }
}

/// Text shaping and layout engine backed by Parley and Fontique.
///
/// The engine owns its font collection, Parley scratch context, and layout cache. It is intended
/// to be owned by the editor/main thread rather than shared behind a mutex; there is no global
/// mutable state.
pub struct TextEngine {
    font_cx: parley::FontContext,
    layout_cx: parley::LayoutContext<[u8; 4]>,
    parley_layout: parley::Layout<[u8; 4]>,
    cache: LayoutCache,
    font_generation: u64,
    fallback_families: Vec<String>,
}

impl Default for TextEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TextEngine {
    /// Creates an engine that discovers system fonts through Fontique.
    #[must_use]
    pub fn new() -> Self {
        Self::with_font_context(parley::FontContext::new())
    }

    /// Creates an engine without scanning system fonts, for bundled fonts and deterministic tests.
    #[must_use]
    pub fn new_without_system_fonts() -> Self {
        let collection = fontique::Collection::new(fontique::CollectionOptions {
            shared: false,
            system_fonts: false,
        });
        let source_cache = fontique::SourceCache::new(fontique::SourceCacheOptions::default());
        Self::with_font_context(parley::FontContext {
            collection,
            source_cache,
        })
    }

    fn with_font_context(font_cx: parley::FontContext) -> Self {
        Self {
            font_cx,
            layout_cx: parley::LayoutContext::new(),
            parley_layout: parley::Layout::new(),
            cache: LayoutCache::new(DEFAULT_MAX_CACHE_ENTRIES, DEFAULT_MAX_CACHE_BYTES),
            font_generation: 0,
            fallback_families: Vec::new(),
        }
    }

    /// Returns the current font generation, bumped whenever fonts or fallback configuration change.
    #[must_use]
    pub fn font_generation(&self) -> u64 {
        self.font_generation
    }

    /// Sets the cache entry and approximate byte limits.
    pub fn set_cache_limits(&mut self, max_entries: usize, max_bytes: usize) {
        self.cache.set_limits(max_entries, max_bytes);
    }

    /// Clears all cached layouts.
    pub fn clear_cache(&mut self) {
        self.cache.clear();
    }

    /// Returns a snapshot of layout cache counters.
    #[must_use]
    pub fn cache_stats(&self) -> CacheStats {
        self.cache.stats()
    }

    /// Registers all font faces contained in the supplied bytes.
    ///
    /// Returns the families that received faces. Bumps [`Self::font_generation`] and clears the
    /// layout cache on success.
    pub fn register_font_bytes(
        &mut self,
        data: impl AsRef<[u8]>,
        registration: Option<&FontRegistration>,
    ) -> Result<Vec<RegisteredFamily>, TextError> {
        let bytes = data.as_ref();
        if bytes.is_empty() {
            return Err(TextError::NoFontsInData);
        }
        let blob = fontique::Blob::from(bytes.to_vec());
        self.register_font_blob(blob, registration)
    }

    fn register_font_blob(
        &mut self,
        blob: fontique::Blob<u8>,
        registration: Option<&FontRegistration>,
    ) -> Result<Vec<RegisteredFamily>, TextError> {
        let override_weight = registration
            .and_then(|registration| registration.weight)
            .map(|weight| FontWeight::new(f32::from(weight)));
        let override_style = registration
            .and_then(|registration| registration.italic)
            .map(|italic| {
                if italic {
                    FontStyle::Italic
                } else {
                    FontStyle::Normal
                }
            });
        let info_override = registration.map(|registration| fontique::FontInfoOverride {
            family_name: registration.family_name.as_deref(),
            weight: override_weight,
            style: override_style,
            ..fontique::FontInfoOverride::default()
        });
        let registered = self.font_cx.collection.register_fonts(blob, info_override);
        if registered.is_empty() {
            return Err(TextError::NoFontsInData);
        }
        let mut families = Vec::with_capacity(registered.len());
        for (family_id, faces) in registered {
            let name = self
                .font_cx
                .collection
                .family_name(family_id)
                .map_or_else(String::new, str::to_owned);
            families.push(RegisteredFamily {
                name,
                faces: faces.len(),
            });
        }
        self.apply_fallbacks();
        self.bump_font_generation();
        Ok(families)
    }

    /// Reads a font file from disk and registers all of its faces.
    pub fn register_font_file(
        &mut self,
        path: impl AsRef<Path>,
        registration: Option<&FontRegistration>,
    ) -> Result<Vec<RegisteredFamily>, TextError> {
        let path = path.as_ref();
        let data = std::fs::read(path).map_err(|source| TextError::FontFileIo {
            path: path.to_path_buf(),
            source,
        })?;
        if data.is_empty() {
            return Err(TextError::NoFontsInData);
        }
        self.register_font_blob(fontique::Blob::from(data), registration)
    }

    /// Returns whether the collection currently exposes a family with the given name.
    pub fn has_family(&mut self, name: &str) -> bool {
        self.font_cx.collection.family_id(name).is_some()
    }

    /// Returns all family names known to the collection.
    pub fn family_names(&mut self) -> Vec<String> {
        self.font_cx
            .collection
            .family_names()
            .map(str::to_owned)
            .collect()
    }

    /// Sets the ordered engine-level fallback families used for scripts and missing glyphs.
    ///
    /// These are appended after a paragraph's own family list. Registered script fallbacks are
    /// updated immediately and the font generation is bumped.
    pub fn set_fallback_families<I, S>(&mut self, families: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.fallback_families = families.into_iter().map(Into::into).collect();
        self.apply_fallbacks();
        self.bump_font_generation();
    }

    /// Returns the configured engine-level fallback families.
    #[must_use]
    pub fn fallback_families(&self) -> &[String] {
        &self.fallback_families
    }

    /// Shapes, breaks, and aligns a paragraph, returning a cached layout when available.
    pub fn layout(
        &mut self,
        text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
    ) -> Result<Arc<TextLayout>, TextError> {
        style.validate(max_width)?;
        let max_width = max_width.or(style.max_width).map(normalize_zero);
        let lookup = LayoutLookup::new(text, style, max_width.map(f32_bits), self.font_generation);
        if let Some(layout) = self.cache.get(&lookup) {
            return Ok(layout);
        }
        let text: Arc<str> = Arc::from(text);
        let key = LayoutKey::new(
            Arc::clone(&text),
            style,
            max_width.map(f32_bits),
            self.font_generation,
        );
        let layout = self.shape(text, style, max_width);
        let weight = layout.cache_weight();
        let layout = Arc::new(layout);
        self.cache.insert(key, Arc::clone(&layout), weight);
        Ok(layout)
    }

    /// Measures a paragraph without requiring the caller to inspect glyph runs.
    pub fn measure(
        &mut self,
        text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
    ) -> Result<TextMetrics, TextError> {
        let layout = self.layout(text, style, max_width)?;
        Ok(layout.metrics())
    }

    fn bump_font_generation(&mut self) {
        self.font_generation = self.font_generation.saturating_add(1);
        self.cache.clear();
    }

    fn apply_fallbacks(&mut self) {
        let mut ids = Vec::with_capacity(self.fallback_families.len());
        for name in &self.fallback_families {
            if let Some(id) = self.font_cx.collection.family_id(name) {
                ids.push(id);
            }
        }
        if ids.is_empty() {
            return;
        }
        let mut existing = Vec::new();
        let mut to_add = Vec::new();
        for script in FALLBACK_SCRIPTS {
            let key = fontique::FallbackKey::new(fontique::Script::from_bytes(**script), None);
            existing.clear();
            existing.extend(self.font_cx.collection.fallback_families(key));
            to_add.clear();
            to_add.extend(ids.iter().copied().filter(|id| !existing.contains(id)));
            if !to_add.is_empty() {
                self.font_cx
                    .collection
                    .append_fallbacks(key, to_add.iter().copied());
            }
        }
    }

    fn shape(&mut self, text: Arc<str>, style: &TextStyle, max_width: Option<f32>) -> TextLayout {
        let Self {
            font_cx,
            layout_cx,
            parley_layout,
            fallback_families,
            ..
        } = self;
        let text_ref: &str = text.as_ref();
        let mut builder = layout_cx.ranged_builder(font_cx, text_ref, 1.0, false);
        builder.push_default(StyleProperty::FontFamily(build_font_family(
            style,
            fallback_families,
        )));
        builder.push_default(StyleProperty::FontSize(style.size));
        builder.push_default(StyleProperty::FontWeight(FontWeight::new(f32::from(
            style.weight,
        ))));
        builder.push_default(StyleProperty::FontStyle(if style.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        }));
        builder.push_default(StyleProperty::LineHeight(map_line_height(
            style.line_height,
        )));
        builder.push_default(StyleProperty::LetterSpacing(style.letter_spacing));
        builder.push_default(StyleProperty::WordSpacing(style.word_spacing));
        builder.push_default(StyleProperty::WordBreak(map_word_break(style.word_break)));
        builder.push_default(StyleProperty::OverflowWrap(map_overflow_wrap(
            style.overflow_wrap,
        )));
        builder.push_default(StyleProperty::Underline(style.underline));
        builder.push_default(StyleProperty::Strikethrough(style.strikethrough));
        if !style.features.is_empty() {
            let features: Vec<parley::FontFeature> = style
                .features
                .iter()
                .map(|feature| {
                    parley::FontFeature::new(
                        parley::setting::Tag::from_bytes(feature.tag),
                        feature.value,
                    )
                })
                .collect();
            builder.push_default(StyleProperty::FontFeatures(parley::FontFeatures::List(
                Cow::Owned(features),
            )));
        }
        if !style.variations.is_empty() {
            let variations: Vec<parley::FontVariation> = style
                .variations
                .iter()
                .map(|variation| {
                    parley::FontVariation::new(
                        parley::setting::Tag::from_bytes(variation.tag),
                        variation.value,
                    )
                })
                .collect();
            builder.push_default(StyleProperty::FontVariations(parley::FontVariations::List(
                Cow::Owned(variations),
            )));
        }
        builder.build_into(parley_layout, text_ref);
        parley_layout.set_alignment(map_alignment(style.text_align), AlignmentOptions::default());
        parley_layout.break_all_lines(max_width);

        let mut lines = Vec::with_capacity(parley_layout.len());
        for line in parley_layout.lines() {
            let metrics = *line.metrics();
            let mut runs = Vec::new();
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                    continue;
                };
                let run = glyph_run.run();
                let synthesis = run.synthesis();
                let style_ref = glyph_run.style();
                let glyphs: Vec<PositionedGlyph> = glyph_run
                    .positioned_glyphs()
                    .map(|glyph| PositionedGlyph {
                        glyph_id: glyph.id,
                        x: glyph.x,
                        y: glyph.y,
                        advance: glyph.advance,
                    })
                    .collect();
                runs.push(GlyphRun {
                    range: run.text_range(),
                    font: FontResource::from_parley(run.font().clone()),
                    font_size: run.font_size(),
                    x: glyph_run.offset(),
                    y: glyph_run.baseline(),
                    advance: glyph_run.advance(),
                    synthetic_bold: synthesis.embolden(),
                    synthetic_skew_degrees: synthesis.skew(),
                    normalized_coords: run
                        .normalized_coords()
                        .iter()
                        .map(|coord| coord.to_bits())
                        .collect(),
                    underline: style_ref.underline.is_some(),
                    strikethrough: style_ref.strikethrough.is_some(),
                    glyphs,
                });
            }
            let mut clusters = Vec::new();
            let mut run_x = metrics.offset + metrics.inline_min_coord;
            for run in line.runs() {
                let mut cluster_x = run_x;
                let rtl = run.is_rtl();
                for cluster in run.visual_clusters() {
                    let advance = cluster.advance();
                    clusters.push(GlyphCluster {
                        range: cluster.text_range(),
                        x: cluster_x,
                        advance,
                        rtl,
                    });
                    cluster_x += advance;
                }
                run_x += run.advance();
            }
            let height = metrics.block_max_coord - metrics.block_min_coord;
            lines.push(TextLine {
                range: line.text_range(),
                x: metrics.offset + metrics.inline_min_coord,
                y: metrics.block_min_coord,
                width: (metrics.advance - metrics.hanging_advance).max(0.0),
                height,
                line_height: metrics.line_height,
                baseline: metrics.baseline,
                ascent: metrics.baseline - metrics.content_block_min_coord,
                descent: metrics.content_block_max_coord - metrics.baseline,
                hanging_advance: metrics.hanging_advance,
                clusters,
                runs,
            });
        }

        let result = TextLayout::new(
            text,
            parley_layout.width(),
            parley_layout.full_width(),
            parley_layout.height(),
            parley_layout.first_baseline(),
            parley_layout.is_rtl(),
            lines,
        );
        parley_layout.clear();
        result
    }
}

fn normalize_zero(value: f32) -> f32 {
    if value == 0.0 { 0.0 } else { value }
}

fn f32_bits(value: f32) -> u32 {
    normalize_zero(value).to_bits()
}

fn build_font_family(style: &TextStyle, engine_fallbacks: &[String]) -> FontFamily<'static> {
    let capacity = 1 + style.fallbacks.len() + engine_fallbacks.len();
    let mut names: Vec<FontFamilyName<'static>> = Vec::with_capacity(capacity);
    let mut seen: Vec<&str> = Vec::with_capacity(capacity);
    let primary = style.family.trim();
    if primary.is_empty() {
        names.push(FontFamilyName::Generic(GenericFamily::SansSerif));
        seen.push("sans-serif");
    } else {
        seen.push(primary);
        names.push(family_name_owned(primary));
    }
    for family in style.fallbacks.iter().chain(engine_fallbacks.iter()) {
        let trimmed = family.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(trimmed))
        {
            continue;
        }
        seen.push(trimmed);
        names.push(family_name_owned(trimmed));
    }
    if names.is_empty() {
        names.push(FontFamilyName::Generic(GenericFamily::SansSerif));
    }
    FontFamily::List(Cow::Owned(names))
}

fn family_name_owned(name: &str) -> FontFamilyName<'static> {
    if name.eq_ignore_ascii_case("serif") {
        FontFamilyName::Generic(GenericFamily::Serif)
    } else if name.eq_ignore_ascii_case("sans-serif") {
        FontFamilyName::Generic(GenericFamily::SansSerif)
    } else if name.eq_ignore_ascii_case("monospace") {
        FontFamilyName::Generic(GenericFamily::Monospace)
    } else if name.eq_ignore_ascii_case("cursive") {
        FontFamilyName::Generic(GenericFamily::Cursive)
    } else if name.eq_ignore_ascii_case("fantasy") {
        FontFamilyName::Generic(GenericFamily::Fantasy)
    } else if name.eq_ignore_ascii_case("system-ui") {
        FontFamilyName::Generic(GenericFamily::SystemUi)
    } else if name.eq_ignore_ascii_case("emoji") {
        FontFamilyName::Generic(GenericFamily::Emoji)
    } else {
        FontFamilyName::Named(Cow::Owned(name.to_owned()))
    }
}

fn map_line_height(line_height: LineHeight) -> ParleyLineHeight {
    match line_height {
        LineHeight::Normal => ParleyLineHeight::MetricsRelative(1.0),
        LineHeight::Multiple(multiple) => ParleyLineHeight::FontSizeRelative(multiple),
        LineHeight::Pixels(pixels) => ParleyLineHeight::Absolute(pixels),
    }
}

fn map_alignment(align: TextAlign) -> Alignment {
    match align {
        TextAlign::Start => Alignment::Start,
        TextAlign::End => Alignment::End,
        TextAlign::Left => Alignment::Left,
        TextAlign::Center => Alignment::Center,
        TextAlign::Right => Alignment::Right,
        TextAlign::Justify => Alignment::Justify,
    }
}

fn map_word_break(word_break: WordBreak) -> parley::WordBreak {
    match word_break {
        WordBreak::Normal => parley::WordBreak::Normal,
        WordBreak::BreakAll => parley::WordBreak::BreakAll,
        WordBreak::KeepAll => parley::WordBreak::KeepAll,
    }
}

fn map_overflow_wrap(overflow_wrap: OverflowWrap) -> parley::OverflowWrap {
    match overflow_wrap {
        OverflowWrap::Normal => parley::OverflowWrap::Normal,
        OverflowWrap::Anywhere => parley::OverflowWrap::Anywhere,
        OverflowWrap::BreakWord => parley::OverflowWrap::BreakWord,
    }
}
