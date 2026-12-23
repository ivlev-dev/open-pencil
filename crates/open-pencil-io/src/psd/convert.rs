//! Conversions between the PSD model and `open-pencil-graph` values.

use std::collections::BTreeMap;

use ag_psd::psd::{
    self as psd, AntiAlias, BezierKnot, BezierPath, BlendMode as PsdBlendMode, Color as PsdColor,
    FillRule as PsdFillRule, Font, GradientStyle, Justification, LayerEffectShadow,
    LayerEffectStroke, LayerEffectsInfo, LayerTextData, LayerVectorMask, LineAlignment,
    LineCapType, LineJoinType, ParagraphStyle, Rgb, Rgba, StrokeFillType, StrokePosition,
    TextGridding, TextShapeType, TextStyle, Units, UnitsValue, VectorContent,
};
use open_pencil_graph::{
    BlendMode, BoxShadow, Color, DataValue, Effect, GradientStop, Node, Paint, PaintKind, Point,
    Stroke, StrokeAlign, StrokeCap, StrokeJoin, TextAlign, TextAutoResize, TextPayload, TextWrap,
};
use smol_str::SmolStr;

/// Plugin-data key holding PSD-specific attributes that the graph cannot represent.
pub(crate) const PSD_META_KEY: &str = "psd";

/// Converts a PSD color to the graph's sRGB color.
pub(crate) fn graph_color(color: &PsdColor) -> Color {
    match *color {
        PsdColor::Rgba(value) => Color::from_rgba8(
            to_u8(value.r),
            to_u8(value.g),
            to_u8(value.b),
            to_u8(value.a),
        ),
        PsdColor::Rgb(value) => Color::from_rgb8(to_u8(value.r), to_u8(value.g), to_u8(value.b)),
        PsdColor::Frgb(value) => Color::new(
            clamp_unit(value.fr),
            clamp_unit(value.fg),
            clamp_unit(value.fb),
            1.0,
        ),
        PsdColor::Hsb(value) => {
            let (r, g, b) = hsb_to_rgb(value.h, value.s, value.b);
            Color::new(r, g, b, 1.0)
        }
        PsdColor::Cmyk(value) => {
            let c = clamp_unit(value.c / 255.0);
            let m = clamp_unit(value.m / 255.0);
            let y = clamp_unit(value.y / 255.0);
            let k = clamp_unit(value.k / 255.0);
            Color::new(
                (1.0 - c) * (1.0 - k),
                (1.0 - m) * (1.0 - k),
                (1.0 - y) * (1.0 - k),
                1.0,
            )
        }
        PsdColor::Lab(value) => {
            let (r, g, b) = lab_to_rgb(value.l * 100.0, value.a * 128.0, value.b * 128.0);
            Color::new(r, g, b, 1.0)
        }
        PsdColor::Grayscale(value) => {
            let k = clamp_unit(value.k / 255.0);
            Color::new(k, k, k, 1.0)
        }
    }
}

/// Converts a graph sRGB color to a PSD RGB or RGBA color.
#[must_use]
pub(crate) fn psd_color(color: Color) -> PsdColor {
    let r = f64::from(color.r.clamp(0.0, 1.0)) * 255.0;
    let g = f64::from(color.g.clamp(0.0, 1.0)) * 255.0;
    let b = f64::from(color.b.clamp(0.0, 1.0)) * 255.0;
    if color.a < 0.999 {
        PsdColor::Rgba(Rgba {
            r,
            g,
            b,
            a: f64::from(color.a.clamp(0.0, 1.0)) * 255.0,
        })
    } else {
        PsdColor::Rgb(Rgb { r, g, b })
    }
}

fn to_u8(value: f64) -> u8 {
    (value.clamp(0.0, 255.0)).round() as u8
}

fn clamp_unit(value: f64) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

fn hsb_to_rgb(h: f64, s: f64, b: f64) -> (f32, f32, f32) {
    let h = (h.rem_euclid(1.0)) * 6.0;
    let s = clamp_unit(s);
    let b = clamp_unit(b);
    let i = h.floor() as i32;
    let f = (h - f64::from(i)) as f32;
    let p = b * (1.0 - s);
    let q = b * (1.0 - f * s);
    let t = b * (1.0 - (1.0 - f) * s);
    match i.rem_euclid(6) {
        0 => (b, t, p),
        1 => (q, b, p),
        2 => (p, b, t),
        3 => (p, q, b),
        4 => (t, p, b),
        _ => (b, p, q),
    }
}

fn lab_to_rgb(l: f64, a: f64, b: f64) -> (f32, f32, f32) {
    let fy = (l + 16.0) / 116.0;
    let fx = fy + a / 500.0;
    let fz = fy - b / 200.0;
    let inv = |t: f64| {
        let t3 = t * t * t;
        if t3 > 0.008_856 {
            t3
        } else {
            (t - 16.0 / 116.0) / 7.787
        }
    };
    let x = 0.950_47 * inv(fx);
    let y = inv(fy);
    let z = 1.088_83 * inv(fz);
    let r = 3.240_6 * x - 1.537_2 * y - 0.498_6 * z;
    let g = -0.969_2 * x + 1.875_8 * y + 0.041_5 * z;
    let bl = 0.055_7 * x - 0.204_0 * y + 1.057_0 * z;
    (linear_to_srgb(r), linear_to_srgb(g), linear_to_srgb(bl))
}

fn linear_to_srgb(value: f64) -> f32 {
    let clamped = value.clamp(0.0, 1.0);
    let encoded = if clamped <= 0.003_130_8 {
        12.92 * clamped
    } else {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    };
    clamp_unit(encoded)
}

