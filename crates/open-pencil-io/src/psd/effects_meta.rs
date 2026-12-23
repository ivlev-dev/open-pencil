//! Opaque serialization of PSD layer effects stored in plugin metadata.

use std::collections::BTreeMap;

use ag_psd::psd::{
    BevelDirection, BevelStyle, BevelTechnique, BlendMode, Color, ColorStop, EffectContour,
    EffectGradient, EffectNoiseGradient, EffectPattern, EffectSolidGradient, ExtraGradientInfo,
    GlowSource, GlowTechnique, GradientColorModel, GradientStyle, GradientWithExtra,
    InterpolationMethod, LayerEffectBevel, LayerEffectGradientOverlay, LayerEffectInnerGlow,
    LayerEffectPatternOverlay, LayerEffectSatin, LayerEffectShadow, LayerEffectSolidFill,
    LayerEffectStroke, LayerEffectsInfo, LayerEffectsOuterGlow, OpacityStop, PointF,
    StrokeFillType, StrokePosition, Units, UnitsValue,
};
use open_pencil_graph::DataValue;
use smol_str::SmolStr;

type Map = BTreeMap<SmolStr, DataValue>;

fn put(map: &mut Map, key: &'static str, value: DataValue) {
    map.insert(SmolStr::new(key), value);
}

fn put_f64(map: &mut Map, key: &'static str, value: Option<f64>) {
    if let Some(number) = value {
        if number.is_finite() {
            put(map, key, DataValue::Number(number));
        }
    }
}

fn put_bool(map: &mut Map, key: &'static str, value: Option<bool>) {
    if let Some(flag) = value {
        put(map, key, DataValue::Bool(flag));
    }
}

fn put_str(map: &mut Map, key: &'static str, value: Option<&str>) {
    if let Some(text) = value {
        put(map, key, DataValue::String(text.to_owned()));
    }
}

fn put_enum<E>(map: &mut Map, key: &'static str, value: Option<E>, encode: fn(E) -> &'static str)
where
    E: Copy,
{
    if let Some(variant) = value {
        put(map, key, DataValue::String(encode(variant).to_owned()));
    }
}

fn map_of(value: &DataValue) -> Option<&Map> {
    if let DataValue::Object(map) = value {
        Some(map)
    } else {
        None
    }
}

fn bool_at(map: &Map, key: &str) -> Option<bool> {
    if let Some(DataValue::Bool(flag)) = map.get(key) {
        Some(*flag)
    } else {
        None
    }
}

fn num_at(map: &Map, key: &str) -> Option<f64> {
    if let Some(DataValue::Number(number)) = map.get(key) {
        if number.is_finite() {
            return Some(*number);
        }
    }
    None
}

fn str_at<'a>(map: &'a Map, key: &str) -> Option<&'a str> {
    if let Some(DataValue::String(text)) = map.get(key) {
        Some(text.as_str())
    } else {
        None
    }
}

fn array_at<'a>(map: &'a Map, key: &str) -> Option<&'a [DataValue]> {
    if let Some(DataValue::Array(items)) = map.get(key) {
        Some(items.as_slice())
    } else {
        None
    }
}

fn enum_at<E>(map: &Map, key: &str, decode: fn(&str) -> Option<E>) -> Option<E> {
    decode(str_at(map, key)?)
}

fn units_str(units: Units) -> &'static str {
    match units {
        Units::Pixels => "pixels",
        Units::Points => "points",
        Units::Picas => "picas",
        Units::Millimeters => "millimeters",
        Units::Centimeters => "centimeters",
        Units::Inches => "inches",
        Units::None => "none",
        Units::Density => "density",
    }
}

fn units_from_str(text: &str) -> Option<Units> {
    match text {
        "pixels" => Some(Units::Pixels),
        "points" => Some(Units::Points),
        "picas" => Some(Units::Picas),
        "millimeters" => Some(Units::Millimeters),
        "centimeters" => Some(Units::Centimeters),
        "inches" => Some(Units::Inches),
        "none" => Some(Units::None),
        "density" => Some(Units::Density),
        _ => None,
    }
}

fn blend_mode_str(mode: BlendMode) -> &'static str {
    match mode {
        BlendMode::PassThrough => "pass_through",
        BlendMode::Normal => "normal",
        BlendMode::Dissolve => "dissolve",
        BlendMode::Darken => "darken",
        BlendMode::Multiply => "multiply",
        BlendMode::ColorBurn => "color_burn",
        BlendMode::LinearBurn => "linear_burn",
        BlendMode::DarkerColor => "darker_color",
        BlendMode::Lighten => "lighten",
        BlendMode::Screen => "screen",
        BlendMode::ColorDodge => "color_dodge",
        BlendMode::LinearDodge => "linear_dodge",
        BlendMode::LighterColor => "lighter_color",
        BlendMode::Overlay => "overlay",
        BlendMode::SoftLight => "soft_light",
        BlendMode::HardLight => "hard_light",
        BlendMode::VividLight => "vivid_light",
        BlendMode::LinearLight => "linear_light",
        BlendMode::PinLight => "pin_light",
        BlendMode::HardMix => "hard_mix",
        BlendMode::Difference => "difference",
        BlendMode::Exclusion => "exclusion",
        BlendMode::Subtract => "subtract",
        BlendMode::Divide => "divide",
        BlendMode::Hue => "hue",
        BlendMode::Saturation => "saturation",
        BlendMode::Color => "color",
        BlendMode::Luminosity => "luminosity",
        BlendMode::LinearHeight => "linear_height",
        BlendMode::Height => "height",
        BlendMode::Subtraction => "subtraction",
    }
}

fn blend_mode_from_str(text: &str) -> Option<BlendMode> {
    match text {
        "pass_through" => Some(BlendMode::PassThrough),
        "normal" => Some(BlendMode::Normal),
        "dissolve" => Some(BlendMode::Dissolve),
        "darken" => Some(BlendMode::Darken),
        "multiply" => Some(BlendMode::Multiply),
        "color_burn" => Some(BlendMode::ColorBurn),
        "linear_burn" => Some(BlendMode::LinearBurn),
        "darker_color" => Some(BlendMode::DarkerColor),
        "lighten" => Some(BlendMode::Lighten),
        "screen" => Some(BlendMode::Screen),
        "color_dodge" => Some(BlendMode::ColorDodge),
        "linear_dodge" => Some(BlendMode::LinearDodge),
        "lighter_color" => Some(BlendMode::LighterColor),
        "overlay" => Some(BlendMode::Overlay),
        "soft_light" => Some(BlendMode::SoftLight),
        "hard_light" => Some(BlendMode::HardLight),
        "vivid_light" => Some(BlendMode::VividLight),
        "linear_light" => Some(BlendMode::LinearLight),
        "pin_light" => Some(BlendMode::PinLight),
        "hard_mix" => Some(BlendMode::HardMix),
        "difference" => Some(BlendMode::Difference),
        "exclusion" => Some(BlendMode::Exclusion),
        "subtract" => Some(BlendMode::Subtract),
        "divide" => Some(BlendMode::Divide),
        "hue" => Some(BlendMode::Hue),
        "saturation" => Some(BlendMode::Saturation),
        "color" => Some(BlendMode::Color),
        "luminosity" => Some(BlendMode::Luminosity),
        "linear_height" => Some(BlendMode::LinearHeight),
        "height" => Some(BlendMode::Height),
        "subtraction" => Some(BlendMode::Subtraction),
        _ => None,
    }
}

fn glow_source_str(source: GlowSource) -> &'static str {
    match source {
        GlowSource::Edge => "edge",
        GlowSource::Center => "center",
    }
}

fn glow_source_from_str(text: &str) -> Option<GlowSource> {
    match text {
        "edge" => Some(GlowSource::Edge),
        "center" => Some(GlowSource::Center),
        _ => None,
    }
}

fn glow_technique_str(technique: GlowTechnique) -> &'static str {
    match technique {
        GlowTechnique::Softer => "softer",
        GlowTechnique::Precise => "precise",
    }
}

fn glow_technique_from_str(text: &str) -> Option<GlowTechnique> {
    match text {
        "softer" => Some(GlowTechnique::Softer),
        "precise" => Some(GlowTechnique::Precise),
        _ => None,
    }
}

fn bevel_style_str(style: BevelStyle) -> &'static str {
    match style {
        BevelStyle::OuterBevel => "outer_bevel",
        BevelStyle::InnerBevel => "inner_bevel",
        BevelStyle::Emboss => "emboss",
        BevelStyle::PillowEmboss => "pillow_emboss",
        BevelStyle::StrokeEmboss => "stroke_emboss",
    }
}

fn bevel_style_from_str(text: &str) -> Option<BevelStyle> {
    match text {
        "outer_bevel" => Some(BevelStyle::OuterBevel),
        "inner_bevel" => Some(BevelStyle::InnerBevel),
        "emboss" => Some(BevelStyle::Emboss),
        "pillow_emboss" => Some(BevelStyle::PillowEmboss),
        "stroke_emboss" => Some(BevelStyle::StrokeEmboss),
        _ => None,
    }
}

