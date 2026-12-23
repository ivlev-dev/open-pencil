//! Opaque serialization of PSD smart-object/placed-layer descriptors.

use std::collections::BTreeMap;

use ag_psd::psd::{
    BlendMode, ChannelDenoise, Color, CompInfo, CurvesFilterAdjustment, CurvesFilterChannel,
    CurvesFilterPoint, CurvesPresetKind, CustomEnvelopeWarp, DeInterlaceEliminate,
    DeInterlaceNewFields, DenoiseChannel, DiffuseMode, DisplacementFile, DisplacementMap,
    ExtrudeDepthMode, ExtrudeType, Filter, FilterVariant, LeftRight, LensType, LowMediumHigh,
    LowerUpper, MezzotintType, MinMax, NamedId, NamedValue, NoiseDistribution, NumDenom,
    OffsetUndefinedAreas, Orientation, PlacedLayer, PlacedLayerFilter, PlacedLayerType, PointF,
    PolarConversion, PuppetMeshPath, PuppetMeshPoint, PuppetPathComponent, PuppetShape,
    RadialBlurMethod, RadialBlurQuality, RadiusFilter, RgbHsbHsl, SmallMediumLarge, SmartBlurMode,
    SmartSharpenBlur, SmartSharpenTone, SpherizeMode, TilesFill, Units, UnitsBounds, UnitsPoint,
    UnitsValue, Warp, WarpStyle, WaveType, WindMethod, WrapOrRepeat, ZigZagStyle,
};
use open_pencil_graph::DataValue;
use smol_str::SmolStr;

type Map = BTreeMap<SmolStr, DataValue>;

fn put(map: &mut Map, key: &str, value: DataValue) {
    map.insert(SmolStr::new(key), value);
}

fn put_f64(map: &mut Map, key: &str, value: Option<f64>) {
    if let Some(number) = value {
        if number.is_finite() {
            put(map, key, DataValue::Number(number));
        }
    }
}

fn put_number(map: &mut Map, key: &str, value: f64) {
    put_f64(map, key, Some(value));
}

fn put_bool(map: &mut Map, key: &str, value: bool) {
    put(map, key, DataValue::Bool(value));
}

fn put_bool_opt(map: &mut Map, key: &str, value: Option<bool>) {
    if let Some(flag) = value {
        put_bool(map, key, flag);
    }
}

fn put_str(map: &mut Map, key: &str, value: &str) {
    put(map, key, DataValue::String(value.to_owned()));
}

fn put_str_opt(map: &mut Map, key: &str, value: Option<&str>) {
    if let Some(text) = value {
        put_str(map, key, text);
    }
}

