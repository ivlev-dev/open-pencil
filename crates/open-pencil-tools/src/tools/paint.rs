//! Fill, stroke, effect, blend mode, and mask tools.

use open_pencil_graph::{
    BlendMode, Blur, BoxShadow, Color, Effect, GradientStop, ImageAdjustments, ImagePaint,
    ImageScaleMode, MaskType, Paint, PaintKind, Point, Stroke, StrokeAlign, StrokeCap, StrokeJoin,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::registry::{ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args};
use crate::values::{format_node_id, parse_color, parse_node_id, validate_string};
use crate::{ToolContext, ToolError};

const MAX_PAINTS: usize = 64;
const MAX_STROKES: usize = 32;
const MAX_EFFECTS: usize = 32;
const MAX_GRADIENT_STOPS: usize = 64;

fn invalid(message: impl Into<String>) -> ToolError {
    ToolError::InvalidInput(message.into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PaintKindArg {
    Solid,
    LinearGradient,
    RadialGradient,
    Image,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PointArg {
    pub x: f32,
    pub y: f32,
}

impl PointArg {
    fn to_point(self) -> Result<Point, ToolError> {
        if !self.x.is_finite() || !self.y.is_finite() {
            return Err(invalid("paint point coordinates must be finite"));
        }
        Ok(Point::new(self.x, self.y))
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GradientStopArg {
    pub position: f32,
    pub color: String,
}

impl GradientStopArg {
    fn to_stop(&self) -> Result<GradientStop, ToolError> {
        if !self.position.is_finite() || !(0.0..=1.0).contains(&self.position) {
            return Err(invalid("gradient stop position must be within 0.0..=1.0"));
        }
        Ok(GradientStop {
            position: self.position,
            color: parse_color(&self.color)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImageScaleModeArg {
    Fill,
    Fit,
    Crop,
    Tile,
}

impl ImageScaleModeArg {
    const fn to_graph(self) -> ImageScaleMode {
        match self {
            Self::Fill => ImageScaleMode::Fill,
            Self::Fit => ImageScaleMode::Fit,
            Self::Crop => ImageScaleMode::Crop,
            Self::Tile => ImageScaleMode::Tile,
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PaintArg {
    #[serde(rename = "type")]
    pub paint_type: Option<PaintKindArg>,
    pub color: Option<String>,
    pub opacity: Option<f32>,
    pub visible: Option<bool>,
    pub stops: Option<Vec<GradientStopArg>>,
    pub from: Option<PointArg>,
    pub to: Option<PointArg>,
    pub center: Option<PointArg>,
    pub radius: Option<f32>,
    pub image_ref: Option<String>,
    pub scale_mode: Option<ImageScaleModeArg>,
}

impl PaintArg {
    fn to_paint(&self, max_name_bytes: usize) -> Result<Paint, ToolError> {
        let kind = match self.paint_type {
            Some(PaintKindArg::Solid) => {
                let color = self
                    .color
                    .as_deref()
                    .ok_or_else(|| invalid("solid paint requires color"))?;
                PaintKind::Solid(parse_color(color)?)
            }
            Some(PaintKindArg::LinearGradient) => {
                let stops = parse_stops(self.stops.as_deref())?;
                let from = self
                    .from
                    .map_or(Ok(Point::new(0.0, 0.0)), PointArg::to_point)?;
                let to = self
                    .to
                    .map_or(Ok(Point::new(1.0, 0.0)), PointArg::to_point)?;
                PaintKind::LinearGradient { stops, from, to }
            }
            Some(PaintKindArg::RadialGradient) => {
                let stops = parse_stops(self.stops.as_deref())?;
                let center = self
                    .center
                    .map_or(Ok(Point::new(0.5, 0.5)), PointArg::to_point)?;
                let radius = self.radius.unwrap_or(0.5);
                if !radius.is_finite() || radius < 0.0 {
                    return Err(invalid(
                        "radial gradient radius must be finite and non-negative",
                    ));
                }
                PaintKind::RadialGradient {
                    stops,
                    center,
                    radius,
                }
            }
            Some(PaintKindArg::Image) => {
                let image_ref = self
                    .image_ref
                    .as_deref()
                    .ok_or_else(|| invalid("image paint requires image_ref"))?;
                validate_string("image_ref", image_ref, max_name_bytes)?;
                if image_ref.trim().is_empty() {
                    return Err(invalid("image_ref must not be empty"));
                }
                PaintKind::Image(ImagePaint {
                    image_ref: image_ref.into(),
                    scale_mode: self
                        .scale_mode
                        .unwrap_or(ImageScaleModeArg::Fill)
                        .to_graph(),
                    adjustments: ImageAdjustments::IDENTITY,
                })
            }
            None => {
                if let Some(color) = self.color.as_deref() {
                    PaintKind::Solid(parse_color(color)?)
                } else if self.image_ref.is_some() {
                    let image_ref = self.image_ref.as_deref().unwrap_or_default();
                    validate_string("image_ref", image_ref, max_name_bytes)?;
                    if image_ref.trim().is_empty() {
                        return Err(invalid("image_ref must not be empty"));
                    }
                    PaintKind::Image(ImagePaint {
                        image_ref: image_ref.into(),
                        scale_mode: self
                            .scale_mode
                            .unwrap_or(ImageScaleModeArg::Fill)
                            .to_graph(),
                        adjustments: ImageAdjustments::IDENTITY,
                    })
                } else {
                    return Err(invalid("paint requires type, color, or image_ref"));
                }
            }
        };
        let opacity = self.opacity.unwrap_or(1.0);
        if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
            return Err(invalid("paint opacity must be finite and within 0.0..=1.0"));
        }
        let paint = Paint {
            kind,
            opacity,
            visible: self.visible.unwrap_or(true),
        };
        if !paint.is_valid() {
            return Err(invalid("paint values are outside valid ranges"));
        }
        Ok(paint)
    }
}

fn parse_stops(stops: Option<&[GradientStopArg]>) -> Result<Vec<GradientStop>, ToolError> {
    let Some(stops) = stops else {
        return Err(invalid("gradient paint requires stops"));
    };
    if stops.is_empty() || stops.len() > MAX_GRADIENT_STOPS {
        return Err(invalid(format!(
            "gradient paint requires 1..={MAX_GRADIENT_STOPS} stops"
        )));
    }
    stops.iter().map(GradientStopArg::to_stop).collect()
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetFillArgs {
    pub id: String,
    pub paints: Option<Vec<PaintArg>>,
    pub color: Option<String>,
    pub opacity: Option<f32>,
    pub clear: Option<bool>,
}

#[must_use]
pub fn set_fill_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetFillArgs>(
            "set_fill",
            "Replace a node's fills with typed solid, gradient, or image paints.",
            ToolCategory::Design,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "count": {"type": "integer"},
                    "fills": {"type": "array", "items": {"type": "object"}}
                }),
                &["id", "count", "fills"],
            ),
        ),
        handler: set_fill,
    }
}

fn set_fill(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetFillArgs = parse_args("set_fill", arguments)?;
    let max_name = context.limits().max_name_bytes;
    let id = parse_node_id(context.document(), &args.id)?;
    let mode_count = usize::from(args.paints.is_some())
        + usize::from(args.color.is_some())
        + usize::from(args.clear == Some(true));
    if mode_count == 0 {
        return Err(invalid("set_fill requires paints, color, or clear"));
    }
    if mode_count > 1 {
        return Err(invalid(
            "set_fill accepts only one of paints, color, or clear",
        ));
    }
    let fills = if args.clear == Some(true) {
        Vec::new()
    } else if let Some(paints) = &args.paints {
        if paints.len() > MAX_PAINTS {
            return Err(ToolError::LimitExceeded(format!(
                "fills exceed the {MAX_PAINTS}-paint limit"
            )));
        }
        paints
            .iter()
            .map(|paint| paint.to_paint(max_name))
            .collect::<Result<Vec<_>, _>>()?
    } else {
        let color = args
            .color
            .as_deref()
            .ok_or_else(|| invalid("color is required"))?;
        let mut paint = Paint::solid(parse_color(color)?);
        if let Some(opacity) = args.opacity {
            if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
                return Err(invalid("opacity must be finite and within 0.0..=1.0"));
            }
            paint.opacity = opacity;
        }
        vec![paint]
    };
    context.transact("Set fill", |tx| {
        tx.set_fills(id, fills)?;
        Ok(())
    })?;
    let node = context
        .document()
        .get(id)
        .ok_or_else(|| ToolError::NodeNotFound(id.to_string()))?;
    let serialized = serde_json::to_value(&node.fills)
        .map_err(|error| ToolError::Serialization(error.to_string()))?;
    Ok(json!({
        "id": format_node_id(id),
        "count": node.fills.len(),
        "fills": serialized,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetImageFillArgs {
    pub id: String,
    pub image_ref: String,
    pub scale_mode: Option<ImageScaleModeArg>,
    pub opacity: Option<f32>,
    pub replace_existing: Option<bool>,
}

#[must_use]
pub fn set_image_fill_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetImageFillArgs>(
            "set_image_fill",
            "Set an image paint on a node, replacing existing fills by default.",
            ToolCategory::Design,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "count": {"type": "integer"},
                    "fills": {"type": "array", "items": {"type": "object"}}
                }),
                &["id", "count", "fills"],
            ),
        ),
        handler: set_image_fill,
    }
}

fn set_image_fill(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetImageFillArgs = parse_args("set_image_fill", arguments)?;
    validate_string(
        "image_ref",
        &args.image_ref,
        context.limits().max_name_bytes,
    )?;
    if args.image_ref.trim().is_empty() {
        return Err(invalid("image_ref must not be empty"));
    }
    let opacity = args.opacity.unwrap_or(1.0);
    if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
        return Err(invalid("opacity must be finite and within 0.0..=1.0"));
    }
    let id = parse_node_id(context.document(), &args.id)?;
    let paint = Paint {
        kind: PaintKind::Image(ImagePaint {
            image_ref: args.image_ref.as_str().into(),
            scale_mode: args
                .scale_mode
                .unwrap_or(ImageScaleModeArg::Fill)
                .to_graph(),
            adjustments: ImageAdjustments::IDENTITY,
        }),
        opacity,
        visible: true,
    };
    if !paint.is_valid() {
        return Err(invalid("image paint values are invalid"));
    }
    context.transact("Set image fill", |tx| {
        let mut fills = if args.replace_existing.unwrap_or(true) {
            Vec::new()
        } else {
            tx.document()
                .get(id)
                .map_or_else(Vec::new, |node| node.fills.clone())
        };
        fills.push(paint.clone());
        if fills.len() > MAX_PAINTS {
            return Err(ToolError::LimitExceeded(format!(
                "fills exceed the {MAX_PAINTS}-paint limit"
            )));
        }
        tx.set_fills(id, fills)?;
        Ok(())
    })?;
    let node = context
        .document()
        .get(id)
        .ok_or_else(|| ToolError::NodeNotFound(id.to_string()))?;
    let serialized = serde_json::to_value(&node.fills)
        .map_err(|error| ToolError::Serialization(error.to_string()))?;
    Ok(json!({
        "id": format_node_id(id),
        "count": node.fills.len(),
        "fills": serialized,
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StrokeAlignArg {
    Center,
    Inside,
    Outside,
}

impl StrokeAlignArg {
    const fn to_graph(self) -> StrokeAlign {
        match self {
            Self::Center => StrokeAlign::Center,
            Self::Inside => StrokeAlign::Inside,
            Self::Outside => StrokeAlign::Outside,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StrokeCapArg {
    Butt,
    Round,
    Square,
}

impl StrokeCapArg {
    const fn to_graph(self) -> StrokeCap {
        match self {
            Self::Butt => StrokeCap::Butt,
            Self::Round => StrokeCap::Round,
            Self::Square => StrokeCap::Square,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StrokeJoinArg {
    Miter,
    Round,
    Bevel,
}

impl StrokeJoinArg {
    const fn to_graph(self) -> StrokeJoin {
        match self {
            Self::Miter => StrokeJoin::Miter,
            Self::Round => StrokeJoin::Round,
            Self::Bevel => StrokeJoin::Bevel,
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StrokeArg {
    pub paint: Option<PaintArg>,
    pub color: Option<String>,
    pub weight: Option<f32>,
    pub align: Option<StrokeAlignArg>,
    pub cap: Option<StrokeCapArg>,
    pub join: Option<StrokeJoinArg>,
    pub dash_pattern: Option<Vec<f32>>,
    pub visible: Option<bool>,
    pub opacity: Option<f32>,
}

impl StrokeArg {
    fn to_stroke(&self, max_name_bytes: usize) -> Result<Stroke, ToolError> {
        let paint = match &self.paint {
            Some(paint) => paint.to_paint(max_name_bytes)?,
            None => {
                let color = self
                    .color
                    .as_deref()
                    .ok_or_else(|| invalid("stroke requires paint or color"))?;
                let mut paint = Paint::solid(parse_color(color)?);
                if let Some(opacity) = self.opacity {
                    if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
                        return Err(invalid("stroke opacity must be within 0.0..=1.0"));
                    }
                    paint.opacity = opacity;
                }
                paint
            }
        };
        let weight = self.weight.unwrap_or(1.0);
        if !weight.is_finite() || weight < 0.0 {
            return Err(invalid("stroke weight must be finite and non-negative"));
        }
        let dash_pattern = self.dash_pattern.clone().unwrap_or_default();
        if dash_pattern.len() > 64
            || dash_pattern
                .iter()
                .any(|dash| !dash.is_finite() || *dash < 0.0)
        {
            return Err(invalid(
                "dash_pattern must contain at most 64 finite non-negative lengths",
            ));
        }
        let stroke = Stroke {
            paint,
            weight,
            align: self.align.unwrap_or(StrokeAlignArg::Center).to_graph(),
            cap: self.cap.unwrap_or(StrokeCapArg::Butt).to_graph(),
            join: self.join.unwrap_or(StrokeJoinArg::Miter).to_graph(),
            dash_pattern,
            visible: self.visible.unwrap_or(true),
        };
        if !stroke.is_valid() {
            return Err(invalid("stroke values are outside valid ranges"));
        }
        Ok(stroke)
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetStrokeArgs {
    pub id: String,
    pub strokes: Option<Vec<StrokeArg>>,
    pub color: Option<String>,
    pub weight: Option<f32>,
    pub align: Option<StrokeAlignArg>,
    pub cap: Option<StrokeCapArg>,
    pub join: Option<StrokeJoinArg>,
    pub dash_pattern: Option<Vec<f32>>,
    pub clear: Option<bool>,
}

#[must_use]
pub fn set_stroke_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetStrokeArgs>(
            "set_stroke",
            "Replace a node's strokes with typed strokes or a single solid stroke.",
            ToolCategory::Design,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "count": {"type": "integer"},
                    "strokes": {"type": "array", "items": {"type": "object"}}
                }),
                &["id", "count", "strokes"],
            ),
        ),
        handler: set_stroke,
    }
}

fn set_stroke(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetStrokeArgs = parse_args("set_stroke", arguments)?;
    let max_name = context.limits().max_name_bytes;
    let id = parse_node_id(context.document(), &args.id)?;
    let has_shortcut = args.color.is_some()
        || args.weight.is_some()
        || args.align.is_some()
        || args.cap.is_some()
        || args.join.is_some()
        || args.dash_pattern.is_some();
    let mode_count = usize::from(args.strokes.is_some())
        + usize::from(args.color.is_some())
        + usize::from(args.clear == Some(true));
    if mode_count == 0 {
        return Err(invalid("set_stroke requires strokes, color, or clear"));
    }
    if mode_count > 1 {
        return Err(invalid(
            "set_stroke accepts only one of strokes, color, or clear",
        ));
    }
    if args.strokes.is_some() && has_shortcut {
        return Err(invalid(
            "stroke shortcut fields cannot be combined with strokes",
        ));
    }
    let strokes = if args.clear == Some(true) {
        Vec::new()
    } else if let Some(strokes) = &args.strokes {
        if strokes.len() > MAX_STROKES {
            return Err(ToolError::LimitExceeded(format!(
                "strokes exceed the {MAX_STROKES}-stroke limit"
            )));
        }
        strokes
            .iter()
            .map(|stroke| stroke.to_stroke(max_name))
            .collect::<Result<Vec<_>, _>>()?
    } else {
        let stroke = StrokeArg {
            paint: None,
            color: args.color.clone(),
            weight: args.weight,
            align: args.align,
            cap: args.cap,
            join: args.join,
            dash_pattern: args.dash_pattern.clone(),
            visible: None,
            opacity: None,
        };
        vec![stroke.to_stroke(max_name)?]
    };
    context.transact("Set stroke", |tx| {
        tx.set_strokes(id, strokes)?;
        Ok(())
    })?;
    let node = context
        .document()
        .get(id)
        .ok_or_else(|| ToolError::NodeNotFound(id.to_string()))?;
    let serialized = serde_json::to_value(&node.strokes)
        .map_err(|error| ToolError::Serialization(error.to_string()))?;
    Ok(json!({
        "id": format_node_id(id),
        "count": node.strokes.len(),
        "strokes": serialized,
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EffectTypeArg {
    DropShadow,
    InnerShadow,
    LayerBlur,
    BackgroundBlur,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EffectArg {
    #[serde(rename = "type")]
    pub effect_type: EffectTypeArg,
    pub color: Option<String>,
    pub offset_x: Option<f32>,
    pub offset_y: Option<f32>,
    pub blur: Option<f32>,
    pub spread: Option<f32>,
    pub radius: Option<f32>,
    pub visible: Option<bool>,
}

impl EffectArg {
    fn to_effect(&self) -> Result<Effect, ToolError> {
        let visible = self.visible.unwrap_or(true);
        let effect = match self.effect_type {
            EffectTypeArg::DropShadow | EffectTypeArg::InnerShadow => {
                let color = match &self.color {
                    Some(color) => parse_color(color)?,
                    None => Color::from_rgba8(0, 0, 0, 64),
                };
                let offset = Point::new(self.offset_x.unwrap_or(0.0), self.offset_y.unwrap_or(0.0));
                let blur = self.blur.unwrap_or(4.0);
                let spread = self.spread.unwrap_or(0.0);
                let shadow = BoxShadow {
                    color,
                    offset,
                    blur,
                    spread,
                    visible,
                };
                match self.effect_type {
                    EffectTypeArg::DropShadow => Effect::DropShadow(shadow),
                    _ => Effect::InnerShadow(shadow),
                }
            }
            EffectTypeArg::LayerBlur | EffectTypeArg::BackgroundBlur => {
                let blur = Blur {
                    radius: self.radius.or(self.blur).unwrap_or(4.0),
                    visible,
                };
                match self.effect_type {
                    EffectTypeArg::LayerBlur => Effect::LayerBlur(blur),
                    _ => Effect::BackgroundBlur(blur),
                }
            }
        };
        if !effect.is_valid() {
            return Err(invalid("effect values are outside valid ranges"));
        }
        Ok(effect)
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetEffectsArgs {
    pub id: String,
    pub effects: Vec<EffectArg>,
}

#[must_use]
pub fn set_effects_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetEffectsArgs>(
            "set_effects",
            "Replace a node's effects with typed drop/inner shadows and layer/background blurs.",
            ToolCategory::Effect,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "count": {"type": "integer"},
                    "effects": {"type": "array", "items": {"type": "object"}}
                }),
                &["id", "count", "effects"],
            ),
        ),
        handler: set_effects,
    }
}

fn set_effects(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetEffectsArgs = parse_args("set_effects", arguments)?;
    if args.effects.len() > MAX_EFFECTS {
        return Err(ToolError::LimitExceeded(format!(
            "effects exceed the {MAX_EFFECTS}-effect limit"
        )));
    }
    let id = parse_node_id(context.document(), &args.id)?;
    let effects = args
        .effects
        .iter()
        .map(EffectArg::to_effect)
        .collect::<Result<Vec<_>, _>>()?;
    context.transact("Set effects", |tx| {
        tx.set_effects(id, effects)?;
        Ok(())
    })?;
    let node = context
        .document()
        .get(id)
        .ok_or_else(|| ToolError::NodeNotFound(id.to_string()))?;
    let serialized = serde_json::to_value(&node.effects)
        .map_err(|error| ToolError::Serialization(error.to_string()))?;
    Ok(json!({
        "id": format_node_id(id),
        "count": node.effects.len(),
        "effects": serialized,
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlendModeArg {
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
    PassThrough,
}

impl BlendModeArg {
    pub(crate) const fn to_graph(self) -> BlendMode {
        match self {
            Self::Normal => BlendMode::Normal,
            Self::Multiply => BlendMode::Multiply,
            Self::Screen => BlendMode::Screen,
            Self::Overlay => BlendMode::Overlay,
            Self::Darken => BlendMode::Darken,
            Self::Lighten => BlendMode::Lighten,
            Self::ColorDodge => BlendMode::ColorDodge,
            Self::ColorBurn => BlendMode::ColorBurn,
            Self::HardLight => BlendMode::HardLight,
            Self::SoftLight => BlendMode::SoftLight,
            Self::Difference => BlendMode::Difference,
            Self::Exclusion => BlendMode::Exclusion,
            Self::Hue => BlendMode::Hue,
            Self::Saturation => BlendMode::Saturation,
            Self::Color => BlendMode::Color,
            Self::Luminosity => BlendMode::Luminosity,
            Self::PassThrough => BlendMode::PassThrough,
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetBlendModeArgs {
    pub id: String,
    pub blend_mode: BlendModeArg,
}

#[must_use]
pub fn set_blend_mode_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetBlendModeArgs>(
            "set_blend_mode",
            "Set a node's compositing blend mode.",
            ToolCategory::Effect,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "blend_mode": {"type": "string"}
                }),
                &["id", "blend_mode"],
            ),
        ),
        handler: set_blend_mode,
    }
}

fn set_blend_mode(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetBlendModeArgs = parse_args("set_blend_mode", arguments)?;
    let id = parse_node_id(context.document(), &args.id)?;
    let mode = args.blend_mode.to_graph();
    context.transact("Set blend mode", |tx| {
        tx.set_blend_mode(id, mode)?;
        Ok(())
    })?;
    Ok(json!({
        "id": format_node_id(id),
        "blend_mode": args.blend_mode,
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MaskTypeArg {
    Alpha,
    Vector,
    Luminance,
}

impl MaskTypeArg {
    const fn to_graph(self) -> MaskType {
        match self {
            Self::Alpha => MaskType::Alpha,
            Self::Vector => MaskType::Vector,
            Self::Luminance => MaskType::Luminance,
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetMaskArgs {
    pub id: String,
    pub is_mask: Option<bool>,
    pub mask_type: Option<MaskTypeArg>,
}

#[must_use]
pub fn set_mask_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetMaskArgs>(
            "set_mask",
            "Mark a node as a mask or change its mask type.",
            ToolCategory::Effect,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "is_mask": {"type": "boolean"},
                    "mask_type": {"type": "string"}
                }),
                &["id", "is_mask", "mask_type"],
            ),
        ),
        handler: set_mask,
    }
}

fn set_mask(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetMaskArgs = parse_args("set_mask", arguments)?;
    if args.is_mask.is_none() && args.mask_type.is_none() {
        return Err(invalid("set_mask requires is_mask or mask_type"));
    }
    let id = parse_node_id(context.document(), &args.id)?;
    let mask_type = args.mask_type.unwrap_or(MaskTypeArg::Alpha).to_graph();
    context.transact("Set mask", |tx| {
        if let Some(is_mask) = args.is_mask {
            tx.set_is_mask(id, is_mask)?;
        } else if args.mask_type.is_some() {
            tx.set_is_mask(id, true)?;
        }
        if args.mask_type.is_some() {
            tx.set_mask_type(id, mask_type)?;
        }
        Ok(())
    })?;
    let node = context
        .document()
        .get(id)
        .ok_or_else(|| ToolError::NodeNotFound(id.to_string()))?;
    Ok(json!({
        "id": format_node_id(id),
        "is_mask": node.is_mask,
        "mask_type": node.mask_type,
    }))
}