fn bevel_technique_str(technique: BevelTechnique) -> &'static str {
    match technique {
        BevelTechnique::Smooth => "smooth",
        BevelTechnique::ChiselHard => "chisel_hard",
        BevelTechnique::ChiselSoft => "chisel_soft",
    }
}

fn bevel_technique_from_str(text: &str) -> Option<BevelTechnique> {
    match text {
        "smooth" => Some(BevelTechnique::Smooth),
        "chisel_hard" => Some(BevelTechnique::ChiselHard),
        "chisel_soft" => Some(BevelTechnique::ChiselSoft),
        _ => None,
    }
}

fn bevel_direction_str(direction: BevelDirection) -> &'static str {
    match direction {
        BevelDirection::Up => "up",
        BevelDirection::Down => "down",
    }
}

fn bevel_direction_from_str(text: &str) -> Option<BevelDirection> {
    match text {
        "up" => Some(BevelDirection::Up),
        "down" => Some(BevelDirection::Down),
        _ => None,
    }
}

fn gradient_style_str(style: GradientStyle) -> &'static str {
    match style {
        GradientStyle::Linear => "linear",
        GradientStyle::Radial => "radial",
        GradientStyle::Angle => "angle",
        GradientStyle::Reflected => "reflected",
        GradientStyle::Diamond => "diamond",
    }
}

fn gradient_style_from_str(text: &str) -> Option<GradientStyle> {
    match text {
        "linear" => Some(GradientStyle::Linear),
        "radial" => Some(GradientStyle::Radial),
        "angle" => Some(GradientStyle::Angle),
        "reflected" => Some(GradientStyle::Reflected),
        "diamond" => Some(GradientStyle::Diamond),
        _ => None,
    }
}

fn gradient_color_model_str(model: GradientColorModel) -> &'static str {
    match model {
        GradientColorModel::Rgb => "rgb",
        GradientColorModel::Hsb => "hsb",
        GradientColorModel::Lab => "lab",
        GradientColorModel::Hsl => "hsl",
    }
}

fn gradient_color_model_from_str(text: &str) -> Option<GradientColorModel> {
    match text {
        "rgb" => Some(GradientColorModel::Rgb),
        "hsb" => Some(GradientColorModel::Hsb),
        "lab" => Some(GradientColorModel::Lab),
        "hsl" => Some(GradientColorModel::Hsl),
        _ => None,
    }
}

fn stroke_position_str(position: StrokePosition) -> &'static str {
    match position {
        StrokePosition::Inside => "inside",
        StrokePosition::Center => "center",
        StrokePosition::Outside => "outside",
    }
}

fn stroke_position_from_str(text: &str) -> Option<StrokePosition> {
    match text {
        "inside" => Some(StrokePosition::Inside),
        "center" => Some(StrokePosition::Center),
        "outside" => Some(StrokePosition::Outside),
        _ => None,
    }
}

fn stroke_fill_type_str(fill_type: StrokeFillType) -> &'static str {
    match fill_type {
        StrokeFillType::Color => "color",
        StrokeFillType::Gradient => "gradient",
        StrokeFillType::Pattern => "pattern",
    }
}

fn stroke_fill_type_from_str(text: &str) -> Option<StrokeFillType> {
    match text {
        "color" => Some(StrokeFillType::Color),
        "gradient" => Some(StrokeFillType::Gradient),
        "pattern" => Some(StrokeFillType::Pattern),
        _ => None,
    }
}

fn interpolation_method_str(method: InterpolationMethod) -> &'static str {
    match method {
        InterpolationMethod::Classic => "classic",
        InterpolationMethod::Perceptual => "perceptual",
        InterpolationMethod::Linear => "linear",
        InterpolationMethod::Smooth => "smooth",
    }
}

fn interpolation_method_from_str(text: &str) -> Option<InterpolationMethod> {
    match text {
        "classic" => Some(InterpolationMethod::Classic),
        "perceptual" => Some(InterpolationMethod::Perceptual),
        "linear" => Some(InterpolationMethod::Linear),
        "smooth" => Some(InterpolationMethod::Smooth),
        _ => None,
    }
}

fn units_to_data(units: &UnitsValue) -> DataValue {
    let mut map = Map::new();
    put(
        &mut map,
        "units",
        DataValue::String(units_str(units.units).to_owned()),
    );
    put_f64(&mut map, "value", Some(units.value));
    DataValue::Object(map)
}

fn units_from_data(value: &DataValue) -> Option<UnitsValue> {
    let map = map_of(value)?;
    let units = units_from_str(str_at(map, "units")?)?;
    Some(UnitsValue {
        units,
        value: num_at(map, "value").unwrap_or(0.0),
    })
}

fn point_to_data(point: &PointF) -> DataValue {
    let mut map = Map::new();
    put_f64(&mut map, "x", Some(point.x));
    put_f64(&mut map, "y", Some(point.y));
    DataValue::Object(map)
}

fn point_from_data(value: &DataValue) -> Option<PointF> {
    let map = map_of(value)?;
    Some(PointF {
        x: num_at(map, "x").unwrap_or(0.0),
        y: num_at(map, "y").unwrap_or(0.0),
    })
}

fn color_to_data(color: &Color) -> DataValue {
    let mut map = Map::new();
    match *color {
        Color::Rgba(c) => {
            put(&mut map, "type", DataValue::String(String::from("rgba")));
            put_f64(&mut map, "r", Some(c.r));
            put_f64(&mut map, "g", Some(c.g));
            put_f64(&mut map, "b", Some(c.b));
            put_f64(&mut map, "a", Some(c.a));
        }
        Color::Rgb(c) => {
            put(&mut map, "type", DataValue::String(String::from("rgb")));
            put_f64(&mut map, "r", Some(c.r));
            put_f64(&mut map, "g", Some(c.g));
            put_f64(&mut map, "b", Some(c.b));
        }
        Color::Frgb(c) => {
            put(&mut map, "type", DataValue::String(String::from("frgb")));
            put_f64(&mut map, "fr", Some(c.fr));
            put_f64(&mut map, "fg", Some(c.fg));
            put_f64(&mut map, "fb", Some(c.fb));
        }
        Color::Hsb(c) => {
            put(&mut map, "type", DataValue::String(String::from("hsb")));
            put_f64(&mut map, "h", Some(c.h));
            put_f64(&mut map, "s", Some(c.s));
            put_f64(&mut map, "b", Some(c.b));
        }
        Color::Cmyk(c) => {
            put(&mut map, "type", DataValue::String(String::from("cmyk")));
            put_f64(&mut map, "c", Some(c.c));
            put_f64(&mut map, "m", Some(c.m));
            put_f64(&mut map, "y", Some(c.y));
            put_f64(&mut map, "k", Some(c.k));
        }
        Color::Lab(c) => {
            put(&mut map, "type", DataValue::String(String::from("lab")));
            put_f64(&mut map, "l", Some(c.l));
            put_f64(&mut map, "a", Some(c.a));
            put_f64(&mut map, "b", Some(c.b));
        }
        Color::Grayscale(c) => {
            put(
                &mut map,
                "type",
                DataValue::String(String::from("grayscale")),
            );
            put_f64(&mut map, "k", Some(c.k));
        }
    }
    DataValue::Object(map)
}

fn color_from_data(value: &DataValue) -> Option<Color> {
    let map = map_of(value)?;
    match str_at(map, "type")? {
        "rgba" => Some(Color::Rgba(ag_psd::psd::Rgba {
            r: num_at(map, "r").unwrap_or(0.0),
            g: num_at(map, "g").unwrap_or(0.0),
            b: num_at(map, "b").unwrap_or(0.0),
            a: num_at(map, "a").unwrap_or(0.0),
        })),
        "rgb" => Some(Color::Rgb(ag_psd::psd::Rgb {
            r: num_at(map, "r").unwrap_or(0.0),
            g: num_at(map, "g").unwrap_or(0.0),
            b: num_at(map, "b").unwrap_or(0.0),
        })),
        "frgb" => Some(Color::Frgb(ag_psd::psd::Frgb {
            fr: num_at(map, "fr").unwrap_or(0.0),
            fg: num_at(map, "fg").unwrap_or(0.0),
            fb: num_at(map, "fb").unwrap_or(0.0),
        })),
        "hsb" => Some(Color::Hsb(ag_psd::psd::Hsb {
            h: num_at(map, "h").unwrap_or(0.0),
            s: num_at(map, "s").unwrap_or(0.0),
            b: num_at(map, "b").unwrap_or(0.0),
        })),
        "cmyk" => Some(Color::Cmyk(ag_psd::psd::Cmyk {
            c: num_at(map, "c").unwrap_or(0.0),
            m: num_at(map, "m").unwrap_or(0.0),
            y: num_at(map, "y").unwrap_or(0.0),
            k: num_at(map, "k").unwrap_or(0.0),
        })),
        "lab" => Some(Color::Lab(ag_psd::psd::Lab {
            l: num_at(map, "l").unwrap_or(0.0),
            a: num_at(map, "a").unwrap_or(0.0),
            b: num_at(map, "b").unwrap_or(0.0),
        })),
        "grayscale" => Some(Color::Grayscale(ag_psd::psd::Grayscale {
            k: num_at(map, "k").unwrap_or(0.0),
        })),
        _ => None,
    }
}

