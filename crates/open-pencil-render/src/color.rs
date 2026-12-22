//! Color space representation for the renderer.
//!
//! The vertical slice renders sRGB-encoded values in both backends (the `tiny-skia` default
//! component-wise blend and the GPU `Rgba8Unorm` fast path). The enum is the extension point for
//! linear-light/P3 blending: widening it later adds a linear working buffer and output transform
//! without changing the display-list model.

/// Working color space of a rendered frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ColorSpace {
    /// sRGB-encoded RGBA8 fast path.
    #[default]
    Srgb,
}

impl ColorSpace {
    /// Returns whether colors are encoded as sRGB components.
    #[must_use]
    pub const fn is_srgb(self) -> bool {
        matches!(self, Self::Srgb)
    }
}