/// Maps a PSD blend mode to the closest graph blend mode.
pub(crate) fn graph_blend(mode: PsdBlendMode) -> BlendMode {
    match mode {
        PsdBlendMode::PassThrough => BlendMode::PassThrough,
        PsdBlendMode::Normal => BlendMode::Normal,
        PsdBlendMode::Darken | PsdBlendMode::DarkerColor => BlendMode::Darken,
        PsdBlendMode::Multiply | PsdBlendMode::LinearBurn => BlendMode::Multiply,
        PsdBlendMode::ColorBurn => BlendMode::ColorBurn,
        PsdBlendMode::Lighten | PsdBlendMode::LighterColor => BlendMode::Lighten,
        PsdBlendMode::Screen | PsdBlendMode::LinearDodge => BlendMode::Screen,
        PsdBlendMode::ColorDodge => BlendMode::ColorDodge,
        PsdBlendMode::Overlay => BlendMode::Overlay,
        PsdBlendMode::SoftLight => BlendMode::SoftLight,
        PsdBlendMode::HardLight => BlendMode::HardLight,
        PsdBlendMode::Difference => BlendMode::Difference,
        PsdBlendMode::Exclusion => BlendMode::Exclusion,
        PsdBlendMode::Hue => BlendMode::Hue,
        PsdBlendMode::Saturation => BlendMode::Saturation,
        PsdBlendMode::Color => BlendMode::Color,
        PsdBlendMode::Luminosity => BlendMode::Luminosity,
        PsdBlendMode::Dissolve
        | PsdBlendMode::VividLight
        | PsdBlendMode::LinearLight
        | PsdBlendMode::PinLight
        | PsdBlendMode::HardMix
        | PsdBlendMode::Subtract
        | PsdBlendMode::Divide
        | PsdBlendMode::LinearHeight
        | PsdBlendMode::Height
        | PsdBlendMode::Subtraction => BlendMode::Normal,
    }
}

/// Maps a graph blend mode to its PSD spelling.
pub(crate) fn psd_blend(mode: BlendMode) -> PsdBlendMode {
    match mode {
        BlendMode::Normal => PsdBlendMode::Normal,
        BlendMode::Multiply => PsdBlendMode::Multiply,
        BlendMode::Screen => PsdBlendMode::Screen,
        BlendMode::Overlay => PsdBlendMode::Overlay,
        BlendMode::Darken => PsdBlendMode::Darken,
        BlendMode::Lighten => PsdBlendMode::Lighten,
        BlendMode::ColorDodge => PsdBlendMode::ColorDodge,
        BlendMode::ColorBurn => PsdBlendMode::ColorBurn,
        BlendMode::HardLight => PsdBlendMode::HardLight,
        BlendMode::SoftLight => PsdBlendMode::SoftLight,
        BlendMode::Difference => PsdBlendMode::Difference,
        BlendMode::Exclusion => PsdBlendMode::Exclusion,
        BlendMode::Hue => PsdBlendMode::Hue,
        BlendMode::Saturation => PsdBlendMode::Saturation,
        BlendMode::Color => PsdBlendMode::Color,
        BlendMode::Luminosity => PsdBlendMode::Luminosity,
        BlendMode::PassThrough => PsdBlendMode::PassThrough,
    }
}

/// Parses a blend mode stored in plugin metadata.
pub(crate) fn psd_blend_from_code(code: &str) -> Option<PsdBlendMode> {
    ag_psd::helpers::to_blend_mode(code)
}

/// Serializes a PSD blend mode into a short debug-stable code.
pub(crate) fn psd_blend_code(mode: PsdBlendMode) -> &'static str {
    match mode {
        PsdBlendMode::PassThrough => "pass",
        PsdBlendMode::Normal => "norm",
        PsdBlendMode::Dissolve => "diss",
        PsdBlendMode::Darken => "dark",
        PsdBlendMode::Multiply => "mul ",
        PsdBlendMode::ColorBurn => "idiv",
        PsdBlendMode::LinearBurn => "lbrn",
        PsdBlendMode::DarkerColor => "dkCl",
        PsdBlendMode::Lighten => "lite",
        PsdBlendMode::Screen => "scrn",
        PsdBlendMode::ColorDodge => "div ",
        PsdBlendMode::LinearDodge => "lddg",
        PsdBlendMode::LighterColor => "lgCl",
        PsdBlendMode::Overlay => "over",
        PsdBlendMode::SoftLight => "sLit",
        PsdBlendMode::HardLight => "hLit",
        PsdBlendMode::VividLight => "vLit",
        PsdBlendMode::LinearLight => "lLit",
        PsdBlendMode::PinLight => "pLit",
        PsdBlendMode::HardMix => "hMix",
        PsdBlendMode::Difference => "diff",
        PsdBlendMode::Exclusion => "smud",
        PsdBlendMode::Subtract => "fsub",
        PsdBlendMode::Divide => "fdiv",
        PsdBlendMode::Hue => "hue ",
        PsdBlendMode::Saturation => "sat ",
        PsdBlendMode::Color => "colr",
        PsdBlendMode::Luminosity => "lum ",
        PsdBlendMode::LinearHeight | PsdBlendMode::Height => "norm",
        PsdBlendMode::Subtraction => "fsub",
    }
}

/// Converts a PSD units value to logical pixels.
pub(crate) fn units_px(value: &UnitsValue) -> f32 {
    let factor = match value.units {
        Units::Pixels | Units::Points | Units::None | Units::Density => 1.0,
        Units::Picas => 16.0,
        Units::Millimeters => 96.0 / 25.4,
        Units::Centimeters => 96.0 / 2.54,
        Units::Inches => 96.0,
    };
    if value.value.is_finite() {
        (value.value * factor) as f32
    } else {
        0.0
    }
}

/// Converts PSD layer effects into graph effects, fills and strokes.
pub(crate) struct ConvertedEffects {
    /// Additional fills contributed by solid or gradient overlays.
    pub fills: Vec<Paint>,
    /// Stroke effects converted into graph strokes.
    pub strokes: Vec<Stroke>,
    /// Shadow effects converted into graph effects.
    pub effects: Vec<Effect>,
}

