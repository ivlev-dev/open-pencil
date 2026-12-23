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

/// How a mask layer combines with the siblings it masks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaskType {
    /// Uses the mask layer's alpha channel.
    #[default]
    Alpha,
    /// Uses the mask layer's shape coverage, ignoring paint opacity.
    Vector,
    /// Uses the mask layer's luminance multiplied by alpha.
    Luminance,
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
    /// Stretch or crop the source region into the box.
    Crop,
    /// Repeat the image.
    Tile,
}

/// Color adjustments applied while drawing an image paint.
///
/// Each value is an offset from the neutral look: zero leaves the channel untouched.
/// Ranges are `-1.0..=1.0` for brightness, contrast, and saturation, and
/// `-180.0..=180.0` degrees for hue.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageAdjustments {
    /// Additive brightness offset in `-1.0..=1.0`.
    pub brightness: f32,
    /// Contrast offset in `-1.0..=1.0`.
    pub contrast: f32,
    /// Saturation offset in `-1.0..=1.0`.
    pub saturation: f32,
    /// Hue rotation in degrees, `-180.0..=180.0`.
    pub hue: f32,
}

impl ImageAdjustments {
    /// Neutral adjustments that leave pixels unchanged.
    pub const IDENTITY: Self = Self {
        brightness: 0.0,
        contrast: 0.0,
        saturation: 0.0,
        hue: 0.0,
    };

    /// Returns whether all adjustments are finite.
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.brightness.is_finite()
            && self.contrast.is_finite()
            && self.saturation.is_finite()
            && self.hue.is_finite()
    }

    /// Returns whether the adjustments leave pixels unchanged.
    #[must_use]
    pub fn is_identity(self) -> bool {
        self.brightness == 0.0 && self.contrast == 0.0 && self.saturation == 0.0 && self.hue == 0.0
    }
}

impl Default for ImageAdjustments {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// An image paint referencing an asset in the document image store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImagePaint {
    /// Stable content hash, data URL, base64 payload, or file path.
    pub image_ref: SmolStr,
    /// How the image is fitted.
    pub scale_mode: ImageScaleMode,
    /// Color adjustments applied to the decoded pixels.
    #[serde(default)]
    pub adjustments: ImageAdjustments,
}

/// Maximum number of color points accepted by a mesh gradient paint.
pub const MAX_MESH_GRADIENT_POINTS: usize = 256;
/// Maximum shader source length in bytes.
pub const MAX_SHADER_SOURCE_BYTES: usize = 16_384;
/// Maximum number of scalar shader parameters.
pub const MAX_SHADER_PARAMS: usize = 64;
/// Maximum shader parameter name length in bytes.
pub const MAX_SHADER_PARAM_NAME_BYTES: usize = 64;

/// A single color point of a mesh gradient.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeshGradientPoint {
    /// Normalized position inside the paint bounds, `(0, 0)` is the top-left corner.
    pub position: Point,
    /// Point color.
    pub color: Color,
    /// Normalized influence radius; zero selects nearest-neighbor weighting.
    pub radius: f32,
}

impl MeshGradientPoint {
    /// Returns whether the color point is valid.
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.position.is_finite()
            && self.color.is_finite()
            && self.radius.is_finite()
            && self.radius >= 0.0
    }
}

impl Default for MeshGradientPoint {
    fn default() -> Self {
        Self {
            position: Point::new(0.5, 0.5),
            color: Color::WHITE,
            radius: 0.5,
        }
    }
}

/// A mesh gradient paint interpolated from positioned color points.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MeshGradientPaint {
    /// Color points used for smooth interpolation.
    pub points: Vec<MeshGradientPoint>,
}

impl MeshGradientPaint {
    /// Returns whether the mesh gradient is valid.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.points.len() <= MAX_MESH_GRADIENT_POINTS
            && self.points.iter().all(|point| point.is_valid())
    }
}

