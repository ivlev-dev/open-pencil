//! Fills, strokes, effects, and blend modes.

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

use crate::Point;

/// An sRGB color with components in the `0.0..=1.0` range.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Color {
    /// Red channel in sRGB space.
    pub r: f32,
    /// Green channel in sRGB space.
    pub g: f32,
    /// Blue channel in sRGB space.
    pub b: f32,
    /// Alpha channel.
    pub a: f32,
}

impl Color {
    /// Transparent black.
    pub const TRANSPARENT: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };
    /// Opaque black.
    pub const BLACK: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };
    /// Opaque white.
    pub const WHITE: Self = Self {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };

    /// Creates a color from floating-point `sRGB` channels.
    #[must_use]
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// Creates an opaque color from 8-bit `sRGB` channels.
    #[must_use]
    pub fn from_rgb8(r: u8, g: u8, b: u8) -> Self {
        Self {
            r: f32::from(r) / 255.0,
            g: f32::from(g) / 255.0,
            b: f32::from(b) / 255.0,
            a: 1.0,
        }
    }

    /// Creates a color from 8-bit `sRGB` channels including alpha.
    #[must_use]
    pub fn from_rgba8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            r: f32::from(r) / 255.0,
            g: f32::from(g) / 255.0,
            b: f32::from(b) / 255.0,
            a: f32::from(a) / 255.0,
        }
    }

    /// Returns whether all channels are finite.
    #[must_use]
    pub fn is_finite(self) -> bool {
        self.r.is_finite() && self.g.is_finite() && self.b.is_finite() && self.a.is_finite()
    }
}

impl Default for Color {
    fn default() -> Self {
        Self::BLACK
    }
}

/// Blend modes understood by the renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlendMode {
    /// Normal source-over compositing.
    #[default]
    Normal,
    /// Multiply.
    Multiply,
    /// Screen.
    Screen,
    /// Overlay.
    Overlay,
    /// Darken.
    Darken,
    /// Lighten.
    Lighten,
    /// Color dodge.
    ColorDodge,
    /// Color burn.
    ColorBurn,
    /// Hard light.
    HardLight,
    /// Soft light.
    SoftLight,
    /// Difference.
    Difference,
    /// Exclusion.
    Exclusion,
    /// Hue.
    Hue,
    /// Saturation.
    Saturation,
    /// Color.
    Color,
    /// Luminosity.
    Luminosity,
    /// Pass-through for containers.
    PassThrough,
}

/// A single color stop of a gradient.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GradientStop {
    /// Position along the gradient in the `0.0..=1.0` range.
    pub position: f32,
    /// Stop color.
    pub color: Color,
}

/// How an image paint is fitted into its bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageScaleMode {
    /// Fill the box, preserving aspect ratio and cropping.
    #[default]
    Fill,
    /// Fit inside the box, preserving aspect ratio.
    Fit,
    /// Crop a selected region.
    Crop,
    /// Repeat the image.
    Tile,
}

/// An image paint referencing an asset in the document image store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImagePaint {
    /// Stable content hash or asset key.
    pub image_ref: SmolStr,
    /// How the image is fitted.
    pub scale_mode: ImageScaleMode,
}

/// The paint payload of a fill or stroke.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaintKind {
    /// A solid sRGB color.
    Solid(Color),
    /// A linear gradient between two points.
    LinearGradient {
        /// Gradient stops.
        stops: Vec<GradientStop>,
        /// Start point in local coordinates.
        from: Point,
        /// End point in local coordinates.
        to: Point,
    },
    /// A radial gradient around a center.
    RadialGradient {
        /// Gradient stops.
        stops: Vec<GradientStop>,
        /// Center point in local coordinates.
        center: Point,
        /// Radius in local pixels.
        radius: f32,
    },
    /// An image paint.
    Image(ImagePaint),
}

/// A paint with visibility and opacity applied on top of its kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Paint {
    /// The paint payload.
    pub kind: PaintKind,
    /// Paint opacity in the `0.0..=1.0` range.
    pub opacity: f32,
    /// Whether the paint is visible.
    pub visible: bool,
}

impl Paint {
    /// Creates a solid paint.
    #[must_use]
    pub fn solid(color: Color) -> Self {
        Self {
            kind: PaintKind::Solid(color),
            opacity: 1.0,
            visible: true,
        }
    }