fn contour_to_data(contour: &EffectContour) -> DataValue {
    let mut map = Map::new();
    put(&mut map, "name", DataValue::String(contour.name.clone()));
    put(
        &mut map,
        "curve",
        DataValue::Array(contour.curve.iter().map(point_to_data).collect()),
    );
    DataValue::Object(map)
}

fn contour_from_data(value: &DataValue) -> Option<EffectContour> {
    let map = map_of(value)?;
    let curve = array_at(map, "curve")
        .map(|items| items.iter().filter_map(point_from_data).collect())
        .unwrap_or_default();
    Some(EffectContour {
        name: str_at(map, "name").unwrap_or_default().to_owned(),
        curve,
    })
}

fn pattern_to_data(pattern: &EffectPattern) -> DataValue {
    let mut map = Map::new();
    put(&mut map, "name", DataValue::String(pattern.name.clone()));
    put(&mut map, "id", DataValue::String(pattern.id.clone()));
    DataValue::Object(map)
}

fn pattern_from_data(value: &DataValue) -> Option<EffectPattern> {
    let map = map_of(value)?;
    Some(EffectPattern {
        name: str_at(map, "name").unwrap_or_default().to_owned(),
        id: str_at(map, "id").unwrap_or_default().to_owned(),
    })
}

fn color_stop_to_data(stop: &ColorStop) -> DataValue {
    let mut map = Map::new();
    put(&mut map, "color", color_to_data(&stop.color));
    put_f64(&mut map, "location", Some(stop.location));
    put_f64(&mut map, "midpoint", Some(stop.midpoint));
    DataValue::Object(map)
}

fn color_stop_from_data(value: &DataValue) -> Option<ColorStop> {
    let map = map_of(value)?;
    let color = color_from_data(map.get("color")?)?;
    Some(ColorStop {
        color,
        location: num_at(map, "location").unwrap_or(0.0),
        midpoint: num_at(map, "midpoint").unwrap_or(0.0),
    })
}

fn opacity_stop_to_data(stop: &OpacityStop) -> DataValue {
    let mut map = Map::new();
    put_f64(&mut map, "opacity", Some(stop.opacity));
    put_f64(&mut map, "location", Some(stop.location));
    put_f64(&mut map, "midpoint", Some(stop.midpoint));
    DataValue::Object(map)
}

fn opacity_stop_from_data(value: &DataValue) -> Option<OpacityStop> {
    let map = map_of(value)?;
    Some(OpacityStop {
        opacity: num_at(map, "opacity").unwrap_or(0.0),
        location: num_at(map, "location").unwrap_or(0.0),
        midpoint: num_at(map, "midpoint").unwrap_or(0.0),
    })
}

fn finite_numbers(value: &DataValue) -> Vec<f64> {
    if let DataValue::Array(items) = value {
        items
            .iter()
            .filter_map(|item| {
                if let DataValue::Number(number) = item {
                    if number.is_finite() {
                        return Some(*number);
                    }
                }
                None
            })
            .collect()
    } else {
        Vec::new()
    }
}

fn gradient_to_data(gradient: &EffectGradient) -> DataValue {
    let mut map = Map::new();
    match gradient {
        EffectGradient::Solid(solid) => {
            put(&mut map, "kind", DataValue::String(String::from("solid")));
            put(&mut map, "name", DataValue::String(solid.name.clone()));
            put_f64(&mut map, "smoothness", solid.smoothness);
            put(
                &mut map,
                "color_stops",
                DataValue::Array(solid.color_stops.iter().map(color_stop_to_data).collect()),
            );
            put(
                &mut map,
                "opacity_stops",
                DataValue::Array(
                    solid
                        .opacity_stops
                        .iter()
                        .map(opacity_stop_to_data)
                        .collect(),
                ),
            );
        }
        EffectGradient::Noise(noise) => {
            put(&mut map, "kind", DataValue::String(String::from("noise")));
            put(&mut map, "name", DataValue::String(noise.name.clone()));
            put_f64(&mut map, "roughness", noise.roughness);
            put_enum(
                &mut map,
                "color_model",
                noise.color_model,
                gradient_color_model_str,
            );
            put_f64(&mut map, "random_seed", noise.random_seed);
            put_bool(&mut map, "restrict_colors", noise.restrict_colors);
            put_bool(&mut map, "add_transparency", noise.add_transparency);
            put(
                &mut map,
                "min",
                DataValue::Array(
                    noise
                        .min
                        .iter()
                        .copied()
                        .filter(|value| value.is_finite())
                        .map(DataValue::Number)
                        .collect(),
                ),
            );
            put(
                &mut map,
                "max",
                DataValue::Array(
                    noise
                        .max
                        .iter()
                        .copied()
                        .filter(|value| value.is_finite())
                        .map(DataValue::Number)
                        .collect(),
                ),
            );
        }
    }
    DataValue::Object(map)
}

fn gradient_from_data(value: &DataValue) -> Option<EffectGradient> {
    let map = map_of(value)?;
    match str_at(map, "kind")? {
        "solid" => {
            let color_stops = array_at(map, "color_stops")
                .map(|items| items.iter().filter_map(color_stop_from_data).collect())
                .unwrap_or_default();
            let opacity_stops = array_at(map, "opacity_stops")
                .map(|items| items.iter().filter_map(opacity_stop_from_data).collect())
                .unwrap_or_default();
            Some(EffectGradient::Solid(EffectSolidGradient {
                name: str_at(map, "name").unwrap_or_default().to_owned(),
                smoothness: num_at(map, "smoothness"),
                color_stops,
                opacity_stops,
            }))
        }
        "noise" => {
            let min = map.get("min").map(finite_numbers).unwrap_or_default();
            let max = map.get("max").map(finite_numbers).unwrap_or_default();
            Some(EffectGradient::Noise(EffectNoiseGradient {
                name: str_at(map, "name").unwrap_or_default().to_owned(),
                roughness: num_at(map, "roughness"),
                color_model: enum_at(map, "color_model", gradient_color_model_from_str),
                random_seed: num_at(map, "random_seed"),
                restrict_colors: bool_at(map, "restrict_colors"),
                add_transparency: bool_at(map, "add_transparency"),
                min,
                max,
            }))
        }
        _ => None,
    }
}

fn extra_gradient_to_data(extra: &ExtraGradientInfo) -> DataValue {
    let mut map = Map::new();
    put_enum(&mut map, "style", extra.style, gradient_style_str);
    put_f64(&mut map, "scale", extra.scale);
    put_f64(&mut map, "angle", extra.angle);
    put_bool(&mut map, "dither", extra.dither);
    put_enum(
        &mut map,
        "interpolation_method",
        extra.interpolation_method,
        interpolation_method_str,
    );
    put_bool(&mut map, "reverse", extra.reverse);
    put_bool(&mut map, "align", extra.align);
    if let Some(offset) = &extra.offset {
        put(&mut map, "offset", point_to_data(offset));
    }
    DataValue::Object(map)
}

fn extra_gradient_from_data(map: &Map) -> ExtraGradientInfo {
    ExtraGradientInfo {
        style: enum_at(map, "style", gradient_style_from_str),
        scale: num_at(map, "scale"),
        angle: num_at(map, "angle"),
        dither: bool_at(map, "dither"),
        interpolation_method: enum_at(map, "interpolation_method", interpolation_method_from_str),
        reverse: bool_at(map, "reverse"),
        align: bool_at(map, "align"),
        offset: map.get("offset").and_then(point_from_data),
    }
}

fn gradient_with_extra_to_data(gradient: &GradientWithExtra) -> DataValue {
    let mut map = Map::new();
    put(&mut map, "gradient", gradient_to_data(&gradient.gradient));
    put(&mut map, "extra", extra_gradient_to_data(&gradient.extra));
    DataValue::Object(map)
}

fn gradient_with_extra_from_data(value: &DataValue) -> Option<GradientWithExtra> {
    let map = map_of(value)?;
    let gradient = gradient_from_data(map.get("gradient")?)?;
    let extra = map
        .get("extra")
        .and_then(map_of)
        .map(extra_gradient_from_data)
        .unwrap_or_default();
    Some(GradientWithExtra { gradient, extra })
}

fn shadow_to_data(shadow: &LayerEffectShadow) -> DataValue {
    let mut map = Map::new();
    put_bool(&mut map, "present", shadow.present);
    put_bool(&mut map, "show_in_dialog", shadow.show_in_dialog);
    put_bool(&mut map, "enabled", shadow.enabled);
    if let Some(size) = &shadow.size {
        put(&mut map, "size", units_to_data(size));
    }
    put_f64(&mut map, "angle", shadow.angle);
    if let Some(distance) = &shadow.distance {
        put(&mut map, "distance", units_to_data(distance));
    }
    if let Some(color) = &shadow.color {
        put(&mut map, "color", color_to_data(color));
    }
    put_enum(&mut map, "blend_mode", shadow.blend_mode, blend_mode_str);
    put_f64(&mut map, "opacity", shadow.opacity);
    put_bool(&mut map, "use_global_light", shadow.use_global_light);
    put_bool(&mut map, "antialiased", shadow.antialiased);
    if let Some(contour) = &shadow.contour {
        put(&mut map, "contour", contour_to_data(contour));
    }
    if let Some(choke) = &shadow.choke {
        put(&mut map, "choke", units_to_data(choke));
    }
    put_bool(&mut map, "layer_conceals", shadow.layer_conceals);
    DataValue::Object(map)
}