/// Source language of a shader paint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShaderLanguage {
    /// SkSL-like expression source.
    #[default]
    Sksl,
    /// WGSL-like expression source.
    Wgsl,
}

/// A named scalar parameter passed to a shader paint.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ShaderParam {
    /// Parameter name referenced from the shader source.
    pub name: SmolStr,
    /// Scalar parameter value.
    pub value: f32,
}

impl ShaderParam {
    /// Returns whether the parameter is valid.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        !self.name.is_empty()
            && self.name.len() <= MAX_SHADER_PARAM_NAME_BYTES
            && self.value.is_finite()
    }
}

/// A shader paint with an approximate CPU expression fallback.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShaderPaint {
    /// Source language flavor.
    pub language: ShaderLanguage,
    /// Shader source or a `preset:<name>` selector.
    pub source: SmolStr,
    /// Scalar parameters exposed as variables to the expression evaluator.
    pub params: Vec<ShaderParam>,
    /// Color used when the CPU fallback cannot evaluate the source.
    pub fallback: Color,
}

impl Default for ShaderPaint {
    fn default() -> Self {
        Self {
            language: ShaderLanguage::Sksl,
            source: SmolStr::default(),
            params: Vec::new(),
            fallback: Color::new(0.82, 0.82, 0.82, 1.0),
        }
    }
}

impl ShaderPaint {
    /// Returns whether the shader paint is valid.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        !self.source.is_empty()
            && self.source.len() <= MAX_SHADER_SOURCE_BYTES
            && self.params.len() <= MAX_SHADER_PARAMS
            && self.params.iter().all(ShaderParam::is_valid)
            && self.fallback.is_finite()
    }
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
    /// A mesh gradient interpolated from positioned color points.
    MeshGradient(MeshGradientPaint),
    /// A shader paint with an approximate CPU fallback.
    Shader(ShaderPaint),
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
            PaintKind::Image(image) => !image.image_ref.is_empty() && image.adjustments.is_valid(),
            PaintKind::MeshGradient(mesh) => mesh.is_valid(),
            PaintKind::Shader(shader) => shader.is_valid(),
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

/// A backdrop blur whose radius grows along a linear direction.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProgressiveBlur {
    /// Maximum blur radius reached at the end of the ramp.
    pub radius: f32,
    /// Normalized ramp start in `0.0..=1.0`.
    pub start: f32,
    /// Normalized ramp end in `0.0..=1.0`.
    pub end: f32,
    /// Ramp angle in degrees; `0` runs left to right and `90` top to bottom.
    pub angle: f32,
    /// Whether the effect is visible.
    pub visible: bool,
}

impl Default for ProgressiveBlur {
    fn default() -> Self {
        Self {
            radius: 8.0,
            start: 0.0,
            end: 1.0,
            angle: 0.0,
            visible: true,
        }
    }
}

impl ProgressiveBlur {
    /// Returns whether the progressive blur is valid.
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.radius.is_finite()
            && self.radius >= 0.0
            && self.start.is_finite()
            && self.end.is_finite()
            && (0.0..=1.0).contains(&self.start)
            && (0.0..=1.0).contains(&self.end)
            && self.start <= self.end
            && self.angle.is_finite()
    }
}

/// A frosted glass effect with backdrop blur, tint, border highlight, and grain.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GlassEffect {
    /// Backdrop blur radius.
    pub blur: f32,
    /// Tint composited over the blurred backdrop.
    pub tint: Color,
    /// Border stroke color.
    pub border: Color,
    /// Border stroke width in logical pixels.
    pub border_width: f32,
    /// White inner highlight strength in `0.0..=1.0`.
    pub highlight: f32,
    /// Grain strength in `0.0..=1.0`.
    pub noise: f32,
    /// Deterministic grain seed.
    pub seed: u32,
    /// Whether the effect is visible.
    pub visible: bool,
}

