//! The text engine: font registration, shaping, line breaking, and layout caching.

use std::borrow::Cow;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Arc;

use parley::{
    Alignment, AlignmentOptions, FontFamily, FontFamilyName, FontStyle, FontWeight, GenericFamily,
    InlineBox as ParleyInlineBox, LineHeight as ParleyLineHeight, PositionedLayoutItem,
    StyleProperty, VerticalAlign as ParleyVerticalAlign,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::cache::{CacheStats, LayoutCache};
use crate::display::DisplayText;
use crate::error::TextError;
use crate::layout::{
    FontResource, GlyphCluster, GlyphRun, InlineObjectPlacement, PositionedGlyph, TextLayout,
    TextLine, TextMetrics,
};
use crate::path::{FlattenedPath, TextPathSegment, TextPathSpec};
use crate::rich::{
    BaselineShift, LetterCase, ListKind, ListSpec, RichTextOptions, StyleRun, TextColor,
    TextDecoration,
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
    max_lines: Option<usize>,
    ellipsis: bool,
    rich: RichLayoutKey,
    font_generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct RichLayoutKey {
    runs: Vec<RunKey>,
    inline_objects: Vec<InlineObjectKey>,
    list: Option<ListKey>,
    on_path: Option<PathKey>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct RunKey {
    start: usize,
    end: usize,
    family: Option<String>,
    size: Option<u32>,
    weight: Option<u16>,
    italic: Option<bool>,
    letter_spacing: Option<u32>,
    line_height: Option<(u8, u32)>,
    color: Option<[u32; 4]>,
    decoration: Option<u8>,
    letter_case: u8,
    baseline_shift: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct InlineObjectKey {
    offset: usize,
    width: u32,
    height: u32,
    baseline: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ListKey {
    kind: u8,
    indent: u32,
    start: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PathKey {
    start_offset: u32,
    segments: Vec<PathSegmentKey>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum PathSegmentKey {
    Linear([u32; 4]),
    Cubic([u32; 8]),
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
    max_lines: Option<usize>,
    ellipsis: bool,
    rich: &'a RichLayoutKey,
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
    max_lines: Option<usize>,
    ellipsis: bool,
    rich: &'a RichLayoutKey,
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
    fields.max_lines.hash(state);
    fields.ellipsis.hash(state);
    fields.rich.hash(state);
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
            max_lines: self.max_lines,
            ellipsis: self.ellipsis,
            rich: &self.rich,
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
            max_lines: self.max_lines,
            ellipsis: self.ellipsis,
            rich: self.rich,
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
        rich: RichLayoutKey,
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
            max_lines: style.max_lines,
            ellipsis: style.ellipsis,
            rich,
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
            && self.max_lines == lookup.max_lines
            && self.ellipsis == lookup.ellipsis
            && self.rich == *lookup.rich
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
            && self.max_lines == key.max_lines
            && self.ellipsis == key.ellipsis
            && self.rich == key.rich
            && self.font_generation == key.font_generation
    }
}

impl<'a> LayoutLookup<'a> {
    fn new(
        text: &'a str,
        style: &'a TextStyle,
        max_width: Option<u32>,
        rich: &'a RichLayoutKey,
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
            max_lines: style.max_lines,
            ellipsis: style.ellipsis,
            rich,
            font_generation,
        }
    }
}

impl RichLayoutKey {
    fn new(options: &RichTextOptions) -> Self {
        let mut runs: Vec<&StyleRun> = options.runs.iter().collect();
        runs.sort_by_key(|run| run.range.start);
        Self {
            runs: runs
                .into_iter()
                .map(|run| RunKey {
                    start: run.range.start,
                    end: run.range.end,
                    family: run.family.clone(),
                    size: run.size.map(f32_bits),
                    weight: run.weight,
                    italic: run.italic,
                    letter_spacing: run.letter_spacing.map(f32_bits),
                    line_height: run.line_height.map(line_height_fields),
                    color: run.color.map(color_bits),
                    decoration: run.decoration.map(decoration_code),
                    letter_case: letter_case_code(run.letter_case),
                    baseline_shift: baseline_shift_code(run.baseline_shift),
                })
                .collect(),
            inline_objects: options
                .inline_objects
                .iter()
                .map(|object| InlineObjectKey {
                    offset: object.offset,
                    width: f32_bits(object.width),
                    height: f32_bits(object.height),
                    baseline: object.baseline.map(f32_bits),
                })
                .collect(),
            list: options.list.map(|list| ListKey {
                kind: match list.kind {
                    ListKind::Bullet => 0,
                    ListKind::Ordered => 1,
                },
                indent: f32_bits(list.indent),
                start: list.start,
            }),
            on_path: options.on_path.as_ref().map(|path| PathKey {
                start_offset: f32_bits(path.start_offset),
                segments: path
                    .segments
                    .iter()
                    .map(|segment| match *segment {
                        TextPathSegment::Linear { from, to } => {
                            PathSegmentKey::Linear(point_bits(from.x, from.y, to.x, to.y))
                        }
                        TextPathSegment::Cubic { from, c1, c2, to } => {
                            PathSegmentKey::Cubic(cubic_bits(from, c1, c2, to))
                        }
                    })
                    .collect(),
            }),
        }
    }
}

fn point_bits(from_x: f32, from_y: f32, to_x: f32, to_y: f32) -> [u32; 4] {
    [
        f32_bits(from_x),
        f32_bits(from_y),
        f32_bits(to_x),
        f32_bits(to_y),
    ]
}

fn cubic_bits(
    from: crate::path::PathPoint,
    c1: crate::path::PathPoint,
    c2: crate::path::PathPoint,
    to: crate::path::PathPoint,
) -> [u32; 8] {
    [
        f32_bits(from.x),
        f32_bits(from.y),
        f32_bits(c1.x),
        f32_bits(c1.y),
        f32_bits(c2.x),
        f32_bits(c2.y),
        f32_bits(to.x),
        f32_bits(to.y),
    ]
}

fn color_bits(color: TextColor) -> [u32; 4] {
    [
        f32_bits(color.r),
        f32_bits(color.g),
        f32_bits(color.b),
        f32_bits(color.a),
    ]
}

fn decoration_code(decoration: TextDecoration) -> u8 {
    match decoration {
        TextDecoration::None => 0,
        TextDecoration::Underline => 1,
        TextDecoration::Strikethrough => 2,
    }
}

fn letter_case_code(case: LetterCase) -> u8 {
    match case {
        LetterCase::None => 0,
        LetterCase::Uppercase => 1,
        LetterCase::Lowercase => 2,
        LetterCase::Title => 3,
    }
}

fn baseline_shift_code(shift: BaselineShift) -> u8 {
    match shift {
        BaselineShift::None => 0,
        BaselineShift::Superscript => 1,
        BaselineShift::Subscript => 2,
    }
}

/// Text shaping and layout engine backed by Parley and Fontique.
///
/// The engine owns its font collection, Parley scratch context, and layout cache. It is intended
/// to be owned by the editor/main thread rather than shared behind a mutex; there is no global
/// mutable state.
pub struct TextEngine {
    font_cx: parley::FontContext,
    layout_cx: parley::LayoutContext<Option<TextColor>>,
    parley_layout: parley::Layout<Option<TextColor>>,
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
    /// WOFF and WOFF2 data is decoded before registration. Returns the families that received
    /// faces. Bumps [`Self::font_generation`] and clears the layout cache on success.
    pub fn register_font_bytes(
        &mut self,
        data: impl AsRef<[u8]>,
        registration: Option<&FontRegistration>,
    ) -> Result<Vec<RegisteredFamily>, TextError> {
        self.register_font_owned_bytes(data.as_ref().to_vec(), registration)
    }

    fn register_font_owned_bytes(
        &mut self,
        bytes: Vec<u8>,
        registration: Option<&FontRegistration>,
    ) -> Result<Vec<RegisteredFamily>, TextError> {
        if bytes.is_empty() {
            return Err(TextError::NoFontsInData);
        }
        let decoded = if crate::web::is_web_font(&bytes) {
            Some(
                crate::web::decode_font_data(&bytes, &crate::web::FontDataLimits::default())?
                    .into_bytes(),
            )
        } else {
            None
        };
        let blob = match decoded {
            Some(decoded) => fontique::Blob::from(decoded),
            None => fontique::Blob::from(bytes),
        };
        self.register_font_blob(blob, registration)
    }

    /// Loads and registers font bytes, including WOFF and WOFF2 data.
    pub fn load_font_bytes(
        &mut self,
        data: impl AsRef<[u8]>,
        registration: Option<&FontRegistration>,
    ) -> Result<Vec<RegisteredFamily>, TextError> {
        self.register_font_bytes(data, registration)
    }

    /// Decodes and registers a web font under an explicit family name.
    ///
    /// When container decoding fails, raw font bytes are tried as a fallback before returning the
    /// decoding error.
    pub fn register_web_font(
        &mut self,
        family: impl Into<String>,
        data: impl AsRef<[u8]>,
    ) -> Result<Vec<RegisteredFamily>, TextError> {
        let family = family.into();
        if family.trim().is_empty() {
            return Err(TextError::InvalidFont("web font family must not be empty"));
        }
        let data = data.as_ref();
        let registration = FontRegistration {
            family_name: Some(family),
            ..FontRegistration::default()
        };
        let limits = crate::web::FontDataLimits::default();
        match crate::web::decode_font_data(data, &limits) {
            Ok(decoded) => self.register_font_blob(
                fontique::Blob::from(decoded.into_bytes()),
                Some(&registration),
            ),
            Err(error @ TextError::InvalidFont(_)) => {
                match self
                    .register_font_blob(fontique::Blob::from(data.to_vec()), Some(&registration))
                {
                    Ok(families) => Ok(families),
                    Err(_) => Err(error),
                }
            }
            Err(error) => Err(error),
        }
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
        self.register_font_owned_bytes(data, registration)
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
        self.layout_rich(text, style, max_width, &RichTextOptions::default())
    }

    /// Shapes a paragraph with styled runs, inline objects, list formatting, or a baseline path.
    pub fn layout_rich(
        &mut self,
        text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
        options: &RichTextOptions,
    ) -> Result<Arc<TextLayout>, TextError> {
        style.validate(max_width)?;
        options.validate(text)?;
        let max_width = max_width.or(style.max_width).map(normalize_zero);
        let max_width_bits = max_width.map(f32_bits);
        let rich_key = RichLayoutKey::new(options);
        let lookup =
            LayoutLookup::new(text, style, max_width_bits, &rich_key, self.font_generation);
        if let Some(layout) = self.cache.get(&lookup) {
            return Ok(layout);
        }
        let text: Arc<str> = Arc::from(text);
        let key = LayoutKey::new(
            Arc::clone(&text),
            style,
            max_width_bits,
            rich_key,
            self.font_generation,
        );
        let layout = self.shape(text, style, max_width, options);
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

    fn shape(
        &mut self,
        text: Arc<str>,
        style: &TextStyle,
        max_width: Option<f32>,
        options: &RichTextOptions,
    ) -> TextLayout {
        if let Some(path) = &options.on_path
            && let Some(flattened) = FlattenedPath::from_segments(&path.segments)
        {
            let mut base_options = options.clone();
            base_options.on_path = None;
            let base = self.shape(Arc::clone(&text), style, None, &base_options);
            return shape_along_path(base, &flattened, path);
        }
        if let Some(list) = options.list {
            return self.shape_list(&text, style, max_width, options, list);
        }
        let raw = self.shape_raw(Arc::clone(&text), style, max_width, options);
        let Some(max_lines) = style.max_lines else {
            return raw;
        };
        if max_lines == 0 {
            return TextLayout::new(text, 0.0, 0.0, 0.0, None, raw.is_rtl, Vec::new());
        }
        if raw.lines.len() <= max_lines {
            return raw;
        }
        if !style.ellipsis {
            return truncate_layout_lines(raw, max_lines);
        }
        self.shape_with_ellipsis(text.as_ref(), style, max_width, options, &raw, max_lines)
    }

    fn shape_with_ellipsis(
        &mut self,
        text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
        options: &RichTextOptions,
        raw: &TextLayout,
        max_lines: usize,
    ) -> TextLayout {
        let Some(last_line) = raw.lines.get(max_lines.saturating_sub(1)) else {
            return truncate_layout_lines(raw.clone(), max_lines);
        };
        let line_start = clamp_boundary(text, last_line.range.start);
        let line_end = trim_trailing_line_breaks(text, clamp_boundary(text, last_line.range.end))
            .max(line_start);
        let line_text = &text[line_start..line_end];
        let prefix = &text[..line_start];
        let mut offsets = vec![0usize];
        for (offset, grapheme) in line_text.grapheme_indices(true) {
            offsets.push(offset + grapheme.len());
        }
        let mut low = 0usize;
        let mut high = offsets.len();
        let mut best: Option<TextLayout> = None;
        while low < high {
            let mid = low + (high - low) / 2;
            let display = build_ellipsis_text(prefix, line_text, offsets[mid]);
            let trimmed = options_for_display(options, display.len());
            let shaped = self.shape_raw(Arc::from(display), style, max_width, &trimmed);
            if ellipsis_fits(&shaped, max_lines, max_width) {
                best = Some(shaped);
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        if let Some(layout) = best {
            return layout;
        }
        let display = build_ellipsis_text(prefix, line_text, 0);
        let trimmed = options_for_display(options, display.len());
        let mut shaped = self.shape_raw(Arc::from(display), style, max_width, &trimmed);
        if shaped.lines.len() > max_lines {
            shaped = truncate_layout_lines(shaped, max_lines);
        }
        shaped
    }

    fn shape_list(
        &mut self,
        source: &Arc<str>,
        style: &TextStyle,
        max_width: Option<f32>,
        options: &RichTextOptions,
        list: ListSpec,
    ) -> TextLayout {
        let text: &str = source.as_ref();
        let mut inner = options.clone();
        inner.list = None;
        let paragraph_count = text.bytes().filter(|byte| *byte == b'\n').count() + 1;
        let markers: Vec<String> = (0..paragraph_count)
            .map(|index| match list.kind {
                ListKind::Bullet => String::from("• "),
                ListKind::Ordered => {
                    #[expect(
                        clippy::cast_possible_truncation,
                        reason = "paragraph counts are bounded by the text length"
                    )]
                    let number = list.start.saturating_add(index as u32);
                    format!("{number}. ")
                }
            })
            .collect();
        let empty_options = RichTextOptions::default();
        let mut marker_layouts = Vec::with_capacity(markers.len());
        let mut max_marker_width = 0.0_f32;
        for marker in &markers {
            let marker_layout =
                self.shape_raw(Arc::from(marker.as_str()), style, None, &empty_options);
            max_marker_width = max_marker_width.max(marker_layout.width);
            marker_layouts.push(marker_layout);
        }
        let offset_x = list.indent + max_marker_width;
        let text_width = max_width.map(|width| (width - offset_x).max(0.0));
        let mut layout = self.shape(Arc::clone(source), style, text_width, &inner);
        if layout.lines.is_empty() {
            return layout;
        }
        for line_index in 0..layout.lines.len() {
            let line_range_start = layout.lines[line_index].range.start.min(text.len());
            let paragraph_index = text[..line_range_start]
                .bytes()
                .filter(|byte| *byte == b'\n')
                .count();
            let paragraph_start = paragraph_start_offset(text, paragraph_index);
            let line = &mut layout.lines[line_index];
            line.x += offset_x;
            for cluster in &mut line.clusters {
                cluster.x += offset_x;
            }
            for object in &mut line.inline_objects {
                object.x += offset_x;
            }
            for run in &mut line.runs {
                run.x += offset_x;
                for glyph in &mut run.glyphs {
                    glyph.x += offset_x;
                }
            }
            line.width += offset_x;
            if line_range_start == paragraph_start
                && let Some(marker_layout) = marker_layouts.get(paragraph_index)
            {
                let marker_baseline = marker_layout.first_baseline.unwrap_or(0.0);
                let baseline_delta = line.baseline - marker_baseline;
                let mut marker_runs = Vec::new();
                for run in marker_layout.glyph_runs() {
                    if run.glyphs.is_empty() {
                        continue;
                    }
                    let mut run = run.clone();
                    run.range = 0..0;
                    run.x += list.indent;
                    run.y = line.baseline;
                    for glyph in &mut run.glyphs {
                        glyph.x += list.indent;
                        glyph.y += baseline_delta;
                    }
                    marker_runs.push(run);
                }
                marker_runs.append(&mut line.runs);
                line.runs = marker_runs;
            }
        }
        layout.width = layout
            .lines
            .iter()
            .map(|line| line.width)
            .fold(0.0_f32, f32::max);
        layout.full_width = layout
            .lines
            .iter()
            .map(|line| line.width + line.hanging_advance)
            .fold(0.0_f32, f32::max);
        layout
    }

    fn shape_raw(
        &mut self,
        text: Arc<str>,
        style: &TextStyle,
        max_width: Option<f32>,
        options: &RichTextOptions,
    ) -> TextLayout {
        let Self {
            font_cx,
            layout_cx,
            parley_layout,
            fallback_families,
            ..
        } = self;
        let display = DisplayText::build(text.as_ref(), options);
        let mut builder = layout_cx.ranged_builder(font_cx, &display.text, 1.0, false);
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
        builder.push_default(StyleProperty::Brush(None::<TextColor>));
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
        for (index, object) in options.inline_objects.iter().enumerate() {
            let Some(position) = display.object_position(index) else {
                continue;
            };
            builder.push_inline_box(ParleyInlineBox {
                id: index as u64,
                index: position,
                width: object.width,
                height: object.height,
                baseline: Some(object.baseline.unwrap_or(object.height)),
                vertical_align: ParleyVerticalAlign::BASELINE,
            });
        }
        let mut sorted_runs: Vec<&StyleRun> = options.runs.iter().collect();
        sorted_runs.sort_by_key(|run| run.range.start);
        for run in sorted_runs {
            let (Some(start), Some(end)) = (
                display.source_to_display(run.range.start),
                display.source_to_display(run.range.end),
            ) else {
                continue;
            };
            if start >= end {
                continue;
            }
            let range = start..end;
            if let Some(family) = &run.family {
                builder.push(
                    StyleProperty::FontFamily(build_font_family_with_primary(
                        family,
                        style,
                        fallback_families,
                    )),
                    range.clone(),
                );
            }
            if let Some(size) = run.size {
                builder.push(StyleProperty::FontSize(size), range.clone());
            }
            if let Some(weight) = run.weight {
                builder.push(
                    StyleProperty::FontWeight(FontWeight::new(f32::from(weight))),
                    range.clone(),
                );
            }
            if let Some(italic) = run.italic {
                builder.push(
                    StyleProperty::FontStyle(if italic {
                        FontStyle::Italic
                    } else {
                        FontStyle::Normal
                    }),
                    range.clone(),
                );
            }
            if let Some(letter_spacing) = run.letter_spacing {
                builder.push(StyleProperty::LetterSpacing(letter_spacing), range.clone());
            }
            if let Some(line_height) = run.line_height {
                builder.push(
                    StyleProperty::LineHeight(map_line_height(line_height)),
                    range.clone(),
                );
            }
            if let Some(color) = run.color {
                builder.push(StyleProperty::Brush(Some(color)), range.clone());
            }
            if let Some(decoration) = run.decoration {
                builder.push(
                    StyleProperty::Underline(matches!(decoration, TextDecoration::Underline)),
                    range.clone(),
                );
                builder.push(
                    StyleProperty::Strikethrough(matches!(
                        decoration,
                        TextDecoration::Strikethrough
                    )),
                    range.clone(),
                );
            }
            match run.baseline_shift {
                BaselineShift::None => {}
                BaselineShift::Superscript => {
                    builder.push(
                        StyleProperty::VerticalAlign(ParleyVerticalAlign::SUPER),
                        range,
                    );
                }
                BaselineShift::Subscript => {
                    builder.push(
                        StyleProperty::VerticalAlign(ParleyVerticalAlign::SUB),
                        range,
                    );
                }
            }
        }
        builder.build_into(parley_layout, &display.text);
        parley_layout.set_alignment(map_alignment(style.text_align), AlignmentOptions::default());
        parley_layout.break_all_lines(max_width);

        let mut lines = Vec::with_capacity(parley_layout.len());
        for line in parley_layout.lines() {
            let metrics = *line.metrics();
            let mut runs = Vec::new();
            let mut inline_objects = Vec::new();
            for item in line.items() {
                match item {
                    PositionedLayoutItem::GlyphRun(glyph_run) => {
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
                                rotation_degrees: 0.0,
                            })
                            .collect();
                        runs.push(GlyphRun {
                            range: display.source_range(run.text_range()),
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
                            color: style_ref.brush,
                            glyphs,
                        });
                    }
                    PositionedLayoutItem::InlineBox(inline_box) => {
                        let Ok(index) = usize::try_from(inline_box.id) else {
                            continue;
                        };
                        if let Some(object) = options.inline_objects.get(index) {
                            let range = display.object_range(index);
                            let offset = range.map_or(object.offset, |range| range.start);
                            let end = range.map_or(object.offset, |range| range.end);
                            inline_objects.push(InlineObjectPlacement {
                                index,
                                offset,
                                end,
                                x: inline_box.x,
                                y: inline_box.y,
                                width: inline_box.width,
                                height: inline_box.height,
                            });
                        }
                    }
                }
            }
            let mut clusters = Vec::new();
            let mut run_x = metrics.offset + metrics.inline_min_coord;
            for run in line.runs() {
                let mut cluster_x = run_x;
                let rtl = run.is_rtl();
                for cluster in run.visual_clusters() {
                    let advance = cluster.advance();
                    let display_range = cluster.text_range();
                    let range = display.source_range(display_range.clone());
                    clusters.push(GlyphCluster {
                        range,
                        x: cluster_x,
                        advance,
                        rtl,
                        inline_object: display.object_at_display_start(display_range.start),
                    });
                    cluster_x += advance;
                }
                run_x += run.advance();
            }
            let height = metrics.block_max_coord - metrics.block_min_coord;
            lines.push(TextLine {
                range: display.source_range(line.text_range()),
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
                inline_objects,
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

fn shape_along_path(
    mut layout: TextLayout,
    path: &FlattenedPath,
    spec: &TextPathSpec,
) -> TextLayout {
    let total = path.total_length();
    if total <= 0.0 || layout.lines.is_empty() {
        return layout;
    }
    layout.lines.truncate(1);
    let start = spec.start_offset.max(0.0);
    let Some(line) = layout.lines.first_mut() else {
        return layout;
    };
    let base_x = line.x;
    let mut last_distance = start;
    for run in &mut line.runs {
        let mut placed = Vec::with_capacity(run.glyphs.len());
        let mut advance = 0.0_f32;
        for mut glyph in std::mem::take(&mut run.glyphs) {
            let progress = glyph.x - base_x;
            let distance = start + progress;
            if distance < 0.0 || distance + glyph.advance > total + 0.01 {
                continue;
            }
            let Some(position) = path.sample(distance) else {
                continue;
            };
            let Some(tangent) = path.sample(distance + glyph.advance * 0.5) else {
                continue;
            };
            glyph.x = position.point.x;
            glyph.y = position.point.y;
            glyph.rotation_degrees = tangent.angle_degrees;
            last_distance = last_distance.max(distance + glyph.advance);
            advance += glyph.advance;
            placed.push(glyph);
        }
        run.x = placed.first().map_or(0.0, |glyph| glyph.x);
        run.y = placed.first().map_or(line.baseline, |glyph| glyph.y);
        run.advance = advance;
        run.glyphs = placed;
    }
    line.width = (last_distance - start).max(0.0);
    line.x = path.sample(start).map_or(0.0, |sample| sample.point.x);
    let width = line.width;
    let height = line.height;
    let baseline = line.baseline;
    layout.width = width;
    layout.full_width = width;
    layout.height = height;
    layout.first_baseline = Some(baseline);
    layout
}

fn options_for_display(options: &RichTextOptions, display_len: usize) -> RichTextOptions {
    let mut trimmed = options.clone();
    trimmed.runs = options
        .runs
        .iter()
        .filter_map(|run| {
            if run.range.start >= display_len {
                return None;
            }
            let mut run = run.clone();
            run.range.end = run.range.end.min(display_len);
            (run.range.start < run.range.end).then_some(run)
        })
        .collect();
    trimmed.inline_objects = options
        .inline_objects
        .iter()
        .copied()
        .filter(|object| object.offset <= display_len)
        .collect();
    trimmed.on_path = None;
    trimmed
}

fn paragraph_start_offset(text: &str, paragraph_index: usize) -> usize {
    let mut offset = 0usize;
    for _ in 0..paragraph_index {
        let Some(position) = text[offset..].find('\n') else {
            break;
        };
        offset += position + 1;
    }
    offset
}

fn truncate_layout_lines(mut layout: TextLayout, max_lines: usize) -> TextLayout {
    layout.lines.truncate(max_lines);
    let top = layout.lines.first().map_or(0.0, |line| line.y);
    let bottom = layout.lines.last().map_or(top, |line| line.y + line.height);
    layout.height = (bottom - top).max(0.0);
    layout.width = layout
        .lines
        .iter()
        .map(|line| line.width)
        .fold(0.0_f32, f32::max);
    layout.full_width = layout
        .lines
        .iter()
        .map(|line| line.width + line.hanging_advance)
        .fold(0.0_f32, f32::max);
    layout.first_baseline = layout.lines.first().map(|line| line.baseline);
    layout
}

fn ellipsis_fits(layout: &TextLayout, max_lines: usize, max_width: Option<f32>) -> bool {
    if layout.lines.len() > max_lines {
        return false;
    }
    match max_width {
        Some(width) => layout.lines.iter().all(|line| line.width <= width + 0.01),
        None => true,
    }
}

fn build_ellipsis_text(prefix: &str, line_text: &str, offset: usize) -> String {
    let mut display = String::with_capacity(prefix.len() + offset + '…'.len_utf8());
    display.push_str(prefix);
    display.push_str(&line_text[..offset]);
    display.push('…');
    display
}

fn trim_trailing_line_breaks(text: &str, end: usize) -> usize {
    let mut end = end.min(text.len());
    while let Some(character) = text[..end].chars().next_back() {
        if matches!(
            character,
            '\n' | '\r' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
        ) {
            end -= character.len_utf8();
        } else {
            break;
        }
    }
    end
}

fn clamp_boundary(text: &str, index: usize) -> usize {
    let mut clamped = index.min(text.len());
    while clamped > 0 && !text.is_char_boundary(clamped) {
        clamped -= 1;
    }
    clamped
}

fn normalize_zero(value: f32) -> f32 {
    if value == 0.0 { 0.0 } else { value }
}

fn f32_bits(value: f32) -> u32 {
    normalize_zero(value).to_bits()
}

fn build_font_family(style: &TextStyle, engine_fallbacks: &[String]) -> FontFamily<'static> {
    build_font_family_with_primary(&style.family, style, engine_fallbacks)
}

fn build_font_family_with_primary(
    primary: &str,
    style: &TextStyle,
    engine_fallbacks: &[String],
) -> FontFamily<'static> {
    let capacity = 1 + style.fallbacks.len() + engine_fallbacks.len();
    let mut names: Vec<FontFamilyName<'static>> = Vec::with_capacity(capacity);
    let mut seen: Vec<&str> = Vec::with_capacity(capacity);
    let primary = primary.trim();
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