fn shadow_from_data(value: &DataValue) -> Option<LayerEffectShadow> {
    let map = map_of(value)?;
    Some(LayerEffectShadow {
        present: bool_at(map, "present"),
        show_in_dialog: bool_at(map, "show_in_dialog"),
        enabled: bool_at(map, "enabled"),
        size: map.get("size").and_then(units_from_data),
        angle: num_at(map, "angle"),
        distance: map.get("distance").and_then(units_from_data),
        color: map.get("color").and_then(color_from_data),
        blend_mode: enum_at(map, "blend_mode", blend_mode_from_str),
        opacity: num_at(map, "opacity"),
        use_global_light: bool_at(map, "use_global_light"),
        antialiased: bool_at(map, "antialiased"),
        contour: map.get("contour").and_then(contour_from_data),
        choke: map.get("choke").and_then(units_from_data),
        layer_conceals: bool_at(map, "layer_conceals"),
    })
}

fn outer_glow_to_data(glow: &LayerEffectsOuterGlow) -> DataValue {
    let mut map = Map::new();
    put_bool(&mut map, "present", glow.present);
    put_bool(&mut map, "show_in_dialog", glow.show_in_dialog);
    put_bool(&mut map, "enabled", glow.enabled);
    if let Some(size) = &glow.size {
        put(&mut map, "size", units_to_data(size));
    }
    if let Some(color) = &glow.color {
        put(&mut map, "color", color_to_data(color));
    }
    put_enum(&mut map, "blend_mode", glow.blend_mode, blend_mode_str);
    put_f64(&mut map, "opacity", glow.opacity);
    put_enum(&mut map, "source", glow.source, glow_source_str);
    put_bool(&mut map, "antialiased", glow.antialiased);
    put_f64(&mut map, "noise", glow.noise);
    put_f64(&mut map, "range", glow.range);
    if let Some(choke) = &glow.choke {
        put(&mut map, "choke", units_to_data(choke));
    }
    put_f64(&mut map, "jitter", glow.jitter);
    if let Some(contour) = &glow.contour {
        put(&mut map, "contour", contour_to_data(contour));
    }
    DataValue::Object(map)
}

fn outer_glow_from_data(value: &DataValue) -> Option<LayerEffectsOuterGlow> {
    let map = map_of(value)?;
    Some(LayerEffectsOuterGlow {
        present: bool_at(map, "present"),
        show_in_dialog: bool_at(map, "show_in_dialog"),
        enabled: bool_at(map, "enabled"),
        size: map.get("size").and_then(units_from_data),
        color: map.get("color").and_then(color_from_data),
        blend_mode: enum_at(map, "blend_mode", blend_mode_from_str),
        opacity: num_at(map, "opacity"),
        source: enum_at(map, "source", glow_source_from_str),
        antialiased: bool_at(map, "antialiased"),
        noise: num_at(map, "noise"),
        range: num_at(map, "range"),
        choke: map.get("choke").and_then(units_from_data),
        jitter: num_at(map, "jitter"),
        contour: map.get("contour").and_then(contour_from_data),
    })
}

fn inner_glow_to_data(glow: &LayerEffectInnerGlow) -> DataValue {
    let mut map = Map::new();
    put_bool(&mut map, "present", glow.present);
    put_bool(&mut map, "show_in_dialog", glow.show_in_dialog);
    put_bool(&mut map, "enabled", glow.enabled);
    if let Some(size) = &glow.size {
        put(&mut map, "size", units_to_data(size));
    }
    if let Some(color) = &glow.color {
        put(&mut map, "color", color_to_data(color));
    }
    put_enum(&mut map, "blend_mode", glow.blend_mode, blend_mode_str);
    put_f64(&mut map, "opacity", glow.opacity);
    put_enum(&mut map, "source", glow.source, glow_source_str);
    put_enum(&mut map, "technique", glow.technique, glow_technique_str);
    put_bool(&mut map, "antialiased", glow.antialiased);
    put_f64(&mut map, "noise", glow.noise);
    put_f64(&mut map, "range", glow.range);
    if let Some(choke) = &glow.choke {
        put(&mut map, "choke", units_to_data(choke));
    }
    put_f64(&mut map, "jitter", glow.jitter);
    if let Some(contour) = &glow.contour {
        put(&mut map, "contour", contour_to_data(contour));
    }
    DataValue::Object(map)
}

fn inner_glow_from_data(value: &DataValue) -> Option<LayerEffectInnerGlow> {
    let map = map_of(value)?;
    Some(LayerEffectInnerGlow {
        present: bool_at(map, "present"),
        show_in_dialog: bool_at(map, "show_in_dialog"),
        enabled: bool_at(map, "enabled"),
        size: map.get("size").and_then(units_from_data),
        color: map.get("color").and_then(color_from_data),
        blend_mode: enum_at(map, "blend_mode", blend_mode_from_str),
        opacity: num_at(map, "opacity"),
        source: enum_at(map, "source", glow_source_from_str),
        technique: enum_at(map, "technique", glow_technique_from_str),
        antialiased: bool_at(map, "antialiased"),
        noise: num_at(map, "noise"),
        range: num_at(map, "range"),
        choke: map.get("choke").and_then(units_from_data),
        jitter: num_at(map, "jitter"),
        contour: map.get("contour").and_then(contour_from_data),
    })
}

fn bevel_to_data(bevel: &LayerEffectBevel) -> DataValue {
    let mut map = Map::new();
    put_bool(&mut map, "present", bevel.present);
    put_bool(&mut map, "show_in_dialog", bevel.show_in_dialog);
    put_bool(&mut map, "enabled", bevel.enabled);
    if let Some(size) = &bevel.size {
        put(&mut map, "size", units_to_data(size));
    }
    put_f64(&mut map, "angle", bevel.angle);
    put_f64(&mut map, "strength", bevel.strength);
    put_enum(
        &mut map,
        "highlight_blend_mode",
        bevel.highlight_blend_mode,
        blend_mode_str,
    );
    put_enum(
        &mut map,
        "shadow_blend_mode",
        bevel.shadow_blend_mode,
        blend_mode_str,
    );
    if let Some(color) = &bevel.highlight_color {
        put(&mut map, "highlight_color", color_to_data(color));
    }
    if let Some(color) = &bevel.shadow_color {
        put(&mut map, "shadow_color", color_to_data(color));
    }
    put_enum(&mut map, "style", bevel.style, bevel_style_str);
    put_f64(&mut map, "highlight_opacity", bevel.highlight_opacity);
    put_f64(&mut map, "shadow_opacity", bevel.shadow_opacity);
    if let Some(soften) = &bevel.soften {
        put(&mut map, "soften", units_to_data(soften));
    }
    put_bool(&mut map, "use_global_light", bevel.use_global_light);
    put_f64(&mut map, "altitude", bevel.altitude);
    put_enum(&mut map, "technique", bevel.technique, bevel_technique_str);
    put_enum(&mut map, "direction", bevel.direction, bevel_direction_str);
    put_bool(&mut map, "use_texture", bevel.use_texture);
    put_bool(&mut map, "use_shape", bevel.use_shape);
    put_bool(&mut map, "antialias_gloss", bevel.antialias_gloss);
    if let Some(contour) = &bevel.contour {
        put(&mut map, "contour", contour_to_data(contour));
    }
    DataValue::Object(map)
}

fn bevel_from_data(value: &DataValue) -> Option<LayerEffectBevel> {
    let map = map_of(value)?;
    Some(LayerEffectBevel {
        present: bool_at(map, "present"),
        show_in_dialog: bool_at(map, "show_in_dialog"),
        enabled: bool_at(map, "enabled"),
        size: map.get("size").and_then(units_from_data),
        angle: num_at(map, "angle"),
        strength: num_at(map, "strength"),
        highlight_blend_mode: enum_at(map, "highlight_blend_mode", blend_mode_from_str),
        shadow_blend_mode: enum_at(map, "shadow_blend_mode", blend_mode_from_str),
        highlight_color: map.get("highlight_color").and_then(color_from_data),
        shadow_color: map.get("shadow_color").and_then(color_from_data),
        style: enum_at(map, "style", bevel_style_from_str),
        highlight_opacity: num_at(map, "highlight_opacity"),
        shadow_opacity: num_at(map, "shadow_opacity"),
        soften: map.get("soften").and_then(units_from_data),
        use_global_light: bool_at(map, "use_global_light"),
        altitude: num_at(map, "altitude"),
        technique: enum_at(map, "technique", bevel_technique_from_str),
        direction: enum_at(map, "direction", bevel_direction_from_str),
        use_texture: bool_at(map, "use_texture"),
        use_shape: bool_at(map, "use_shape"),
        antialias_gloss: bool_at(map, "antialias_gloss"),
        contour: map.get("contour").and_then(contour_from_data),
    })
}