/// Converts the PSD effect set attached to a layer.
pub(crate) fn effects_from_psd(info: &LayerEffectsInfo) -> ConvertedEffects {
    let enabled = !info.disabled.unwrap_or(false);
    let mut output = ConvertedEffects {
        fills: Vec::new(),
        strokes: Vec::new(),
        effects: Vec::new(),
    };
    if !enabled {
        return output;
    }
    if let Some(shadows) = &info.drop_shadow {
        output.effects.extend(
            shadows
                .iter()
                .filter(|shadow| shadow.enabled.unwrap_or(true) && shadow.present.unwrap_or(true))
                .filter_map(|shadow| shadow_from_psd(shadow).map(Effect::DropShadow)),
        );
    }
    if let Some(shadows) = &info.inner_shadow {
        output.effects.extend(
            shadows
                .iter()
                .filter(|shadow| shadow.enabled.unwrap_or(true) && shadow.present.unwrap_or(true))
                .filter_map(|shadow| shadow_from_psd(shadow).map(Effect::InnerShadow)),
        );
    }
    if let Some(strokes) = &info.stroke {
        output.strokes.extend(
            strokes
                .iter()
                .filter(|stroke| stroke.enabled.unwrap_or(true) && stroke.present.unwrap_or(true))
                .filter_map(stroke_from_psd),
        );
    }
    if let Some(fills) = &info.solid_fill {
        output.fills.extend(
            fills
                .iter()
                .filter(|fill| fill.enabled.unwrap_or(true) && fill.present.unwrap_or(true))
                .filter_map(|fill| {
                    let color = fill.color.as_ref()?;
                    Some(Paint {
                        kind: PaintKind::Solid(graph_color(color)),
                        opacity: clamp_unit(fill.opacity.unwrap_or(1.0)),
                        visible: true,
                    })
                }),
        );
    }
    if let Some(overlays) = &info.gradient_overlay {
        for overlay in overlays
            .iter()
            .filter(|overlay| overlay.enabled.unwrap_or(true) && overlay.present.unwrap_or(true))
        {
            if let Some(GradientStyle::Linear) = overlay.gradient_type
                && let Some(gradient) = &overlay.gradient
                && let Some(paint) = linear_gradient_paint(gradient, overlay.opacity.unwrap_or(1.0))
            {
                output.fills.push(paint);
            }
        }
    }
    output
}

fn linear_gradient_paint(gradient: &psd::EffectGradient, opacity: f64) -> Option<Paint> {
    match gradient {
        psd::EffectGradient::Solid(gradient) => linear_gradient_paint_solid(gradient, opacity),
        psd::EffectGradient::Noise(_) => None,
    }
}

fn linear_gradient_paint_solid(gradient: &psd::EffectSolidGradient, opacity: f64) -> Option<Paint> {
    let stops: Vec<GradientStop> = gradient
        .color_stops
        .iter()
        .map(|stop| GradientStop {
            position: clamp_unit(stop.location),
            color: graph_color(&stop.color),
        })
        .collect();
    if stops.is_empty() {
        return None;
    }
    Some(Paint {
        kind: PaintKind::LinearGradient {
            stops,
            from: Point::new(0.0, 0.5),
            to: Point::new(1.0, 0.5),
        },
        opacity: clamp_unit(opacity),
        visible: true,
    })
}

fn shadow_from_psd(shadow: &LayerEffectShadow) -> Option<BoxShadow> {
    let color = shadow.color.as_ref().map(graph_color)?;
    let opacity = clamp_unit(shadow.opacity.unwrap_or(1.0));
    let distance = shadow.distance.as_ref().map(units_px).unwrap_or(0.0);
    let angle = (shadow.angle.unwrap_or(120.0) as f32).to_radians();
    let blur = shadow.size.as_ref().map(units_px).unwrap_or(0.0).max(0.0);
    let spread = shadow.choke.as_ref().map(units_px).unwrap_or(0.0);
    Some(BoxShadow {
        color: Color::new(color.r, color.g, color.b, color.a * opacity),
        offset: Point::new(-distance * angle.cos(), distance * angle.sin()),
        blur,
        spread,
        visible: true,
    })
}

fn stroke_from_psd(stroke: &LayerEffectStroke) -> Option<Stroke> {
    if stroke.fill_type.unwrap_or(StrokeFillType::Color) != StrokeFillType::Color {
        return None;
    }
    let paint = Paint {
        kind: PaintKind::Solid(graph_color(stroke.color.as_ref()?)),
        opacity: clamp_unit(stroke.opacity.unwrap_or(1.0)),
        visible: true,
    };
    Some(Stroke {
        paint,
        weight: stroke.size.as_ref().map(units_px).unwrap_or(1.0).max(0.0),
        align: match stroke.position.unwrap_or(StrokePosition::Outside) {
            StrokePosition::Inside => StrokeAlign::Inside,
            StrokePosition::Center => StrokeAlign::Center,
            StrokePosition::Outside => StrokeAlign::Outside,
        },
        cap: StrokeCap::Butt,
        join: StrokeJoin::Miter,
        dash_pattern: Vec::new(),
        visible: true,
    })
}

/// Converts graph shadow effects into a PSD effect set.
pub(crate) fn effects_to_psd(node: &Node, scale: f32) -> Option<LayerEffectsInfo> {
    let mut info = LayerEffectsInfo::default();
    for effect in &node.effects {
        match effect {
            Effect::DropShadow(shadow) if shadow.visible => {
                info.drop_shadow
                    .get_or_insert_with(Vec::new)
                    .push(shadow_to_psd(*shadow, scale));
            }
            Effect::InnerShadow(shadow) if shadow.visible => {
                info.inner_shadow
                    .get_or_insert_with(Vec::new)
                    .push(shadow_to_psd(*shadow, scale));
            }
            Effect::LayerBlur(_)
            | Effect::BackgroundBlur(_)
            | Effect::ProgressiveBlur(_)
            | Effect::Glass(_)
            | Effect::Noise(_)
            | Effect::Dither(_)
            | Effect::DropShadow(_)
            | Effect::InnerShadow(_) => {}
        }
    }
    if node.strokes.iter().any(|stroke| stroke.visible) {
        info.stroke = Some(
            node.strokes
                .iter()
                .filter(|stroke| stroke.visible)
                .map(|stroke| stroke_to_psd(stroke, scale))
                .collect(),
        );
    }
    let has_any =
        info.drop_shadow.is_some() || info.inner_shadow.is_some() || info.stroke.is_some();
    has_any.then_some(info)
}