    /// Returns whether the paint is valid.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        if !self.opacity.is_finite() || !(0.0..=1.0).contains(&self.opacity) {
            return false;
        }
        match &self.kind {
            PaintKind::Solid(color) => color.is_finite(),
            PaintKind::LinearGradient { stops, from, to } => {
                stops.iter().all(|stop| {
                    stop.color.is_finite()
                        && stop.position.is_finite()
                        && (0.0..=1.0).contains(&stop.position)
                }) && from.is_finite()
                    && to.is_finite()
            }
            PaintKind::RadialGradient {
                stops,
                center,
                radius,
            } => {
                stops.iter().all(|stop| {
                    stop.color.is_finite()
                        && stop.position.is_finite()
                        && (0.0..=1.0).contains(&stop.position)
                }) && center.is_finite()
                    && radius.is_finite()
                    && *radius >= 0.0
            }
            PaintKind::Image(image) => !image.image_ref.is_empty(),
        }
    }
}

impl Default for Paint {
    fn default() -> Self {
        Self::solid(Color::BLACK)
    }
}

/// How a stroke is aligned to the shape outline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrokeAlign {
    /// Centered on the outline.
    #[default]
    Center,
    /// Inside the outline.
    Inside,
    /// Outside the outline.
    Outside,
}

/// Stroke line cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrokeCap {
    /// Flat cap.
    #[default]
    Butt,
    /// Rounded cap.
    Round,
    /// Square cap.
    Square,
}

/// Stroke line join.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrokeJoin {
    /// Miter join.
    #[default]
    Miter,
    /// Round join.
    Round,
    /// Bevel join.
    Bevel,
}

/// A stroke description.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    /// Stroke paint.
    pub paint: Paint,
    /// Stroke width in logical pixels.
    pub weight: f32,
    /// Alignment relative to the outline.
    pub align: StrokeAlign,
    /// Line cap.
    pub cap: StrokeCap,
    /// Line join.
    pub join: StrokeJoin,
    /// Dash pattern lengths in logical pixels.
    pub dash_pattern: Vec<f32>,
    /// Whether the stroke is visible.
    pub visible: bool,
}

impl Stroke {
    /// Creates a solid stroke.
    #[must_use]
    pub fn solid(color: Color, weight: f32) -> Self {
        Self {
            paint: Paint::solid(color),
            weight,
            align: StrokeAlign::Center,
            cap: StrokeCap::Butt,
            join: StrokeJoin::Miter,
            dash_pattern: Vec::new(),
            visible: true,
        }
    }

    /// Returns whether the stroke is valid.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.paint.is_valid()
            && self.weight.is_finite()
            && self.weight >= 0.0
            && self
                .dash_pattern
                .iter()
                .all(|dash| dash.is_finite() && *dash >= 0.0)
    }
}

/// A drop or inner shadow.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BoxShadow {
    /// Shadow color.
    pub color: Color,
    /// Offset in local coordinates.
    pub offset: Point,
    /// Blur radius.
    pub blur: f32,
    /// Spread distance.
    pub spread: f32,
    /// Whether the effect is visible.
    pub visible: bool,
}

impl BoxShadow {
    /// Returns whether the shadow is valid.
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.color.is_finite()
            && self.offset.is_finite()
            && self.blur.is_finite()
            && self.blur >= 0.0
            && self.spread.is_finite()
    }
}

/// A Gaussian blur effect.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Blur {
    /// Blur radius.
    pub radius: f32,
    /// Whether the effect is visible.
    pub visible: bool,
}

impl Blur {
    /// Returns whether the blur is valid.
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.radius.is_finite() && self.radius >= 0.0
    }
}

/// A visual effect attached to a node.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// A shadow cast outside the shape.
    DropShadow(BoxShadow),
    /// A shadow cast inside the shape.
    InnerShadow(BoxShadow),
    /// A blur of the layer itself.
    LayerBlur(Blur),
    /// A blur of the content behind the layer.
    BackgroundBlur(Blur),
}

impl Effect {
    /// Returns whether the effect is valid.
    #[must_use]
    pub fn is_valid(self) -> bool {
        match self {
            Self::DropShadow(shadow) | Self::InnerShadow(shadow) => shadow.is_valid(),
            Self::LayerBlur(blur) | Self::BackgroundBlur(blur) => blur.is_valid(),
        }
    }
}