fn solid_fill_to_data(fill: &LayerEffectSolidFill) -> DataValue {
    let mut map = Map::new();
    put_bool(&mut map, "present", fill.present);
    put_bool(&mut map, "show_in_dialog", fill.show_in_dialog);
    put_bool(&mut map, "enabled", fill.enabled);
    put_enum(&mut map, "blend_mode", fill.blend_mode, blend_mode_str);
    if let Some(color) = &fill.color {
        put(&mut map, "color", color_to_data(color));
    }
    put_f64(&mut map, "opacity", fill.opacity);
    DataValue::Object(map)
}

fn solid_fill_from_data(value: &DataValue) -> Option<LayerEffectSolidFill> {
    let map = map_of(value)?;
    Some(LayerEffectSolidFill {
        present: bool_at(map, "present"),
        show_in_dialog: bool_at(map, "show_in_dialog"),
        enabled: bool_at(map, "enabled"),
        blend_mode: enum_at(map, "blend_mode", blend_mode_from_str),
        color: map.get("color").and_then(color_from_data),
        opacity: num_at(map, "opacity"),
    })
}

fn stroke_to_data(stroke: &LayerEffectStroke) -> DataValue {
    let mut map = Map::new();
    put_bool(&mut map, "present", stroke.present);
    put_bool(&mut map, "show_in_dialog", stroke.show_in_dialog);
    put_bool(&mut map, "enabled", stroke.enabled);
    put_bool(&mut map, "overprint", stroke.overprint);
    if let Some(size) = &stroke.size {
        put(&mut map, "size", units_to_data(size));
    }
    put_enum(&mut map, "position", stroke.position, stroke_position_str);
    put_enum(
        &mut map,
        "fill_type",
        stroke.fill_type,
        stroke_fill_type_str,
    );
    put_enum(&mut map, "blend_mode", stroke.blend_mode, blend_mode_str);
    put_f64(&mut map, "opacity", stroke.opacity);
    if let Some(color) = &stroke.color {
        put(&mut map, "color", color_to_data(color));
    }
    if let Some(gradient) = &stroke.gradient {
        put(&mut map, "gradient", gradient_with_extra_to_data(gradient));
    }
    if let Some(pattern) = &stroke.pattern {
        put(&mut map, "pattern", pattern_to_data(pattern));
    }
    DataValue::Object(map)
}

fn stroke_from_data(value: &DataValue) -> Option<LayerEffectStroke> {
    let map = map_of(value)?;
    Some(LayerEffectStroke {
        present: bool_at(map, "present"),
        show_in_dialog: bool_at(map, "show_in_dialog"),
        enabled: bool_at(map, "enabled"),
        overprint: bool_at(map, "overprint"),
        size: map.get("size").and_then(units_from_data),
        position: enum_at(map, "position", stroke_position_from_str),
        fill_type: enum_at(map, "fill_type", stroke_fill_type_from_str),
        blend_mode: enum_at(map, "blend_mode", blend_mode_from_str),
        opacity: num_at(map, "opacity"),
        color: map.get("color").and_then(color_from_data),
        gradient: map.get("gradient").and_then(gradient_with_extra_from_data),
        pattern: map.get("pattern").and_then(pattern_from_data),
    })
}

fn satin_to_data(satin: &LayerEffectSatin) -> DataValue {
    let mut map = Map::new();
    put_bool(&mut map, "present", satin.present);
    put_bool(&mut map, "show_in_dialog", satin.show_in_dialog);
    put_bool(&mut map, "enabled", satin.enabled);
    if let Some(size) = &satin.size {
        put(&mut map, "size", units_to_data(size));
    }
    put_enum(&mut map, "blend_mode", satin.blend_mode, blend_mode_str);
    if let Some(color) = &satin.color {
        put(&mut map, "color", color_to_data(color));
    }
    put_bool(&mut map, "antialiased", satin.antialiased);
    put_f64(&mut map, "opacity", satin.opacity);
    if let Some(distance) = &satin.distance {
        put(&mut map, "distance", units_to_data(distance));
    }
    put_bool(&mut map, "invert", satin.invert);
    put_f64(&mut map, "angle", satin.angle);
    if let Some(contour) = &satin.contour {
        put(&mut map, "contour", contour_to_data(contour));
    }
    DataValue::Object(map)
}

fn satin_from_data(value: &DataValue) -> Option<LayerEffectSatin> {
    let map = map_of(value)?;
    Some(LayerEffectSatin {
        present: bool_at(map, "present"),
        show_in_dialog: bool_at(map, "show_in_dialog"),
        enabled: bool_at(map, "enabled"),
        size: map.get("size").and_then(units_from_data),
        blend_mode: enum_at(map, "blend_mode", blend_mode_from_str),
        color: map.get("color").and_then(color_from_data),
        antialiased: bool_at(map, "antialiased"),
        opacity: num_at(map, "opacity"),
        distance: map.get("distance").and_then(units_from_data),
        invert: bool_at(map, "invert"),
        angle: num_at(map, "angle"),
        contour: map.get("contour").and_then(contour_from_data),
    })
}

fn pattern_overlay_to_data(overlay: &LayerEffectPatternOverlay) -> DataValue {
    let mut map = Map::new();
    put_bool(&mut map, "present", overlay.present);
    put_bool(&mut map, "show_in_dialog", overlay.show_in_dialog);
    put_bool(&mut map, "enabled", overlay.enabled);
    put_enum(&mut map, "blend_mode", overlay.blend_mode, blend_mode_str);
    put_f64(&mut map, "opacity", overlay.opacity);
    put_f64(&mut map, "scale", overlay.scale);
    if let Some(pattern) = &overlay.pattern {
        put(&mut map, "pattern", pattern_to_data(pattern));
    }
    if let Some(phase) = &overlay.phase {
        put(&mut map, "phase", point_to_data(phase));
    }
    put_bool(&mut map, "align", overlay.align);
    DataValue::Object(map)
}

fn pattern_overlay_from_data(value: &DataValue) -> Option<LayerEffectPatternOverlay> {
    let map = map_of(value)?;
    Some(LayerEffectPatternOverlay {
        present: bool_at(map, "present"),
        show_in_dialog: bool_at(map, "show_in_dialog"),
        enabled: bool_at(map, "enabled"),
        blend_mode: enum_at(map, "blend_mode", blend_mode_from_str),
        opacity: num_at(map, "opacity"),
        scale: num_at(map, "scale"),
        pattern: map.get("pattern").and_then(pattern_from_data),
        phase: map.get("phase").and_then(point_from_data),
        align: bool_at(map, "align"),
    })
}

fn gradient_overlay_to_data(overlay: &LayerEffectGradientOverlay) -> DataValue {
    let mut map = Map::new();
    put_str(&mut map, "blend_mode", overlay.blend_mode.as_deref());
    put_bool(&mut map, "present", overlay.present);
    put_bool(&mut map, "show_in_dialog", overlay.show_in_dialog);
    put_bool(&mut map, "enabled", overlay.enabled);
    put_f64(&mut map, "opacity", overlay.opacity);
    put_bool(&mut map, "align", overlay.align);
    put_f64(&mut map, "scale", overlay.scale);
    put_bool(&mut map, "dither", overlay.dither);
    put_bool(&mut map, "reverse", overlay.reverse);
    put_enum(
        &mut map,
        "gradient_type",
        overlay.gradient_type,
        gradient_style_str,
    );
    if let Some(offset) = &overlay.offset {
        put(&mut map, "offset", point_to_data(offset));
    }
    if let Some(gradient) = &overlay.gradient {
        put(&mut map, "gradient", gradient_to_data(gradient));
    }
    put_enum(
        &mut map,
        "interpolation_method",
        overlay.interpolation_method,
        interpolation_method_str,
    );
    put_f64(&mut map, "angle", overlay.angle);
    DataValue::Object(map)
}

fn gradient_overlay_from_data(value: &DataValue) -> Option<LayerEffectGradientOverlay> {
    let map = map_of(value)?;
    Some(LayerEffectGradientOverlay {
        blend_mode: str_at(map, "blend_mode").map(str::to_owned),
        present: bool_at(map, "present"),
        show_in_dialog: bool_at(map, "show_in_dialog"),
        enabled: bool_at(map, "enabled"),
        opacity: num_at(map, "opacity"),
        align: bool_at(map, "align"),
        scale: num_at(map, "scale"),
        dither: bool_at(map, "dither"),
        reverse: bool_at(map, "reverse"),
        gradient_type: enum_at(map, "gradient_type", gradient_style_from_str),
        offset: map.get("offset").and_then(point_from_data),
        gradient: map.get("gradient").and_then(gradient_from_data),
        interpolation_method: enum_at(map, "interpolation_method", interpolation_method_from_str),
        angle: num_at(map, "angle"),
    })
}

fn list_from_data<T>(map: &Map, key: &str, decode: fn(&DataValue) -> Option<T>) -> Option<Vec<T>> {
    let items = array_at(map, key)?;
    Some(items.iter().filter_map(decode).collect())
}

