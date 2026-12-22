//! Font discovery, shaping, and text layout for the OpenPencil design editor.
//!
//! The crate wraps `Parley` 0.14 and `Fontique` 0.14 behind an owned [`TextEngine`]. It registers
//! system, bundled, and web fonts, shapes and line-breaks paragraphs with [`TextStyle`], caches
//! layouts per engine, and exposes positioned glyph runs for the renderer together with basic
//! hit-testing and caret geometry for the editor.
#![forbid(unsafe_code)]

mod cache;
mod engine;
mod error;
mod layout;
mod style;

pub use cache::CacheStats;
pub use engine::{FontRegistration, RegisteredFamily, TextEngine};
pub use error::TextError;
pub use layout::{
    CaretPosition, FontResource, GlyphCluster, GlyphRun, PositionedGlyph, TextHit, TextLayout,
    TextLine, TextMetrics,
};
pub use style::{
    FontFeatureSetting, FontVariationSetting, LineHeight, OverflowWrap, TextAlign, TextStyle,
    WordBreak,
};

#[cfg(test)]
mod tests;
