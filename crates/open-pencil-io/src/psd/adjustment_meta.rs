//! Opaque serialization of PSD adjustment layers stored in plugin metadata.

use std::collections::BTreeMap;

use ag_psd::psd::{
    AdjustmentLayer, BlackAndWhiteAdjustment, BrightnessAdjustment, ChannelMixerAdjustment,
    ChannelMixerChannel, Color, ColorBalanceAdjustment, ColorBalanceValues, ColorLookupAdjustment,
    ColorLookupType, ColorStop, CurvesAdjustment, CurvesPoint, ExposureAdjustment,
    GradientColorModel, GradientMapAdjustment, GradientMapType, HueSaturationAdjustment,
    HueSaturationAdjustmentChannel, InterpolationMethod, InvertAdjustment, LevelsAdjustment,
    LevelsAdjustmentChannel, LutFormat, OpacityStop, PhotoFilterAdjustment, PosterizeAdjustment,
    PresetInfo, RgbBgrOrder, SelectiveColorAdjustment, SelectiveColorMode, ThresholdAdjustment,
    VibranceAdjustment,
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

fn put_bool(map: &mut Map, key: &str, value: Option<bool>) {
    if let Some(flag) = value {
        put(map, key, DataValue::Bool(flag));
    }
}

fn put_str(map: &mut Map, key: &str, value: Option<&str>) {
    if let Some(text) = value {
        put(map, key, DataValue::String(text.to_owned()));
    }
}

fn put_enum<E>(map: &mut Map, key: &str, value: Option<E>, encode: fn(E) -> &'static str)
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

fn bytes_to_data(bytes: &[u8]) -> DataValue {
    DataValue::Array(
        bytes
            .iter()
            .map(|byte| DataValue::Number(f64::from(*byte)))
            .collect(),
    )
}

fn bytes_from_data(value: &DataValue) -> Option<Vec<u8>> {
    if let DataValue::Array(items) = value {
        Some(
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
                .collect(),
        )
    } else {
        None
    }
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
    color_lookup_type_str,
    color_lookup_type_from_str,
    ColorLookupType,
    "lut3d" => Lut3D,
    "abstract_profile" => AbstractProfile,
    "device_link_profile" => DeviceLinkProfile,
);

enum_codec!(
    lut_format_str,
    lut_format_from_str,
    LutFormat,
    "look" => Look,
    "cube" => Cube,
    "3dl" => ThreeDl,
);

enum_codec!(
    rgb_bgr_order_str,
    rgb_bgr_order_from_str,
    RgbBgrOrder,
    "rgb" => Rgb,
    "bgr" => Bgr,
);

enum_codec!(
    gradient_map_type_str,
    gradient_map_type_from_str,
    GradientMapType,
    "solid" => Solid,
    "noise" => Noise,
);

enum_codec!(
    selective_color_mode_str,
    selective_color_mode_from_str,
    SelectiveColorMode,
    "relative" => Relative,
    "absolute" => Absolute,
);

enum_codec!(
    gradient_color_model_str,
    gradient_color_model_from_str,
    GradientColorModel,
    "rgb" => Rgb,
    "hsb" => Hsb,
    "lab" => Lab,
    "hsl" => Hsl,
);

enum_codec!(
    interpolation_method_str,
    interpolation_method_from_str,
    InterpolationMethod,
    "classic" => Classic,
    "perceptual" => Perceptual,
    "linear" => Linear,
    "smooth" => Smooth,
);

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
    let number = |key: &str| num_at(map, key).unwrap_or(0.0);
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

fn preset_to_data(preset: &PresetInfo) -> DataValue {
    let mut map = Map::new();
    put_f64(&mut map, "preset_kind", preset.preset_kind);
    put_str(
        &mut map,
        "preset_file_name",
        preset.preset_file_name.as_deref(),
    );
    DataValue::Object(map)
}

fn preset_from_data(value: Option<&DataValue>) -> PresetInfo {
    let Some(map) = value.and_then(map_of) else {
        return PresetInfo::default();
    };
    PresetInfo {
        preset_kind: num_at(map, "preset_kind"),
        preset_file_name: str_at(map, "preset_file_name").map(str::to_owned),
    }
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

fn levels_channel_to_data(channel: &LevelsAdjustmentChannel) -> DataValue {
    let mut map = Map::new();
    put_f64(&mut map, "shadow_input", Some(channel.shadow_input));
    put_f64(&mut map, "highlight_input", Some(channel.highlight_input));
    put_f64(&mut map, "shadow_output", Some(channel.shadow_output));
    put_f64(&mut map, "highlight_output", Some(channel.highlight_output));
    put_f64(&mut map, "midtone_input", Some(channel.midtone_input));
    DataValue::Object(map)
}

fn levels_channel_from_data(value: &DataValue) -> Option<LevelsAdjustmentChannel> {
    let map = map_of(value)?;
    Some(LevelsAdjustmentChannel {
        shadow_input: num_at(map, "shadow_input").unwrap_or(0.0),
        highlight_input: num_at(map, "highlight_input").unwrap_or(0.0),
        shadow_output: num_at(map, "shadow_output").unwrap_or(0.0),
        highlight_output: num_at(map, "highlight_output").unwrap_or(0.0),
        midtone_input: num_at(map, "midtone_input").unwrap_or(0.0),
    })
}

fn curves_channel_to_data(channel: &[CurvesPoint]) -> DataValue {
    DataValue::Array(
        channel
            .iter()
            .map(|point| {
                let mut map = Map::new();
                put_f64(&mut map, "input", Some(point.input));
                put_f64(&mut map, "output", Some(point.output));
                DataValue::Object(map)
            })
            .collect(),
    )
}

fn curves_channel_from_data(value: &DataValue) -> Vec<CurvesPoint> {
    if let DataValue::Array(items) = value {
        items
            .iter()
            .filter_map(|item| {
                let map = map_of(item)?;
                Some(CurvesPoint {
                    input: num_at(map, "input").unwrap_or(0.0),
                    output: num_at(map, "output").unwrap_or(0.0),
                })
            })
            .collect()
    } else {
        Vec::new()
    }
}

fn hue_sat_channel_to_data(channel: &HueSaturationAdjustmentChannel) -> DataValue {
    let mut map = Map::new();
    put_f64(&mut map, "a", Some(channel.a));
    put_f64(&mut map, "b", Some(channel.b));
    put_f64(&mut map, "c", Some(channel.c));
    put_f64(&mut map, "d", Some(channel.d));
    put_f64(&mut map, "hue", Some(channel.hue));
    put_f64(&mut map, "saturation", Some(channel.saturation));
    put_f64(&mut map, "lightness", Some(channel.lightness));
    DataValue::Object(map)
}

fn hue_sat_channel_from_data(value: &DataValue) -> Option<HueSaturationAdjustmentChannel> {
    let map = map_of(value)?;
    Some(HueSaturationAdjustmentChannel {
        a: num_at(map, "a").unwrap_or(0.0),
        b: num_at(map, "b").unwrap_or(0.0),
        c: num_at(map, "c").unwrap_or(0.0),
        d: num_at(map, "d").unwrap_or(0.0),
        hue: num_at(map, "hue").unwrap_or(0.0),
        saturation: num_at(map, "saturation").unwrap_or(0.0),
        lightness: num_at(map, "lightness").unwrap_or(0.0),
    })
}

fn color_balance_values_to_data(values: &ColorBalanceValues) -> DataValue {
    let mut map = Map::new();
    put_f64(&mut map, "cyan_red", Some(values.cyan_red));
    put_f64(&mut map, "magenta_green", Some(values.magenta_green));
    put_f64(&mut map, "yellow_blue", Some(values.yellow_blue));
    DataValue::Object(map)
}

fn color_balance_values_from_data(value: &DataValue) -> Option<ColorBalanceValues> {
    let map = map_of(value)?;
    Some(ColorBalanceValues {
        cyan_red: num_at(map, "cyan_red").unwrap_or(0.0),
        magenta_green: num_at(map, "magenta_green").unwrap_or(0.0),
        yellow_blue: num_at(map, "yellow_blue").unwrap_or(0.0),
    })
}

fn channel_mixer_channel_to_data(channel: &ChannelMixerChannel) -> DataValue {
    let mut map = Map::new();
    put_f64(&mut map, "red", Some(channel.red));
    put_f64(&mut map, "green", Some(channel.green));
    put_f64(&mut map, "blue", Some(channel.blue));
    put_f64(&mut map, "constant", Some(channel.constant));
    DataValue::Object(map)
}

fn channel_mixer_channel_from_data(value: &DataValue) -> Option<ChannelMixerChannel> {
    let map = map_of(value)?;
    Some(ChannelMixerChannel {
        red: num_at(map, "red").unwrap_or(0.0),
        green: num_at(map, "green").unwrap_or(0.0),
        blue: num_at(map, "blue").unwrap_or(0.0),
        constant: num_at(map, "constant").unwrap_or(0.0),
    })
}

fn cmyk_to_data(color: &ag_psd::psd::Cmyk) -> DataValue {
    let mut map = Map::new();
    put_f64(&mut map, "c", Some(color.c));
    put_f64(&mut map, "m", Some(color.m));
    put_f64(&mut map, "y", Some(color.y));
    put_f64(&mut map, "k", Some(color.k));
    DataValue::Object(map)
}

fn cmyk_from_data(value: &DataValue) -> Option<ag_psd::psd::Cmyk> {
    let map = map_of(value)?;
    Some(ag_psd::psd::Cmyk {
        c: num_at(map, "c").unwrap_or(0.0),
        m: num_at(map, "m").unwrap_or(0.0),
        y: num_at(map, "y").unwrap_or(0.0),
        k: num_at(map, "k").unwrap_or(0.0),
    })
}

fn put_opt_array<T>(map: &mut Map, key: &str, value: Option<&[T]>, encode: fn(&T) -> DataValue) {
    if let Some(items) = value {
        put(
            map,
            key,
            DataValue::Array(items.iter().map(encode).collect()),
        );
    }
}

fn put_opt_color(map: &mut Map, key: &str, value: Option<&Color>) {
    if let Some(color) = value {
        put(map, key, color_to_data(color));
    }
}

fn put_opt_numbers(map: &mut Map, key: &str, value: Option<&Vec<f64>>) {
    if let Some(values) = value {
        put(map, key, numbers_to_data(values));
    }
}

fn levels_to_map(adjustment: &LevelsAdjustment) -> Map {
    let mut map = Map::new();
    put(&mut map, "preset", preset_to_data(&adjustment.preset));
    if let Some(rgb) = &adjustment.rgb {
        put(&mut map, "rgb", levels_channel_to_data(rgb));
    }
    if let Some(red) = &adjustment.red {
        put(&mut map, "red", levels_channel_to_data(red));
    }
    if let Some(green) = &adjustment.green {
        put(&mut map, "green", levels_channel_to_data(green));
    }
    if let Some(blue) = &adjustment.blue {
        put(&mut map, "blue", levels_channel_to_data(blue));
    }
    map
}

fn curves_to_map(adjustment: &CurvesAdjustment) -> Map {
    let mut map = Map::new();
    put(&mut map, "preset", preset_to_data(&adjustment.preset));
    for (key, channel) in [
        ("rgb", &adjustment.rgb),
        ("red", &adjustment.red),
        ("green", &adjustment.green),
        ("blue", &adjustment.blue),
    ] {
        if let Some(points) = channel {
            put(&mut map, key, curves_channel_to_data(points));
        }
    }
    map
}

fn hue_saturation_to_map(adjustment: &HueSaturationAdjustment) -> Map {
    let mut map = Map::new();
    put(&mut map, "preset", preset_to_data(&adjustment.preset));
    for (key, channel) in [
        ("master", &adjustment.master),
        ("reds", &adjustment.reds),
        ("yellows", &adjustment.yellows),
        ("greens", &adjustment.greens),
        ("cyans", &adjustment.cyans),
        ("blues", &adjustment.blues),
        ("magentas", &adjustment.magentas),
    ] {
        if let Some(value) = channel {
            put(&mut map, key, hue_sat_channel_to_data(value));
        }
    }
    map
}

fn channel_mixer_to_map(adjustment: &ChannelMixerAdjustment) -> Map {
    let mut map = Map::new();
    put(&mut map, "preset", preset_to_data(&adjustment.preset));
    put_bool(&mut map, "monochrome", adjustment.monochrome);
    for (key, channel) in [
        ("red", &adjustment.red),
        ("green", &adjustment.green),
        ("blue", &adjustment.blue),
        ("gray", &adjustment.gray),
    ] {
        if let Some(value) = channel {
            put(&mut map, key, channel_mixer_channel_to_data(value));
        }
    }
    map
}

/// Serializes an adjustment layer into a tagged metadata object.
#[expect(clippy::too_many_lines, reason = "flat field serialization")]
pub(crate) fn adjustment_to_data(adjustment: &AdjustmentLayer) -> Option<DataValue> {
    let map = match adjustment {
        AdjustmentLayer::Brightness(value) => {
            let mut map = Map::new();
            put(
                &mut map,
                "type",
                DataValue::String(String::from("brightness")),
            );
            put_f64(&mut map, "brightness", value.brightness);
            put_f64(&mut map, "contrast", value.contrast);
            put_f64(&mut map, "mean_value", value.mean_value);
            put_bool(&mut map, "use_legacy", value.use_legacy);
            put_bool(&mut map, "lab_color_only", value.lab_color_only);
            put_bool(&mut map, "auto", value.auto);
            map
        }
        AdjustmentLayer::Levels(value) => {
            let mut map = levels_to_map(value);
            put(&mut map, "type", DataValue::String(String::from("levels")));
            map
        }
        AdjustmentLayer::Curves(value) => {
            let mut map = curves_to_map(value);
            put(&mut map, "type", DataValue::String(String::from("curves")));
            map
        }
        AdjustmentLayer::Exposure(value) => {
            let mut map = Map::new();
            put(
                &mut map,
                "type",
                DataValue::String(String::from("exposure")),
            );
            put(&mut map, "preset", preset_to_data(&value.preset));
            put_f64(&mut map, "exposure", value.exposure);
            put_f64(&mut map, "offset", value.offset);
            put_f64(&mut map, "gamma", value.gamma);
            map
        }
        AdjustmentLayer::Vibrance(value) => {
            let mut map = Map::new();
            put(
                &mut map,
                "type",
                DataValue::String(String::from("vibrance")),
            );
            put_f64(&mut map, "vibrance", value.vibrance);
            put_f64(&mut map, "saturation", value.saturation);
            map
        }
        AdjustmentLayer::HueSaturation(value) => {
            let mut map = hue_saturation_to_map(value);
            put(
                &mut map,
                "type",
                DataValue::String(String::from("hue_saturation")),
            );
            map
        }
        AdjustmentLayer::ColorBalance(value) => {
            let mut map = Map::new();
            put(
                &mut map,
                "type",
                DataValue::String(String::from("color_balance")),
            );
            if let Some(values) = &value.shadows {
                put(&mut map, "shadows", color_balance_values_to_data(values));
            }
            if let Some(values) = &value.midtones {
                put(&mut map, "midtones", color_balance_values_to_data(values));
            }
            if let Some(values) = &value.highlights {
                put(&mut map, "highlights", color_balance_values_to_data(values));
            }
            put_bool(&mut map, "preserve_luminosity", value.preserve_luminosity);
            map
        }
        AdjustmentLayer::BlackAndWhite(value) => {
            let mut map = Map::new();
            put(
                &mut map,
                "type",
                DataValue::String(String::from("black_and_white")),
            );
            put(&mut map, "preset", preset_to_data(&value.preset));
            put_f64(&mut map, "reds", value.reds);
            put_f64(&mut map, "yellows", value.yellows);
            put_f64(&mut map, "greens", value.greens);
            put_f64(&mut map, "cyans", value.cyans);
            put_f64(&mut map, "blues", value.blues);
            put_f64(&mut map, "magentas", value.magentas);
            put_bool(&mut map, "use_tint", value.use_tint);
            put_opt_color(&mut map, "tint_color", value.tint_color.as_ref());
            map
        }
        AdjustmentLayer::PhotoFilter(value) => {
            let mut map = Map::new();
            put(
                &mut map,
                "type",
                DataValue::String(String::from("photo_filter")),
            );
            put_opt_color(&mut map, "color", value.color.as_ref());
            put_f64(&mut map, "density", value.density);
            put_bool(&mut map, "preserve_luminosity", value.preserve_luminosity);
            map
        }
        AdjustmentLayer::ChannelMixer(value) => {
            let mut map = channel_mixer_to_map(value);
            put(
                &mut map,
                "type",
                DataValue::String(String::from("channel_mixer")),
            );
            map
        }
        AdjustmentLayer::ColorLookup(value) => {
            let mut map = Map::new();
            put(
                &mut map,
                "type",
                DataValue::String(String::from("color_lookup")),
            );
            put_enum(
                &mut map,
                "lookup_type",
                value.lookup_type,
                color_lookup_type_str,
            );
            put_str(&mut map, "name", value.name.as_deref());
            put_bool(&mut map, "dither", value.dither);
            if let Some(profile) = &value.profile {
                put(&mut map, "profile", bytes_to_data(profile));
            }
            put_enum(&mut map, "lut_format", value.lut_format, lut_format_str);
            put_enum(&mut map, "data_order", value.data_order, rgb_bgr_order_str);
            put_enum(
                &mut map,
                "table_order",
                value.table_order,
                rgb_bgr_order_str,
            );
            if let Some(data) = &value.lut3d_file_data {
                put(&mut map, "lut3d_file_data", bytes_to_data(data));
            }
            put_str(
                &mut map,
                "lut3d_file_name",
                value.lut3d_file_name.as_deref(),
            );
            map
        }
        AdjustmentLayer::Invert(_) => {
            let mut map = Map::new();
            put(&mut map, "type", DataValue::String(String::from("invert")));
            map
        }
        AdjustmentLayer::Posterize(value) => {
            let mut map = Map::new();
            put(
                &mut map,
                "type",
                DataValue::String(String::from("posterize")),
            );
            put_f64(&mut map, "levels", value.levels);
            map
        }
        AdjustmentLayer::Threshold(value) => {
            let mut map = Map::new();
            put(
                &mut map,
                "type",
                DataValue::String(String::from("threshold")),
            );
            put_f64(&mut map, "level", value.level);
            map
        }
        AdjustmentLayer::GradientMap(value) => {
            let mut map = Map::new();
            put(
                &mut map,
                "type",
                DataValue::String(String::from("gradient_map")),
            );
            put_str(&mut map, "name", value.name.as_deref());
            put(
                &mut map,
                "gradient_type",
                DataValue::String(gradient_map_type_str(value.gradient_type).to_owned()),
            );
            put_bool(&mut map, "dither", value.dither);
            put_bool(&mut map, "reverse", value.reverse);
            put_enum(&mut map, "method", value.method, interpolation_method_str);
            put_f64(&mut map, "smoothness", value.smoothness);
            put_opt_array(
                &mut map,
                "color_stops",
                value.color_stops.as_deref(),
                color_stop_to_data,
            );
            put_opt_array(
                &mut map,
                "opacity_stops",
                value.opacity_stops.as_deref(),
                opacity_stop_to_data,
            );
            put_f64(&mut map, "roughness", value.roughness);
            put_enum(
                &mut map,
                "color_model",
                value.color_model,
                gradient_color_model_str,
            );
            put_f64(&mut map, "random_seed", value.random_seed);
            put_bool(&mut map, "restrict_colors", value.restrict_colors);
            put_bool(&mut map, "add_transparency", value.add_transparency);
            put_opt_numbers(&mut map, "min", value.min.as_ref());
            put_opt_numbers(&mut map, "max", value.max.as_ref());
            map
        }
        AdjustmentLayer::SelectiveColor(value) => {
            let mut map = Map::new();
            put(
                &mut map,
                "type",
                DataValue::String(String::from("selective_color")),
            );
            put_enum(&mut map, "mode", value.mode, selective_color_mode_str);
            for (key, color) in [
                ("reds", &value.reds),
                ("yellows", &value.yellows),
                ("greens", &value.greens),
                ("cyans", &value.cyans),
                ("blues", &value.blues),
                ("magentas", &value.magentas),
                ("whites", &value.whites),
                ("neutrals", &value.neutrals),
                ("blacks", &value.blacks),
            ] {
                if let Some(cmyk) = color {
                    put(&mut map, key, cmyk_to_data(cmyk));
                }
            }
            map
        }
    };
    Some(DataValue::Object(map))
}

fn levels_from_map(map: &Map) -> LevelsAdjustment {
    LevelsAdjustment {
        preset: preset_from_data(map.get("preset")),
        rgb: map.get("rgb").and_then(levels_channel_from_data),
        red: map.get("red").and_then(levels_channel_from_data),
        green: map.get("green").and_then(levels_channel_from_data),
        blue: map.get("blue").and_then(levels_channel_from_data),
    }
}

fn curves_from_map(map: &Map) -> CurvesAdjustment {
    CurvesAdjustment {
        preset: preset_from_data(map.get("preset")),
        rgb: map.get("rgb").map(curves_channel_from_data),
        red: map.get("red").map(curves_channel_from_data),
        green: map.get("green").map(curves_channel_from_data),
        blue: map.get("blue").map(curves_channel_from_data),
    }
}

fn hue_saturation_from_map(map: &Map) -> HueSaturationAdjustment {
    HueSaturationAdjustment {
        preset: preset_from_data(map.get("preset")),
        master: map.get("master").and_then(hue_sat_channel_from_data),
        reds: map.get("reds").and_then(hue_sat_channel_from_data),
        yellows: map.get("yellows").and_then(hue_sat_channel_from_data),
        greens: map.get("greens").and_then(hue_sat_channel_from_data),
        cyans: map.get("cyans").and_then(hue_sat_channel_from_data),
        blues: map.get("blues").and_then(hue_sat_channel_from_data),
        magentas: map.get("magentas").and_then(hue_sat_channel_from_data),
    }
}

fn channel_mixer_from_map(map: &Map) -> ChannelMixerAdjustment {
    ChannelMixerAdjustment {
        preset: preset_from_data(map.get("preset")),
        monochrome: bool_at(map, "monochrome"),
        red: map.get("red").and_then(channel_mixer_channel_from_data),
        green: map.get("green").and_then(channel_mixer_channel_from_data),
        blue: map.get("blue").and_then(channel_mixer_channel_from_data),
        gray: map.get("gray").and_then(channel_mixer_channel_from_data),
    }
}

/// Restores an adjustment layer from tagged metadata, returning `None` for unknown or malformed input.
pub(crate) fn adjustment_from_data(value: &DataValue) -> Option<AdjustmentLayer> {
    let map = map_of(value)?;
    let kind = str_at(map, "type")?;
    let array_items = |key: &str| array_at(map, key);
    let adjustments = match kind {
        "brightness" => AdjustmentLayer::Brightness(BrightnessAdjustment {
            brightness: num_at(map, "brightness"),
            contrast: num_at(map, "contrast"),
            mean_value: num_at(map, "mean_value"),
            use_legacy: bool_at(map, "use_legacy"),
            lab_color_only: bool_at(map, "lab_color_only"),
            auto: bool_at(map, "auto"),
        }),
        "levels" => AdjustmentLayer::Levels(levels_from_map(map)),
        "curves" => AdjustmentLayer::Curves(curves_from_map(map)),
        "exposure" => AdjustmentLayer::Exposure(ExposureAdjustment {
            preset: preset_from_data(map.get("preset")),
            exposure: num_at(map, "exposure"),
            offset: num_at(map, "offset"),
            gamma: num_at(map, "gamma"),
        }),
        "vibrance" => AdjustmentLayer::Vibrance(VibranceAdjustment {
            vibrance: num_at(map, "vibrance"),
            saturation: num_at(map, "saturation"),
        }),
        "hue_saturation" => AdjustmentLayer::HueSaturation(hue_saturation_from_map(map)),
        "color_balance" => AdjustmentLayer::ColorBalance(ColorBalanceAdjustment {
            shadows: map.get("shadows").and_then(color_balance_values_from_data),
            midtones: map.get("midtones").and_then(color_balance_values_from_data),
            highlights: map
                .get("highlights")
                .and_then(color_balance_values_from_data),
            preserve_luminosity: bool_at(map, "preserve_luminosity"),
        }),
        "black_and_white" => AdjustmentLayer::BlackAndWhite(BlackAndWhiteAdjustment {
            preset: preset_from_data(map.get("preset")),
            reds: num_at(map, "reds"),
            yellows: num_at(map, "yellows"),
            greens: num_at(map, "greens"),
            cyans: num_at(map, "cyans"),
            blues: num_at(map, "blues"),
            magentas: num_at(map, "magentas"),
            use_tint: bool_at(map, "use_tint"),
            tint_color: map.get("tint_color").and_then(color_from_data),
        }),
        "photo_filter" => AdjustmentLayer::PhotoFilter(PhotoFilterAdjustment {
            color: map.get("color").and_then(color_from_data),
            density: num_at(map, "density"),
            preserve_luminosity: bool_at(map, "preserve_luminosity"),
        }),
        "channel_mixer" => AdjustmentLayer::ChannelMixer(channel_mixer_from_map(map)),
        "color_lookup" => AdjustmentLayer::ColorLookup(ColorLookupAdjustment {
            lookup_type: enum_at(map, "lookup_type", color_lookup_type_from_str),
            name: str_at(map, "name").map(str::to_owned),
            dither: bool_at(map, "dither"),
            profile: map.get("profile").and_then(bytes_from_data),
            lut_format: enum_at(map, "lut_format", lut_format_from_str),
            data_order: enum_at(map, "data_order", rgb_bgr_order_from_str),
            table_order: enum_at(map, "table_order", rgb_bgr_order_from_str),
            lut3d_file_data: map.get("lut3d_file_data").and_then(bytes_from_data),
            lut3d_file_name: str_at(map, "lut3d_file_name").map(str::to_owned),
        }),
        "invert" => AdjustmentLayer::Invert(InvertAdjustment),
        "posterize" => AdjustmentLayer::Posterize(PosterizeAdjustment {
            levels: num_at(map, "levels"),
        }),
        "threshold" => AdjustmentLayer::Threshold(ThresholdAdjustment {
            level: num_at(map, "level"),
        }),
        "gradient_map" => {
            let color_stops = array_items("color_stops").map(|items| {
                items
                    .iter()
                    .filter_map(color_stop_from_data)
                    .collect::<Vec<_>>()
            });
            let opacity_stops = array_items("opacity_stops").map(|items| {
                items
                    .iter()
                    .filter_map(opacity_stop_from_data)
                    .collect::<Vec<_>>()
            });
            AdjustmentLayer::GradientMap(GradientMapAdjustment {
                name: str_at(map, "name").map(str::to_owned),
                gradient_type: enum_at(map, "gradient_type", gradient_map_type_from_str)
                    .unwrap_or(GradientMapType::Solid),
                dither: bool_at(map, "dither"),
                reverse: bool_at(map, "reverse"),
                method: enum_at(map, "method", interpolation_method_from_str),
                smoothness: num_at(map, "smoothness"),
                color_stops,
                opacity_stops,
                roughness: num_at(map, "roughness"),
                color_model: enum_at(map, "color_model", gradient_color_model_from_str),
                random_seed: num_at(map, "random_seed"),
                restrict_colors: bool_at(map, "restrict_colors"),
                add_transparency: bool_at(map, "add_transparency"),
                min: map.get("min").map(numbers_from_data),
                max: map.get("max").map(numbers_from_data),
            })
        }
        "selective_color" => AdjustmentLayer::SelectiveColor(SelectiveColorAdjustment {
            mode: enum_at(map, "mode", selective_color_mode_from_str),
            reds: map.get("reds").and_then(cmyk_from_data),
            yellows: map.get("yellows").and_then(cmyk_from_data),
            greens: map.get("greens").and_then(cmyk_from_data),
            cyans: map.get("cyans").and_then(cmyk_from_data),
            blues: map.get("blues").and_then(cmyk_from_data),
            magentas: map.get("magentas").and_then(cmyk_from_data),
            whites: map.get("whites").and_then(cmyk_from_data),
            neutrals: map.get("neutrals").and_then(cmyk_from_data),
            blacks: map.get("blacks").and_then(cmyk_from_data),
        }),
        _ => return None,
    };
    Some(adjustments)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ag_psd::psd::{Cmyk, OpacityStop, Rgba};

    fn preset() -> PresetInfo {
        PresetInfo {
            preset_kind: Some(2.0),
            preset_file_name: Some(String::from("custom.acv")),
        }
    }

    fn channel() -> LevelsAdjustmentChannel {
        LevelsAdjustmentChannel {
            shadow_input: 5.0,
            highlight_input: 240.0,
            shadow_output: 2.0,
            highlight_output: 250.0,
            midtone_input: 1.2,
        }
    }

    fn hue_sat_channel() -> HueSaturationAdjustmentChannel {
        HueSaturationAdjustmentChannel {
            a: 1.0,
            b: 2.0,
            c: 3.0,
            d: 4.0,
            hue: 15.0,
            saturation: -20.0,
            lightness: 10.0,
        }
    }

    fn round_trip(adjustment: AdjustmentLayer) -> AdjustmentLayer {
        let data = adjustment_to_data(&adjustment).expect("adjustment serializes");
        adjustment_from_data(&data).expect("adjustment deserializes")
    }

    #[test]
    fn round_trips_brightness() {
        let restored = round_trip(AdjustmentLayer::Brightness(BrightnessAdjustment {
            brightness: Some(12.0),
            contrast: Some(-8.0),
            mean_value: Some(0.5),
            use_legacy: Some(true),
            lab_color_only: Some(false),
            auto: Some(true),
        }));
        match restored {
            AdjustmentLayer::Brightness(value) => {
                assert_eq!(value.brightness, Some(12.0));
                assert_eq!(value.contrast, Some(-8.0));
                assert_eq!(value.mean_value, Some(0.5));
                assert_eq!(value.use_legacy, Some(true));
                assert_eq!(value.lab_color_only, Some(false));
                assert_eq!(value.auto, Some(true));
            }
            other => panic!("unexpected adjustment: {other:?}"),
        }
    }

    #[test]
    fn round_trips_levels_and_curves() {
        let restored = round_trip(AdjustmentLayer::Levels(LevelsAdjustment {
            preset: preset(),
            rgb: Some(channel()),
            red: None,
            green: Some(channel()),
            blue: None,
        }));
        match restored {
            AdjustmentLayer::Levels(value) => {
                assert_eq!(value.preset.preset_kind, Some(2.0));
                assert_eq!(value.preset.preset_file_name.as_deref(), Some("custom.acv"));
                let rgb = value.rgb.expect("rgb channel");
                assert_eq!(rgb.shadow_input, 5.0);
                assert_eq!(rgb.highlight_input, 240.0);
                assert_eq!(rgb.shadow_output, 2.0);
                assert_eq!(rgb.highlight_output, 250.0);
                assert_eq!(rgb.midtone_input, 1.2);
                assert!(value.red.is_none());
                assert_eq!(value.green.expect("green").midtone_input, 1.2);
                assert!(value.blue.is_none());
            }
            other => panic!("unexpected adjustment: {other:?}"),
        }

        let restored = round_trip(AdjustmentLayer::Curves(CurvesAdjustment {
            preset: preset(),
            rgb: Some(vec![
                CurvesPoint {
                    input: 0.0,
                    output: 0.0,
                },
                CurvesPoint {
                    input: 0.5,
                    output: 0.6,
                },
            ]),
            red: Some(vec![CurvesPoint {
                input: 0.25,
                output: 0.75,
            }]),
            green: None,
            blue: None,
        }));
        match restored {
            AdjustmentLayer::Curves(value) => {
                let rgb = value.rgb.expect("rgb curve");
                assert_eq!(rgb.len(), 2);
                assert_eq!(rgb[1].input, 0.5);
                assert_eq!(rgb[1].output, 0.6);
                assert_eq!(value.red.expect("red curve")[0].output, 0.75);
                assert!(value.green.is_none());
                assert!(value.blue.is_none());
            }
            other => panic!("unexpected adjustment: {other:?}"),
        }
    }

    #[test]
    fn round_trips_hue_saturation_and_color_balance() {
        let restored = round_trip(AdjustmentLayer::HueSaturation(HueSaturationAdjustment {
            preset: preset(),
            master: Some(hue_sat_channel()),
            reds: Some(HueSaturationAdjustmentChannel {
                hue: 30.0,
                ..HueSaturationAdjustmentChannel::default()
            }),
            yellows: None,
            greens: None,
            cyans: None,
            blues: None,
            magentas: Some(HueSaturationAdjustmentChannel {
                saturation: 40.0,
                ..HueSaturationAdjustmentChannel::default()
            }),
        }));
        match restored {
            AdjustmentLayer::HueSaturation(value) => {
                let master = value.master.expect("master");
                assert_eq!(master.a, 1.0);
                assert_eq!(master.d, 4.0);
                assert_eq!(master.hue, 15.0);
                assert_eq!(master.saturation, -20.0);
                assert_eq!(master.lightness, 10.0);
                assert_eq!(value.reds.expect("reds").hue, 30.0);
                assert!(value.yellows.is_none());
                assert_eq!(value.magentas.expect("magentas").saturation, 40.0);
            }
            other => panic!("unexpected adjustment: {other:?}"),
        }

        let restored = round_trip(AdjustmentLayer::ColorBalance(ColorBalanceAdjustment {
            shadows: Some(ColorBalanceValues {
                cyan_red: 10.0,
                magenta_green: -5.0,
                yellow_blue: 3.0,
            }),
            midtones: None,
            highlights: Some(ColorBalanceValues {
                cyan_red: -2.0,
                magenta_green: 8.0,
                yellow_blue: -4.0,
            }),
            preserve_luminosity: Some(true),
        }));
        match restored {
            AdjustmentLayer::ColorBalance(value) => {
                let shadows = value.shadows.expect("shadows");
                assert_eq!(shadows.cyan_red, 10.0);
                assert_eq!(shadows.magenta_green, -5.0);
                assert_eq!(shadows.yellow_blue, 3.0);
                assert!(value.midtones.is_none());
                assert_eq!(value.highlights.expect("highlights").magenta_green, 8.0);
                assert_eq!(value.preserve_luminosity, Some(true));
            }
            other => panic!("unexpected adjustment: {other:?}"),
        }
    }

    #[test]
    fn round_trips_gradient_map_invert_posterize_selective_color() {
        let restored = round_trip(AdjustmentLayer::GradientMap(GradientMapAdjustment {
            name: Some(String::from("Sunset")),
            gradient_type: GradientMapType::Solid,
            dither: Some(true),
            reverse: Some(false),
            method: Some(InterpolationMethod::Perceptual),
            smoothness: Some(0.75),
            color_stops: Some(vec![ColorStop {
                color: Color::Rgba(Rgba {
                    r: 255.0,
                    g: 128.0,
                    b: 0.0,
                    a: 255.0,
                }),
                location: 0.5,
                midpoint: 0.25,
            }]),
            opacity_stops: Some(vec![OpacityStop {
                opacity: 0.8,
                location: 0.6,
                midpoint: 0.5,
            }]),
            roughness: Some(0.2),
            color_model: Some(GradientColorModel::Hsb),
            random_seed: Some(42.0),
            restrict_colors: Some(true),
            add_transparency: Some(false),
            min: Some(vec![0.1, 0.2]),
            max: Some(vec![0.8, 0.9]),
        }));
        match restored {
            AdjustmentLayer::GradientMap(value) => {
                assert_eq!(value.name.as_deref(), Some("Sunset"));
                assert_eq!(value.gradient_type, GradientMapType::Solid);
                assert_eq!(value.dither, Some(true));
                assert_eq!(value.reverse, Some(false));
                assert_eq!(value.method, Some(InterpolationMethod::Perceptual));
                assert_eq!(value.smoothness, Some(0.75));
                let stops = value.color_stops.expect("color stops");
                assert_eq!(stops.len(), 1);
                assert_eq!(stops[0].location, 0.5);
                assert_eq!(
                    stops[0].color,
                    Color::Rgba(Rgba {
                        r: 255.0,
                        g: 128.0,
                        b: 0.0,
                        a: 255.0,
                    })
                );
                let opacity = value.opacity_stops.expect("opacity stops");
                assert_eq!(opacity[0].opacity, 0.8);
                assert_eq!(value.color_model, Some(GradientColorModel::Hsb));
                assert_eq!(value.random_seed, Some(42.0));
                assert_eq!(value.min, Some(vec![0.1, 0.2]));
                assert_eq!(value.max, Some(vec![0.8, 0.9]));
            }
            other => panic!("unexpected adjustment: {other:?}"),
        }

        let restored = round_trip(AdjustmentLayer::Invert(InvertAdjustment));
        assert!(matches!(
            restored,
            AdjustmentLayer::Invert(InvertAdjustment)
        ));

        let restored = round_trip(AdjustmentLayer::Posterize(PosterizeAdjustment {
            levels: Some(5.0),
        }));
        match restored {
            AdjustmentLayer::Posterize(value) => assert_eq!(value.levels, Some(5.0)),
            other => panic!("unexpected adjustment: {other:?}"),
        }

        let restored = round_trip(AdjustmentLayer::SelectiveColor(SelectiveColorAdjustment {
            mode: Some(SelectiveColorMode::Absolute),
            reds: Some(Cmyk {
                c: 10.0,
                m: 20.0,
                y: 30.0,
                k: 40.0,
            }),
            yellows: None,
            greens: None,
            cyans: Some(Cmyk {
                c: 1.0,
                m: 2.0,
                y: 3.0,
                k: 4.0,
            }),
            blues: None,
            magentas: None,
            whites: None,
            neutrals: Some(Cmyk {
                c: 5.0,
                m: 6.0,
                y: 7.0,
                k: 8.0,
            }),
            blacks: None,
        }));
        match restored {
            AdjustmentLayer::SelectiveColor(value) => {
                assert_eq!(value.mode, Some(SelectiveColorMode::Absolute));
                let reds = value.reds.expect("reds");
                assert_eq!((reds.c, reds.m, reds.y, reds.k), (10.0, 20.0, 30.0, 40.0));
                assert!(value.yellows.is_none());
                assert_eq!(value.cyans.expect("cyans").y, 3.0);
                assert_eq!(value.neutrals.expect("neutrals").k, 8.0);
                assert!(value.blacks.is_none());
            }
            other => panic!("unexpected adjustment: {other:?}"),
        }
    }

    #[test]
    fn round_trips_remaining_variants() {
        let restored = round_trip(AdjustmentLayer::Exposure(ExposureAdjustment {
            preset: preset(),
            exposure: Some(1.5),
            offset: Some(-0.2),
            gamma: Some(2.2),
        }));
        match restored {
            AdjustmentLayer::Exposure(value) => {
                assert_eq!(value.exposure, Some(1.5));
                assert_eq!(value.offset, Some(-0.2));
                assert_eq!(value.gamma, Some(2.2));
            }
            other => panic!("unexpected adjustment: {other:?}"),
        }

        let restored = round_trip(AdjustmentLayer::Vibrance(VibranceAdjustment {
            vibrance: Some(25.0),
            saturation: Some(-10.0),
        }));
        match restored {
            AdjustmentLayer::Vibrance(value) => {
                assert_eq!(value.vibrance, Some(25.0));
                assert_eq!(value.saturation, Some(-10.0));
            }
            other => panic!("unexpected adjustment: {other:?}"),
        }

        let restored = round_trip(AdjustmentLayer::BlackAndWhite(BlackAndWhiteAdjustment {
            preset: preset(),
            reds: Some(10.0),
            yellows: Some(20.0),
            greens: Some(30.0),
            cyans: Some(40.0),
            blues: Some(50.0),
            magentas: Some(60.0),
            use_tint: Some(true),
            tint_color: Some(Color::Rgb(ag_psd::psd::Rgb {
                r: 100.0,
                g: 120.0,
                b: 140.0,
            })),
        }));
        match restored {
            AdjustmentLayer::BlackAndWhite(value) => {
                assert_eq!(value.reds, Some(10.0));
                assert_eq!(value.magentas, Some(60.0));
                assert_eq!(value.use_tint, Some(true));
                assert_eq!(
                    value.tint_color,
                    Some(Color::Rgb(ag_psd::psd::Rgb {
                        r: 100.0,
                        g: 120.0,
                        b: 140.0,
                    }))
                );
            }
            other => panic!("unexpected adjustment: {other:?}"),
        }

        let restored = round_trip(AdjustmentLayer::PhotoFilter(PhotoFilterAdjustment {
            color: Some(Color::Rgb(ag_psd::psd::Rgb {
                r: 200.0,
                g: 150.0,
                b: 50.0,
            })),
            density: Some(35.0),
            preserve_luminosity: Some(false),
        }));
        match restored {
            AdjustmentLayer::PhotoFilter(value) => {
                assert_eq!(value.density, Some(35.0));
                assert_eq!(value.preserve_luminosity, Some(false));
                assert!(value.color.is_some());
            }
            other => panic!("unexpected adjustment: {other:?}"),
        }

        let restored = round_trip(AdjustmentLayer::ChannelMixer(ChannelMixerAdjustment {
            preset: preset(),
            monochrome: Some(true),
            red: Some(ChannelMixerChannel {
                red: 100.0,
                green: 20.0,
                blue: 5.0,
                constant: -2.0,
            }),
            green: None,
            blue: None,
            gray: Some(ChannelMixerChannel {
                red: 30.0,
                green: 60.0,
                blue: 10.0,
                constant: 0.0,
            }),
        }));
        match restored {
            AdjustmentLayer::ChannelMixer(value) => {
                assert_eq!(value.monochrome, Some(true));
                let red = value.red.expect("red");
                assert_eq!(
                    (red.red, red.green, red.blue, red.constant),
                    (100.0, 20.0, 5.0, -2.0)
                );
                assert!(value.green.is_none());
                assert_eq!(value.gray.expect("gray").green, 60.0);
            }
            other => panic!("unexpected adjustment: {other:?}"),
        }

        let restored = round_trip(AdjustmentLayer::ColorLookup(ColorLookupAdjustment {
            lookup_type: Some(ColorLookupType::DeviceLinkProfile),
            name: Some(String::from("LUT")),
            dither: Some(true),
            profile: Some(vec![1, 2, 3, 255]),
            lut_format: Some(LutFormat::ThreeDl),
            data_order: Some(RgbBgrOrder::Bgr),
            table_order: Some(RgbBgrOrder::Rgb),
            lut3d_file_data: Some(vec![0, 128, 255]),
            lut3d_file_name: Some(String::from("lookup.3dl")),
        }));
        match restored {
            AdjustmentLayer::ColorLookup(value) => {
                assert_eq!(value.lookup_type, Some(ColorLookupType::DeviceLinkProfile));
                assert_eq!(value.name.as_deref(), Some("LUT"));
                assert_eq!(value.dither, Some(true));
                assert_eq!(value.profile, Some(vec![1, 2, 3, 255]));
                assert_eq!(value.lut_format, Some(LutFormat::ThreeDl));
                assert_eq!(value.data_order, Some(RgbBgrOrder::Bgr));
                assert_eq!(value.table_order, Some(RgbBgrOrder::Rgb));
                assert_eq!(value.lut3d_file_data, Some(vec![0, 128, 255]));
                assert_eq!(value.lut3d_file_name.as_deref(), Some("lookup.3dl"));
            }
            other => panic!("unexpected adjustment: {other:?}"),
        }

        let restored = round_trip(AdjustmentLayer::Threshold(ThresholdAdjustment {
            level: Some(128.0),
        }));
        match restored {
            AdjustmentLayer::Threshold(value) => assert_eq!(value.level, Some(128.0)),
            other => panic!("unexpected adjustment: {other:?}"),
        }
    }

    #[test]
    fn malformed_values_do_not_panic() {
        assert!(adjustment_from_data(&DataValue::Null).is_none());
        assert!(adjustment_from_data(&DataValue::String(String::from("x"))).is_none());
        assert!(adjustment_from_data(&DataValue::Array(Vec::new())).is_none());
        assert!(adjustment_from_data(&DataValue::Object(Map::new())).is_none());

        let mut unknown = Map::new();
        put(
            &mut unknown,
            "type",
            DataValue::String(String::from("unknown")),
        );
        assert!(adjustment_from_data(&DataValue::Object(unknown)).is_none());

        let mut broken = Map::new();
        put(
            &mut broken,
            "type",
            DataValue::String(String::from("brightness")),
        );
        put(
            &mut broken,
            "brightness",
            DataValue::String(String::from("bright")),
        );
        put(&mut broken, "contrast", DataValue::Number(f64::NAN));
        put(&mut broken, "use_legacy", DataValue::Number(1.0));
        match adjustment_from_data(&DataValue::Object(broken)) {
            Some(AdjustmentLayer::Brightness(value)) => {
                assert!(value.brightness.is_none());
                assert!(value.contrast.is_none());
                assert!(value.use_legacy.is_none());
            }
            _ => panic!("expected tolerant brightness"),
        }

        let mut broken = Map::new();
        put(
            &mut broken,
            "type",
            DataValue::String(String::from("levels")),
        );
        put(
            &mut broken,
            "rgb",
            DataValue::String(String::from("broken")),
        );
        put(&mut broken, "red", DataValue::Array(Vec::new()));
        match adjustment_from_data(&DataValue::Object(broken)) {
            Some(AdjustmentLayer::Levels(value)) => {
                assert!(value.rgb.is_none());
                assert!(value.red.is_none());
            }
            _ => panic!("expected tolerant levels"),
        }

        let mut broken = Map::new();
        put(
            &mut broken,
            "type",
            DataValue::String(String::from("gradient_map")),
        );
        put(
            &mut broken,
            "gradient_type",
            DataValue::String(String::from("bogus")),
        );
        put(
            &mut broken,
            "color_stops",
            DataValue::Array(vec![
                DataValue::String(String::from("bad")),
                DataValue::Object(Map::new()),
            ]),
        );
        put(&mut broken, "min", DataValue::String(String::from("nope")));
        put(
            &mut broken,
            "max",
            DataValue::Array(vec![DataValue::Number(f64::INFINITY)]),
        );
        match adjustment_from_data(&DataValue::Object(broken)) {
            Some(AdjustmentLayer::GradientMap(value)) => {
                assert_eq!(value.gradient_type, GradientMapType::Solid);
                assert_eq!(value.color_stops.map(|stops| stops.len()), Some(0));
                assert_eq!(value.min, Some(Vec::new()));
                assert_eq!(value.max, Some(Vec::new()));
            }
            _ => panic!("expected tolerant gradient map"),
        }

        let mut broken = Map::new();
        put(
            &mut broken,
            "type",
            DataValue::String(String::from("selective_color")),
        );
        put(
            &mut broken,
            "mode",
            DataValue::String(String::from("bogus")),
        );
        put(&mut broken, "reds", DataValue::String(String::from("bad")));
        put(&mut broken, "blues", DataValue::Object(Map::new()));
        match adjustment_from_data(&DataValue::Object(broken)) {
            Some(AdjustmentLayer::SelectiveColor(value)) => {
                assert!(value.mode.is_none());
                assert!(value.reds.is_none());
                let blues = value
                    .blues
                    .expect("empty cmyk object tolerates to defaults");
                assert_eq!((blues.c, blues.m, blues.y, blues.k), (0.0, 0.0, 0.0, 0.0));
            }
            _ => panic!("expected tolerant selective color"),
        }

        let mut broken = Map::new();
        put(
            &mut broken,
            "type",
            DataValue::String(String::from("color_lookup")),
        );
        put(
            &mut broken,
            "profile",
            DataValue::Array(vec![DataValue::Number(-5.0)]),
        );
        put(
            &mut broken,
            "lut_format",
            DataValue::String(String::from("cube")),
        );
        put(
            &mut broken,
            "data_order",
            DataValue::String(String::from("bad")),
        );
        match adjustment_from_data(&DataValue::Object(broken)) {
            Some(AdjustmentLayer::ColorLookup(value)) => {
                assert_eq!(value.profile, Some(Vec::new()));
                assert_eq!(value.lut_format, Some(LutFormat::Cube));
                assert!(value.data_order.is_none());
            }
            _ => panic!("expected tolerant color lookup"),
        }
    }

    #[test]
    fn non_finite_numbers_are_dropped() {
        let adjustment = AdjustmentLayer::Brightness(BrightnessAdjustment {
            brightness: Some(f64::NAN),
            contrast: Some(f64::INFINITY),
            mean_value: Some(0.25),
            ..BrightnessAdjustment::default()
        });
        let data = adjustment_to_data(&adjustment).expect("adjustment serializes");
        match adjustment_from_data(&data) {
            Some(AdjustmentLayer::Brightness(value)) => {
                assert!(value.brightness.is_none());
                assert!(value.contrast.is_none());
                assert_eq!(value.mean_value, Some(0.25));
            }
            _ => panic!("expected brightness"),
        }

        let adjustment = AdjustmentLayer::Invert(InvertAdjustment);
        let data = adjustment_to_data(&adjustment).expect("invert serializes");
        assert!(matches!(
            adjustment_from_data(&data),
            Some(AdjustmentLayer::Invert(InvertAdjustment))
        ));
    }
}