fn list_to_data<T>(items: &[T], encode: fn(&T) -> DataValue) -> DataValue {
    DataValue::Array(items.iter().map(encode).collect())
}

fn is_empty(info: &LayerEffectsInfo) -> bool {
    info.disabled.is_none()
        && info.scale.is_none()
        && info.drop_shadow.is_none()
        && info.inner_shadow.is_none()
        && info.outer_glow.is_none()
        && info.inner_glow.is_none()
        && info.bevel.is_none()
        && info.solid_fill.is_none()
        && info.satin.is_none()
        && info.stroke.is_none()
        && info.gradient_overlay.is_none()
        && info.pattern_overlay.is_none()
}

pub(crate) fn effects_to_data(info: &LayerEffectsInfo) -> Option<DataValue> {
    if is_empty(info) {
        return None;
    }
    let mut map = Map::new();
    put_bool(&mut map, "disabled", info.disabled);
    put_f64(&mut map, "scale", info.scale);
    if let Some(shadows) = &info.drop_shadow {
        put(
            &mut map,
            "drop_shadow",
            list_to_data(shadows, shadow_to_data),
        );
    }
    if let Some(shadows) = &info.inner_shadow {
        put(
            &mut map,
            "inner_shadow",
            list_to_data(shadows, shadow_to_data),
        );
    }
    if let Some(glow) = &info.outer_glow {
        put(&mut map, "outer_glow", outer_glow_to_data(glow));
    }
    if let Some(glow) = &info.inner_glow {
        put(&mut map, "inner_glow", inner_glow_to_data(glow));
    }
    if let Some(bevel) = &info.bevel {
        put(&mut map, "bevel", bevel_to_data(bevel));
    }
    if let Some(fills) = &info.solid_fill {
        put(
            &mut map,
            "solid_fill",
            list_to_data(fills, solid_fill_to_data),
        );
    }
    if let Some(satin) = &info.satin {
        put(&mut map, "satin", satin_to_data(satin));
    }
    if let Some(strokes) = &info.stroke {
        put(&mut map, "stroke", list_to_data(strokes, stroke_to_data));
    }
    if let Some(overlays) = &info.gradient_overlay {
        put(
            &mut map,
            "gradient_overlay",
            list_to_data(overlays, gradient_overlay_to_data),
        );
    }
    if let Some(overlay) = &info.pattern_overlay {
        put(
            &mut map,
            "pattern_overlay",
            pattern_overlay_to_data(overlay),
        );
    }
    Some(DataValue::Object(map))
}

pub(crate) fn effects_from_data(value: &DataValue) -> Option<LayerEffectsInfo> {
    let map = map_of(value)?;
    let info = LayerEffectsInfo {
        disabled: bool_at(map, "disabled"),
        scale: num_at(map, "scale"),
        drop_shadow: list_from_data(map, "drop_shadow", shadow_from_data),
        inner_shadow: list_from_data(map, "inner_shadow", shadow_from_data),
        outer_glow: map.get("outer_glow").and_then(outer_glow_from_data),
        inner_glow: map.get("inner_glow").and_then(inner_glow_from_data),
        bevel: map.get("bevel").and_then(bevel_from_data),
        solid_fill: list_from_data(map, "solid_fill", solid_fill_from_data),
        satin: map.get("satin").and_then(satin_from_data),
        stroke: list_from_data(map, "stroke", stroke_from_data),
        gradient_overlay: list_from_data(map, "gradient_overlay", gradient_overlay_from_data),
        pattern_overlay: map
            .get("pattern_overlay")
            .and_then(pattern_overlay_from_data),
    };
    if is_empty(&info) {
        return None;
    }
    Some(info)
}

#[cfg(test)]
mod tests {
    use ag_psd::psd::{
        BevelDirection, BevelStyle, BevelTechnique, BlendMode, Cmyk, Color, ColorStop,
        EffectContour, EffectGradient, EffectNoiseGradient, EffectPattern, EffectSolidGradient,
        ExtraGradientInfo, Frgb, GlowSource, GlowTechnique, GradientColorModel, GradientStyle,
        GradientWithExtra, InterpolationMethod, LayerEffectBevel, LayerEffectGradientOverlay,
        LayerEffectInnerGlow, LayerEffectPatternOverlay, LayerEffectSatin, LayerEffectShadow,
        LayerEffectSolidFill, LayerEffectStroke, LayerEffectsInfo, LayerEffectsOuterGlow,
        OpacityStop, PointF, Rgb, Rgba, StrokeFillType, StrokePosition, Units, UnitsValue,
    };
    use open_pencil_graph::DataValue;

    use super::{effects_from_data, effects_to_data};

    fn px(value: f64) -> UnitsValue {
        UnitsValue {
            units: Units::Pixels,
            value,
        }
    }

    fn contour() -> EffectContour {
        EffectContour {
            name: String::from("Custom"),
            curve: vec![
                PointF { x: 0.0, y: 0.0 },
                PointF { x: 0.5, y: 1.0 },
                PointF { x: 1.0, y: 0.0 },
            ],
        }
    }

