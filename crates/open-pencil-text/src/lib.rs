//! Font discovery, shaping, and text layout for the OpenPencil design editor.
//!
//! The crate wraps `Parley` 0.14 and `Fontique` 0.14 behind an owned [`TextEngine`]. It registers
//! system, bundled, and web fonts, shapes and line-breaks paragraphs with [`TextStyle`], caches
//! layouts per engine, and exposes positioned glyph runs for the renderer together with basic
//! hit-testing and caret geometry for the editor.
#![forbid(unsafe_code)]

mod cache;
mod catalog;
mod display;
mod engine;
mod error;
mod layout;
mod path;
mod rich;
mod style;
mod web;

pub use cache::CacheStats;
pub use catalog::{
    CatalogLimits, CatalogOptions, CatalogStats, FontAxisInfo, FontCatalog, FontFaceInfo,
    FontFaceStyle, FontFamilyInfo, FontGenericAlias, ResolvedFont, SystemFonts,
};
pub use engine::{FontRegistration, RegisteredFamily, TextEngine};
pub use error::TextError;
pub use fontique::GenericFamily;
pub use layout::{
    CaretPosition, FontResource, GlyphCluster, GlyphRun, InlineObjectPlacement, PositionedGlyph,
    SelectionRect, TextHit, TextLayout, TextLine, TextMetrics, WordHit,
};
pub use path::{FlattenedPath, PathPoint, PathSample, TextPathSegment, TextPathSpec};
pub use rich::{
    BaselineShift, InlineObjectSpec, LetterCase, ListKind, ListSpec, MAX_LAYOUT_INLINE_OBJECTS,
    MAX_LAYOUT_RUNS, RichTextOptions, StyleRun, TextColor, TextDecoration,
};
pub use style::{
    FontFeatureSetting, FontVariationSetting, LineHeight, OverflowWrap, TextAlign, TextStyle,
    WordBreak,
};
pub use web::{DecodedFont, FontDataLimits, FontFormat, WebFont, decode_font_data};

#[cfg(test)]
mod tests;