fn shadow_to_psd(shadow: BoxShadow, scale: f32) -> LayerEffectShadow {
    let distance = f64::from(shadow.offset.x.hypot(shadow.offset.y)) * f64::from(scale);
    let angle = f64::from(
        shadow
            .offset
            .y
            .atan2(-shadow.offset.x)
            .to_degrees()
            .rem_euclid(360.0),
    );
    let color = PsdColor::Rgb(Rgb {
        r: f64::from(shadow.color.r) * 255.0,
        g: f64::from(shadow.color.g) * 255.0,
        b: f64::from(shadow.color.b) * 255.0,
    });
    LayerEffectShadow {
        present: Some(true),
        show_in_dialog: Some(true),
        enabled: Some(true),
        size: Some(pixel_units(
            f64::from(shadow.blur.max(0.0)) * f64::from(scale),
        )),
        angle: Some(angle.rem_euclid(360.0)),
        distance: Some(pixel_units(distance)),
        color: Some(color),
        blend_mode: Some(PsdBlendMode::Multiply),
        opacity: Some(f64::from(shadow.color.a.clamp(0.0, 1.0))),
        choke: Some(pixel_units(f64::from(shadow.spread) * f64::from(scale))),
        ..Default::default()
    }
}

fn stroke_to_psd(stroke: &Stroke, scale: f32) -> LayerEffectStroke {
    let color = match &stroke.paint.kind {
        PaintKind::Solid(color) => psd_color(*color),
        PaintKind::LinearGradient { stops, .. } | PaintKind::RadialGradient { stops, .. } => stops
            .first()
            .map_or_else(|| psd_color(Color::BLACK), |stop| psd_color(stop.color)),
        PaintKind::Image(_) | PaintKind::MeshGradient(_) | PaintKind::Shader(_) => {
            psd_color(Color::BLACK)
        }
    };
    LayerEffectStroke {
        present: Some(true),
        show_in_dialog: Some(true),
        enabled: Some(true),
        size: Some(pixel_units(f64::from(stroke.weight) * f64::from(scale))),
        position: Some(match stroke.align {
            StrokeAlign::Inside => StrokePosition::Inside,
            StrokeAlign::Center => StrokePosition::Center,
            StrokeAlign::Outside => StrokePosition::Outside,
        }),
        fill_type: Some(StrokeFillType::Color),
        color: Some(color),
        opacity: Some(f64::from(stroke.paint.opacity.clamp(0.0, 1.0))),
        blend_mode: Some(PsdBlendMode::Normal),
        ..Default::default()
    }
}

fn pixel_units(value: f64) -> UnitsValue {
    UnitsValue {
        units: Units::Pixels,
        value,
    }
}

/// Extracts a text payload and its solid fill color from a PSD type layer.
pub(crate) fn text_from_psd(text: &LayerTextData) -> (TextPayload, Option<Paint>) {
    let style = text.style.as_ref();
    let paragraph = text.paragraph_style.as_ref();
    let font_name = style
        .and_then(|style| style.font.as_ref())
        .map(|font| font.name.as_str())
        .unwrap_or("Inter");
    let font_size = style
        .and_then(|style| style.font_size)
        .filter(|size| size.is_finite() && *size > 0.0)
        .map_or(16.0, |size| size as f32);
    let italic = style.and_then(|style| style.faux_italic).unwrap_or(false)
        || contains_ignore_case(font_name, "italic")
        || contains_ignore_case(font_name, "oblique");
    let bold = style.and_then(|style| style.faux_bold).unwrap_or(false)
        || contains_ignore_case(font_name, "bold")
        || contains_ignore_case(font_name, "black")
        || contains_ignore_case(font_name, "heavy");
    let tracking = style.and_then(|style| style.tracking).unwrap_or(0.0) as f32;
    let letter_spacing = tracking * font_size / 1000.0;
    let leading = style
        .and_then(|style| style.leading)
        .filter(|leading| leading.is_finite() && *leading > 0.0)
        .map(|leading| leading as f32);
    let align = match paragraph.and_then(|style| style.justification) {
        Some(Justification::Right) => TextAlign::Right,
        Some(Justification::Center) => TextAlign::Center,
        Some(
            Justification::JustifyLeft
            | Justification::JustifyRight
            | Justification::JustifyCenter
            | Justification::JustifyAll,
        ) => TextAlign::Justified,
        Some(Justification::Left) | None => TextAlign::Left,
    };
    let (wrap, auto_resize) = match text.shape_type {
        Some(TextShapeType::Point) => (TextWrap::NoWrap, TextAutoResize::WidthAndHeight),
        Some(TextShapeType::Box) | None => (TextWrap::Word, TextAutoResize::Height),
    };
    let content = text.text.replace("\r\n", "\n").replace('\r', "\n");
    let payload = TextPayload {
        content: content.into(),
        font_family: SmolStr::new(font_name),
        font_size,
        font_weight: if bold { 700 } else { 400 },
        italic,
        letter_spacing,
        line_height: leading,
        align,
        vertical_align: open_pencil_graph::VerticalAlign::Top,
        wrap,
        auto_resize,
        ..TextPayload::default()
    };
    let fill = Some(
        style
            .and_then(|style| style.fill_color.as_ref())
            .map_or_else(
                || Paint::solid(Color::BLACK),
                |color| Paint::solid(graph_color(color)),
            ),
    );
    (payload, fill)
}