    fn full_effects() -> LayerEffectsInfo {
        LayerEffectsInfo {
            disabled: Some(true),
            scale: Some(0.75),
            drop_shadow: Some(vec![LayerEffectShadow {
                present: Some(true),
                show_in_dialog: Some(true),
                enabled: Some(true),
                size: Some(px(12.0)),
                angle: Some(120.0),
                distance: Some(px(8.0)),
                color: Some(Color::Rgba(Rgba {
                    r: 10.0,
                    g: 20.0,
                    b: 30.0,
                    a: 128.0,
                })),
                blend_mode: Some(BlendMode::Multiply),
                opacity: Some(50.0),
                use_global_light: Some(false),
                antialiased: Some(true),
                contour: Some(contour()),
                choke: Some(px(5.0)),
                layer_conceals: Some(true),
            }]),
            inner_shadow: Some(vec![LayerEffectShadow {
                present: Some(true),
                show_in_dialog: Some(false),
                enabled: Some(true),
                size: Some(px(6.0)),
                angle: Some(45.0),
                distance: Some(px(4.0)),
                color: Some(Color::Rgb(Rgb {
                    r: 1.0,
                    g: 2.0,
                    b: 3.0,
                })),
                blend_mode: Some(BlendMode::Screen),
                opacity: Some(25.0),
                use_global_light: Some(true),
                antialiased: Some(false),
                contour: None,
                choke: Some(px(0.0)),
                layer_conceals: None,
            }]),
            outer_glow: Some(LayerEffectsOuterGlow {
                present: Some(true),
                show_in_dialog: Some(true),
                enabled: Some(true),
                size: Some(px(16.0)),
                color: Some(Color::Hsb(ag_psd::psd::Hsb {
                    h: 0.5,
                    s: 0.6,
                    b: 0.7,
                })),
                blend_mode: Some(BlendMode::Overlay),
                opacity: Some(60.0),
                source: Some(GlowSource::Center),
                antialiased: Some(true),
                noise: Some(3.0),
                range: Some(40.0),
                choke: Some(px(2.0)),
                jitter: Some(7.0),
                contour: Some(contour()),
            }),
            inner_glow: Some(LayerEffectInnerGlow {
                present: Some(true),
                show_in_dialog: Some(false),
                enabled: Some(true),
                size: Some(px(9.0)),
                color: Some(Color::Lab(ag_psd::psd::Lab {
                    l: 0.4,
                    a: -0.2,
                    b: 0.1,
                })),
                blend_mode: Some(BlendMode::ColorDodge),
                opacity: Some(70.0),
                source: Some(GlowSource::Edge),
                technique: Some(GlowTechnique::Precise),
                antialiased: Some(false),
                noise: Some(1.0),
                range: Some(30.0),
                choke: Some(px(1.0)),
                jitter: Some(2.0),
                contour: Some(contour()),
            }),
            bevel: Some(LayerEffectBevel {
                present: Some(true),
                show_in_dialog: Some(true),
                enabled: Some(true),
                size: Some(px(10.0)),
                angle: Some(90.0),
                strength: Some(150.0),
                highlight_blend_mode: Some(BlendMode::Screen),
                shadow_blend_mode: Some(BlendMode::Multiply),
                highlight_color: Some(Color::Frgb(Frgb {
                    fr: 1.0,
                    fg: 0.9,
                    fb: 0.8,
                })),
                shadow_color: Some(Color::Grayscale(ag_psd::psd::Grayscale { k: 20.0 })),
                style: Some(BevelStyle::InnerBevel),
                highlight_opacity: Some(80.0),
                shadow_opacity: Some(55.0),
                soften: Some(px(3.0)),
                use_global_light: Some(false),
                altitude: Some(35.0),
                technique: Some(BevelTechnique::ChiselHard),
                direction: Some(BevelDirection::Down),
                use_texture: Some(true),
                use_shape: Some(false),
                antialias_gloss: Some(true),
                contour: Some(contour()),
            }),
            solid_fill: Some(vec![
                LayerEffectSolidFill {
                    present: Some(true),
                    show_in_dialog: Some(true),
                    enabled: Some(true),
                    blend_mode: Some(BlendMode::Normal),
                    color: Some(Color::Cmyk(Cmyk {
                        c: 10.0,
                        m: 20.0,
                        y: 30.0,
                        k: 40.0,
                    })),
                    opacity: Some(100.0),
                },
                LayerEffectSolidFill {
                    present: Some(false),
                    show_in_dialog: Some(false),
                    enabled: Some(false),
                    blend_mode: Some(BlendMode::Difference),
                    color: None,
                    opacity: Some(10.0),
                },
            ]),
            satin: Some(LayerEffectSatin {
                present: Some(true),
                show_in_dialog: Some(false),
                enabled: Some(true),
                size: Some(px(11.0)),
                blend_mode: Some(BlendMode::SoftLight),
                color: Some(Color::Rgb(Rgb {
                    r: 50.0,
                    g: 60.0,
                    b: 70.0,
                })),
                antialiased: Some(true),
                opacity: Some(45.0),
                distance: Some(px(7.0)),
                invert: Some(true),
                angle: Some(15.0),
                contour: Some(contour()),
            }),
            stroke: Some(vec![
                LayerEffectStroke {
                    present: Some(true),
                    show_in_dialog: Some(true),
                    enabled: Some(true),
                    overprint: Some(true),
                    size: Some(px(4.0)),
                    position: Some(StrokePosition::Outside),
                    fill_type: Some(StrokeFillType::Color),
                    blend_mode: Some(BlendMode::HardLight),
                    opacity: Some(95.0),
                    color: Some(Color::Rgb(Rgb {
                        r: 200.0,
                        g: 100.0,
                        b: 50.0,
                    })),
                    gradient: None,
                    pattern: None,
                },
                LayerEffectStroke {
                    present: Some(true),
                    show_in_dialog: Some(false),
                    enabled: Some(true),
                    overprint: Some(false),
                    size: Some(px(6.0)),
                    position: Some(StrokePosition::Inside),
                    fill_type: Some(StrokeFillType::Gradient),
                    blend_mode: Some(BlendMode::LinearBurn),
                    opacity: Some(88.0),
                    color: None,
                    gradient: Some(GradientWithExtra {
                        gradient: EffectGradient::Solid(EffectSolidGradient {
                            name: String::from("Stroke gradient"),
                            smoothness: Some(0.5),
                            color_stops: vec![ColorStop {
                                color: Color::Rgba(Rgba {
                                    r: 255.0,
                                    g: 0.0,
                                    b: 0.0,
                                    a: 255.0,
                                }),
                                location: 0.0,
                                midpoint: 0.5,
                            }],
                            opacity_stops: vec![OpacityStop {
                                opacity: 1.0,
                                location: 0.25,
                                midpoint: 0.75,
                            }],
                        }),
                        extra: ExtraGradientInfo {
                            style: Some(GradientStyle::Linear),
                            scale: Some(1.5),
                            angle: Some(45.0),
                            dither: Some(true),
                            interpolation_method: Some(InterpolationMethod::Perceptual),
                            reverse: Some(false),
                            align: Some(true),
                            offset: Some(PointF { x: 0.1, y: 0.2 }),
                        },
                    }),
                    pattern: Some(EffectPattern {
                        name: String::from("Stroke pattern"),
                        id: String::from("pattern-id"),
                    }),
                },
            ]),
            gradient_overlay: Some(vec![LayerEffectGradientOverlay {
                blend_mode: Some(String::from("overlay")),
                present: Some(true),
                show_in_dialog: Some(true),
                enabled: Some(true),
                opacity: Some(65.0),
                align: Some(true),
                scale: Some(1.25),
                dither: Some(true),
                reverse: Some(true),
                gradient_type: Some(GradientStyle::Radial),
                offset: Some(PointF { x: 0.3, y: 0.4 }),
                gradient: Some(EffectGradient::Noise(EffectNoiseGradient {
                    name: String::from("Noise gradient"),
                    roughness: Some(0.25),
                    color_model: Some(GradientColorModel::Hsb),
                    random_seed: Some(42.0),
                    restrict_colors: Some(false),
                    add_transparency: Some(true),
                    min: vec![0.0, 0.1],
                    max: vec![0.9, 1.0],
                })),
                interpolation_method: Some(InterpolationMethod::Smooth),
                angle: Some(90.0),
            }]),
            pattern_overlay: Some(LayerEffectPatternOverlay {
                present: Some(true),
                show_in_dialog: Some(false),
                enabled: Some(true),
                blend_mode: Some(BlendMode::PinLight),
                opacity: Some(33.0),
                scale: Some(2.0),
                pattern: Some(EffectPattern {
                    name: String::from("Overlay pattern"),
                    id: String::from("overlay-pattern-id"),
                }),
                phase: Some(PointF { x: 5.0, y: 6.0 }),
                align: Some(false),
            }),
        }
    }