impl Default for GlassEffect {
    fn default() -> Self {
        Self {
            blur: 8.0,
            tint: Color::new(1.0, 1.0, 1.0, 0.18),
            border: Color::new(1.0, 1.0, 1.0, 0.35),
            border_width: 1.0,
            highlight: 0.25,
            noise: 0.02,
            seed: 0,
            visible: true,
        }
    }
}

impl GlassEffect {
    /// Returns whether the glass effect is valid.
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.blur.is_finite()
            && self.blur >= 0.0
            && self.tint.is_finite()
            && self.border.is_finite()
            && self.border_width.is_finite()
            && self.border_width >= 0.0
            && self.highlight.is_finite()
            && (0.0..=1.0).contains(&self.highlight)
            && self.noise.is_finite()
            && (0.0..=1.0).contains(&self.noise)
    }
}

/// A deterministic grain or noise overlay.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoiseEffect {
    /// Deterministic noise seed.
    pub seed: u32,
    /// Fraction of active grain cells in `0.0..=1.0`.
    pub density: f32,
    /// Overlay opacity in `0.0..=1.0`.
    pub opacity: f32,
    /// Grain cell size in logical pixels.
    pub scale: f32,
    /// Whether the effect is visible.
    pub visible: bool,
}

impl Default for NoiseEffect {
    fn default() -> Self {
        Self {
            seed: 0,
            density: 0.25,
            opacity: 0.25,
            scale: 1.0,
            visible: true,
        }
    }
}

impl NoiseEffect {
    /// Returns whether the noise effect is valid.
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.density.is_finite()
            && (0.0..=1.0).contains(&self.density)
            && self.opacity.is_finite()
            && (0.0..=1.0).contains(&self.opacity)
            && self.scale.is_finite()
            && self.scale > 0.0
    }
}

/// Ordered dither threshold pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DitherPattern {
    /// Four by four Bayer matrix.
    #[default]
    Bayer4x4,
    /// Two by two Bayer matrix.
    Bayer2x2,
    /// Alternating checker cells.
    Checker,
}

/// A deterministic dither or texture overlay.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DitherEffect {
    /// Deterministic pattern offset seed.
    pub seed: u32,
    /// Pattern coverage threshold in `0.0..=1.0`.
    pub density: f32,
    /// Overlay opacity in `0.0..=1.0`.
    pub opacity: f32,
    /// Pattern cell size in logical pixels.
    pub scale: f32,
    /// Threshold pattern.
    pub pattern: DitherPattern,
    /// Whether the effect is visible.
    pub visible: bool,
}

impl Default for DitherEffect {
    fn default() -> Self {
        Self {
            seed: 0,
            density: 0.5,
            opacity: 0.25,
            scale: 1.0,
            pattern: DitherPattern::Bayer4x4,
            visible: true,
        }
    }
}

impl DitherEffect {
    /// Returns whether the dither effect is valid.
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.density.is_finite()
            && (0.0..=1.0).contains(&self.density)
            && self.opacity.is_finite()
            && (0.0..=1.0).contains(&self.opacity)
            && self.scale.is_finite()
            && self.scale > 0.0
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
    /// A backdrop blur that grows along a linear ramp.
    ProgressiveBlur(ProgressiveBlur),
    /// A frosted glass treatment combining blur, tint, border, and grain.
    Glass(GlassEffect),
    /// A deterministic grain overlay.
    Noise(NoiseEffect),
    /// A deterministic dither or texture overlay.
    Dither(DitherEffect),
}

impl Effect {
    /// Returns whether the effect is valid.
    #[must_use]
    pub fn is_valid(self) -> bool {
        match self {
            Self::DropShadow(shadow) | Self::InnerShadow(shadow) => shadow.is_valid(),
            Self::LayerBlur(blur) | Self::BackgroundBlur(blur) => blur.is_valid(),
            Self::ProgressiveBlur(blur) => blur.is_valid(),
            Self::Glass(glass) => glass.is_valid(),
            Self::Noise(noise) => noise.is_valid(),
            Self::Dither(dither) => dither.is_valid(),
        }
    }
}