/// Converts a graph text node into PSD type layer data.
pub(crate) fn text_to_psd(
    node: &Node,
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
    scale: f32,
) -> Option<LayerTextData> {
    let payload = node.text.as_deref()?;
    let fill = node
        .fills
        .iter()
        .find_map(|paint| match &paint.kind {
            PaintKind::Solid(color) => Some(psd_color(*color)),
            _ => None,
        })
        .unwrap_or_else(|| psd_color(Color::BLACK));
    let family = payload.font_family.trim();
    let lower = family.to_ascii_lowercase();
    let styled = ["bold", "black", "heavy", "italic", "oblique", "regular"]
        .iter()
        .any(|suffix| lower.contains(suffix));
    let bold_suffix = lower.contains("bold") || lower.contains("black") || lower.contains("heavy");
    let italic_suffix = lower.contains("italic") || lower.contains("oblique");
    let font_name = if family.is_empty() {
        String::from("Inter-Regular")
    } else if styled {
        family.to_owned()
    } else if payload.italic && payload.font_weight >= 700 {
        format!("{family}-BoldItalic")
    } else if payload.italic {
        format!("{family}-Italic")
    } else if payload.font_weight >= 700 {
        format!("{family}-Bold")
    } else {
        format!("{family}-Regular")
    };
    let scaled_size = f64::from(payload.font_size) * f64::from(scale);
    let style = TextStyle {
        font: Some(Font {
            name: font_name,
            script: Some(0.0),
            font_type: Some(0.0),
            synthetic: Some(0.0),
        }),
        font_size: Some(scaled_size),
        faux_bold: Some(payload.font_weight >= 700 && !bold_suffix),
        faux_italic: Some(payload.italic && !italic_suffix),
        leading: payload
            .line_height
            .filter(|height| *height > 0.0)
            .map(|height| f64::from(height) * f64::from(scale)),
        auto_leading: Some(payload.line_height.is_none()),
        tracking: Some(if payload.font_size > 0.0 {
            f64::from(payload.letter_spacing) / f64::from(payload.font_size) * 1000.0
        } else {
            0.0
        }),
        fill_color: Some(fill),
        ..Default::default()
    };
    let justification = match payload.align {
        TextAlign::Left => Justification::Left,
        TextAlign::Center => Justification::Center,
        TextAlign::Right => Justification::Right,
        TextAlign::Justified => Justification::JustifyAll,
    };
    let shape_type = match (payload.wrap, payload.auto_resize) {
        (TextWrap::NoWrap, _) | (_, TextAutoResize::WidthAndHeight) => TextShapeType::Point,
        _ => TextShapeType::Box,
    };
    let text = payload.content.replace("\r\n", "\n").replace('\r', "\n");
    Some(LayerTextData {
        text,
        transform: Some(vec![1.0, 0.0, 0.0, 1.0, left, top]),
        anti_alias: Some(AntiAlias::Smooth),
        gridding: Some(TextGridding::None),
        orientation: Some(psd::Orientation::Horizontal),
        index: Some(0.0),
        shape_type: Some(shape_type),
        point_base: matches!(shape_type, TextShapeType::Point).then_some(vec![0.0, 0.0]),
        box_bounds: matches!(shape_type, TextShapeType::Box)
            .then_some(vec![left, top, right, bottom]),
        left: Some(left),
        top: Some(top),
        right: Some(right),
        bottom: Some(bottom),
        style: Some(style),
        paragraph_style: Some(ParagraphStyle {
            justification: Some(justification),
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    haystack
        .to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

/// Converts a PSD vector fill into graph fills.
pub(crate) fn paints_from_vector(content: &VectorContent) -> Vec<Paint> {
    match content {
        VectorContent::Color(color) => vec![Paint::solid(graph_color(color))],
        VectorContent::SolidGradient { gradient, .. } => linear_gradient_paint_solid(gradient, 1.0)
            .into_iter()
            .collect(),
        VectorContent::NoiseGradient { .. } | VectorContent::Pattern { .. } => Vec::new(),
    }
}

/// Converts a PSD vector stroke into a graph stroke.
pub(crate) fn stroke_from_vector(stroke: &psd::VectorStroke) -> Option<Stroke> {
    if !stroke.stroke_enabled.unwrap_or(true) {
        return None;
    }
    let content = stroke.content.as_ref()?;
    let paint = match content {
        VectorContent::Color(color) => Paint {
            kind: PaintKind::Solid(graph_color(color)),
            opacity: clamp_unit(stroke.opacity.unwrap_or(1.0)),
            visible: true,
        },
        VectorContent::SolidGradient { gradient, .. } => {
            let mut paint = linear_gradient_paint_solid(gradient, stroke.opacity.unwrap_or(1.0))?;
            paint.opacity = clamp_unit(stroke.opacity.unwrap_or(1.0));
            paint
        }
        VectorContent::NoiseGradient { .. } | VectorContent::Pattern { .. } => return None,
    };
    Some(Stroke {
        paint,
        weight: stroke
            .line_width
            .as_ref()
            .map(units_px)
            .unwrap_or(1.0)
            .max(0.0),
        align: match stroke.line_alignment.unwrap_or(LineAlignment::Center) {
            LineAlignment::Inside => StrokeAlign::Inside,
            LineAlignment::Center => StrokeAlign::Center,
            LineAlignment::Outside => StrokeAlign::Outside,
        },
        cap: match stroke.line_cap_type.unwrap_or(LineCapType::Butt) {
            LineCapType::Butt => StrokeCap::Butt,
            LineCapType::Round => StrokeCap::Round,
            LineCapType::Square => StrokeCap::Square,
        },
        join: match stroke.line_join_type.unwrap_or(LineJoinType::Miter) {
            LineJoinType::Miter => StrokeJoin::Miter,
            LineJoinType::Round => StrokeJoin::Round,
            LineJoinType::Bevel => StrokeJoin::Bevel,
        },
        dash_pattern: stroke
            .line_dash_set
            .as_ref()
            .map(|dashes| {
                dashes
                    .iter()
                    .map(units_px)
                    .filter(|value| *value >= 0.0)
                    .collect()
            })
            .unwrap_or_default(),
        visible: true,
    })
}

fn map_vector_mask_points(
    mask: &LayerVectorMask,
    transform: impl Fn(f64, f64) -> (f64, f64),
) -> LayerVectorMask {
    let mut output = mask.clone();
    for path in &mut output.paths {
        for knot in &mut path.knots {
            for pair in knot.points.as_chunks_mut::<2>().0 {
                let (x, y) = transform(pair[0], pair[1]);
                pair[0] = x;
                pair[1] = y;
            }
        }
    }
    output
}

/// Converts document-space PSD vector points into coordinates local to the layer bounds.
pub(crate) fn vector_mask_relative_to(
    mask: &LayerVectorMask,
    left: f64,
    top: f64,
) -> LayerVectorMask {
    map_vector_mask_points(mask, |x, y| (x - left, y - top))
}

/// Converts local layer vector points into PSD document coordinates at the export transform.
pub(crate) fn vector_mask_to_canvas(
    mask: &LayerVectorMask,
    left: f64,
    top: f64,
    scale: f64,
) -> LayerVectorMask {
    map_vector_mask_points(mask, |x, y| (left + x * scale, top + y * scale))
}

/// Translates and scales local SVG/PSD paths into PSD document coordinates.
pub(crate) fn vector_paths_to_canvas(paths: &mut [BezierPath], left: f64, top: f64, scale: f64) {
    for path in paths {
        for knot in &mut path.knots {
            for pair in knot.points.as_chunks_mut::<2>().0 {
                pair[0] = left + pair[0] * scale;
                pair[1] = top + pair[1] * scale;
            }
        }
    }
}

/// Builds an SVG path string from PSD vector mask paths.
pub(crate) fn svg_path_from_vector(mask: &LayerVectorMask) -> String {
    let mut output = String::new();
    for path in &mask.paths {
        append_bezier_path(&mut output, path);
    }
    output
}

fn append_bezier_path(output: &mut String, path: &BezierPath) {
    let Some(first) = path.knots.first() else {
        return;
    };
    let anchor = knot_anchor(first);
    output.push_str(&format!("M {} {} ", number(anchor.0), number(anchor.1)));
    let mut previous = first;
    for knot in path.knots.iter().skip(1) {
        let outgoing = knot_outgoing(previous);
        let incoming = knot_incoming(knot);
        let anchor = knot_anchor(knot);
        output.push_str(&format!(
            "C {} {} {} {} {} {} ",
            number(outgoing.0),
            number(outgoing.1),
            number(incoming.0),
            number(incoming.1),
            number(anchor.0),
            number(anchor.1)
        ));
        previous = knot;
    }
    if !path.open && path.knots.len() > 1 {
        let outgoing = knot_outgoing(previous);
        let incoming = knot_incoming(first);
        let anchor = knot_anchor(first);
        output.push_str(&format!(
            "C {} {} {} {} {} {} ",
            number(outgoing.0),
            number(outgoing.1),
            number(incoming.0),
            number(incoming.1),
            number(anchor.0),
            number(anchor.1)
        ));
        output.push('Z');
    }
}

fn knot_point(knot: &BezierKnot, index: usize) -> (f64, f64) {
    let x = knot.points.get(index * 2).copied().unwrap_or(0.0);
    let y = knot.points.get(index * 2 + 1).copied().unwrap_or(0.0);
    (x, y)
}

fn knot_incoming(knot: &BezierKnot) -> (f64, f64) {
    knot_point(knot, 0)
}

fn knot_anchor(knot: &BezierKnot) -> (f64, f64) {
    knot_point(knot, 1)
}

fn knot_outgoing(knot: &BezierKnot) -> (f64, f64) {
    knot_point(knot, 2)
}

fn number(value: f64) -> String {
    let mut text = format!("{value:.3}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

/// Converts an SVG path produced by [`svg_path_from_vector`] into a simple PSD path.
///
/// Unsupported commands fall back to straight segments between anchors.
pub(crate) fn vector_from_svg_path(data: &str) -> Option<Vec<BezierPath>> {
    let tokens = tokenize_path(data)?;
    let mut paths: Vec<BezierPath> = Vec::new();
    let mut current: Option<BezierPath> = None;
    let mut index = 0usize;
    let mut command = '\0';
    while index < tokens.len() {
        if let PathToken::Command(value) = tokens[index] {
            command = value;
            index += 1;
        }
        match command {
            'M' => {
                let x = token_number(&tokens, index)?;
                let y = token_number(&tokens, index + 1)?;
                index += 2;
                if let Some(path) = current.take() {
                    paths.push(path);
                }
                let mut path = BezierPath {
                    open: false,
                    operation: None,
                    knots: Vec::new(),
                    fill_rule: PsdFillRule::NonZero,
                };
                path.knots.push(knot_from_points((x, y), (x, y), (x, y)));
                current = Some(path);
                command = 'L';
            }
            'L' => {
                let x = token_number(&tokens, index)?;
                let y = token_number(&tokens, index + 1)?;
                index += 2;
                let path = current.as_mut()?;
                path.knots.push(knot_from_points((x, y), (x, y), (x, y)));
            }
            'C' => {
                let x1 = token_number(&tokens, index)?;
                let y1 = token_number(&tokens, index + 1)?;
                let x2 = token_number(&tokens, index + 2)?;
                let y2 = token_number(&tokens, index + 3)?;
                let x = token_number(&tokens, index + 4)?;
                let y = token_number(&tokens, index + 5)?;
                index += 6;
                let path = current.as_mut()?;
                if let Some(previous) = path.knots.last_mut() {
                    set_knot_outgoing(previous, (x1, y1));
                }
                path.knots.push(knot_from_points((x2, y2), (x, y), (x, y)));
            }
            'Z' => {
                if let Some(mut path) = current.take() {
                    if path.knots.len() > 1
                        && let (Some(first), Some(last)) = (path.knots.first(), path.knots.last())
                        && knot_anchor(first) == knot_anchor(last)
                    {
                        let first_incoming = knot_incoming(first);
                        if let Some(last) = path.knots.last_mut() {
                            set_knot_incoming(last, first_incoming);
                        }
                        path.knots.pop();
                    }
                    paths.push(path);
                }
                command = '\0';
            }
            _ => return None,
        }
    }
    if let Some(path) = current {
        paths.push(path);
    }
    Some(paths)
}

fn knot_from_points(incoming: (f64, f64), anchor: (f64, f64), outgoing: (f64, f64)) -> BezierKnot {
    BezierKnot {
        linked: false,
        points: vec![
            incoming.0, incoming.1, anchor.0, anchor.1, outgoing.0, outgoing.1,
        ],
    }
}

fn set_knot_incoming(knot: &mut BezierKnot, point: (f64, f64)) {
    if knot.points.len() < 6 {
        knot.points = vec![0.0; 6];
    }
    knot.points[0] = point.0;
    knot.points[1] = point.1;
}

fn set_knot_outgoing(knot: &mut BezierKnot, point: (f64, f64)) {
    if knot.points.len() < 6 {
        knot.points = vec![0.0; 6];
    }
    knot.points[4] = point.0;
    knot.points[5] = point.1;
}

enum PathToken {
    Command(char),
    Number(f64),
}

fn tokenize_path(data: &str) -> Option<Vec<PathToken>> {
    let mut tokens = Vec::new();
    let mut number = String::new();
    for character in data.chars() {
        if character.is_ascii_alphabetic() {
            if !number.is_empty() {
                tokens.push(PathToken::Number(number.parse().ok()?));
                number.clear();
            }
            tokens.push(PathToken::Command(character.to_ascii_uppercase()));
        } else if character.is_ascii_digit() || matches!(character, '.' | '-' | '+' | 'e' | 'E') {
            number.push(character);
        } else if !number.is_empty() {
            tokens.push(PathToken::Number(number.parse().ok()?));
            number.clear();
        }
    }
    if !number.is_empty() {
        tokens.push(PathToken::Number(number.parse().ok()?));
    }
    Some(tokens)
}

fn token_number(tokens: &[PathToken], index: usize) -> Option<f64> {
    match tokens.get(index)? {
        PathToken::Number(value) => Some(*value),
        PathToken::Command(_) => None,
    }
}

/// Serializes PSD metadata for storage in a `.fig`-compatible plugin-data string.
pub(crate) fn meta_to_plugin_value(meta: &DataValue) -> DataValue {
    DataValue::String(serde_json::to_string(meta).unwrap_or_else(|_| String::from("{}")))
}

/// Reads a plugin-data metadata object from a node.
pub(crate) fn psd_meta(node: &Node) -> Option<DataValue> {
    let DataValue::String(text) = node.plugin_data.get(PSD_META_KEY)? else {
        return None;
    };
    serde_json::from_str::<DataValue>(text).ok()
}

/// Returns a string entry from a PSD metadata object.
pub(crate) fn meta_str<'a>(meta: &'a DataValue, key: &str) -> Option<&'a str> {
    let DataValue::Object(map) = meta else {
        return None;
    };
    match map.get(key)? {
        DataValue::String(value) => Some(value.as_str()),
        _ => None,
    }
}

/// Returns a boolean entry from a PSD metadata object.
pub(crate) fn meta_bool(meta: &DataValue, key: &str) -> Option<bool> {
    let DataValue::Object(map) = meta else {
        return None;
    };
    match map.get(key)? {
        DataValue::Bool(value) => Some(*value),
        _ => None,
    }
}

/// Builds a PSD metadata object with the given entries.
pub(crate) fn meta_object(
    entries: impl IntoIterator<Item = (&'static str, DataValue)>,
) -> DataValue {
    let mut map = BTreeMap::new();
    for (key, value) in entries {
        map.insert(SmolStr::new(key), value);
    }
    DataValue::Object(map)
}

/// Serializes PSD vector paths into plugin data.
pub(crate) fn vector_to_data(mask: &LayerVectorMask) -> DataValue {
    let paths: Vec<DataValue> = mask
        .paths
        .iter()
        .map(|path| {
            let knots: Vec<DataValue> = path
                .knots
                .iter()
                .map(|knot| {
                    DataValue::Array(
                        knot.points
                            .iter()
                            .map(|point| DataValue::Number(*point))
                            .collect(),
                    )
                })
                .collect();
            meta_object([
                ("open", DataValue::Bool(path.open)),
                (
                    "fill_rule",
                    DataValue::String(match path.fill_rule {
                        PsdFillRule::EvenOdd => String::from("even_odd"),
                        PsdFillRule::NonZero => String::from("non_zero"),
                    }),
                ),
                ("knots", DataValue::Array(knots)),
            ])
        })
        .collect();
    meta_object([
        ("invert", DataValue::Bool(mask.invert.unwrap_or(false))),
        ("paths", DataValue::Array(paths)),
    ])
}

/// Deserializes PSD vector paths from plugin data.
pub(crate) fn vector_from_data(value: &DataValue) -> Option<LayerVectorMask> {
    let DataValue::Object(map) = value else {
        return None;
    };
    let DataValue::Array(paths) = map.get("paths")? else {
        return None;
    };
    let mut mask = LayerVectorMask {
        invert: Some(matches!(map.get("invert"), Some(DataValue::Bool(true)))),
        ..Default::default()
    };
    for path in paths {
        let DataValue::Object(path_map) = path else {
            continue;
        };
        let DataValue::Array(knot_data) = path_map.get("knots")? else {
            continue;
        };
        let knots = knot_data
            .iter()
            .filter_map(|knot| {
                let DataValue::Array(points) = knot else {
                    return None;
                };
                let points = points
                    .iter()
                    .map(|value| match value {
                        DataValue::Number(number) => Some(*number),
                        _ => None,
                    })
                    .collect::<Option<Vec<f64>>>()?;
                Some(BezierKnot {
                    linked: false,
                    points,
                })
            })
            .collect();
        mask.paths.push(BezierPath {
            open: matches!(path_map.get("open"), Some(DataValue::Bool(true))),
            operation: None,
            knots,
            fill_rule: match path_map.get("fill_rule") {
                Some(DataValue::String(value)) if value == "even_odd" => PsdFillRule::EvenOdd,
                _ => PsdFillRule::NonZero,
            },
        });
    }
    Some(mask)
}

/// Builds a PSD color vector fill when the first graph fill is solid.
///
/// `ag-psd` 0.3 cannot serialize vector gradients or patterns, so unsupported paints fall back to
/// a raster layer instead of producing a malformed vector section.
pub(crate) fn vector_color_from_paints(fills: &[Paint]) -> Option<VectorContent> {
    let paint = fills.first()?;
    match &paint.kind {
        PaintKind::Solid(color) => Some(VectorContent::Color(psd_color(*color))),
        PaintKind::LinearGradient { .. }
        | PaintKind::RadialGradient { .. }
        | PaintKind::Image(_)
        | PaintKind::MeshGradient(_)
        | PaintKind::Shader(_) => None,
    }
}

/// Converts graph strokes into a PSD vector stroke when a single solid stroke exists.
pub(crate) fn vector_stroke_from_strokes(
    strokes: &[Stroke],
    scale: f32,
) -> Option<psd::VectorStroke> {
    let first = strokes.first()?;
    let color = match vector_color_from_paints(std::slice::from_ref(&first.paint)) {
        Some(VectorContent::Color(color)) => color,
        _ => return None,
    };
    Some(psd::VectorStroke {
        stroke_enabled: Some(true),
        fill_enabled: Some(true),
        line_width: Some(pixel_units(f64::from(first.weight) * f64::from(scale))),
        line_cap_type: Some(match first.cap {
            StrokeCap::Butt => LineCapType::Butt,
            StrokeCap::Round => LineCapType::Round,
            StrokeCap::Square => LineCapType::Square,
        }),
        line_join_type: Some(match first.join {
            StrokeJoin::Miter => LineJoinType::Miter,
            StrokeJoin::Round => LineJoinType::Round,
            StrokeJoin::Bevel => LineJoinType::Bevel,
        }),
        line_alignment: Some(match first.align {
            StrokeAlign::Inside => LineAlignment::Inside,
            StrokeAlign::Center => LineAlignment::Center,
            StrokeAlign::Outside => LineAlignment::Outside,
        }),
        line_dash_set: (!first.dash_pattern.is_empty()).then(|| {
            first
                .dash_pattern
                .iter()
                .map(|value| pixel_units(f64::from(*value) * f64::from(scale)))
                .collect()
        }),
        opacity: Some(f64::from(first.paint.opacity.clamp(0.0, 1.0))),
        content: Some(VectorContent::Color(color)),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadow_angle_roundtrips_through_psd() {
        let shadow = BoxShadow {
            color: Color::new(0.0, 0.0, 0.0, 0.5),
            offset: Point::new(0.0, 4.0),
            blur: 6.0,
            spread: 2.0,
            visible: true,
        };
        let psd_shadow = shadow_to_psd(shadow, 2.0);
        assert!((psd_shadow.angle.unwrap_or(0.0) - 90.0).abs() < 0.01);
        assert!(
            (psd_shadow
                .distance
                .as_ref()
                .map_or(0.0, |value| value.value)
                - 8.0)
                .abs()
                < 0.01
        );
        assert!((psd_shadow.size.as_ref().map_or(0.0, |value| value.value) - 12.0).abs() < 0.01);
        let roundtrip = shadow_from_psd(&psd_shadow).expect("shadow");
        assert!(roundtrip.offset.x.abs() < 0.01);
        assert!((roundtrip.offset.y - 8.0).abs() < 0.01);
    }

    #[test]
    fn psd_color_keeps_alpha_when_translucent() {
        let color = Color::new(0.5, 0.25, 0.75, 0.5);
        let converted = psd_color(color);
        match converted {
            PsdColor::Rgba(value) => assert!((value.a - 127.5).abs() < 0.1),
            other => panic!("expected rgba, got {other:?}"),
        }
        let opaque = psd_color(Color::new(1.0, 0.0, 0.0, 1.0));
        assert!(matches!(opaque, PsdColor::Rgb(_)));
    }

    #[test]
    fn vector_paths_roundtrip_through_data_and_svg() {
        let mask = LayerVectorMask {
            invert: Some(true),
            paths: vec![BezierPath {
                open: false,
                operation: None,
                fill_rule: PsdFillRule::EvenOdd,
                knots: vec![
                    BezierKnot {
                        linked: false,
                        points: vec![0.0, 0.0, 0.0, 0.0, 4.0, 0.0],
                    },
                    BezierKnot {
                        linked: false,
                        points: vec![6.0, 0.0, 10.0, 0.0, 10.0, 0.0],
                    },
                    BezierKnot {
                        linked: false,
                        points: vec![10.0, 6.0, 10.0, 10.0, 10.0, 10.0],
                    },
                ],
            }],
            ..Default::default()
        };
        let data = vector_to_data(&mask);
        let restored = vector_from_data(&data).expect("vector data");
        assert_eq!(restored.invert, Some(true));
        assert_eq!(restored.paths.len(), 1);
        assert_eq!(restored.paths[0].knots.len(), 3);
        let svg = svg_path_from_vector(&mask);
        assert!(svg.starts_with("M 0 0"));
        assert!(svg.ends_with('Z'));
        let parsed = vector_from_svg_path(&svg).expect("path parses");
        assert_eq!(parsed.len(), 1);
        assert!(!parsed[0].knots.is_empty());
    }
}