    #[test]
    fn round_trips_all_effects() {
        let original = full_effects();
        let data = effects_to_data(&original).expect("effects serialize");
        let restored = effects_from_data(&data).expect("effects deserialize");

        assert_eq!(restored.disabled, Some(true));
        assert_eq!(restored.scale, Some(0.75));

        let drop_shadow = restored.drop_shadow.as_deref().expect("drop shadow");
        assert_eq!(drop_shadow.len(), 1);
        let shadow = &drop_shadow[0];
        assert_eq!(shadow.present, Some(true));
        assert_eq!(
            shadow.size.map(|v| (v.units, v.value)),
            Some((Units::Pixels, 12.0))
        );
        assert_eq!(
            shadow.distance.map(|v| (v.units, v.value)),
            Some((Units::Pixels, 8.0))
        );
        assert_eq!(
            shadow.color,
            Some(Color::Rgba(Rgba {
                r: 10.0,
                g: 20.0,
                b: 30.0,
                a: 128.0,
            }))
        );
        assert_eq!(shadow.blend_mode, Some(BlendMode::Multiply));
        assert_eq!(shadow.opacity, Some(50.0));
        assert_eq!(shadow.choke.map(|v| v.value), Some(5.0));
        assert_eq!(shadow.layer_conceals, Some(true));
        let shadow_contour = shadow.contour.as_ref().expect("shadow contour");
        assert_eq!(shadow_contour.name, "Custom");
        assert_eq!(shadow_contour.curve.len(), 3);
        assert_eq!(shadow_contour.curve[1], PointF { x: 0.5, y: 1.0 });

        let inner_shadow = restored.inner_shadow.as_deref().expect("inner shadow");
        assert_eq!(inner_shadow[0].blend_mode, Some(BlendMode::Screen));
        assert_eq!(
            inner_shadow[0].color,
            Some(Color::Rgb(Rgb {
                r: 1.0,
                g: 2.0,
                b: 3.0,
            }))
        );
        assert!(inner_shadow[0].contour.is_none());

        let outer_glow = restored.outer_glow.as_ref().expect("outer glow");
        assert_eq!(outer_glow.source, Some(GlowSource::Center));
        assert_eq!(outer_glow.noise, Some(3.0));
        assert_eq!(outer_glow.jitter, Some(7.0));
        assert_eq!(outer_glow.opacity, Some(60.0));
        assert_eq!(outer_glow.blend_mode, Some(BlendMode::Overlay));

        let inner_glow = restored.inner_glow.as_ref().expect("inner glow");
        assert_eq!(inner_glow.source, Some(GlowSource::Edge));
        assert_eq!(inner_glow.technique, Some(GlowTechnique::Precise));
        assert_eq!(inner_glow.range, Some(30.0));

        let bevel = restored.bevel.as_ref().expect("bevel");
        assert_eq!(bevel.style, Some(BevelStyle::InnerBevel));
        assert_eq!(bevel.technique, Some(BevelTechnique::ChiselHard));
        assert_eq!(bevel.direction, Some(BevelDirection::Down));
        assert_eq!(bevel.strength, Some(150.0));
        assert_eq!(bevel.soften.map(|v| v.value), Some(3.0));
        assert_eq!(bevel.altitude, Some(35.0));
        assert_eq!(bevel.highlight_blend_mode, Some(BlendMode::Screen));
        assert_eq!(bevel.shadow_blend_mode, Some(BlendMode::Multiply));
        assert_eq!(
            bevel.shadow_color,
            Some(Color::Grayscale(ag_psd::psd::Grayscale { k: 20.0 }))
        );

        let solid_fill = restored.solid_fill.as_deref().expect("solid fill");
        assert_eq!(solid_fill.len(), 2);
        assert_eq!(
            solid_fill[0].color,
            Some(Color::Cmyk(Cmyk {
                c: 10.0,
                m: 20.0,
                y: 30.0,
                k: 40.0,
            }))
        );
        assert_eq!(solid_fill[0].blend_mode, Some(BlendMode::Normal));
        assert_eq!(solid_fill[1].enabled, Some(false));
        assert_eq!(solid_fill[1].color, None);
        assert_eq!(solid_fill[1].blend_mode, Some(BlendMode::Difference));

        let satin = restored.satin.as_ref().expect("satin");
        assert_eq!(satin.invert, Some(true));
        assert_eq!(satin.angle, Some(15.0));
        assert_eq!(satin.distance.map(|v| v.value), Some(7.0));
        assert_eq!(satin.opacity, Some(45.0));
        assert_eq!(satin.blend_mode, Some(BlendMode::SoftLight));

        let stroke = restored.stroke.as_deref().expect("stroke");
        assert_eq!(stroke.len(), 2);
        assert_eq!(stroke[0].position, Some(StrokePosition::Outside));
        assert_eq!(stroke[0].fill_type, Some(StrokeFillType::Color));
        assert_eq!(stroke[0].overprint, Some(true));
        assert_eq!(stroke[0].opacity, Some(95.0));
        assert!(stroke[0].gradient.is_none());

        let gradient = stroke[1].gradient.as_ref().expect("stroke gradient");
        assert_eq!(gradient.extra.style, Some(GradientStyle::Linear));
        assert_eq!(gradient.extra.angle, Some(45.0));
        assert_eq!(gradient.extra.scale, Some(1.5));
        assert_eq!(gradient.extra.dither, Some(true));
        assert_eq!(
            gradient.extra.interpolation_method,
            Some(InterpolationMethod::Perceptual)
        );
        assert_eq!(gradient.extra.offset, Some(PointF { x: 0.1, y: 0.2 }));
        match &gradient.gradient {
            EffectGradient::Solid(solid) => {
                assert_eq!(solid.name, "Stroke gradient");
                assert_eq!(solid.smoothness, Some(0.5));
                assert_eq!(solid.color_stops.len(), 1);
                assert_eq!(solid.color_stops[0].location, 0.0);
                assert_eq!(solid.color_stops[0].midpoint, 0.5);
                assert_eq!(
                    solid.color_stops[0].color,
                    Color::Rgba(Rgba {
                        r: 255.0,
                        g: 0.0,
                        b: 0.0,
                        a: 255.0,
                    })
                );
                assert_eq!(solid.opacity_stops.len(), 1);
                assert_eq!(solid.opacity_stops[0].opacity, 1.0);
                assert_eq!(solid.opacity_stops[0].location, 0.25);
                assert_eq!(solid.opacity_stops[0].midpoint, 0.75);
            }
            EffectGradient::Noise(_) => panic!("expected solid gradient"),
        }
        let pattern = stroke[1].pattern.as_ref().expect("stroke pattern");
        assert_eq!(pattern.name, "Stroke pattern");
        assert_eq!(pattern.id, "pattern-id");

        let overlay = restored
            .gradient_overlay
            .as_deref()
            .expect("gradient overlay");
        assert_eq!(overlay[0].blend_mode.as_deref(), Some("overlay"));
        assert_eq!(overlay[0].gradient_type, Some(GradientStyle::Radial));
        assert_eq!(overlay[0].opacity, Some(65.0));
        assert_eq!(overlay[0].scale, Some(1.25));
        assert_eq!(overlay[0].angle, Some(90.0));
        assert_eq!(overlay[0].dither, Some(true));
        assert_eq!(overlay[0].reverse, Some(true));
        assert_eq!(overlay[0].offset, Some(PointF { x: 0.3, y: 0.4 }));
        assert_eq!(
            overlay[0].interpolation_method,
            Some(InterpolationMethod::Smooth)
        );
        match overlay[0].gradient.as_ref().expect("noise gradient") {
            EffectGradient::Noise(noise) => {
                assert_eq!(noise.name, "Noise gradient");
                assert_eq!(noise.roughness, Some(0.25));
                assert_eq!(noise.color_model, Some(GradientColorModel::Hsb));
                assert_eq!(noise.random_seed, Some(42.0));
                assert_eq!(noise.restrict_colors, Some(false));
                assert_eq!(noise.add_transparency, Some(true));
                assert_eq!(noise.min, vec![0.0, 0.1]);
                assert_eq!(noise.max, vec![0.9, 1.0]);
            }
            EffectGradient::Solid(_) => panic!("expected noise gradient"),
        }

        let pattern_overlay = restored.pattern_overlay.as_ref().expect("pattern overlay");
        assert_eq!(pattern_overlay.blend_mode, Some(BlendMode::PinLight));

        assert_eq!(pattern_overlay.opacity, Some(33.0));
        assert_eq!(pattern_overlay.scale, Some(2.0));
        assert_eq!(pattern_overlay.phase, Some(PointF { x: 5.0, y: 6.0 }));
        assert_eq!(pattern_overlay.align, Some(false));
        let overlay_pattern = pattern_overlay.pattern.as_ref().expect("overlay pattern");
        assert_eq!(overlay_pattern.name, "Overlay pattern");
        assert_eq!(overlay_pattern.id, "overlay-pattern-id");
    }

    #[test]
    fn empty_effects_return_none() {
        assert!(effects_to_data(&LayerEffectsInfo::default()).is_none());
        assert!(effects_from_data(&DataValue::Null).is_none());
        assert!(effects_from_data(&DataValue::Object(Default::default())).is_none());
    }

    #[test]
    fn malformed_values_do_not_panic() {
        let mut broken = std::collections::BTreeMap::new();
        broken.insert(
            smol_str::SmolStr::new("disabled"),
            DataValue::String(String::from("yes")),
        );
        broken.insert(smol_str::SmolStr::new("scale"), DataValue::Number(f64::NAN));
        broken.insert(
            smol_str::SmolStr::new("drop_shadow"),
            DataValue::Array(vec![
                DataValue::String(String::from("not an object")),
                DataValue::Object(std::collections::BTreeMap::new()),
                DataValue::Object({
                    let mut map = std::collections::BTreeMap::new();
                    map.insert(
                        smol_str::SmolStr::new("size"),
                        DataValue::Object({
                            let mut units = std::collections::BTreeMap::new();
                            units.insert(
                                smol_str::SmolStr::new("units"),
                                DataValue::String(String::from("bogus")),
                            );
                            units.insert(
                                smol_str::SmolStr::new("value"),
                                DataValue::String(String::from("big")),
                            );
                            units
                        }),
                    );
                    map.insert(
                        smol_str::SmolStr::new("color"),
                        DataValue::Object({
                            let mut color = std::collections::BTreeMap::new();
                            color.insert(
                                smol_str::SmolStr::new("type"),
                                DataValue::String(String::from("unknown")),
                            );
                            color
                        }),
                    );
                    map.insert(
                        smol_str::SmolStr::new("blend_mode"),
                        DataValue::String(String::from("no_such_mode")),
                    );
                    map.insert(
                        smol_str::SmolStr::new("opacity"),
                        DataValue::String(String::from("half")),
                    );
                    map
                }),
            ]),
        );
        broken.insert(
            smol_str::SmolStr::new("bevel"),
            DataValue::String(String::from("broken bevel")),
        );
        broken.insert(
            smol_str::SmolStr::new("satin"),
            DataValue::Array(vec![DataValue::Bool(true)]),
        );
        broken.insert(
            smol_str::SmolStr::new("stroke"),
            DataValue::Array(vec![DataValue::Object({
                let mut map = std::collections::BTreeMap::new();
                map.insert(
                    smol_str::SmolStr::new("gradient"),
                    DataValue::Object({
                        let mut gradient = std::collections::BTreeMap::new();
                        gradient.insert(
                            smol_str::SmolStr::new("kind"),
                            DataValue::String(String::from("solid")),
                        );
                        gradient.insert(
                            smol_str::SmolStr::new("color_stops"),
                            DataValue::Array(vec![DataValue::Number(f64::INFINITY)]),
                        );
                        gradient.insert(
                            smol_str::SmolStr::new("opacity_stops"),
                            DataValue::String(String::from("oops")),
                        );
                        gradient
                    }),
                );
                map.insert(
                    smol_str::SmolStr::new("color"),
                    DataValue::Object(std::collections::BTreeMap::new()),
                );
                map
            })]),
        );
        broken.insert(
            smol_str::SmolStr::new("gradient_overlay"),
            DataValue::Array(vec![DataValue::Array(vec![DataValue::Number(1.0)])]),
        );
        broken.insert(
            smol_str::SmolStr::new("pattern_overlay"),
            DataValue::Object(std::collections::BTreeMap::new()),
        );

        let broken_value = DataValue::Object(broken);
        let restored = effects_from_data(&broken_value);
        let _ = restored;
        assert!(effects_from_data(&DataValue::Array(Vec::new())).is_none());
        assert!(effects_from_data(&DataValue::String(String::from("x"))).is_none());
    }

    #[test]
    fn non_finite_numbers_are_dropped() {
        let info = LayerEffectsInfo {
            scale: Some(f64::NAN),
            drop_shadow: Some(vec![LayerEffectShadow {
                opacity: Some(f64::INFINITY),
                size: Some(px(f64::NEG_INFINITY)),
                ..Default::default()
            }]),
            ..Default::default()
        };
        let data = effects_to_data(&info).expect("effects serialize");
        let restored = effects_from_data(&data).expect("effects deserialize");
        assert_eq!(restored.scale, None);
        let shadow = &restored.drop_shadow.as_deref().expect("drop shadow")[0];
        assert_eq!(shadow.opacity, None);
        assert_eq!(
            shadow.size.map(|v| (v.units, v.value)),
            Some((Units::Pixels, 0.0))
        );
    }
}