fn put_enum<E>(map: &mut Map, key: &str, value: E, encode: fn(E) -> &'static str)
where
    E: Copy,
{
    put(map, key, DataValue::String(encode(value).to_owned()));
}

fn put_enum_opt<E>(map: &mut Map, key: &str, value: Option<E>, encode: fn(E) -> &'static str)
where
    E: Copy,
{
    if let Some(variant) = value {
        put_enum(map, key, variant, encode);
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

fn bool_or_default(map: &Map, key: &str) -> bool {
    bool_at(map, key).unwrap_or(false)
}

fn num_at(map: &Map, key: &str) -> Option<f64> {
    if let Some(DataValue::Number(number)) = map.get(key) {
        if number.is_finite() {
            return Some(*number);
        }
    }
    None
}

fn num_or_default(map: &Map, key: &str) -> f64 {
    num_at(map, key).unwrap_or(0.0)
}

fn str_at<'a>(map: &'a Map, key: &str) -> Option<&'a str> {
    if let Some(DataValue::String(text)) = map.get(key) {
        Some(text.as_str())
    } else {
        None
    }
}

fn str_or_default(map: &Map, key: &str) -> String {
    str_at(map, key).unwrap_or_default().to_owned()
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

fn numbers_to_data(values: &[f64]) -> DataValue {
    DataValue::Array(
        values
            .iter()
            .copied()
            .filter(|number| number.is_finite())
            .map(DataValue::Number)
            .collect(),
    )
}

fn numbers_from_data(value: &DataValue) -> Vec<f64> {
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

fn numbers_opt_to_data(map: &mut Map, key: &str, values: Option<&Vec<f64>>) {
    if let Some(numbers) = values {
        put(map, key, numbers_to_data(numbers));
    }
}

fn numbers_at(map: &Map, key: &str) -> Vec<f64> {
    map.get(key).map(numbers_from_data).unwrap_or_default()
}

fn numbers_opt_at(map: &Map, key: &str) -> Option<Vec<f64>> {
    map.get(key).map(numbers_from_data)
}

fn bools_to_data(values: &[bool]) -> DataValue {
    DataValue::Array(values.iter().copied().map(DataValue::Bool).collect())
}

fn bools_from_data(value: &DataValue) -> Vec<bool> {
    if let DataValue::Array(items) = value {
        items
            .iter()
            .filter_map(|item| {
                if let DataValue::Bool(flag) = item {
                    Some(*flag)
                } else {
                    None
                }
            })
            .collect()
    } else {
        Vec::new()
    }
}

fn bools_at(map: &Map, key: &str) -> Vec<bool> {
    map.get(key).map(bools_from_data).unwrap_or_default()
}

fn bytes_to_data(bytes: &[u8]) -> DataValue {
    DataValue::Array(
        bytes
            .iter()
            .map(|byte| DataValue::Number(f64::from(*byte)))
            .collect(),
    )
}

fn bytes_from_data(value: &DataValue) -> Vec<u8> {
    if let DataValue::Array(items) = value {
        items
            .iter()
            .filter_map(|item| {
                if let DataValue::Number(number) = item {
                    if number.is_finite() && *number >= 0.0 && *number <= 255.0 {
                        return Some(*number as u8);
                    }
                }
                None
            })
            .collect()
    } else {
        Vec::new()
    }
}

fn enum_strings_to_data<E>(values: &[E], encode: fn(E) -> &'static str) -> DataValue
where
    E: Copy,
{
    DataValue::Array(
        values
            .iter()
            .copied()
            .map(|value| DataValue::String(encode(value).to_owned()))
            .collect(),
    )
}

fn enum_strings_from_data<E>(value: &DataValue, decode: fn(&str) -> Option<E>) -> Vec<E> {
    if let DataValue::Array(items) = value {
        items
            .iter()
            .filter_map(|item| {
                if let DataValue::String(text) = item {
                    decode(text)
                } else {
                    None
                }
            })
            .collect()
    } else {
        Vec::new()
    }
}

fn enum_strings_at<E>(map: &Map, key: &str, decode: fn(&str) -> Option<E>) -> Vec<E> {
    map.get(key)
        .map(|value| enum_strings_from_data(value, decode))
        .unwrap_or_default()
}

macro_rules! enum_codec {
    ($to:ident, $from:ident, $ty:ident, $($text:literal => $variant:ident),+ $(,)?) => {
        fn $to(value: $ty) -> &'static str {
            match value {
                $($ty::$variant => $text,)+
            }
        }

        fn $from(text: &str) -> Option<$ty> {
            match text {
                $($text => Some($ty::$variant),)+
                _ => None,
            }
        }
    };
}

enum_codec!(
    units_str,
    units_from_str,
    Units,
    "pixels" => Pixels,
    "points" => Points,
    "picas" => Picas,
    "millimeters" => Millimeters,
    "centimeters" => Centimeters,
    "inches" => Inches,
    "none" => None,
    "density" => Density,
);

enum_codec!(
    placed_type_str,
    placed_type_from_str,
    PlacedLayerType,
    "unknown" => Unknown,
    "vector" => Vector,
    "raster" => Raster,
    "image_stack" => ImageStack,
);

enum_codec!(
    warp_style_str,
    warp_style_from_str,
    WarpStyle,
    "none" => None,
    "arc" => Arc,
    "arc_lower" => ArcLower,
    "arc_upper" => ArcUpper,
    "arch" => Arch,
    "bulge" => Bulge,
    "shell_lower" => ShellLower,
    "shell_upper" => ShellUpper,
    "flag" => Flag,
    "wave" => Wave,
    "fish" => Fish,
    "rise" => Rise,
    "fisheye" => Fisheye,
    "inflate" => Inflate,
    "squeeze" => Squeeze,
    "twist" => Twist,
    "custom" => Custom,
    "cylinder" => Cylinder,
);

enum_codec!(
    orientation_str,
    orientation_from_str,
    Orientation,
    "horizontal" => Horizontal,
    "vertical" => Vertical,
);

enum_codec!(
    blend_mode_str,
    blend_mode_from_str,
    BlendMode,
    "pass_through" => PassThrough,
    "normal" => Normal,
    "dissolve" => Dissolve,
    "darken" => Darken,
    "multiply" => Multiply,
    "color_burn" => ColorBurn,
    "linear_burn" => LinearBurn,
    "darker_color" => DarkerColor,
    "lighten" => Lighten,
    "screen" => Screen,
    "color_dodge" => ColorDodge,
    "linear_dodge" => LinearDodge,
    "lighter_color" => LighterColor,
    "overlay" => Overlay,
    "soft_light" => SoftLight,
    "hard_light" => HardLight,
    "vivid_light" => VividLight,
    "linear_light" => LinearLight,
    "pin_light" => PinLight,
    "hard_mix" => HardMix,
    "difference" => Difference,
    "exclusion" => Exclusion,
    "subtract" => Subtract,
    "divide" => Divide,
    "hue" => Hue,
    "saturation" => Saturation,
    "color" => Color,
    "luminosity" => Luminosity,
    "linear_height" => LinearHeight,
    "height" => Height,
    "subtraction" => Subtraction,
);

enum_codec!(
    radial_blur_method_str,
    radial_blur_method_from_str,
    RadialBlurMethod,
    "spin" => Spin,
    "zoom" => Zoom,
);

enum_codec!(
    radial_blur_quality_str,
    radial_blur_quality_from_str,
    RadialBlurQuality,
    "draft" => Draft,
    "good" => Good,
    "best" => Best,
);

enum_codec!(
    low_medium_high_str,
    low_medium_high_from_str,
    LowMediumHigh,
    "low" => Low,
    "medium" => Medium,
    "high" => High,
);

enum_codec!(
    smart_blur_mode_str,
    smart_blur_mode_from_str,
    SmartBlurMode,
    "normal" => Normal,
    "edge_only" => EdgeOnly,
    "overlay_edge" => OverlayEdge,
);

enum_codec!(
    displacement_map_str,
    displacement_map_from_str,
    DisplacementMap,
    "stretch_to_fit" => StretchToFit,
    "tile" => Tile,
);

enum_codec!(
    wrap_or_repeat_str,
    wrap_or_repeat_from_str,
    WrapOrRepeat,
    "wrap_around" => WrapAround,
    "repeat_edge_pixels" => RepeatEdgePixels,
);

enum_codec!(
    polar_conversion_str,
    polar_conversion_from_str,
    PolarConversion,
    "rectangular_to_polar" => RectangularToPolar,
    "polar_to_rectangular" => PolarToRectangular,
);

enum_codec!(
    small_medium_large_str,
    small_medium_large_from_str,
    SmallMediumLarge,
    "small" => Small,
    "medium" => Medium,
    "large" => Large,
);

enum_codec!(
    spherize_mode_str,
    spherize_mode_from_str,
    SpherizeMode,
    "normal" => Normal,
    "horizontal_only" => HorizontalOnly,
    "vertical_only" => VerticalOnly,
);

enum_codec!(
    wave_type_str,
    wave_type_from_str,
    WaveType,
    "sine" => Sine,
    "triangle" => Triangle,
    "square" => Square,
);

enum_codec!(
    zig_zag_style_str,
    zig_zag_style_from_str,
    ZigZagStyle,
    "around_center" => AroundCenter,
    "out_from_center" => OutFromCenter,
    "pond_ripples" => PondRipples,
);

enum_codec!(
    noise_distribution_str,
    noise_distribution_from_str,
    NoiseDistribution,
    "uniform" => Uniform,
    "gaussian" => Gaussian,
);

enum_codec!(
    denoise_channel_str,
    denoise_channel_from_str,
    DenoiseChannel,
    "red" => Red,
    "green" => Green,
    "blue" => Blue,
    "composite" => Composite,
);

enum_codec!(
    mezzotint_type_str,
    mezzotint_type_from_str,
    MezzotintType,
    "fine_dots" => FineDots,
    "medium_dots" => MediumDots,
    "grainy_dots" => GrainyDots,
    "coarse_dots" => CoarseDots,
    "short_lines" => ShortLines,
    "medium_lines" => MediumLines,
    "long_lines" => LongLines,
    "short_strokes" => ShortStrokes,
    "medium_strokes" => MediumStrokes,
    "long_strokes" => LongStrokes,
);

enum_codec!(
    lens_type_str,
    lens_type_from_str,
    LensType,
    "zoom_50_300" => Zoom50To300,
    "prime_32" => Prime32,
    "prime_105" => Prime105,
    "movie_prime" => MoviePrime,
);

enum_codec!(
    smart_sharpen_blur_str,
    smart_sharpen_blur_from_str,
    SmartSharpenBlur,
    "gaussian_blur" => GaussianBlur,
    "lens_blur" => LensBlur,
    "motion_blur" => MotionBlur,
);

enum_codec!(
    diffuse_mode_str,
    diffuse_mode_from_str,
    DiffuseMode,
    "normal" => Normal,
    "darken_only" => DarkenOnly,
    "lighten_only" => LightenOnly,
    "anisotropic" => Anisotropic,
);

enum_codec!(
    extrude_type_str,
    extrude_type_from_str,
    ExtrudeType,
    "blocks" => Blocks,
    "pyramids" => Pyramids,
);

enum_codec!(
    extrude_depth_mode_str,
    extrude_depth_mode_from_str,
    ExtrudeDepthMode,
    "random" => Random,
    "level_based" => LevelBased,
);

enum_codec!(
    tiles_fill_str,
    tiles_fill_from_str,
    TilesFill,
    "background_color" => BackgroundColor,
    "foreground_color" => ForegroundColor,
    "inverse_image" => InverseImage,
    "unaltered_image" => UnalteredImage,
);

enum_codec!(
    lower_upper_str,
    lower_upper_from_str,
    LowerUpper,
    "lower" => Lower,
    "upper" => Upper,
);

enum_codec!(
    wind_method_str,
    wind_method_from_str,
    WindMethod,
    "wind" => Wind,
    "blast" => Blast,
    "stagger" => Stagger,
);

enum_codec!(
    left_right_str,
    left_right_from_str,
    LeftRight,
    "left" => Left,
    "right" => Right,
);

enum_codec!(
    de_interlace_eliminate_str,
    de_interlace_eliminate_from_str,
    DeInterlaceEliminate,
    "odd_lines" => OddLines,
    "even_lines" => EvenLines,
);

enum_codec!(
    de_interlace_new_fields_str,
    de_interlace_new_fields_from_str,
    DeInterlaceNewFields,
    "duplication" => Duplication,
    "interpolation" => Interpolation,
);

enum_codec!(
    offset_undefined_areas_str,
    offset_undefined_areas_from_str,
    OffsetUndefinedAreas,
    "set_to_transparent" => SetToTransparent,
    "repeat_edge_pixels" => RepeatEdgePixels,
    "wrap_around" => WrapAround,
);

enum_codec!(
    rgb_hsb_hsl_str,
    rgb_hsb_hsl_from_str,
    RgbHsbHsl,
    "rgb" => Rgb,
    "hsb" => Hsb,
    "hsl" => Hsl,
);

enum_codec!(
    curves_preset_kind_str,
    curves_preset_kind_from_str,
    CurvesPresetKind,
    "custom" => Custom,
    "default" => Default,
);

enum_codec!(
    curves_filter_channel_str,
    curves_filter_channel_from_str,
    CurvesFilterChannel,
    "composite" => Composite,
    "red" => Red,
    "green" => Green,
    "blue" => Blue,
);

fn color_to_data(color: &Color) -> DataValue {
    let mut map = Map::new();
    match *color {
        Color::Rgba(c) => {
            put(&mut map, "type", DataValue::String(String::from("rgba")));
            put_number(&mut map, "r", c.r);
            put_number(&mut map, "g", c.g);
            put_number(&mut map, "b", c.b);
            put_number(&mut map, "a", c.a);
        }
        Color::Rgb(c) => {
            put(&mut map, "type", DataValue::String(String::from("rgb")));
            put_number(&mut map, "r", c.r);
            put_number(&mut map, "g", c.g);
            put_number(&mut map, "b", c.b);
        }
        Color::Frgb(c) => {
            put(&mut map, "type", DataValue::String(String::from("frgb")));
            put_number(&mut map, "fr", c.fr);
            put_number(&mut map, "fg", c.fg);
            put_number(&mut map, "fb", c.fb);
        }
        Color::Hsb(c) => {
            put(&mut map, "type", DataValue::String(String::from("hsb")));
            put_number(&mut map, "h", c.h);
            put_number(&mut map, "s", c.s);
            put_number(&mut map, "b", c.b);
        }
        Color::Cmyk(c) => {
            put(&mut map, "type", DataValue::String(String::from("cmyk")));
            put_number(&mut map, "c", c.c);
            put_number(&mut map, "m", c.m);
            put_number(&mut map, "y", c.y);
            put_number(&mut map, "k", c.k);
        }
        Color::Lab(c) => {
            put(&mut map, "type", DataValue::String(String::from("lab")));
            put_number(&mut map, "l", c.l);
            put_number(&mut map, "a", c.a);
            put_number(&mut map, "b", c.b);
        }
        Color::Grayscale(c) => {
            put(
                &mut map,
                "type",
                DataValue::String(String::from("grayscale")),
            );
            put_number(&mut map, "k", c.k);
        }
    }
    DataValue::Object(map)
}

fn default_color() -> Color {
    Color::Rgb(ag_psd::psd::Rgb {
        r: 0.0,
        g: 0.0,
        b: 0.0,
    })
}

fn color_from_data(value: &DataValue) -> Option<Color> {
    let map = map_of(value)?;
    let number = |key: &str| num_or_default(map, key);
    match str_at(map, "type")? {
        "rgba" => Some(Color::Rgba(ag_psd::psd::Rgba {
            r: number("r"),
            g: number("g"),
            b: number("b"),
            a: number("a"),
        })),
        "rgb" => Some(Color::Rgb(ag_psd::psd::Rgb {
            r: number("r"),
            g: number("g"),
            b: number("b"),
        })),
        "frgb" => Some(Color::Frgb(ag_psd::psd::Frgb {
            fr: number("fr"),
            fg: number("fg"),
            fb: number("fb"),
        })),
        "hsb" => Some(Color::Hsb(ag_psd::psd::Hsb {
            h: number("h"),
            s: number("s"),
            b: number("b"),
        })),
        "cmyk" => Some(Color::Cmyk(ag_psd::psd::Cmyk {
            c: number("c"),
            m: number("m"),
            y: number("y"),
            k: number("k"),
        })),
        "lab" => Some(Color::Lab(ag_psd::psd::Lab {
            l: number("l"),
            a: number("a"),
            b: number("b"),
        })),
        "grayscale" => Some(Color::Grayscale(ag_psd::psd::Grayscale { k: number("k") })),
        _ => None,
    }
}

fn units_value_to_data(units: &UnitsValue) -> DataValue {
    let mut map = Map::new();
    put_enum(&mut map, "units", units.units, units_str);
    put_number(&mut map, "value", units.value);
    DataValue::Object(map)
}

fn units_value_from_data(value: &DataValue) -> UnitsValue {
    let fallback = UnitsValue {
        units: Units::Pixels,
        value: 0.0,
    };
    let Some(map) = map_of(value) else {
        return fallback;
    };
    UnitsValue {
        units: enum_at(map, "units", units_from_str).unwrap_or(Units::Pixels),
        value: num_or_default(map, "value"),
    }
}

fn units_value_or_default(value: Option<&DataValue>) -> UnitsValue {
    value.map(units_value_from_data).unwrap_or(UnitsValue {
        units: Units::Pixels,
        value: 0.0,
    })
}

fn units_value_opt_to_data(map: &mut Map, key: &str, value: Option<&UnitsValue>) {
    if let Some(units) = value {
        put(map, key, units_value_to_data(units));
    }
}

fn units_point_to_data(point: &UnitsPoint) -> DataValue {
    let mut map = Map::new();
    put(&mut map, "x", units_value_to_data(&point.x));
    put(&mut map, "y", units_value_to_data(&point.y));
    DataValue::Object(map)
}

fn units_point_from_data(value: &DataValue) -> UnitsPoint {
    let default = units_value_or_default(None);
    let Some(map) = map_of(value) else {
        return UnitsPoint {
            x: default,
            y: default,
        };
    };
    UnitsPoint {
        x: units_value_or_default(map.get("x")),
        y: units_value_or_default(map.get("y")),
    }
}

fn units_bounds_to_data(bounds: &UnitsBounds) -> DataValue {
    let mut map = Map::new();
    put(&mut map, "top", units_value_to_data(&bounds.top));
    put(&mut map, "left", units_value_to_data(&bounds.left));
    put(&mut map, "right", units_value_to_data(&bounds.right));
    put(&mut map, "bottom", units_value_to_data(&bounds.bottom));
    DataValue::Object(map)
}

fn units_bounds_from_data(value: &DataValue) -> UnitsBounds {
    let default = units_value_or_default(None);
    let Some(map) = map_of(value) else {
        return UnitsBounds {
            top: default,
            left: default,
            right: default,
            bottom: default,
        };
    };
    UnitsBounds {
        top: units_value_or_default(map.get("top")),
        left: units_value_or_default(map.get("left")),
        right: units_value_or_default(map.get("right")),
        bottom: units_value_or_default(map.get("bottom")),
    }
}

fn point_to_data(point: &PointF) -> DataValue {
    let mut map = Map::new();
    put_number(&mut map, "x", point.x);
    put_number(&mut map, "y", point.y);
    DataValue::Object(map)
}

fn point_from_data(value: &DataValue) -> PointF {
    let Some(map) = map_of(value) else {
        return PointF::default();
    };
    PointF {
        x: num_or_default(map, "x"),
        y: num_or_default(map, "y"),
    }
}

fn points_to_data(points: &[PointF]) -> DataValue {
    DataValue::Array(points.iter().map(point_to_data).collect())
}

fn points_from_data(value: &DataValue) -> Vec<PointF> {
    if let DataValue::Array(items) = value {
        items.iter().map(point_from_data).collect()
    } else {
        Vec::new()
    }
}

fn points_at(map: &Map, key: &str) -> Vec<PointF> {
    map.get(key).map(points_from_data).unwrap_or_default()
}

fn min_max_to_data(value: &MinMax) -> DataValue {
    let mut map = Map::new();
    put_number(&mut map, "min", value.min);
    put_number(&mut map, "max", value.max);
    DataValue::Object(map)
}

fn min_max_from_data(value: &DataValue) -> MinMax {
    let Some(map) = map_of(value) else {
        return MinMax::default();
    };
    MinMax {
        min: num_or_default(map, "min"),
        max: num_or_default(map, "max"),
    }
}

fn num_denom_to_data(value: &NumDenom) -> DataValue {
    let mut map = Map::new();
    put_number(&mut map, "numerator", value.numerator);
    put_number(&mut map, "denominator", value.denominator);
    DataValue::Object(map)
}

fn num_denom_from_data(value: &DataValue) -> NumDenom {
    let Some(map) = map_of(value) else {
        return NumDenom::default();
    };
    NumDenom {
        numerator: num_or_default(map, "numerator"),
        denominator: num_or_default(map, "denominator"),
    }
}

fn comp_info_to_data(value: &CompInfo) -> DataValue {
    let mut map = Map::new();
    put_number(&mut map, "comp_id", value.comp_id);
    put_number(&mut map, "original_comp_id", value.original_comp_id);
    DataValue::Object(map)
}

fn comp_info_from_data(value: &DataValue) -> Option<CompInfo> {
    let map = map_of(value)?;
    Some(CompInfo {
        comp_id: num_or_default(map, "comp_id"),
        original_comp_id: num_or_default(map, "original_comp_id"),
    })
}

fn custom_envelope_warp_to_data(warp: &CustomEnvelopeWarp) -> DataValue {
    let mut map = Map::new();
    numbers_opt_to_data(&mut map, "quilt_slice_x", warp.quilt_slice_x.as_ref());
    numbers_opt_to_data(&mut map, "quilt_slice_y", warp.quilt_slice_y.as_ref());
    put(&mut map, "mesh_points", points_to_data(&warp.mesh_points));
    DataValue::Object(map)
}

fn custom_envelope_warp_from_data(value: &DataValue) -> Option<CustomEnvelopeWarp> {
    let map = map_of(value)?;
    Some(CustomEnvelopeWarp {
        quilt_slice_x: numbers_opt_at(map, "quilt_slice_x"),
        quilt_slice_y: numbers_opt_at(map, "quilt_slice_y"),
        mesh_points: points_at(map, "mesh_points"),
    })
}

fn warp_to_data(warp: &Warp) -> DataValue {
    let mut map = Map::new();
    put_enum_opt(&mut map, "style", warp.style, warp_style_str);
    put_f64(&mut map, "value", warp.value);
    numbers_opt_to_data(&mut map, "values", warp.values.as_ref());
    put_f64(&mut map, "perspective", warp.perspective);
    put_f64(&mut map, "perspective_other", warp.perspective_other);
    put_enum_opt(&mut map, "rotate", warp.rotate, orientation_str);
    if let Some(bounds) = &warp.bounds {
        put(&mut map, "bounds", units_bounds_to_data(bounds));
    }
    put_f64(&mut map, "u_order", warp.u_order);
    put_f64(&mut map, "v_order", warp.v_order);
    put_f64(&mut map, "deform_num_rows", warp.deform_num_rows);
    put_f64(&mut map, "deform_num_cols", warp.deform_num_cols);
    if let Some(custom) = &warp.custom_envelope_warp {
        put(
            &mut map,
            "custom_envelope_warp",
            custom_envelope_warp_to_data(custom),
        );
    }
    DataValue::Object(map)
}

fn warp_from_data(value: &DataValue) -> Option<Warp> {
    let map = map_of(value)?;
    Some(Warp {
        style: enum_at(map, "style", warp_style_from_str),
        value: num_at(map, "value"),
        values: numbers_opt_at(map, "values"),
        perspective: num_at(map, "perspective"),
        perspective_other: num_at(map, "perspective_other"),
        rotate: enum_at(map, "rotate", orientation_from_str),
        bounds: map.get("bounds").map(units_bounds_from_data),
        u_order: num_at(map, "u_order"),
        v_order: num_at(map, "v_order"),
        deform_num_rows: num_at(map, "deform_num_rows"),
        deform_num_cols: num_at(map, "deform_num_cols"),
        custom_envelope_warp: map
            .get("custom_envelope_warp")
            .and_then(custom_envelope_warp_from_data),
    })
}

fn named_id_to_data(value: &NamedId) -> DataValue {
    let mut map = Map::new();
    put_str(&mut map, "name", &value.name);
    put_str(&mut map, "id", &value.id);
    DataValue::Object(map)
}

fn named_id_from_data(value: &DataValue) -> NamedId {
    let Some(map) = map_of(value) else {
        return NamedId::default();
    };
    NamedId {
        name: str_or_default(map, "name"),
        id: str_or_default(map, "id"),
    }
}

fn named_value_to_data(value: &NamedValue) -> DataValue {
    let mut map = Map::new();
    put_str(&mut map, "name", &value.name);
    put_number(&mut map, "value", value.value);
    DataValue::Object(map)
}

fn named_value_from_data(value: &DataValue) -> NamedValue {
    let Some(map) = map_of(value) else {
        return NamedValue::default();
    };
    NamedValue {
        name: str_or_default(map, "name"),
        value: num_or_default(map, "value"),
    }
}

fn displacement_file_to_data(value: &DisplacementFile) -> DataValue {
    let mut map = Map::new();
    put_str(&mut map, "signature", &value.signature);
    put_str(&mut map, "path", &value.path);
    DataValue::Object(map)
}

fn displacement_file_from_data(value: &DataValue) -> DisplacementFile {
    let Some(map) = map_of(value) else {
        return DisplacementFile::default();
    };
    DisplacementFile {
        signature: str_or_default(map, "signature"),
        path: str_or_default(map, "path"),
    }
}

fn smart_sharpen_tone_to_data(value: &SmartSharpenTone) -> DataValue {
    let mut map = Map::new();
    put_number(&mut map, "fade_amount", value.fade_amount);
    put_number(&mut map, "tonal_width", value.tonal_width);
    put_number(&mut map, "radius", value.radius);
    DataValue::Object(map)
}

fn smart_sharpen_tone_from_data(value: &DataValue) -> SmartSharpenTone {
    let Some(map) = map_of(value) else {
        return SmartSharpenTone::default();
    };
    SmartSharpenTone {
        fade_amount: num_or_default(map, "fade_amount"),
        tonal_width: num_or_default(map, "tonal_width"),
        radius: num_or_default(map, "radius"),
    }
}

fn channel_denoise_to_data(value: &ChannelDenoise) -> DataValue {
    let mut map = Map::new();
    put(
        &mut map,
        "channels",
        enum_strings_to_data(&value.channels, denoise_channel_str),
    );
    put_number(&mut map, "amount", value.amount);
    put_f64(&mut map, "preserve_details", value.preserve_details);
    DataValue::Object(map)
}

fn channel_denoise_from_data(value: &DataValue) -> ChannelDenoise {
    let Some(map) = map_of(value) else {
        return ChannelDenoise::default();
    };
    ChannelDenoise {
        channels: enum_strings_at(map, "channels", denoise_channel_from_str),
        amount: num_or_default(map, "amount"),
        preserve_details: num_at(map, "preserve_details"),
    }
}

fn curves_filter_point_to_data(value: &CurvesFilterPoint) -> DataValue {
    let mut map = Map::new();
    put_number(&mut map, "x", value.x);
    put_number(&mut map, "y", value.y);
    put_bool_opt(&mut map, "curved", value.curved);
    DataValue::Object(map)
}

fn curves_filter_point_from_data(value: &DataValue) -> CurvesFilterPoint {
    let Some(map) = map_of(value) else {
        return CurvesFilterPoint::default();
    };
    CurvesFilterPoint {
        x: num_or_default(map, "x"),
        y: num_or_default(map, "y"),
        curved: bool_at(map, "curved"),
    }
}

fn curves_filter_adjustment_to_data(value: &CurvesFilterAdjustment) -> DataValue {
    let mut map = Map::new();
    match value {
        CurvesFilterAdjustment::Curve { channels, curve } => {
            put_str(&mut map, "kind", "curve");
            put(
                &mut map,
                "channels",
                enum_strings_to_data(channels, curves_filter_channel_str),
            );
            put(
                &mut map,
                "curve",
                DataValue::Array(curve.iter().map(curves_filter_point_to_data).collect()),
            );
        }
        CurvesFilterAdjustment::Values { channels, values } => {
            put_str(&mut map, "kind", "values");
            put(
                &mut map,
                "channels",
                enum_strings_to_data(channels, curves_filter_channel_str),
            );
            put(&mut map, "values", numbers_to_data(values));
        }
    }
    DataValue::Object(map)
}

fn curves_filter_adjustment_from_data(value: &DataValue) -> Option<CurvesFilterAdjustment> {
    let map = map_of(value)?;
    let channels = enum_strings_at(map, "channels", curves_filter_channel_from_str);
    match str_at(map, "kind")? {
        "curve" => {
            let curve = array_at(map, "curve")
                .map(|items| items.iter().map(curves_filter_point_from_data).collect())
                .unwrap_or_default();
            Some(CurvesFilterAdjustment::Curve { channels, curve })
        }
        "values" => Some(CurvesFilterAdjustment::Values {
            channels,
            values: numbers_at(map, "values"),
        }),
        _ => None,
    }
}

fn puppet_mesh_point_to_data(value: &PuppetMeshPoint) -> DataValue {
    let mut map = Map::new();
    put(&mut map, "anchor", units_point_to_data(&value.anchor));
    put(&mut map, "forward", units_point_to_data(&value.forward));
    put(&mut map, "backward", units_point_to_data(&value.backward));
    put_bool(&mut map, "smooth", value.smooth);
    DataValue::Object(map)
}

fn puppet_mesh_point_from_data(value: &DataValue) -> PuppetMeshPoint {
    let default = units_point_from_data(&DataValue::Null);
    let Some(map) = map_of(value) else {
        return PuppetMeshPoint {
            anchor: default,
            forward: default,
            backward: default,
            smooth: false,
        };
    };
    PuppetMeshPoint {
        anchor: map
            .get("anchor")
            .map(units_point_from_data)
            .unwrap_or(default),
        forward: map
            .get("forward")
            .map(units_point_from_data)
            .unwrap_or(default),
        backward: map
            .get("backward")
            .map(units_point_from_data)
            .unwrap_or(default),
        smooth: bool_or_default(map, "smooth"),
    }
}

fn puppet_mesh_path_to_data(value: &PuppetMeshPath) -> DataValue {
    let mut map = Map::new();
    put_bool(&mut map, "closed", value.closed);
    put(
        &mut map,
        "points",
        DataValue::Array(value.points.iter().map(puppet_mesh_point_to_data).collect()),
    );
    DataValue::Object(map)
}

fn puppet_mesh_path_from_data(value: &DataValue) -> PuppetMeshPath {
    let Some(map) = map_of(value) else {
        return PuppetMeshPath::default();
    };
    PuppetMeshPath {
        closed: bool_or_default(map, "closed"),
        points: array_at(map, "points")
            .map(|items| items.iter().map(puppet_mesh_point_from_data).collect())
            .unwrap_or_default(),
    }
}

fn puppet_path_component_to_data(value: &PuppetPathComponent) -> DataValue {
    let mut map = Map::new();
    put_str(&mut map, "shape_operation", &value.shape_operation);
    put(
        &mut map,
        "paths",
        DataValue::Array(value.paths.iter().map(puppet_mesh_path_to_data).collect()),
    );
    DataValue::Object(map)
}

fn puppet_path_component_from_data(value: &DataValue) -> PuppetPathComponent {
    let Some(map) = map_of(value) else {
        return PuppetPathComponent::default();
    };
    PuppetPathComponent {
        shape_operation: str_or_default(map, "shape_operation"),
        paths: array_at(map, "paths")
            .map(|items| items.iter().map(puppet_mesh_path_from_data).collect())
            .unwrap_or_default(),
    }
}

fn puppet_shape_to_data(value: &PuppetShape) -> DataValue {
    let mut map = Map::new();
    put_bool(&mut map, "rigid_type", value.rigid_type);
    put(
        &mut map,
        "original_vertex_array",
        points_to_data(&value.original_vertex_array),
    );
    put(
        &mut map,
        "deformed_vertex_array",
        points_to_data(&value.deformed_vertex_array),
    );
    put(&mut map, "index_array", numbers_to_data(&value.index_array));
    put(&mut map, "pin_offsets", points_to_data(&value.pin_offsets));
    put(
        &mut map,
        "pos_final_pins",
        points_to_data(&value.pos_final_pins),
    );
    put(
        &mut map,
        "pin_vertex_indices",
        numbers_to_data(&value.pin_vertex_indices),
    );
    put(
        &mut map,
        "selected_pin",
        numbers_to_data(&value.selected_pin),
    );
    put(
        &mut map,
        "pin_position",
        points_to_data(&value.pin_position),
    );
    put(
        &mut map,
        "pin_rotation",
        numbers_to_data(&value.pin_rotation),
    );
    put(&mut map, "pin_overlay", bools_to_data(&value.pin_overlay));
    put(&mut map, "pin_depth", numbers_to_data(&value.pin_depth));
    put_number(&mut map, "mesh_quality", value.mesh_quality);
    put_number(&mut map, "mesh_expansion", value.mesh_expansion);
    put_number(&mut map, "mesh_rigidity", value.mesh_rigidity);
    put_number(&mut map, "image_resolution", value.image_resolution);
    put(
        &mut map,
        "mesh_boundary_path",
        DataValue::Array(
            value
                .mesh_boundary_path
                .iter()
                .map(puppet_path_component_to_data)
                .collect(),
        ),
    );
    DataValue::Object(map)
}

fn puppet_shape_from_data(value: &DataValue) -> PuppetShape {
    let Some(map) = map_of(value) else {
        return PuppetShape::default();
    };
    PuppetShape {
        rigid_type: bool_or_default(map, "rigid_type"),
        original_vertex_array: points_at(map, "original_vertex_array"),
        deformed_vertex_array: points_at(map, "deformed_vertex_array"),
        index_array: numbers_at(map, "index_array"),
        pin_offsets: points_at(map, "pin_offsets"),
        pos_final_pins: points_at(map, "pos_final_pins"),
        pin_vertex_indices: numbers_at(map, "pin_vertex_indices"),
        selected_pin: numbers_at(map, "selected_pin"),
        pin_position: points_at(map, "pin_position"),
        pin_rotation: numbers_at(map, "pin_rotation"),
        pin_overlay: bools_at(map, "pin_overlay"),
        pin_depth: numbers_at(map, "pin_depth"),
        mesh_quality: num_or_default(map, "mesh_quality"),
        mesh_expansion: num_or_default(map, "mesh_expansion"),
        mesh_rigidity: num_or_default(map, "mesh_rigidity"),
        image_resolution: num_or_default(map, "image_resolution"),
        mesh_boundary_path: array_at(map, "mesh_boundary_path")
            .map(|items| items.iter().map(puppet_path_component_from_data).collect())
            .unwrap_or_default(),
    }
}

fn nested_numbers_to_data(values: &[Vec<f64>]) -> DataValue {
    DataValue::Array(values.iter().map(|row| numbers_to_data(row)).collect())
}

fn nested_numbers_from_data(value: &DataValue) -> Vec<Vec<f64>> {
    if let DataValue::Array(items) = value {
        items.iter().map(numbers_from_data).collect()
    } else {
        Vec::new()
    }
}

fn units_points_to_data(points: &[UnitsPoint]) -> DataValue {
    DataValue::Array(points.iter().map(units_point_to_data).collect())
}

fn units_points_from_data(value: &DataValue) -> Vec<UnitsPoint> {
    if let DataValue::Array(items) = value {
        items.iter().map(units_point_from_data).collect()
    } else {
        Vec::new()
    }
}

fn variant_tag(variant: &FilterVariant) -> &'static str {
    match variant {
        FilterVariant::Average => "average",
        FilterVariant::Blur => "blur",
        FilterVariant::BlurMore => "blur_more",
        FilterVariant::BoxBlur(_) => "box_blur",
        FilterVariant::GaussianBlur(_) => "gaussian_blur",
        FilterVariant::MotionBlur { .. } => "motion_blur",
        FilterVariant::RadialBlur { .. } => "radial_blur",
        FilterVariant::ShapeBlur { .. } => "shape_blur",
        FilterVariant::SmartBlur { .. } => "smart_blur",
        FilterVariant::SurfaceBlur { .. } => "surface_blur",
        FilterVariant::Displace { .. } => "displace",
        FilterVariant::Pinch { .. } => "pinch",
        FilterVariant::PolarCoordinates { .. } => "polar_coordinates",
        FilterVariant::Ripple { .. } => "ripple",
        FilterVariant::Shear { .. } => "shear",
        FilterVariant::Spherize { .. } => "spherize",
        FilterVariant::Twirl { .. } => "twirl",
        FilterVariant::Wave { .. } => "wave",
        FilterVariant::ZigZag { .. } => "zig_zag",
        FilterVariant::AddNoise { .. } => "add_noise",
        FilterVariant::Despeckle => "despeckle",
        FilterVariant::DustAndScratches { .. } => "dust_and_scratches",
        FilterVariant::Median(_) => "median",
        FilterVariant::ReduceNoise { .. } => "reduce_noise",
        FilterVariant::ColorHalftone { .. } => "color_halftone",
        FilterVariant::Crystallize { .. } => "crystallize",
        FilterVariant::Facet => "facet",
        FilterVariant::Fragment => "fragment",
        FilterVariant::Mezzotint { .. } => "mezzotint",
        FilterVariant::Mosaic { .. } => "mosaic",
        FilterVariant::Pointillize { .. } => "pointillize",
        FilterVariant::Clouds { .. } => "clouds",
        FilterVariant::DifferenceClouds { .. } => "difference_clouds",
        FilterVariant::Fibers { .. } => "fibers",
        FilterVariant::LensFlare { .. } => "lens_flare",
        FilterVariant::Sharpen => "sharpen",
        FilterVariant::SharpenEdges => "sharpen_edges",
        FilterVariant::SharpenMore => "sharpen_more",
        FilterVariant::SmartSharpen { .. } => "smart_sharpen",
        FilterVariant::UnsharpMask { .. } => "unsharp_mask",
        FilterVariant::Diffuse { .. } => "diffuse",
        FilterVariant::Emboss { .. } => "emboss",
        FilterVariant::Extrude { .. } => "extrude",
        FilterVariant::FindEdges => "find_edges",
        FilterVariant::Solarize => "solarize",
        FilterVariant::Tiles { .. } => "tiles",
        FilterVariant::TraceContour { .. } => "trace_contour",
        FilterVariant::Wind { .. } => "wind",
        FilterVariant::DeInterlace { .. } => "de_interlace",
        FilterVariant::NtscColors => "ntsc_colors",
        FilterVariant::Custom { .. } => "custom",
        FilterVariant::HighPass(_) => "high_pass",
        FilterVariant::Maximum(_) => "maximum",
        FilterVariant::Minimum(_) => "minimum",
        FilterVariant::Offset { .. } => "offset",
        FilterVariant::Puppet { .. } => "puppet",
        FilterVariant::OilPaintPlugin { .. } => "oil_paint_plugin",
        FilterVariant::HsbHsl { .. } => "hsb_hsl",
        FilterVariant::OilPaint { .. } => "oil_paint",
        FilterVariant::Liquify { .. } => "liquify",
        FilterVariant::PerspectiveWarp { .. } => "perspective_warp",
        FilterVariant::Curves { .. } => "curves",
        FilterVariant::Invert => "invert",
        FilterVariant::BrightnessContrast { .. } => "brightness_contrast",
    }
}

fn put_radius(map: &mut Map, key: &str, value: &RadiusFilter) {
    put(map, key, units_value_to_data(&value.radius));
}

fn radius_from_data(value: Option<&DataValue>) -> RadiusFilter {
    RadiusFilter {
        radius: units_value_or_default(value),
    }
}

#[expect(clippy::too_many_lines, reason = "flat filter payload serialization")]
fn put_variant_payload(variant: &FilterVariant, map: &mut Map) {
    match variant {
        FilterVariant::Average
        | FilterVariant::Blur
        | FilterVariant::BlurMore
        | FilterVariant::Despeckle
        | FilterVariant::Facet
        | FilterVariant::Fragment
        | FilterVariant::Sharpen
        | FilterVariant::SharpenEdges
        | FilterVariant::SharpenMore
        | FilterVariant::FindEdges
        | FilterVariant::Solarize
        | FilterVariant::NtscColors
        | FilterVariant::Invert => {}
        FilterVariant::BoxBlur(value)
        | FilterVariant::GaussianBlur(value)
        | FilterVariant::Median(value)
        | FilterVariant::HighPass(value)
        | FilterVariant::Maximum(value)
        | FilterVariant::Minimum(value) => put_radius(map, "radius", value),
        FilterVariant::MotionBlur { angle, distance } => {
            put_number(map, "angle", *angle);
            put(map, "distance", units_value_to_data(distance));
        }
        FilterVariant::RadialBlur {
            amount,
            method,
            quality,
        } => {
            put_number(map, "amount", *amount);
            put_enum(map, "method", *method, radial_blur_method_str);
            put_enum(map, "quality", *quality, radial_blur_quality_str);
        }
        FilterVariant::ShapeBlur {
            radius,
            custom_shape,
        } => {
            put(map, "radius", units_value_to_data(radius));
            put(map, "custom_shape", named_id_to_data(custom_shape));
        }
        FilterVariant::SmartBlur {
            radius,
            threshold,
            quality,
            mode,
        } => {
            put_number(map, "radius", *radius);
            put_number(map, "threshold", *threshold);
            put_enum(map, "quality", *quality, low_medium_high_str);
            put_enum(map, "mode", *mode, smart_blur_mode_str);
        }
        FilterVariant::SurfaceBlur { radius, threshold } => {
            put(map, "radius", units_value_to_data(radius));
            put_number(map, "threshold", *threshold);
        }
        FilterVariant::Displace {
            horizontal_scale,
            vertical_scale,
            displacement_map,
            undefined_areas,
            displacement_file,
        } => {
            put_number(map, "horizontal_scale", *horizontal_scale);
            put_number(map, "vertical_scale", *vertical_scale);
            put_enum(
                map,
                "displacement_map",
                *displacement_map,
                displacement_map_str,
            );
            put_enum(map, "undefined_areas", *undefined_areas, wrap_or_repeat_str);
            put(
                map,
                "displacement_file",
                displacement_file_to_data(displacement_file),
            );
        }
        FilterVariant::Pinch { amount } => put_number(map, "amount", *amount),
        FilterVariant::PolarCoordinates { conversion } => {
            put_enum(map, "conversion", *conversion, polar_conversion_str);
        }
        FilterVariant::Ripple { amount, size } => {
            put_number(map, "amount", *amount);
            put_enum(map, "size", *size, small_medium_large_str);
        }
        FilterVariant::Shear {
            shear_points,
            shear_start,
            shear_end,
            undefined_areas,
        } => {
            put(map, "shear_points", points_to_data(shear_points));
            put_number(map, "shear_start", *shear_start);
            put_number(map, "shear_end", *shear_end);
            put_enum(map, "undefined_areas", *undefined_areas, wrap_or_repeat_str);
        }
        FilterVariant::Spherize { amount, mode } => {
            put_number(map, "amount", *amount);
            put_enum(map, "mode", *mode, spherize_mode_str);
        }
        FilterVariant::Twirl { angle } => put_number(map, "angle", *angle),
        FilterVariant::Wave {
            number_of_generators,
            wave_type,
            wavelength,
            amplitude,
            scale,
            random_seed,
            undefined_areas,
        } => {
            put_number(map, "number_of_generators", *number_of_generators);
            put_enum(map, "wave_type", *wave_type, wave_type_str);
            put(map, "wavelength", min_max_to_data(wavelength));
            put(map, "amplitude", min_max_to_data(amplitude));
            put(map, "scale", point_to_data(scale));
            put_number(map, "random_seed", *random_seed);
            put_enum(map, "undefined_areas", *undefined_areas, wrap_or_repeat_str);
        }
        FilterVariant::ZigZag {
            amount,
            ridges,
            style,
        } => {
            put_number(map, "amount", *amount);
            put_number(map, "ridges", *ridges);
            put_enum(map, "style", *style, zig_zag_style_str);
        }
        FilterVariant::AddNoise {
            amount,
            distribution,
            monochromatic,
            random_seed,
        } => {
            put_number(map, "amount", *amount);
            put_enum(map, "distribution", *distribution, noise_distribution_str);
            put_bool(map, "monochromatic", *monochromatic);
            put_number(map, "random_seed", *random_seed);
        }
        FilterVariant::DustAndScratches { radius, threshold } => {
            put_number(map, "radius", *radius);
            put_number(map, "threshold", *threshold);
        }
        FilterVariant::ReduceNoise {
            preset,
            remove_jpeg_artifact,
            reduce_color_noise,
            sharpen_details,
            channel_denoise,
        } => {
            put_str(map, "preset", preset);
            put_bool(map, "remove_jpeg_artifact", *remove_jpeg_artifact);
            put_number(map, "reduce_color_noise", *reduce_color_noise);
            put_number(map, "sharpen_details", *sharpen_details);
            put(
                map,
                "channel_denoise",
                DataValue::Array(
                    channel_denoise
                        .iter()
                        .map(channel_denoise_to_data)
                        .collect(),
                ),
            );
        }
        FilterVariant::ColorHalftone {
            radius,
            angle1,
            angle2,
            angle3,
            angle4,
        } => {
            put_number(map, "radius", *radius);
            put_number(map, "angle1", *angle1);
            put_number(map, "angle2", *angle2);
            put_number(map, "angle3", *angle3);
            put_number(map, "angle4", *angle4);
        }
        FilterVariant::Crystallize {
            cell_size,
            random_seed,
        }
        | FilterVariant::Pointillize {
            cell_size,
            random_seed,
        } => {
            put_number(map, "cell_size", *cell_size);
            put_number(map, "random_seed", *random_seed);
        }
        FilterVariant::Mezzotint {
            mezzotint_type,
            random_seed,
        } => {
            put_enum(map, "mezzotint_type", *mezzotint_type, mezzotint_type_str);
            put_number(map, "random_seed", *random_seed);
        }
        FilterVariant::Mosaic { cell_size } => {
            put(map, "cell_size", units_value_to_data(cell_size));
        }
        FilterVariant::Clouds { random_seed } | FilterVariant::DifferenceClouds { random_seed } => {
            put_number(map, "random_seed", *random_seed);
        }
        FilterVariant::Fibers {
            variance,
            strength,
            random_seed,
        } => {
            put_number(map, "variance", *variance);
            put_number(map, "strength", *strength);
            put_number(map, "random_seed", *random_seed);
        }
        FilterVariant::LensFlare {
            brightness,
            position,
            lens_type,
        } => {
            put_number(map, "brightness", *brightness);
            put(map, "position", point_to_data(position));
            put_enum(map, "lens_type", *lens_type, lens_type_str);
        }
        FilterVariant::SmartSharpen {
            amount,
            radius,
            threshold,
            angle,
            more_accurate,
            blur,
            preset,
            shadow,
            highlight,
        } => {
            put_number(map, "amount", *amount);
            put(map, "radius", units_value_to_data(radius));
            put_number(map, "threshold", *threshold);
            put_number(map, "angle", *angle);
            put_bool(map, "more_accurate", *more_accurate);
            put_enum(map, "blur", *blur, smart_sharpen_blur_str);
            put_str(map, "preset", preset);
            put(map, "shadow", smart_sharpen_tone_to_data(shadow));
            put(map, "highlight", smart_sharpen_tone_to_data(highlight));
        }
        FilterVariant::UnsharpMask {
            amount,
            radius,
            threshold,
        } => {
            put_number(map, "amount", *amount);
            put(map, "radius", units_value_to_data(radius));
            put_number(map, "threshold", *threshold);
        }
        FilterVariant::Diffuse { mode, random_seed } => {
            put_enum(map, "mode", *mode, diffuse_mode_str);
            put_number(map, "random_seed", *random_seed);
        }
        FilterVariant::Emboss {
            angle,
            height,
            amount,
        } => {
            put_number(map, "angle", *angle);
            put_number(map, "height", *height);
            put_number(map, "amount", *amount);
        }
        FilterVariant::Extrude {
            extrude_type,
            size,
            depth,
            depth_mode,
            random_seed,
            solid_front_faces,
            mask_incomplete_blocks,
        } => {
            put_enum(map, "extrude_type", *extrude_type, extrude_type_str);
            put_number(map, "size", *size);
            put_number(map, "depth", *depth);
            put_enum(map, "depth_mode", *depth_mode, extrude_depth_mode_str);
            put_number(map, "random_seed", *random_seed);
            put_bool(map, "solid_front_faces", *solid_front_faces);
            put_bool(map, "mask_incomplete_blocks", *mask_incomplete_blocks);
        }
        FilterVariant::Tiles {
            number_of_tiles,
            maximum_offset,
            fill_empty_area_with,
            random_seed,
        } => {
            put_number(map, "number_of_tiles", *number_of_tiles);
            put_number(map, "maximum_offset", *maximum_offset);
            put_enum(
                map,
                "fill_empty_area_with",
                *fill_empty_area_with,
                tiles_fill_str,
            );
            put_number(map, "random_seed", *random_seed);
        }
        FilterVariant::TraceContour { level, edge } => {
            put_number(map, "level", *level);
            put_enum(map, "edge", *edge, lower_upper_str);
        }
        FilterVariant::Wind { method, direction } => {
            put_enum(map, "method", *method, wind_method_str);
            put_enum(map, "direction", *direction, left_right_str);
        }
        FilterVariant::DeInterlace {
            eliminate,
            new_fields_by,
        } => {
            put_enum(map, "eliminate", *eliminate, de_interlace_eliminate_str);
            put_enum(
                map,
                "new_fields_by",
                *new_fields_by,
                de_interlace_new_fields_str,
            );
        }
        FilterVariant::Custom {
            scale,
            offset,
            matrix,
        } => {
            put_number(map, "scale", *scale);
            put_number(map, "offset", *offset);
            put(map, "matrix", numbers_to_data(matrix));
        }
        FilterVariant::Offset {
            horizontal,
            vertical,
            undefined_areas,
        } => {
            put_number(map, "horizontal", *horizontal);
            put_number(map, "vertical", *vertical);
            put_enum(
                map,
                "undefined_areas",
                *undefined_areas,
                offset_undefined_areas_str,
            );
        }
        FilterVariant::Puppet {
            rigid_type,
            bounds,
            puppet_shape_list,
        } => {
            put_bool(map, "rigid_type", *rigid_type);
            put(map, "bounds", points_to_data(bounds));
            put(
                map,
                "puppet_shape_list",
                DataValue::Array(puppet_shape_list.iter().map(puppet_shape_to_data).collect()),
            );
        }
        FilterVariant::OilPaintPlugin {
            name,
            gpu,
            lighting,
            parameters,
        } => {
            put_str(map, "name", name);
            put_bool(map, "gpu", *gpu);
            put_bool(map, "lighting", *lighting);
            put(
                map,
                "parameters",
                DataValue::Array(parameters.iter().map(named_value_to_data).collect()),
            );
        }
        FilterVariant::HsbHsl {
            input_mode,
            row_order,
        } => {
            put_enum(map, "input_mode", *input_mode, rgb_hsb_hsl_str);
            put_enum(map, "row_order", *row_order, rgb_hsb_hsl_str);
        }
        FilterVariant::OilPaint {
            lighting_on,
            stylization,
            cleanliness,
            brush_scale,
            micro_brush,
            light_direction,
            specularity,
        } => {
            put_bool(map, "lighting_on", *lighting_on);
            put_number(map, "stylization", *stylization);
            put_number(map, "cleanliness", *cleanliness);
            put_number(map, "brush_scale", *brush_scale);
            put_number(map, "micro_brush", *micro_brush);
            put_number(map, "light_direction", *light_direction);
            put_number(map, "specularity", *specularity);
        }
        FilterVariant::Liquify { liquify_mesh } => {
            put(map, "liquify_mesh", bytes_to_data(liquify_mesh));
        }
        FilterVariant::PerspectiveWarp {
            quads,
            vertices,
            warped_vertices,
        } => {
            put(map, "quads", nested_numbers_to_data(quads));
            put(map, "vertices", units_points_to_data(vertices));
            put(
                map,
                "warped_vertices",
                units_points_to_data(warped_vertices),
            );
        }
        FilterVariant::Curves {
            preset_kind,
            adjustments,
        } => {
            put_enum(map, "preset_kind", *preset_kind, curves_preset_kind_str);
            if let Some(items) = adjustments {
                put(
                    map,
                    "adjustments",
                    DataValue::Array(items.iter().map(curves_filter_adjustment_to_data).collect()),
                );
            }
        }
        FilterVariant::BrightnessContrast {
            brightness,
            contrast,
            use_legacy,
        } => {
            put_number(map, "brightness", *brightness);
            put_number(map, "contrast", *contrast);
            put_bool(map, "use_legacy", *use_legacy);
        }
    }
}

fn variant_from_map(map: &Map) -> Option<FilterVariant> {
    let kind = str_at(map, "type")?;
    let unit = match kind {
        "average" => Some(FilterVariant::Average),
        "blur" => Some(FilterVariant::Blur),
        "blur_more" => Some(FilterVariant::BlurMore),
        "despeckle" => Some(FilterVariant::Despeckle),
        "facet" => Some(FilterVariant::Facet),
        "fragment" => Some(FilterVariant::Fragment),
        "sharpen" => Some(FilterVariant::Sharpen),
        "sharpen_edges" => Some(FilterVariant::SharpenEdges),
        "sharpen_more" => Some(FilterVariant::SharpenMore),
        "find_edges" => Some(FilterVariant::FindEdges),
        "solarize" => Some(FilterVariant::Solarize),
        "ntsc_colors" => Some(FilterVariant::NtscColors),
        "invert" => Some(FilterVariant::Invert),
        _ => None,
    };
    if let Some(variant) = unit {
        return Some(variant);
    }
    let variant = match kind {
        "box_blur" => FilterVariant::BoxBlur(radius_from_data(map.get("radius"))),
        "gaussian_blur" => FilterVariant::GaussianBlur(radius_from_data(map.get("radius"))),
        "median" => FilterVariant::Median(radius_from_data(map.get("radius"))),
        "high_pass" => FilterVariant::HighPass(radius_from_data(map.get("radius"))),
        "maximum" => FilterVariant::Maximum(radius_from_data(map.get("radius"))),
        "minimum" => FilterVariant::Minimum(radius_from_data(map.get("radius"))),
        "motion_blur" => FilterVariant::MotionBlur {
            angle: num_or_default(map, "angle"),
            distance: units_value_or_default(map.get("distance")),
        },
        "radial_blur" => FilterVariant::RadialBlur {
            amount: num_or_default(map, "amount"),
            method: enum_at(map, "method", radial_blur_method_from_str)
                .unwrap_or(RadialBlurMethod::Spin),
            quality: enum_at(map, "quality", radial_blur_quality_from_str)
                .unwrap_or(RadialBlurQuality::Draft),
        },
        "shape_blur" => FilterVariant::ShapeBlur {
            radius: units_value_or_default(map.get("radius")),
            custom_shape: map
                .get("custom_shape")
                .map(named_id_from_data)
                .unwrap_or_default(),
        },
        "smart_blur" => FilterVariant::SmartBlur {
            radius: num_or_default(map, "radius"),
            threshold: num_or_default(map, "threshold"),
            quality: enum_at(map, "quality", low_medium_high_from_str)
                .unwrap_or(LowMediumHigh::Low),
            mode: enum_at(map, "mode", smart_blur_mode_from_str).unwrap_or(SmartBlurMode::Normal),
        },
        "surface_blur" => FilterVariant::SurfaceBlur {
            radius: units_value_or_default(map.get("radius")),
            threshold: num_or_default(map, "threshold"),
        },
        "displace" => FilterVariant::Displace {
            horizontal_scale: num_or_default(map, "horizontal_scale"),
            vertical_scale: num_or_default(map, "vertical_scale"),
            displacement_map: enum_at(map, "displacement_map", displacement_map_from_str)
                .unwrap_or(DisplacementMap::StretchToFit),
            undefined_areas: enum_at(map, "undefined_areas", wrap_or_repeat_from_str)
                .unwrap_or(WrapOrRepeat::WrapAround),
            displacement_file: map
                .get("displacement_file")
                .map(displacement_file_from_data)
                .unwrap_or_default(),
        },
        "pinch" => FilterVariant::Pinch {
            amount: num_or_default(map, "amount"),
        },
        "polar_coordinates" => FilterVariant::PolarCoordinates {
            conversion: enum_at(map, "conversion", polar_conversion_from_str)
                .unwrap_or(PolarConversion::RectangularToPolar),
        },
        "ripple" => FilterVariant::Ripple {
            amount: num_or_default(map, "amount"),
            size: enum_at(map, "size", small_medium_large_from_str)
                .unwrap_or(SmallMediumLarge::Small),
        },
        "shear" => FilterVariant::Shear {
            shear_points: points_at(map, "shear_points"),
            shear_start: num_or_default(map, "shear_start"),
            shear_end: num_or_default(map, "shear_end"),
            undefined_areas: enum_at(map, "undefined_areas", wrap_or_repeat_from_str)
                .unwrap_or(WrapOrRepeat::WrapAround),
        },
        "spherize" => FilterVariant::Spherize {
            amount: num_or_default(map, "amount"),
            mode: enum_at(map, "mode", spherize_mode_from_str).unwrap_or(SpherizeMode::Normal),
        },
        "twirl" => FilterVariant::Twirl {
            angle: num_or_default(map, "angle"),
        },
        "wave" => FilterVariant::Wave {
            number_of_generators: num_or_default(map, "number_of_generators"),
            wave_type: enum_at(map, "wave_type", wave_type_from_str).unwrap_or(WaveType::Sine),
            wavelength: map
                .get("wavelength")
                .map(min_max_from_data)
                .unwrap_or_default(),
            amplitude: map
                .get("amplitude")
                .map(min_max_from_data)
                .unwrap_or_default(),
            scale: map.get("scale").map(point_from_data).unwrap_or_default(),
            random_seed: num_or_default(map, "random_seed"),
            undefined_areas: enum_at(map, "undefined_areas", wrap_or_repeat_from_str)
                .unwrap_or(WrapOrRepeat::WrapAround),
        },
        "zig_zag" => FilterVariant::ZigZag {
            amount: num_or_default(map, "amount"),
            ridges: num_or_default(map, "ridges"),
            style: enum_at(map, "style", zig_zag_style_from_str)
                .unwrap_or(ZigZagStyle::AroundCenter),
        },
        "add_noise" => FilterVariant::AddNoise {
            amount: num_or_default(map, "amount"),
            distribution: enum_at(map, "distribution", noise_distribution_from_str)
                .unwrap_or(NoiseDistribution::Uniform),
            monochromatic: bool_or_default(map, "monochromatic"),
            random_seed: num_or_default(map, "random_seed"),
        },
        "dust_and_scratches" => FilterVariant::DustAndScratches {
            radius: num_or_default(map, "radius"),
            threshold: num_or_default(map, "threshold"),
        },
        "reduce_noise" => FilterVariant::ReduceNoise {
            preset: str_or_default(map, "preset"),
            remove_jpeg_artifact: bool_or_default(map, "remove_jpeg_artifact"),
            reduce_color_noise: num_or_default(map, "reduce_color_noise"),
            sharpen_details: num_or_default(map, "sharpen_details"),
            channel_denoise: array_at(map, "channel_denoise")
                .map(|items| items.iter().map(channel_denoise_from_data).collect())
                .unwrap_or_default(),
        },
        "color_halftone" => FilterVariant::ColorHalftone {
            radius: num_or_default(map, "radius"),
            angle1: num_or_default(map, "angle1"),
            angle2: num_or_default(map, "angle2"),
            angle3: num_or_default(map, "angle3"),
            angle4: num_or_default(map, "angle4"),
        },
        "crystallize" => FilterVariant::Crystallize {
            cell_size: num_or_default(map, "cell_size"),
            random_seed: num_or_default(map, "random_seed"),
        },
        "pointillize" => FilterVariant::Pointillize {
            cell_size: num_or_default(map, "cell_size"),
            random_seed: num_or_default(map, "random_seed"),
        },
        "mezzotint" => FilterVariant::Mezzotint {
            mezzotint_type: enum_at(map, "mezzotint_type", mezzotint_type_from_str)
                .unwrap_or(MezzotintType::FineDots),
            random_seed: num_or_default(map, "random_seed"),
        },
        "mosaic" => FilterVariant::Mosaic {
            cell_size: units_value_or_default(map.get("cell_size")),
        },
        "clouds" => FilterVariant::Clouds {
            random_seed: num_or_default(map, "random_seed"),
        },
        "difference_clouds" => FilterVariant::DifferenceClouds {
            random_seed: num_or_default(map, "random_seed"),
        },
        "fibers" => FilterVariant::Fibers {
            variance: num_or_default(map, "variance"),
            strength: num_or_default(map, "strength"),
            random_seed: num_or_default(map, "random_seed"),
        },
        "lens_flare" => FilterVariant::LensFlare {
            brightness: num_or_default(map, "brightness"),
            position: map.get("position").map(point_from_data).unwrap_or_default(),
            lens_type: enum_at(map, "lens_type", lens_type_from_str)
                .unwrap_or(LensType::Zoom50To300),
        },
        "smart_sharpen" => FilterVariant::SmartSharpen {
            amount: num_or_default(map, "amount"),
            radius: units_value_or_default(map.get("radius")),
            threshold: num_or_default(map, "threshold"),
            angle: num_or_default(map, "angle"),
            more_accurate: bool_or_default(map, "more_accurate"),
            blur: enum_at(map, "blur", smart_sharpen_blur_from_str)
                .unwrap_or(SmartSharpenBlur::GaussianBlur),
            preset: str_or_default(map, "preset"),
            shadow: map
                .get("shadow")
                .map(smart_sharpen_tone_from_data)
                .unwrap_or_default(),
            highlight: map
                .get("highlight")
                .map(smart_sharpen_tone_from_data)
                .unwrap_or_default(),
        },
        "unsharp_mask" => FilterVariant::UnsharpMask {
            amount: num_or_default(map, "amount"),
            radius: units_value_or_default(map.get("radius")),
            threshold: num_or_default(map, "threshold"),
        },
        "diffuse" => FilterVariant::Diffuse {
            mode: enum_at(map, "mode", diffuse_mode_from_str).unwrap_or(DiffuseMode::Normal),
            random_seed: num_or_default(map, "random_seed"),
        },
        "emboss" => FilterVariant::Emboss {
            angle: num_or_default(map, "angle"),
            height: num_or_default(map, "height"),
            amount: num_or_default(map, "amount"),
        },
        "extrude" => FilterVariant::Extrude {
            extrude_type: enum_at(map, "extrude_type", extrude_type_from_str)
                .unwrap_or(ExtrudeType::Blocks),
            size: num_or_default(map, "size"),
            depth: num_or_default(map, "depth"),
            depth_mode: enum_at(map, "depth_mode", extrude_depth_mode_from_str)
                .unwrap_or(ExtrudeDepthMode::Random),
            random_seed: num_or_default(map, "random_seed"),
            solid_front_faces: bool_or_default(map, "solid_front_faces"),
            mask_incomplete_blocks: bool_or_default(map, "mask_incomplete_blocks"),
        },
        "tiles" => FilterVariant::Tiles {
            number_of_tiles: num_or_default(map, "number_of_tiles"),
            maximum_offset: num_or_default(map, "maximum_offset"),
            fill_empty_area_with: enum_at(map, "fill_empty_area_with", tiles_fill_from_str)
                .unwrap_or(TilesFill::BackgroundColor),
            random_seed: num_or_default(map, "random_seed"),
        },
        "trace_contour" => FilterVariant::TraceContour {
            level: num_or_default(map, "level"),
            edge: enum_at(map, "edge", lower_upper_from_str).unwrap_or(LowerUpper::Lower),
        },
        "wind" => FilterVariant::Wind {
            method: enum_at(map, "method", wind_method_from_str).unwrap_or(WindMethod::Wind),
            direction: enum_at(map, "direction", left_right_from_str).unwrap_or(LeftRight::Left),
        },
        "de_interlace" => FilterVariant::DeInterlace {
            eliminate: enum_at(map, "eliminate", de_interlace_eliminate_from_str)
                .unwrap_or(DeInterlaceEliminate::OddLines),
            new_fields_by: enum_at(map, "new_fields_by", de_interlace_new_fields_from_str)
                .unwrap_or(DeInterlaceNewFields::Duplication),
        },
        "custom" => FilterVariant::Custom {
            scale: num_or_default(map, "scale"),
            offset: num_or_default(map, "offset"),
            matrix: numbers_at(map, "matrix"),
        },
        "offset" => FilterVariant::Offset {
            horizontal: num_or_default(map, "horizontal"),
            vertical: num_or_default(map, "vertical"),
            undefined_areas: enum_at(map, "undefined_areas", offset_undefined_areas_from_str)
                .unwrap_or(OffsetUndefinedAreas::SetToTransparent),
        },
        "puppet" => FilterVariant::Puppet {
            rigid_type: bool_or_default(map, "rigid_type"),
            bounds: points_at(map, "bounds"),
            puppet_shape_list: array_at(map, "puppet_shape_list")
                .map(|items| items.iter().map(puppet_shape_from_data).collect())
                .unwrap_or_default(),
        },
        "oil_paint_plugin" => FilterVariant::OilPaintPlugin {
            name: str_or_default(map, "name"),
            gpu: bool_or_default(map, "gpu"),
            lighting: bool_or_default(map, "lighting"),
            parameters: array_at(map, "parameters")
                .map(|items| items.iter().map(named_value_from_data).collect())
                .unwrap_or_default(),
        },
        "hsb_hsl" => FilterVariant::HsbHsl {
            input_mode: enum_at(map, "input_mode", rgb_hsb_hsl_from_str).unwrap_or(RgbHsbHsl::Rgb),
            row_order: enum_at(map, "row_order", rgb_hsb_hsl_from_str).unwrap_or(RgbHsbHsl::Rgb),
        },
        "oil_paint" => FilterVariant::OilPaint {
            lighting_on: bool_or_default(map, "lighting_on"),
            stylization: num_or_default(map, "stylization"),
            cleanliness: num_or_default(map, "cleanliness"),
            brush_scale: num_or_default(map, "brush_scale"),
            micro_brush: num_or_default(map, "micro_brush"),
            light_direction: num_or_default(map, "light_direction"),
            specularity: num_or_default(map, "specularity"),
        },
        "liquify" => FilterVariant::Liquify {
            liquify_mesh: map
                .get("liquify_mesh")
                .map(bytes_from_data)
                .unwrap_or_default(),
        },
        "perspective_warp" => FilterVariant::PerspectiveWarp {
            quads: map
                .get("quads")
                .map(nested_numbers_from_data)
                .unwrap_or_default(),
            vertices: map
                .get("vertices")
                .map(units_points_from_data)
                .unwrap_or_default(),
            warped_vertices: map
                .get("warped_vertices")
                .map(units_points_from_data)
                .unwrap_or_default(),
        },
        "curves" => FilterVariant::Curves {
            preset_kind: enum_at(map, "preset_kind", curves_preset_kind_from_str)
                .unwrap_or(CurvesPresetKind::Custom),
            adjustments: array_at(map, "adjustments").map(|items| {
                items
                    .iter()
                    .filter_map(curves_filter_adjustment_from_data)
                    .collect()
            }),
        },
        "brightness_contrast" => FilterVariant::BrightnessContrast {
            brightness: num_or_default(map, "brightness"),
            contrast: num_or_default(map, "contrast"),
            use_legacy: bool_or_default(map, "use_legacy"),
        },
        _ => return None,
    };
    Some(variant)
}

fn filter_to_data(filter: &Filter) -> DataValue {
    let mut map = Map::new();
    let mut payload = Map::new();
    put_str(&mut payload, "type", variant_tag(&filter.variant));
    put_variant_payload(&filter.variant, &mut payload);
    put(&mut map, "variant", DataValue::Object(payload));
    put_str(&mut map, "name", &filter.name);
    put_number(&mut map, "opacity", filter.opacity);
    put_enum(&mut map, "blend_mode", filter.blend_mode, blend_mode_str);
    put_bool(&mut map, "enabled", filter.enabled);
    put_bool(&mut map, "has_options", filter.has_options);
    put(
        &mut map,
        "foreground_color",
        color_to_data(&filter.foreground_color),
    );
    put(
        &mut map,
        "background_color",
        color_to_data(&filter.background_color),
    );
    DataValue::Object(map)
}

fn filter_from_data(value: &DataValue) -> Option<Filter> {
    let map = map_of(value)?;
    let variant = map
        .get("variant")
        .and_then(map_of)
        .and_then(variant_from_map)?;
    Some(Filter {
        variant,
        name: str_or_default(map, "name"),
        opacity: num_or_default(map, "opacity"),
        blend_mode: enum_at(map, "blend_mode", blend_mode_from_str).unwrap_or(BlendMode::Normal),
        enabled: bool_or_default(map, "enabled"),
        has_options: bool_or_default(map, "has_options"),
        foreground_color: map
            .get("foreground_color")
            .and_then(color_from_data)
            .unwrap_or_else(default_color),
        background_color: map
            .get("background_color")
            .and_then(color_from_data)
            .unwrap_or_else(default_color),
    })
}

fn placed_filter_to_data(filter: &PlacedLayerFilter) -> DataValue {
    let mut map = Map::new();
    put_bool(&mut map, "enabled", filter.enabled);
    put_bool(&mut map, "valid_at_position", filter.valid_at_position);
    put_bool(&mut map, "mask_enabled", filter.mask_enabled);
    put_bool(&mut map, "mask_linked", filter.mask_linked);
    put_bool(
        &mut map,
        "mask_extend_with_white",
        filter.mask_extend_with_white,
    );
    put(
        &mut map,
        "list",
        DataValue::Array(filter.list.iter().map(filter_to_data).collect()),
    );
    DataValue::Object(map)
}

fn placed_filter_from_data(value: &DataValue) -> Option<PlacedLayerFilter> {
    let map = map_of(value)?;
    Some(PlacedLayerFilter {
        enabled: bool_or_default(map, "enabled"),
        valid_at_position: bool_or_default(map, "valid_at_position"),
        mask_enabled: bool_or_default(map, "mask_enabled"),
        mask_linked: bool_or_default(map, "mask_linked"),
        mask_extend_with_white: bool_or_default(map, "mask_extend_with_white"),
        list: array_at(map, "list")
            .map(|items| items.iter().filter_map(filter_from_data).collect())
            .unwrap_or_default(),
    })
}

fn placed_is_empty(placed: &PlacedLayer) -> bool {
    placed.id.is_empty()
        && placed.placed.is_none()
        && placed.layer_type.is_none()
        && placed.page_number.is_none()
        && placed.total_pages.is_none()
        && placed.frame_step.is_none()
        && placed.duration.is_none()
        && placed.frame_count.is_none()
        && placed.transform.is_empty()
        && placed.non_affine_transform.is_none()
        && placed.width.is_none()
        && placed.height.is_none()
        && placed.resolution.is_none()
        && placed.warp.is_none()
        && placed.crop.is_none()
        && placed.comp.is_none()
        && placed.comp_info.is_none()
        && placed.filter.is_none()
}

/// Serializes a placed-layer descriptor, returning `None` for an empty descriptor.
pub(crate) fn placed_to_data(placed: &PlacedLayer) -> Option<DataValue> {
    if placed_is_empty(placed) {
        return None;
    }
    let mut map = Map::new();
    if !placed.id.is_empty() {
        put_str(&mut map, "id", &placed.id);
    }
    put_str_opt(&mut map, "placed", placed.placed.as_deref());
    put_enum_opt(&mut map, "layer_type", placed.layer_type, placed_type_str);
    put_f64(&mut map, "page_number", placed.page_number);
    put_f64(&mut map, "total_pages", placed.total_pages);
    if let Some(step) = &placed.frame_step {
        put(&mut map, "frame_step", num_denom_to_data(step));
    }
    if let Some(duration) = &placed.duration {
        put(&mut map, "duration", num_denom_to_data(duration));
    }
    put_f64(&mut map, "frame_count", placed.frame_count);
    if !placed.transform.is_empty() {
        put(&mut map, "transform", numbers_to_data(&placed.transform));
    }
    numbers_opt_to_data(
        &mut map,
        "non_affine_transform",
        placed.non_affine_transform.as_ref(),
    );
    put_f64(&mut map, "width", placed.width);
    put_f64(&mut map, "height", placed.height);
    units_value_opt_to_data(&mut map, "resolution", placed.resolution.as_ref());
    if let Some(warp) = &placed.warp {
        put(&mut map, "warp", warp_to_data(warp));
    }
    put_f64(&mut map, "crop", placed.crop);
    put_f64(&mut map, "comp", placed.comp);
    if let Some(comp_info) = &placed.comp_info {
        put(&mut map, "comp_info", comp_info_to_data(comp_info));
    }
    if let Some(filter) = &placed.filter {
        put(&mut map, "filter", placed_filter_to_data(filter));
    }
    Some(DataValue::Object(map))
}

/// Restores a placed-layer descriptor from metadata, returning `None` for unknown or empty input.
pub(crate) fn placed_from_data(value: &DataValue) -> Option<PlacedLayer> {
    let map = map_of(value)?;
    let placed = PlacedLayer {
        id: str_or_default(map, "id"),
        placed: str_at(map, "placed").map(str::to_owned),
        layer_type: enum_at(map, "layer_type", placed_type_from_str),
        page_number: num_at(map, "page_number"),
        total_pages: num_at(map, "total_pages"),
        frame_step: map.get("frame_step").map(num_denom_from_data),
        duration: map.get("duration").map(num_denom_from_data),
        frame_count: num_at(map, "frame_count"),
        transform: numbers_at(map, "transform"),
        non_affine_transform: numbers_opt_at(map, "non_affine_transform"),
        width: num_at(map, "width"),
        height: num_at(map, "height"),
        resolution: map.get("resolution").map(units_value_from_data),
        warp: map.get("warp").and_then(warp_from_data),
        crop: num_at(map, "crop"),
        comp: num_at(map, "comp"),
        comp_info: map.get("comp_info").and_then(comp_info_from_data),
        filter: map.get("filter").and_then(placed_filter_from_data),
    };
    if placed_is_empty(&placed) {
        return None;
    }
    Some(placed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ag_psd::psd::{Rgb, Rgba};

    fn units(value: f64) -> UnitsValue {
        UnitsValue {
            units: Units::Pixels,
            value,
        }
    }

    fn units_point(x: f64, y: f64) -> UnitsPoint {
        UnitsPoint {
            x: units(x),
            y: units(y),
        }
    }

    fn filter(variant: FilterVariant, name: &str) -> Filter {
        Filter {
            variant,
            name: name.to_owned(),
            opacity: 80.0,
            blend_mode: BlendMode::Multiply,
            enabled: true,
            has_options: true,
            foreground_color: Color::Rgba(Rgba {
                r: 10.0,
                g: 20.0,
                b: 30.0,
                a: 255.0,
            }),
            background_color: Color::Rgb(Rgb {
                r: 200.0,
                g: 210.0,
                b: 220.0,
            }),
        }
    }

    fn puppet_point(x: f64, y: f64) -> PuppetMeshPoint {
        PuppetMeshPoint {
            anchor: units_point(x, y),
            forward: units_point(x + 1.0, y + 1.0),
            backward: units_point(x - 1.0, y - 1.0),
            smooth: true,
        }
    }

    fn full_placed() -> PlacedLayer {
        PlacedLayer {
            id: String::from("20953ddb-9391-11ec-b4f1-c15674f50bc4"),
            placed: Some(String::from("placed-id")),
            layer_type: Some(PlacedLayerType::Vector),
            page_number: Some(1.0),
            total_pages: Some(3.0),
            frame_step: Some(NumDenom {
                numerator: 2.0,
                denominator: 30.0,
            }),
            duration: Some(NumDenom {
                numerator: 1.0,
                denominator: 24.0,
            }),
            frame_count: Some(12.0),
            transform: vec![0.0, 0.0, 100.0, 0.0, 100.0, 80.0, 0.0, 80.0],
            non_affine_transform: Some(vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]),
            width: Some(100.0),
            height: Some(80.0),
            resolution: Some(UnitsValue {
                units: Units::Density,
                value: 72.0,
            }),
            warp: Some(Warp {
                style: Some(WarpStyle::Custom),
                value: Some(1.5),
                values: Some(vec![1.0, 2.0, 3.0]),
                perspective: Some(0.5),
                perspective_other: Some(-0.5),
                rotate: Some(Orientation::Vertical),
                bounds: Some(UnitsBounds {
                    top: units(10.0),
                    left: units(20.0),
                    right: units(110.0),
                    bottom: units(90.0),
                }),
                u_order: Some(3.0),
                v_order: Some(4.0),
                deform_num_rows: Some(5.0),
                deform_num_cols: Some(6.0),
                custom_envelope_warp: Some(CustomEnvelopeWarp {
                    quilt_slice_x: Some(vec![0.25, 0.75]),
                    quilt_slice_y: Some(vec![0.5, 0.5]),
                    mesh_points: vec![
                        PointF { x: 0.0, y: 0.0 },
                        PointF { x: 1.0, y: 0.0 },
                        PointF { x: 0.0, y: 1.0 },
                        PointF { x: 1.0, y: 1.0 },
                    ],
                }),
            }),
            crop: Some(5.0),
            comp: Some(2.0),
            comp_info: Some(CompInfo {
                comp_id: 7.0,
                original_comp_id: 3.0,
            }),
            filter: Some(PlacedLayerFilter {
                enabled: true,
                valid_at_position: true,
                mask_enabled: false,
                mask_linked: true,
                mask_extend_with_white: false,
                list: vec![
                    filter(
                        FilterVariant::GaussianBlur(RadiusFilter { radius: units(3.5) }),
                        "Gaussian Blur",
                    ),
                    filter(
                        FilterVariant::MotionBlur {
                            angle: 45.0,
                            distance: units(12.0),
                        },
                        "Motion Blur",
                    ),
                    filter(
                        FilterVariant::RadialBlur {
                            amount: 15.0,
                            method: RadialBlurMethod::Zoom,
                            quality: RadialBlurQuality::Best,
                        },
                        "Radial Blur",
                    ),
                    filter(
                        FilterVariant::ShapeBlur {
                            radius: units(5.0),
                            custom_shape: NamedId {
                                name: String::from("Triangle"),
                                id: String::from("shape-id"),
                            },
                        },
                        "Shape Blur",
                    ),
                    filter(
                        FilterVariant::SmartBlur {
                            radius: 4.0,
                            threshold: 10.0,
                            quality: LowMediumHigh::High,
                            mode: SmartBlurMode::OverlayEdge,
                        },
                        "Smart Blur",
                    ),
                    filter(
                        FilterVariant::Displace {
                            horizontal_scale: 10.0,
                            vertical_scale: 20.0,
                            displacement_map: DisplacementMap::Tile,
                            undefined_areas: WrapOrRepeat::RepeatEdgePixels,
                            displacement_file: DisplacementFile {
                                signature: String::from("8BPS"),
                                path: String::from("map.psd"),
                            },
                        },
                        "Displace",
                    ),
                    filter(
                        FilterVariant::Shear {
                            shear_points: vec![
                                PointF { x: 0.0, y: 0.0 },
                                PointF { x: 1.0, y: 1.0 },
                            ],
                            shear_start: 10.0,
                            shear_end: 20.0,
                            undefined_areas: WrapOrRepeat::WrapAround,
                        },
                        "Shear",
                    ),
                    filter(
                        FilterVariant::Wave {
                            number_of_generators: 5.0,
                            wave_type: WaveType::Triangle,
                            wavelength: MinMax {
                                min: 10.0,
                                max: 20.0,
                            },
                            amplitude: MinMax {
                                min: 5.0,
                                max: 15.0,
                            },
                            scale: PointF { x: 50.0, y: 100.0 },
                            random_seed: 7.0,
                            undefined_areas: WrapOrRepeat::WrapAround,
                        },
                        "Wave",
                    ),
                    filter(
                        FilterVariant::AddNoise {
                            amount: 0.2,
                            distribution: NoiseDistribution::Gaussian,
                            monochromatic: true,
                            random_seed: 11.0,
                        },
                        "Add Noise",
                    ),
                    filter(
                        FilterVariant::ReduceNoise {
                            preset: String::from("strong"),
                            remove_jpeg_artifact: true,
                            reduce_color_noise: 0.5,
                            sharpen_details: 0.3,
                            channel_denoise: vec![ChannelDenoise {
                                channels: vec![DenoiseChannel::Red, DenoiseChannel::Composite],
                                amount: 0.4,
                                preserve_details: Some(60.0),
                            }],
                        },
                        "Reduce Noise",
                    ),
                    filter(
                        FilterVariant::ColorHalftone {
                            radius: 4.0,
                            angle1: 45.0,
                            angle2: 15.0,
                            angle3: 75.0,
                            angle4: 0.0,
                        },
                        "Color Halftone",
                    ),
                    filter(
                        FilterVariant::Mezzotint {
                            mezzotint_type: MezzotintType::ShortStrokes,
                            random_seed: 9.0,
                        },
                        "Mezzotint",
                    ),
                    filter(
                        FilterVariant::LensFlare {
                            brightness: 120.0,
                            position: PointF { x: 30.0, y: 40.0 },
                            lens_type: LensType::Prime105,
                        },
                        "Lens Flare",
                    ),
                    filter(
                        FilterVariant::SmartSharpen {
                            amount: 0.75,
                            radius: units(2.0),
                            threshold: 5.0,
                            angle: 30.0,
                            more_accurate: true,
                            blur: SmartSharpenBlur::LensBlur,
                            preset: String::from("sharp"),
                            shadow: SmartSharpenTone {
                                fade_amount: 0.1,
                                tonal_width: 0.5,
                                radius: 3.0,
                            },
                            highlight: SmartSharpenTone {
                                fade_amount: 0.2,
                                tonal_width: 0.4,
                                radius: 4.0,
                            },
                        },
                        "Smart Sharpen",
                    ),
                    filter(
                        FilterVariant::Extrude {
                            extrude_type: ExtrudeType::Pyramids,
                            size: 10.0,
                            depth: 20.0,
                            depth_mode: ExtrudeDepthMode::LevelBased,
                            random_seed: 3.0,
                            solid_front_faces: true,
                            mask_incomplete_blocks: false,
                        },
                        "Extrude",
                    ),
                    filter(
                        FilterVariant::Tiles {
                            number_of_tiles: 8.0,
                            maximum_offset: 10.0,
                            fill_empty_area_with: TilesFill::UnalteredImage,
                            random_seed: 2.0,
                        },
                        "Tiles",
                    ),
                    filter(
                        FilterVariant::TraceContour {
                            level: 128.0,
                            edge: LowerUpper::Upper,
                        },
                        "Trace Contour",
                    ),
                    filter(
                        FilterVariant::Wind {
                            method: WindMethod::Blast,
                            direction: LeftRight::Right,
                        },
                        "Wind",
                    ),
                    filter(
                        FilterVariant::DeInterlace {
                            eliminate: DeInterlaceEliminate::EvenLines,
                            new_fields_by: DeInterlaceNewFields::Interpolation,
                        },
                        "De-Interlace",
                    ),
                    filter(
                        FilterVariant::Custom {
                            scale: 2.0,
                            offset: 5.0,
                            matrix: vec![0.1, 0.2, 0.3, 0.4],
                        },
                        "Custom",
                    ),
                    filter(
                        FilterVariant::Offset {
                            horizontal: 5.0,
                            vertical: -5.0,
                            undefined_areas: OffsetUndefinedAreas::WrapAround,
                        },
                        "Offset",
                    ),
                    filter(
                        FilterVariant::Puppet {
                            rigid_type: true,
                            bounds: vec![PointF { x: 0.0, y: 0.0 }, PointF { x: 10.0, y: 10.0 }],
                            puppet_shape_list: vec![PuppetShape {
                                rigid_type: true,
                                original_vertex_array: vec![PointF { x: 1.0, y: 2.0 }],
                                deformed_vertex_array: vec![PointF { x: 1.5, y: 2.5 }],
                                index_array: vec![0.0, 1.0, 2.0],
                                pin_offsets: vec![PointF { x: 0.5, y: 0.5 }],
                                pos_final_pins: vec![PointF { x: 3.0, y: 4.0 }],
                                pin_vertex_indices: vec![0.0],
                                selected_pin: vec![1.0],
                                pin_position: vec![PointF { x: 2.0, y: 3.0 }],
                                pin_rotation: vec![45.0],
                                pin_overlay: vec![true],
                                pin_depth: vec![0.5],
                                mesh_quality: 3.0,
                                mesh_expansion: 1.0,
                                mesh_rigidity: 2.0,
                                image_resolution: 72.0,
                                mesh_boundary_path: vec![PuppetPathComponent {
                                    shape_operation: String::from("add"),
                                    paths: vec![PuppetMeshPath {
                                        closed: true,
                                        points: vec![
                                            puppet_point(1.0, 2.0),
                                            puppet_point(3.0, 4.0),
                                        ],
                                    }],
                                }],
                            }],
                        },
                        "Puppet",
                    ),
                    filter(
                        FilterVariant::OilPaintPlugin {
                            name: String::from("plugin"),
                            gpu: true,
                            lighting: true,
                            parameters: vec![NamedValue {
                                name: String::from("param"),
                                value: 5.0,
                            }],
                        },
                        "Oil Paint Plugin",
                    ),
                    filter(
                        FilterVariant::HsbHsl {
                            input_mode: RgbHsbHsl::Hsb,
                            row_order: RgbHsbHsl::Hsl,
                        },
                        "Hsb/Hsl",
                    ),
                    filter(
                        FilterVariant::OilPaint {
                            lighting_on: true,
                            stylization: 1.0,
                            cleanliness: 2.0,
                            brush_scale: 3.0,
                            micro_brush: 4.0,
                            light_direction: 45.0,
                            specularity: 5.0,
                        },
                        "Oil Paint",
                    ),
                    filter(
                        FilterVariant::Liquify {
                            liquify_mesh: vec![0, 1, 2, 255],
                        },
                        "Liquify",
                    ),
                    filter(
                        FilterVariant::PerspectiveWarp {
                            quads: vec![vec![0.0, 1.0, 2.0, 3.0]],
                            vertices: vec![units_point(0.0, 0.0), units_point(10.0, 10.0)],
                            warped_vertices: vec![units_point(1.0, 1.0), units_point(9.0, 9.0)],
                        },
                        "Perspective Warp",
                    ),
                    filter(
                        FilterVariant::Curves {
                            preset_kind: CurvesPresetKind::Default,
                            adjustments: Some(vec![
                                CurvesFilterAdjustment::Curve {
                                    channels: vec![
                                        CurvesFilterChannel::Composite,
                                        CurvesFilterChannel::Red,
                                    ],
                                    curve: vec![CurvesFilterPoint {
                                        x: 0.0,
                                        y: 0.0,
                                        curved: Some(true),
                                    }],
                                },
                                CurvesFilterAdjustment::Values {
                                    channels: vec![CurvesFilterChannel::Blue],
                                    values: vec![0.0, 0.5, 1.0],
                                },
                            ]),
                        },
                        "Curves",
                    ),
                    filter(
                        FilterVariant::BrightnessContrast {
                            brightness: 10.0,
                            contrast: -5.0,
                            use_legacy: true,
                        },
                        "Brightness/Contrast",
                    ),
                    filter(
                        FilterVariant::Mosaic {
                            cell_size: units(6.0),
                        },
                        "Mosaic",
                    ),
                    filter(FilterVariant::Pinch { amount: 25.0 }, "Pinch"),
                    filter(
                        FilterVariant::Ripple {
                            amount: 50.0,
                            size: SmallMediumLarge::Large,
                        },
                        "Ripple",
                    ),
                    filter(
                        FilterVariant::ZigZag {
                            amount: 10.0,
                            ridges: 5.0,
                            style: ZigZagStyle::PondRipples,
                        },
                        "ZigZag",
                    ),
                    filter(
                        FilterVariant::Spherize {
                            amount: 20.0,
                            mode: SpherizeMode::HorizontalOnly,
                        },
                        "Spherize",
                    ),
                    filter(
                        FilterVariant::Emboss {
                            angle: 30.0,
                            height: 2.0,
                            amount: 100.0,
                        },
                        "Emboss",
                    ),
                    filter(FilterVariant::Clouds { random_seed: 1.0 }, "Clouds"),
                    filter(
                        FilterVariant::DifferenceClouds { random_seed: 2.0 },
                        "Difference Clouds",
                    ),
                    filter(
                        FilterVariant::Fibers {
                            variance: 16.0,
                            strength: 4.0,
                            random_seed: 3.0,
                        },
                        "Fibers",
                    ),
                    filter(
                        FilterVariant::Crystallize {
                            cell_size: 10.0,
                            random_seed: 4.0,
                        },
                        "Crystallize",
                    ),
                    filter(
                        FilterVariant::Pointillize {
                            cell_size: 8.0,
                            random_seed: 5.0,
                        },
                        "Pointillize",
                    ),
                    filter(
                        FilterVariant::DustAndScratches {
                            radius: 2.0,
                            threshold: 4.0,
                        },
                        "Dust & Scratches",
                    ),
                    filter(
                        FilterVariant::SurfaceBlur {
                            radius: units(4.0),
                            threshold: 12.0,
                        },
                        "Surface Blur",
                    ),
                    filter(
                        FilterVariant::PolarCoordinates {
                            conversion: PolarConversion::PolarToRectangular,
                        },
                        "Polar Coordinates",
                    ),
                    filter(FilterVariant::Twirl { angle: 60.0 }, "Twirl"),
                    filter(FilterVariant::Despeckle, "Despeckle"),
                    filter(FilterVariant::Blur, "Blur"),
                    filter(FilterVariant::BlurMore, "Blur More"),
                    filter(FilterVariant::Average, "Average"),
                    filter(FilterVariant::Facet, "Facet"),
                    filter(FilterVariant::Fragment, "Fragment"),
                    filter(FilterVariant::Sharpen, "Sharpen"),
                    filter(FilterVariant::SharpenEdges, "Sharpen Edges"),
                    filter(FilterVariant::SharpenMore, "Sharpen More"),
                    filter(FilterVariant::FindEdges, "Find Edges"),
                    filter(FilterVariant::Solarize, "Solarize"),
                    filter(FilterVariant::NtscColors, "NTSC"),
                    filter(FilterVariant::Invert, "Invert"),
                ],
            }),
        }
    }

    #[test]
    fn round_trips_placed_layer() {
        let original = full_placed();
        let data = placed_to_data(&original).expect("placed serializes");
        let restored = placed_from_data(&data).expect("placed deserializes");

        assert_eq!(format!("{restored:?}"), format!("{original:?}"));
        assert_eq!(restored.id, original.id);
        assert_eq!(restored.layer_type, Some(PlacedLayerType::Vector));
        assert_eq!(restored.width, Some(100.0));
        assert_eq!(restored.height, Some(80.0));
        assert_eq!(restored.transform.len(), 8);
        let resolution = restored.resolution.expect("resolution");
        assert_eq!(resolution.units, Units::Density);
        assert_eq!(resolution.value, 72.0);
        let warp = restored.warp.expect("warp");
        assert_eq!(warp.style, Some(WarpStyle::Custom));
        assert_eq!(warp.rotate, Some(Orientation::Vertical));
        let bounds = warp.bounds.expect("warp bounds");
        assert_eq!(bounds.top.value, 10.0);
        assert_eq!(bounds.bottom.value, 90.0);
        let custom = warp.custom_envelope_warp.expect("custom warp");
        assert_eq!(custom.quilt_slice_x, Some(vec![0.25, 0.75]));
        assert_eq!(custom.mesh_points.len(), 4);
        let comp_info = restored.comp_info.expect("comp info");
        assert_eq!(comp_info.comp_id, 7.0);
        let filter = restored.filter.expect("filter");
        assert_eq!(
            filter.list.len(),
            original.filter.expect("original filter").list.len()
        );
        match &filter.list[0].variant {
            FilterVariant::GaussianBlur(radius) => {
                assert_eq!(radius.radius.units, Units::Pixels);
                assert_eq!(radius.radius.value, 3.5);
            }
            other => panic!("unexpected variant: {other:?}"),
        }
    }

    #[test]
    fn empty_and_malformed_inputs_return_none() {
        assert!(placed_to_data(&PlacedLayer::default()).is_none());
        assert!(placed_from_data(&DataValue::Null).is_none());
        assert!(placed_from_data(&DataValue::String(String::from("x"))).is_none());
        assert!(placed_from_data(&DataValue::Array(Vec::new())).is_none());
        assert!(placed_from_data(&DataValue::Object(Map::new())).is_none());
    }

    #[test]
    fn malformed_fields_do_not_panic() {
        let mut broken = Map::new();
        put(&mut broken, "id", DataValue::Number(42.0));
        put(
            &mut broken,
            "transform",
            DataValue::String(String::from("bad")),
        );
        put(&mut broken, "warp", DataValue::String(String::from("bad")));
        put(&mut broken, "filter", DataValue::Array(Vec::new()));
        assert!(placed_from_data(&DataValue::Object(broken)).is_none());

        let mut broken = Map::new();
        put(
            &mut broken,
            "id",
            DataValue::String(String::from("keep-me")),
        );
        put(
            &mut broken,
            "layer_type",
            DataValue::String(String::from("bogus")),
        );
        put(&mut broken, "width", DataValue::Number(f64::NAN));
        put(
            &mut broken,
            "transform",
            DataValue::Array(vec![
                DataValue::Number(1.0),
                DataValue::String(String::from("bad")),
                DataValue::Number(f64::INFINITY),
            ]),
        );
        put(
            &mut broken,
            "warp",
            DataValue::Object({
                let mut warp = Map::new();
                put(&mut warp, "style", DataValue::String(String::from("bogus")));
                put(&mut warp, "bounds", DataValue::String(String::from("bad")));
                put(
                    &mut warp,
                    "custom_envelope_warp",
                    DataValue::Object({
                        let mut envelope = Map::new();
                        put(
                            &mut envelope,
                            "mesh_points",
                            DataValue::Array(vec![
                                DataValue::Number(1.0),
                                DataValue::String(String::from("bad")),
                            ]),
                        );
                        envelope
                    }),
                );
                warp
            }),
        );
        put(
            &mut broken,
            "filter",
            DataValue::Object({
                let mut filter = Map::new();
                put(
                    &mut filter,
                    "list",
                    DataValue::Array(vec![
                        DataValue::String(String::from("bad")),
                        DataValue::Object(Map::new()),
                        DataValue::Object({
                            let mut unknown = Map::new();
                            put(
                                &mut unknown,
                                "type",
                                DataValue::String(String::from("unknown")),
                            );
                            unknown
                        }),
                        DataValue::Object({
                            let mut gaussian = Map::new();
                            put(
                                &mut gaussian,
                                "variant",
                                DataValue::Object({
                                    let mut variant = Map::new();
                                    put(
                                        &mut variant,
                                        "type",
                                        DataValue::String(String::from("gaussian_blur")),
                                    );
                                    put(
                                        &mut variant,
                                        "radius",
                                        DataValue::String(String::from("bad")),
                                    );
                                    variant
                                }),
                            );
                            put(
                                &mut gaussian,
                                "blend_mode",
                                DataValue::String(String::from("bogus")),
                            );
                            put(
                                &mut gaussian,
                                "foreground_color",
                                DataValue::Array(Vec::new()),
                            );
                            gaussian
                        }),
                    ]),
                );
                filter
            }),
        );
        match placed_from_data(&DataValue::Object(broken)) {
            Some(placed) => {
                assert_eq!(placed.id, "keep-me");
                assert!(placed.layer_type.is_none());
                assert!(placed.width.is_none());
                assert_eq!(placed.transform, vec![1.0]);
                let warp = placed.warp.expect("warp");
                assert!(warp.style.is_none());
                let bounds = warp.bounds.expect("bounds default");
                assert_eq!(bounds.top.units, Units::Pixels);
                let envelope = warp.custom_envelope_warp.expect("envelope");
                assert_eq!(envelope.mesh_points.len(), 2);
                assert_eq!(envelope.mesh_points[1].x, 0.0);
                let filter = placed.filter.expect("filter");
                assert_eq!(filter.list.len(), 1);
                assert_eq!(filter.list[0].name, "");
                assert!(matches!(
                    filter.list[0].variant,
                    FilterVariant::GaussianBlur(_)
                ));
                assert_eq!(filter.list[0].blend_mode, BlendMode::Normal);
            }
            None => panic!("expected tolerant placed layer"),
        }
    }

    #[test]
    fn non_finite_numbers_are_dropped() {
        let placed = PlacedLayer {
            id: String::from("id"),
            width: Some(f64::NAN),
            transform: vec![1.0, f64::INFINITY, 2.0],
            resolution: Some(UnitsValue {
                units: Units::Pixels,
                value: f64::NEG_INFINITY,
            }),
            ..PlacedLayer::default()
        };
        let data = placed_to_data(&placed).expect("placed serializes");
        let restored = placed_from_data(&data).expect("placed deserializes");
        assert!(restored.width.is_none());
        assert_eq!(restored.transform, vec![1.0, 2.0]);
        assert_eq!(restored.resolution.expect("resolution").value, 0.0);
    }
}
