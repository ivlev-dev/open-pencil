//! Opaque serialization of PSD text extras stored in plugin metadata.

use std::collections::BTreeMap;

use ag_psd::psd::{
    AntiAlias, Color, CustomEnvelopeWarp, Font, Justification, LayerTextData, Orientation,
    ParagraphStyle, ParagraphStyleRun, PointF, TextGridInfo, TextGridding, TextPath,
    TextPathBaselineAlignment, TextPathBezierCurve, TextPathData, TextPathPathData, TextShapeType,
    TextStyle, TextStyleRun, Units, UnitsBounds, UnitsValue, Warp, WarpStyle,
};
use open_pencil_graph::DataValue;
use smol_str::SmolStr;

type DataMap = BTreeMap<SmolStr, DataValue>;

fn put(map: &mut DataMap, key: &str, value: DataValue) {
    map.insert(SmolStr::new(key), value);
}

fn put_number(map: &mut DataMap, key: &str, value: Option<f64>) {
    if let Some(value) = value {
        put(map, key, DataValue::Number(value));
    }
}

fn put_bool(map: &mut DataMap, key: &str, value: Option<bool>) {
    if let Some(value) = value {
        put(map, key, DataValue::Bool(value));
    }
}

fn put_number_vec(map: &mut DataMap, key: &str, value: &Option<Vec<f64>>) {
    if let Some(value) = value {
        put(map, key, numbers_to_data(value));
    }
}

fn put_color(map: &mut DataMap, key: &str, value: Option<Color>) {
    if let Some(value) = value {
        put(map, key, color_to_data(&value));
    }
}

fn numbers_to_data(values: &[f64]) -> DataValue {
    DataValue::Array(values.iter().copied().map(DataValue::Number).collect())
}

fn as_object(value: &DataValue) -> Option<&DataMap> {
    match value {
        DataValue::Object(map) => Some(map),
        _ => None,
    }
}

fn as_array(value: &DataValue) -> Option<&[DataValue]> {
    match value {
        DataValue::Array(items) => Some(items),
        _ => None,
    }
}

fn as_string(value: &DataValue) -> Option<&str> {
    match value {
        DataValue::String(text) => Some(text),
        _ => None,
    }
}

fn as_number(value: &DataValue) -> Option<f64> {
    match value {
        DataValue::Number(number) => Some(*number),
        _ => None,
    }
}

fn as_bool(value: &DataValue) -> Option<bool> {
    match value {
        DataValue::Bool(flag) => Some(*flag),
        _ => None,
    }
}

fn get_number(map: &DataMap, key: &str) -> Option<f64> {
    map.get(key).and_then(as_number)
}

fn number_vec(value: &DataValue) -> Option<Vec<f64>> {
    Some(as_array(value)?.iter().filter_map(as_number).collect())
}

fn is_empty_object(value: &DataValue) -> bool {
    matches!(value, DataValue::Object(map) if map.is_empty())
}

fn color_to_data(color: &Color) -> DataValue {
    let mut map = DataMap::new();
    match color {
        Color::Rgba(color) => {
            put(&mut map, "type", DataValue::String("rgba".to_owned()));
            put(&mut map, "r", DataValue::Number(color.r));
            put(&mut map, "g", DataValue::Number(color.g));
            put(&mut map, "b", DataValue::Number(color.b));
            put(&mut map, "a", DataValue::Number(color.a));
        }
        Color::Rgb(color) => {
            put(&mut map, "type", DataValue::String("rgb".to_owned()));
            put(&mut map, "r", DataValue::Number(color.r));
            put(&mut map, "g", DataValue::Number(color.g));
            put(&mut map, "b", DataValue::Number(color.b));
        }
        Color::Frgb(color) => {
            put(&mut map, "type", DataValue::String("frgb".to_owned()));
            put(&mut map, "fr", DataValue::Number(color.fr));
            put(&mut map, "fg", DataValue::Number(color.fg));
            put(&mut map, "fb", DataValue::Number(color.fb));
        }
        Color::Hsb(color) => {
            put(&mut map, "type", DataValue::String("hsb".to_owned()));
            put(&mut map, "h", DataValue::Number(color.h));
            put(&mut map, "s", DataValue::Number(color.s));
            put(&mut map, "b", DataValue::Number(color.b));
        }
        Color::Cmyk(color) => {
            put(&mut map, "type", DataValue::String("cmyk".to_owned()));
            put(&mut map, "c", DataValue::Number(color.c));
            put(&mut map, "m", DataValue::Number(color.m));
            put(&mut map, "y", DataValue::Number(color.y));
            put(&mut map, "k", DataValue::Number(color.k));
        }
        Color::Lab(color) => {
            put(&mut map, "type", DataValue::String("lab".to_owned()));
            put(&mut map, "l", DataValue::Number(color.l));
            put(&mut map, "a", DataValue::Number(color.a));
            put(&mut map, "b", DataValue::Number(color.b));
        }
        Color::Grayscale(color) => {
            put(&mut map, "type", DataValue::String("grayscale".to_owned()));
            put(&mut map, "k", DataValue::Number(color.k));
        }
    }
    DataValue::Object(map)
}

fn color_from_data(value: &DataValue) -> Option<Color> {
    let map = as_object(value)?;
    let kind = map.get("type").and_then(as_string)?;
    let number = |key: &str| get_number(map, key).unwrap_or(0.0);
    match kind {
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

fn orientation_to_str(value: Orientation) -> &'static str {
    match value {
        Orientation::Horizontal => "horizontal",
        Orientation::Vertical => "vertical",
    }
}

fn orientation_from_str(value: &str) -> Option<Orientation> {
    match value {
        "horizontal" => Some(Orientation::Horizontal),
        "vertical" => Some(Orientation::Vertical),
        _ => None,
    }
}

fn anti_alias_to_str(value: AntiAlias) -> &'static str {
    match value {
        AntiAlias::None => "none",
        AntiAlias::Sharp => "sharp",
        AntiAlias::Crisp => "crisp",
        AntiAlias::Strong => "strong",
        AntiAlias::Smooth => "smooth",
        AntiAlias::Platform => "platform",
        AntiAlias::PlatformLcd => "platformLCD",
    }
}

fn anti_alias_from_str(value: &str) -> Option<AntiAlias> {
    match value {
        "none" => Some(AntiAlias::None),
        "sharp" => Some(AntiAlias::Sharp),
        "crisp" => Some(AntiAlias::Crisp),
        "strong" => Some(AntiAlias::Strong),
        "smooth" => Some(AntiAlias::Smooth),
        "platform" => Some(AntiAlias::Platform),
        "platformLCD" => Some(AntiAlias::PlatformLcd),
        _ => None,
    }
}

fn gridding_to_str(value: TextGridding) -> &'static str {
    match value {
        TextGridding::None => "none",
        TextGridding::Round => "round",
    }
}

fn gridding_from_str(value: &str) -> Option<TextGridding> {
    match value {
        "none" => Some(TextGridding::None),
        "round" => Some(TextGridding::Round),
        _ => None,
    }
}

fn warp_style_to_str(value: WarpStyle) -> &'static str {
    match value {
        WarpStyle::None => "none",
        WarpStyle::Arc => "arc",
        WarpStyle::ArcLower => "arcLower",
        WarpStyle::ArcUpper => "arcUpper",
        WarpStyle::Arch => "arch",
        WarpStyle::Bulge => "bulge",
        WarpStyle::ShellLower => "shellLower",
        WarpStyle::ShellUpper => "shellUpper",
        WarpStyle::Flag => "flag",
        WarpStyle::Wave => "wave",
        WarpStyle::Fish => "fish",
        WarpStyle::Rise => "rise",
        WarpStyle::Fisheye => "fisheye",
        WarpStyle::Inflate => "inflate",
        WarpStyle::Squeeze => "squeeze",
        WarpStyle::Twist => "twist",
        WarpStyle::Custom => "custom",
        WarpStyle::Cylinder => "cylinder",
    }
}

fn warp_style_from_str(value: &str) -> Option<WarpStyle> {
    match value {
        "none" => Some(WarpStyle::None),
        "arc" => Some(WarpStyle::Arc),
        "arcLower" => Some(WarpStyle::ArcLower),
        "arcUpper" => Some(WarpStyle::ArcUpper),
        "arch" => Some(WarpStyle::Arch),
        "bulge" => Some(WarpStyle::Bulge),
        "shellLower" => Some(WarpStyle::ShellLower),
        "shellUpper" => Some(WarpStyle::ShellUpper),
        "flag" => Some(WarpStyle::Flag),
        "wave" => Some(WarpStyle::Wave),
        "fish" => Some(WarpStyle::Fish),
        "rise" => Some(WarpStyle::Rise),
        "fisheye" => Some(WarpStyle::Fisheye),
        "inflate" => Some(WarpStyle::Inflate),
        "squeeze" => Some(WarpStyle::Squeeze),
        "twist" => Some(WarpStyle::Twist),
        "custom" => Some(WarpStyle::Custom),
        "cylinder" => Some(WarpStyle::Cylinder),
        _ => None,
    }
}

fn justification_to_str(value: Justification) -> &'static str {
    match value {
        Justification::Left => "left",
        Justification::Right => "right",
        Justification::Center => "center",
        Justification::JustifyLeft => "justify-left",
        Justification::JustifyRight => "justify-right",
        Justification::JustifyCenter => "justify-center",
        Justification::JustifyAll => "justify-all",
    }
}

fn justification_from_str(value: &str) -> Option<Justification> {
    match value {
        "left" => Some(Justification::Left),
        "right" => Some(Justification::Right),
        "center" => Some(Justification::Center),
        "justify-left" => Some(Justification::JustifyLeft),
        "justify-right" => Some(Justification::JustifyRight),
        "justify-center" => Some(Justification::JustifyCenter),
        "justify-all" => Some(Justification::JustifyAll),
        _ => None,
    }
}

fn shape_type_to_str(value: TextShapeType) -> &'static str {
    match value {
        TextShapeType::Point => "point",
        TextShapeType::Box => "box",
    }
}

fn shape_type_from_str(value: &str) -> Option<TextShapeType> {
    match value {
        "point" => Some(TextShapeType::Point),
        "box" => Some(TextShapeType::Box),
        _ => None,
    }
}

fn units_to_str(value: Units) -> &'static str {
    match value {
        Units::Pixels => "Pixels",
        Units::Points => "Points",
        Units::Picas => "Picas",
        Units::Millimeters => "Millimeters",
        Units::Centimeters => "Centimeters",
        Units::Inches => "Inches",
        Units::None => "None",
        Units::Density => "Density",
    }
}

fn units_from_str(value: &str) -> Option<Units> {
    match value {
        "Pixels" => Some(Units::Pixels),
        "Points" => Some(Units::Points),
        "Picas" => Some(Units::Picas),
        "Millimeters" => Some(Units::Millimeters),
        "Centimeters" => Some(Units::Centimeters),
        "Inches" => Some(Units::Inches),
        "None" => Some(Units::None),
        "Density" => Some(Units::Density),
        _ => None,
    }
}

fn units_value_to_data(value: &UnitsValue) -> DataValue {
    let mut map = DataMap::new();
    put(
        &mut map,
        "units",
        DataValue::String(units_to_str(value.units).to_owned()),
    );
    put(&mut map, "value", DataValue::Number(value.value));
    DataValue::Object(map)
}

fn units_value_from_data(value: &DataValue) -> Option<UnitsValue> {
    let map = as_object(value)?;
    let units = map
        .get("units")
        .and_then(as_string)
        .and_then(units_from_str)?;
    Some(UnitsValue {
        units,
        value: get_number(map, "value").unwrap_or(0.0),
    })
}

fn units_bounds_to_data(bounds: &UnitsBounds) -> DataValue {
    let mut map = DataMap::new();
    put(&mut map, "top", units_value_to_data(&bounds.top));
    put(&mut map, "left", units_value_to_data(&bounds.left));
    put(&mut map, "right", units_value_to_data(&bounds.right));
    put(&mut map, "bottom", units_value_to_data(&bounds.bottom));
    DataValue::Object(map)
}

fn units_bounds_from_data(value: &DataValue) -> Option<UnitsBounds> {
    let map = as_object(value)?;
    Some(UnitsBounds {
        top: map.get("top").and_then(units_value_from_data)?,
        left: map.get("left").and_then(units_value_from_data)?,
        right: map.get("right").and_then(units_value_from_data)?,
        bottom: map.get("bottom").and_then(units_value_from_data)?,
    })
}

fn point_to_data(point: &PointF) -> DataValue {
    let mut map = DataMap::new();
    put(&mut map, "x", DataValue::Number(point.x));
    put(&mut map, "y", DataValue::Number(point.y));
    DataValue::Object(map)
}

fn point_from_data(value: &DataValue) -> Option<PointF> {
    let map = as_object(value)?;
    Some(PointF {
        x: get_number(map, "x").unwrap_or(0.0),
        y: get_number(map, "y").unwrap_or(0.0),
    })
}

fn custom_envelope_to_data(custom: &CustomEnvelopeWarp) -> DataValue {
    let mut map = DataMap::new();
    put_number_vec(&mut map, "quilt_slice_x", &custom.quilt_slice_x);
    put_number_vec(&mut map, "quilt_slice_y", &custom.quilt_slice_y);
    put(
        &mut map,
        "mesh_points",
        DataValue::Array(custom.mesh_points.iter().map(point_to_data).collect()),
    );
    DataValue::Object(map)
}

fn custom_envelope_from_data(value: &DataValue) -> Option<CustomEnvelopeWarp> {
    let map = as_object(value)?;
    let mesh_points = map
        .get("mesh_points")
        .and_then(as_array)
        .map(|items| items.iter().filter_map(point_from_data).collect())
        .unwrap_or_default();
    Some(CustomEnvelopeWarp {
        quilt_slice_x: map.get("quilt_slice_x").and_then(number_vec),
        quilt_slice_y: map.get("quilt_slice_y").and_then(number_vec),
        mesh_points,
    })
}

fn warp_to_data(warp: &Warp) -> DataValue {
    let mut map = DataMap::new();
    if let Some(style) = warp.style {
        put(
            &mut map,
            "style",
            DataValue::String(warp_style_to_str(style).to_owned()),
        );
    }
    put_number(&mut map, "value", warp.value);
    put_number_vec(&mut map, "values", &warp.values);
    put_number(&mut map, "perspective", warp.perspective);
    put_number(&mut map, "perspective_other", warp.perspective_other);
    if let Some(rotate) = warp.rotate {
        put(
            &mut map,
            "rotate",
            DataValue::String(orientation_to_str(rotate).to_owned()),
        );
    }
    if let Some(bounds) = warp.bounds.as_ref() {
        put(&mut map, "bounds", units_bounds_to_data(bounds));
    }
    put_number(&mut map, "u_order", warp.u_order);
    put_number(&mut map, "v_order", warp.v_order);
    put_number(&mut map, "deform_num_rows", warp.deform_num_rows);
    put_number(&mut map, "deform_num_cols", warp.deform_num_cols);
    if let Some(custom) = warp.custom_envelope_warp.as_ref() {
        put(
            &mut map,
            "custom_envelope_warp",
            custom_envelope_to_data(custom),
        );
    }
    DataValue::Object(map)
}

fn warp_from_data(value: &DataValue) -> Option<Warp> {
    let map = as_object(value)?;
    Some(Warp {
        style: map
            .get("style")
            .and_then(as_string)
            .and_then(warp_style_from_str),
        value: get_number(map, "value"),
        values: map.get("values").and_then(number_vec),
        perspective: get_number(map, "perspective"),
        perspective_other: get_number(map, "perspective_other"),
        rotate: map
            .get("rotate")
            .and_then(as_string)
            .and_then(orientation_from_str),
        bounds: map.get("bounds").and_then(units_bounds_from_data),
        u_order: get_number(map, "u_order"),
        v_order: get_number(map, "v_order"),
        deform_num_rows: get_number(map, "deform_num_rows"),
        deform_num_cols: get_number(map, "deform_num_cols"),
        custom_envelope_warp: map
            .get("custom_envelope_warp")
            .and_then(custom_envelope_from_data),
    })
}

fn grid_info_to_data(info: &TextGridInfo) -> DataValue {
    let mut map = DataMap::new();
    put_bool(&mut map, "is_on", info.is_on);
    put_bool(&mut map, "show", info.show);
    put_number(&mut map, "size", info.size);
    put_number(&mut map, "leading", info.leading);
    put_color(&mut map, "color", info.color);
    put_color(&mut map, "leading_fill_color", info.leading_fill_color);
    put_bool(
        &mut map,
        "align_line_height_to_grid_flags",
        info.align_line_height_to_grid_flags,
    );
    DataValue::Object(map)
}

fn grid_info_from_data(value: &DataValue) -> Option<TextGridInfo> {
    let map = as_object(value)?;
    Some(TextGridInfo {
        is_on: map.get("is_on").and_then(as_bool),
        show: map.get("show").and_then(as_bool),
        size: get_number(map, "size"),
        leading: get_number(map, "leading"),
        color: map.get("color").and_then(color_from_data),
        leading_fill_color: map.get("leading_fill_color").and_then(color_from_data),
        align_line_height_to_grid_flags: map
            .get("align_line_height_to_grid_flags")
            .and_then(as_bool),
    })
}

fn bezier_curve_to_data(curve: &TextPathBezierCurve) -> DataValue {
    let mut map = DataMap::new();
    put(
        &mut map,
        "control_points",
        numbers_to_data(&curve.control_points),
    );
    DataValue::Object(map)
}

fn bezier_curve_from_data(value: &DataValue) -> Option<TextPathBezierCurve> {
    let map = as_object(value)?;
    Some(TextPathBezierCurve {
        control_points: map
            .get("control_points")
            .and_then(number_vec)
            .unwrap_or_default(),
    })
}

fn baseline_alignment_to_data(alignment: &TextPathBaselineAlignment) -> DataValue {
    let mut map = DataMap::new();
    put_number(&mut map, "flag", alignment.flag);
    put_number(&mut map, "min", alignment.min);
    DataValue::Object(map)
}

fn baseline_alignment_from_data(value: &DataValue) -> Option<TextPathBaselineAlignment> {
    let map = as_object(value)?;
    Some(TextPathBaselineAlignment {
        flag: get_number(map, "flag"),
        min: get_number(map, "min"),
    })
}

fn path_data_to_data(path_data: &TextPathPathData) -> DataValue {
    let mut map = DataMap::new();
    put_bool(&mut map, "reversed", path_data.reversed);
    put_number(&mut map, "spacing", path_data.spacing);
    DataValue::Object(map)
}

fn path_data_from_map(map: &DataMap, key: &str) -> TextPathPathData {
    let Some(inner) = map.get(key).and_then(as_object) else {
        return TextPathPathData::default();
    };
    TextPathPathData {
        reversed: inner.get("reversed").and_then(as_bool),
        spacing: get_number(inner, "spacing"),
    }
}

fn text_path_data_to_data(data: &TextPathData) -> DataValue {
    let mut map = DataMap::new();
    put_number(&mut map, "path_type", data.path_type);
    put_number(&mut map, "orientation", data.orientation);
    put(
        &mut map,
        "frame_matrix",
        numbers_to_data(&data.frame_matrix),
    );
    put(&mut map, "text_range", numbers_to_data(&data.text_range));
    put_number(&mut map, "row_gutter", data.row_gutter);
    put_number(&mut map, "column_gutter", data.column_gutter);
    if let Some(alignment) = data.baseline_alignment.as_ref() {
        put(
            &mut map,
            "baseline_alignment",
            baseline_alignment_to_data(alignment),
        );
    }
    put(&mut map, "path_data", path_data_to_data(&data.path_data));
    DataValue::Object(map)
}

fn text_path_data_from_map(map: &DataMap, key: &str) -> TextPathData {
    let Some(inner) = map.get(key).and_then(as_object) else {
        return TextPathData::default();
    };
    TextPathData {
        path_type: get_number(inner, "path_type"),
        orientation: get_number(inner, "orientation"),
        frame_matrix: inner
            .get("frame_matrix")
            .and_then(number_vec)
            .unwrap_or_default(),
        text_range: inner
            .get("text_range")
            .and_then(number_vec)
            .unwrap_or_default(),
        row_gutter: get_number(inner, "row_gutter"),
        column_gutter: get_number(inner, "column_gutter"),
        baseline_alignment: inner
            .get("baseline_alignment")
            .and_then(baseline_alignment_from_data),
        path_data: path_data_from_map(inner, "path_data"),
    }
}

fn text_path_to_data(path: &TextPath) -> DataValue {
    let mut map = DataMap::new();
    put_number_vec(&mut map, "name", &path.name);
    if let Some(curve) = path.bezier_curve.as_ref() {
        put(&mut map, "bezier_curve", bezier_curve_to_data(curve));
    }
    put(&mut map, "data", text_path_data_to_data(&path.data));
    if let Some(uuid) = path.uuid.as_ref() {
        put(&mut map, "uuid", DataValue::String(uuid.clone()));
    }
    DataValue::Object(map)
}

fn text_path_from_data(value: &DataValue) -> Option<TextPath> {
    let map = as_object(value)?;
    Some(TextPath {
        name: map.get("name").and_then(number_vec),
        bezier_curve: map.get("bezier_curve").and_then(bezier_curve_from_data),
        data: text_path_data_from_map(map, "data"),
        uuid: map.get("uuid").and_then(as_string).map(str::to_owned),
    })
}

fn font_to_data(font: &Font) -> DataValue {
    let mut map = DataMap::new();
    put(&mut map, "name", DataValue::String(font.name.clone()));
    put_number(&mut map, "script", font.script);
    put_number(&mut map, "font_type", font.font_type);
    put_number(&mut map, "synthetic", font.synthetic);
    DataValue::Object(map)
}

fn font_from_data(value: &DataValue) -> Option<Font> {
    let map = as_object(value)?;
    Some(Font {
        name: map
            .get("name")
            .and_then(as_string)
            .unwrap_or_default()
            .to_owned(),
        script: get_number(map, "script"),
        font_type: get_number(map, "font_type"),
        synthetic: get_number(map, "synthetic"),
    })
}

fn style_to_data(style: &TextStyle, include_graph_fields: bool) -> DataValue {
    let mut map = DataMap::new();
    if include_graph_fields {
        if let Some(font) = style.font.as_ref() {
            put(&mut map, "font", font_to_data(font));
        }
        put_number(&mut map, "font_size", style.font_size);
        put_bool(&mut map, "faux_bold", style.faux_bold);
        put_bool(&mut map, "faux_italic", style.faux_italic);
        put_bool(&mut map, "auto_leading", style.auto_leading);
        put_number(&mut map, "leading", style.leading);
        put_number(&mut map, "tracking", style.tracking);
        put_color(&mut map, "fill_color", style.fill_color);
    }
    put_number(&mut map, "horizontal_scale", style.horizontal_scale);
    put_number(&mut map, "vertical_scale", style.vertical_scale);
    put_bool(&mut map, "auto_kerning", style.auto_kerning);
    put_number(&mut map, "kerning", style.kerning);
    put_number(&mut map, "baseline_shift", style.baseline_shift);
    put_number(&mut map, "font_caps", style.font_caps);
    put_number(&mut map, "font_baseline", style.font_baseline);
    put_bool(&mut map, "underline", style.underline);
    put_bool(&mut map, "strikethrough", style.strikethrough);
    put_bool(&mut map, "ligatures", style.ligatures);
    put_bool(&mut map, "d_ligatures", style.d_ligatures);
    put_number(&mut map, "baseline_direction", style.baseline_direction);
    put_number(&mut map, "tsume", style.tsume);
    put_number(&mut map, "style_run_alignment", style.style_run_alignment);
    put_number(&mut map, "language", style.language);
    put_bool(&mut map, "no_break", style.no_break);
    put_color(&mut map, "stroke_color", style.stroke_color);
    put_bool(&mut map, "fill_flag", style.fill_flag);
    put_bool(&mut map, "stroke_flag", style.stroke_flag);
    put_bool(&mut map, "fill_first", style.fill_first);
    put_number(&mut map, "y_underline", style.y_underline);
    put_number(&mut map, "outline_width", style.outline_width);
    put_number(&mut map, "character_direction", style.character_direction);
    put_bool(&mut map, "hindi_numbers", style.hindi_numbers);
    put_number(&mut map, "kashida", style.kashida);
    put_number(&mut map, "diacritic_pos", style.diacritic_pos);
    DataValue::Object(map)
}

fn style_from_data(value: &DataValue) -> Option<TextStyle> {
    let map = as_object(value)?;
    Some(TextStyle {
        font: map.get("font").and_then(font_from_data),
        font_size: get_number(map, "font_size"),
        faux_bold: map.get("faux_bold").and_then(as_bool),
        faux_italic: map.get("faux_italic").and_then(as_bool),
        auto_leading: map.get("auto_leading").and_then(as_bool),
        leading: get_number(map, "leading"),
        horizontal_scale: get_number(map, "horizontal_scale"),
        vertical_scale: get_number(map, "vertical_scale"),
        tracking: get_number(map, "tracking"),
        auto_kerning: map.get("auto_kerning").and_then(as_bool),
        kerning: get_number(map, "kerning"),
        baseline_shift: get_number(map, "baseline_shift"),
        font_caps: get_number(map, "font_caps"),
        font_baseline: get_number(map, "font_baseline"),
        underline: map.get("underline").and_then(as_bool),
        strikethrough: map.get("strikethrough").and_then(as_bool),
        ligatures: map.get("ligatures").and_then(as_bool),
        d_ligatures: map.get("d_ligatures").and_then(as_bool),
        baseline_direction: get_number(map, "baseline_direction"),
        tsume: get_number(map, "tsume"),
        style_run_alignment: get_number(map, "style_run_alignment"),
        language: get_number(map, "language"),
        no_break: map.get("no_break").and_then(as_bool),
        fill_color: map.get("fill_color").and_then(color_from_data),
        stroke_color: map.get("stroke_color").and_then(color_from_data),
        fill_flag: map.get("fill_flag").and_then(as_bool),
        stroke_flag: map.get("stroke_flag").and_then(as_bool),
        fill_first: map.get("fill_first").and_then(as_bool),
        y_underline: get_number(map, "y_underline"),
        outline_width: get_number(map, "outline_width"),
        character_direction: get_number(map, "character_direction"),
        hindi_numbers: map.get("hindi_numbers").and_then(as_bool),
        kashida: get_number(map, "kashida"),
        diacritic_pos: get_number(map, "diacritic_pos"),
    })
}

fn paragraph_style_to_data(style: &ParagraphStyle, include_justification: bool) -> DataValue {
    let mut map = DataMap::new();
    if include_justification {
        if let Some(justification) = style.justification {
            put(
                &mut map,
                "justification",
                DataValue::String(justification_to_str(justification).to_owned()),
            );
        }
    }
    put_number(&mut map, "first_line_indent", style.first_line_indent);
    put_number(&mut map, "start_indent", style.start_indent);
    put_number(&mut map, "end_indent", style.end_indent);
    put_number(&mut map, "space_before", style.space_before);
    put_number(&mut map, "space_after", style.space_after);
    put_bool(&mut map, "auto_hyphenate", style.auto_hyphenate);
    put_number(&mut map, "hyphenated_word_size", style.hyphenated_word_size);
    put_number(&mut map, "pre_hyphen", style.pre_hyphen);
    put_number(&mut map, "post_hyphen", style.post_hyphen);
    put_number(&mut map, "consecutive_hyphens", style.consecutive_hyphens);
    put_number(&mut map, "zone", style.zone);
    put_number_vec(&mut map, "word_spacing", &style.word_spacing);
    put_number_vec(&mut map, "letter_spacing", &style.letter_spacing);
    put_number_vec(&mut map, "glyph_spacing", &style.glyph_spacing);
    put_number(&mut map, "auto_leading", style.auto_leading);
    put_number(&mut map, "leading_type", style.leading_type);
    put_bool(&mut map, "hanging", style.hanging);
    put_bool(&mut map, "burasagari", style.burasagari);
    put_number(&mut map, "kinsoku_order", style.kinsoku_order);
    put_bool(&mut map, "every_line_composer", style.every_line_composer);
    DataValue::Object(map)
}

fn paragraph_style_from_data(value: &DataValue) -> Option<ParagraphStyle> {
    let map = as_object(value)?;
    Some(ParagraphStyle {
        justification: map
            .get("justification")
            .and_then(as_string)
            .and_then(justification_from_str),
        first_line_indent: get_number(map, "first_line_indent"),
        start_indent: get_number(map, "start_indent"),
        end_indent: get_number(map, "end_indent"),
        space_before: get_number(map, "space_before"),
        space_after: get_number(map, "space_after"),
        auto_hyphenate: map.get("auto_hyphenate").and_then(as_bool),
        hyphenated_word_size: get_number(map, "hyphenated_word_size"),
        pre_hyphen: get_number(map, "pre_hyphen"),
        post_hyphen: get_number(map, "post_hyphen"),
        consecutive_hyphens: get_number(map, "consecutive_hyphens"),
        zone: get_number(map, "zone"),
        word_spacing: map.get("word_spacing").and_then(number_vec),
        letter_spacing: map.get("letter_spacing").and_then(number_vec),
        glyph_spacing: map.get("glyph_spacing").and_then(number_vec),
        auto_leading: get_number(map, "auto_leading"),
        leading_type: get_number(map, "leading_type"),
        hanging: map.get("hanging").and_then(as_bool),
        burasagari: map.get("burasagari").and_then(as_bool),
        kinsoku_order: get_number(map, "kinsoku_order"),
        every_line_composer: map.get("every_line_composer").and_then(as_bool),
    })
}

fn style_run_to_data(run: &TextStyleRun) -> DataValue {
    let mut map = DataMap::new();
    put(&mut map, "length", DataValue::Number(run.length));
    put(&mut map, "style", style_to_data(&run.style, true));
    DataValue::Object(map)
}

fn style_run_from_data(value: &DataValue) -> Option<TextStyleRun> {
    let map = as_object(value)?;
    let length = get_number(map, "length")?;
    let style = map
        .get("style")
        .and_then(style_from_data)
        .unwrap_or_default();
    Some(TextStyleRun { length, style })
}

fn paragraph_style_run_to_data(run: &ParagraphStyleRun) -> DataValue {
    let mut map = DataMap::new();
    put(&mut map, "length", DataValue::Number(run.length));
    put(&mut map, "style", paragraph_style_to_data(&run.style, true));
    DataValue::Object(map)
}

fn paragraph_style_run_from_data(value: &DataValue) -> Option<ParagraphStyleRun> {
    let map = as_object(value)?;
    let length = get_number(map, "length")?;
    let style = map
        .get("style")
        .and_then(paragraph_style_from_data)
        .unwrap_or_default();
    Some(ParagraphStyleRun { length, style })
}

fn merge_style_extras(target: &mut TextStyle, source: &TextStyle) {
    if source.horizontal_scale.is_some() {
        target.horizontal_scale = source.horizontal_scale;
    }
    if source.vertical_scale.is_some() {
        target.vertical_scale = source.vertical_scale;
    }
    if source.auto_kerning.is_some() {
        target.auto_kerning = source.auto_kerning;
    }
    if source.kerning.is_some() {
        target.kerning = source.kerning;
    }
    if source.baseline_shift.is_some() {
        target.baseline_shift = source.baseline_shift;
    }
    if source.font_caps.is_some() {
        target.font_caps = source.font_caps;
    }
    if source.font_baseline.is_some() {
        target.font_baseline = source.font_baseline;
    }
    if source.underline.is_some() {
        target.underline = source.underline;
    }
    if source.strikethrough.is_some() {
        target.strikethrough = source.strikethrough;
    }
    if source.ligatures.is_some() {
        target.ligatures = source.ligatures;
    }
    if source.d_ligatures.is_some() {
        target.d_ligatures = source.d_ligatures;
    }
    if source.baseline_direction.is_some() {
        target.baseline_direction = source.baseline_direction;
    }
    if source.tsume.is_some() {
        target.tsume = source.tsume;
    }
    if source.style_run_alignment.is_some() {
        target.style_run_alignment = source.style_run_alignment;
    }
    if source.language.is_some() {
        target.language = source.language;
    }
    if source.no_break.is_some() {
        target.no_break = source.no_break;
    }
    if source.stroke_color.is_some() {
        target.stroke_color = source.stroke_color;
    }
    if source.fill_flag.is_some() {
        target.fill_flag = source.fill_flag;
    }
    if source.stroke_flag.is_some() {
        target.stroke_flag = source.stroke_flag;
    }
    if source.fill_first.is_some() {
        target.fill_first = source.fill_first;
    }
    if source.y_underline.is_some() {
        target.y_underline = source.y_underline;
    }
    if source.outline_width.is_some() {
        target.outline_width = source.outline_width;
    }
    if source.character_direction.is_some() {
        target.character_direction = source.character_direction;
    }
    if source.hindi_numbers.is_some() {
        target.hindi_numbers = source.hindi_numbers;
    }
    if source.kashida.is_some() {
        target.kashida = source.kashida;
    }
    if source.diacritic_pos.is_some() {
        target.diacritic_pos = source.diacritic_pos;
    }
}

fn merge_paragraph_extras(target: &mut ParagraphStyle, source: &ParagraphStyle) {
    if source.first_line_indent.is_some() {
        target.first_line_indent = source.first_line_indent;
    }
    if source.start_indent.is_some() {
        target.start_indent = source.start_indent;
    }
    if source.end_indent.is_some() {
        target.end_indent = source.end_indent;
    }
    if source.space_before.is_some() {
        target.space_before = source.space_before;
    }
    if source.space_after.is_some() {
        target.space_after = source.space_after;
    }
    if source.auto_hyphenate.is_some() {
        target.auto_hyphenate = source.auto_hyphenate;
    }
    if source.hyphenated_word_size.is_some() {
        target.hyphenated_word_size = source.hyphenated_word_size;
    }
    if source.pre_hyphen.is_some() {
        target.pre_hyphen = source.pre_hyphen;
    }
    if source.post_hyphen.is_some() {
        target.post_hyphen = source.post_hyphen;
    }
    if source.consecutive_hyphens.is_some() {
        target.consecutive_hyphens = source.consecutive_hyphens;
    }
    if source.zone.is_some() {
        target.zone = source.zone;
    }
    if source.word_spacing.is_some() {
        target.word_spacing = source.word_spacing.clone();
    }
    if source.letter_spacing.is_some() {
        target.letter_spacing = source.letter_spacing.clone();
    }
    if source.glyph_spacing.is_some() {
        target.glyph_spacing = source.glyph_spacing.clone();
    }
    if source.auto_leading.is_some() {
        target.auto_leading = source.auto_leading;
    }
    if source.leading_type.is_some() {
        target.leading_type = source.leading_type;
    }
    if source.hanging.is_some() {
        target.hanging = source.hanging;
    }
    if source.burasagari.is_some() {
        target.burasagari = source.burasagari;
    }
    if source.kinsoku_order.is_some() {
        target.kinsoku_order = source.kinsoku_order;
    }
    if source.every_line_composer.is_some() {
        target.every_line_composer = source.every_line_composer;
    }
}

fn style_has_extras(style: &TextStyle) -> bool {
    !is_empty_object(&style_to_data(style, false))
}

fn paragraph_has_extras(style: &ParagraphStyle) -> bool {
    !is_empty_object(&paragraph_style_to_data(style, false))
}

pub(crate) fn text_extras_to_data(text: &LayerTextData) -> Option<DataValue> {
    let mut map = DataMap::new();
    if let Some(value) = text.anti_alias {
        put(
            &mut map,
            "anti_alias",
            DataValue::String(anti_alias_to_str(value).to_owned()),
        );
    }
    if let Some(value) = text.gridding {
        put(
            &mut map,
            "gridding",
            DataValue::String(gridding_to_str(value).to_owned()),
        );
    }
    if let Some(value) = text.orientation {
        put(
            &mut map,
            "orientation",
            DataValue::String(orientation_to_str(value).to_owned()),
        );
    }
    put_number(&mut map, "index", text.index);
    if let Some(warp) = text.warp.as_ref() {
        put(&mut map, "warp", warp_to_data(warp));
    }
    if let Some(info) = text.grid_info.as_ref() {
        put(&mut map, "grid_info", grid_info_to_data(info));
    }
    put_bool(
        &mut map,
        "use_fractional_glyph_widths",
        text.use_fractional_glyph_widths,
    );
    if let Some(style) = text.style.as_ref() {
        let style_data = style_to_data(style, false);
        if !is_empty_object(&style_data) {
            put(&mut map, "style", style_data);
        }
    }
    if let Some(runs) = text.style_runs.as_ref() {
        if !runs.is_empty() {
            put(
                &mut map,
                "style_runs",
                DataValue::Array(runs.iter().map(style_run_to_data).collect()),
            );
        }
    }
    if let Some(style) = text.paragraph_style.as_ref() {
        let style_data = paragraph_style_to_data(style, false);
        if !is_empty_object(&style_data) {
            put(&mut map, "paragraph_style", style_data);
        }
    }
    if let Some(runs) = text.paragraph_style_runs.as_ref() {
        if !runs.is_empty() {
            put(
                &mut map,
                "paragraph_style_runs",
                DataValue::Array(runs.iter().map(paragraph_style_run_to_data).collect()),
            );
        }
    }
    put_number(&mut map, "superscript_size", text.superscript_size);
    put_number(&mut map, "superscript_position", text.superscript_position);
    put_number(&mut map, "subscript_size", text.subscript_size);
    put_number(&mut map, "subscript_position", text.subscript_position);
    put_number(&mut map, "small_cap_size", text.small_cap_size);
    if let Some(shape_type) = text.shape_type {
        put(
            &mut map,
            "shape_type",
            DataValue::String(shape_type_to_str(shape_type).to_owned()),
        );
    }
    put_number_vec(&mut map, "point_base", &text.point_base);
    put_number_vec(&mut map, "box_bounds", &text.box_bounds);
    if let Some(bounds) = text.bounds.as_ref() {
        put(&mut map, "bounds", units_bounds_to_data(bounds));
    }
    if let Some(bounds) = text.bounding_box.as_ref() {
        put(&mut map, "bounding_box", units_bounds_to_data(bounds));
    }
    if let Some(path) = text.text_path.as_ref() {
        put(&mut map, "text_path", text_path_to_data(path));
    }
    if map.is_empty() {
        None
    } else {
        Some(DataValue::Object(map))
    }
}

pub(crate) fn apply_text_extras(target: &mut LayerTextData, extras: &DataValue) {
    let Some(map) = as_object(extras) else {
        return;
    };
    if let Some(value) = map
        .get("anti_alias")
        .and_then(as_string)
        .and_then(anti_alias_from_str)
    {
        target.anti_alias = Some(value);
    }
    if let Some(value) = map
        .get("gridding")
        .and_then(as_string)
        .and_then(gridding_from_str)
    {
        target.gridding = Some(value);
    }
    if let Some(value) = map
        .get("orientation")
        .and_then(as_string)
        .and_then(orientation_from_str)
    {
        target.orientation = Some(value);
    }
    if let Some(value) = get_number(map, "index") {
        target.index = Some(value);
    }
    if let Some(warp) = map.get("warp").and_then(warp_from_data) {
        target.warp = Some(warp);
    }
    if let Some(info) = map.get("grid_info").and_then(grid_info_from_data) {
        target.grid_info = Some(info);
    }
    if let Some(value) = map.get("use_fractional_glyph_widths").and_then(as_bool) {
        target.use_fractional_glyph_widths = Some(value);
    }
    if let Some(style) = map.get("style").and_then(style_from_data) {
        if let Some(target_style) = target.style.as_mut() {
            merge_style_extras(target_style, &style);
        } else if style_has_extras(&style) {
            let mut merged = TextStyle::default();
            merge_style_extras(&mut merged, &style);
            target.style = Some(merged);
        }
    }
    if let Some(runs) = map.get("style_runs").and_then(as_array) {
        let parsed: Vec<TextStyleRun> = runs.iter().filter_map(style_run_from_data).collect();
        if !parsed.is_empty() || runs.is_empty() {
            target.style_runs = Some(parsed);
        }
    }
    if let Some(style) = map
        .get("paragraph_style")
        .and_then(paragraph_style_from_data)
    {
        if let Some(target_style) = target.paragraph_style.as_mut() {
            merge_paragraph_extras(target_style, &style);
        } else if paragraph_has_extras(&style) {
            let mut merged = ParagraphStyle::default();
            merge_paragraph_extras(&mut merged, &style);
            target.paragraph_style = Some(merged);
        }
    }
    if let Some(runs) = map.get("paragraph_style_runs").and_then(as_array) {
        let parsed: Vec<ParagraphStyleRun> = runs
            .iter()
            .filter_map(paragraph_style_run_from_data)
            .collect();
        if !parsed.is_empty() || runs.is_empty() {
            target.paragraph_style_runs = Some(parsed);
        }
    }
    if let Some(value) = get_number(map, "superscript_size") {
        target.superscript_size = Some(value);
    }
    if let Some(value) = get_number(map, "superscript_position") {
        target.superscript_position = Some(value);
    }
    if let Some(value) = get_number(map, "subscript_size") {
        target.subscript_size = Some(value);
    }
    if let Some(value) = get_number(map, "subscript_position") {
        target.subscript_position = Some(value);
    }
    if let Some(value) = get_number(map, "small_cap_size") {
        target.small_cap_size = Some(value);
    }
    if target.shape_type.is_none() {
        if let Some(value) = map
            .get("shape_type")
            .and_then(as_string)
            .and_then(shape_type_from_str)
        {
            target.shape_type = Some(value);
        }
    }
    if let Some(values) = map.get("point_base").and_then(number_vec) {
        target.point_base = Some(values);
    }
    if let Some(values) = map.get("box_bounds").and_then(number_vec) {
        target.box_bounds = Some(values);
    }
    if let Some(bounds) = map.get("bounds").and_then(units_bounds_from_data) {
        target.bounds = Some(bounds);
    }
    if let Some(bounds) = map.get("bounding_box").and_then(units_bounds_from_data) {
        target.bounding_box = Some(bounds);
    }
    if let Some(path) = map.get("text_path").and_then(text_path_from_data) {
        target.text_path = Some(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ag_psd::psd::{
        Cmyk, Frgb, Grayscale, Hsb, Lab, Rgb, Rgba, TextPathBaselineAlignment, TextPathBezierCurve,
        TextPathData, TextPathPathData,
    };

    fn units_bounds(top: f64, left: f64, right: f64, bottom: f64, units: Units) -> UnitsBounds {
        UnitsBounds {
            top: UnitsValue { units, value: top },
            left: UnitsValue { units, value: left },
            right: UnitsValue {
                units,
                value: right,
            },
            bottom: UnitsValue {
                units,
                value: bottom,
            },
        }
    }

    fn rich_text() -> LayerTextData {
        LayerTextData {
            text: "Hello world".to_owned(),
            anti_alias: Some(AntiAlias::Sharp),
            gridding: Some(TextGridding::Round),
            orientation: Some(Orientation::Vertical),
            index: Some(3.0),
            warp: Some(Warp {
                style: Some(WarpStyle::Custom),
                value: Some(15.0),
                values: Some(vec![1.0, 2.0, 3.0]),
                perspective: Some(0.5),
                perspective_other: Some(0.25),
                rotate: Some(Orientation::Vertical),
                bounds: Some(units_bounds(1.0, 2.0, 3.0, 4.0, Units::Points)),
                u_order: Some(4.0),
                v_order: Some(4.0),
                deform_num_rows: Some(4.0),
                deform_num_cols: Some(4.0),
                custom_envelope_warp: Some(CustomEnvelopeWarp {
                    quilt_slice_x: Some(vec![10.0, 20.0]),
                    quilt_slice_y: Some(vec![30.0, 40.0]),
                    mesh_points: vec![
                        PointF { x: 0.0, y: 0.0 },
                        PointF { x: 1.0, y: 2.0 },
                        PointF { x: 3.0, y: 4.0 },
                    ],
                }),
            }),
            grid_info: Some(TextGridInfo {
                is_on: Some(true),
                show: Some(true),
                size: Some(18.0),
                leading: Some(22.0),
                color: Some(Color::Cmyk(Cmyk {
                    c: 1.0,
                    m: 2.0,
                    y: 3.0,
                    k: 4.0,
                })),
                leading_fill_color: Some(Color::Grayscale(Grayscale { k: 128.0 })),
                align_line_height_to_grid_flags: Some(true),
            }),
            use_fractional_glyph_widths: Some(true),
            style: Some(TextStyle {
                horizontal_scale: Some(1.1),
                vertical_scale: Some(0.9),
                auto_kerning: Some(false),
                kerning: Some(12.0),
                baseline_shift: Some(3.0),
                font_caps: Some(2.0),
                font_baseline: Some(1.0),
                underline: Some(true),
                strikethrough: Some(true),
                ligatures: Some(false),
                d_ligatures: Some(true),
                baseline_direction: Some(1.0),
                tsume: Some(0.5),
                style_run_alignment: Some(2.0),
                language: Some(5.0),
                no_break: Some(true),
                stroke_color: Some(Color::Rgb(Rgb {
                    r: 10.0,
                    g: 20.0,
                    b: 30.0,
                })),
                fill_flag: Some(false),
                stroke_flag: Some(true),
                fill_first: Some(false),
                y_underline: Some(2.0),
                outline_width: Some(4.0),
                character_direction: Some(1.0),
                hindi_numbers: Some(true),
                kashida: Some(1.5),
                diacritic_pos: Some(3.0),
                ..Default::default()
            }),
            style_runs: Some(vec![
                TextStyleRun {
                    length: 5.0,
                    style: TextStyle {
                        font: Some(Font {
                            name: "Inter-Bold".to_owned(),
                            script: Some(1.0),
                            font_type: Some(2.0),
                            synthetic: Some(1.0),
                        }),
                        font_size: Some(24.0),
                        faux_bold: Some(true),
                        faux_italic: Some(true),
                        auto_leading: Some(false),
                        leading: Some(30.0),
                        tracking: Some(20.0),
                        underline: Some(true),
                        fill_color: Some(Color::Rgb(Rgb {
                            r: 255.0,
                            g: 0.0,
                            b: 0.0,
                        })),
                        ..Default::default()
                    },
                },
                TextStyleRun {
                    length: 6.0,
                    style: TextStyle {
                        font: Some(Font {
                            name: "Inter-Italic".to_owned(),
                            script: None,
                            font_type: None,
                            synthetic: None,
                        }),
                        font_size: Some(18.0),
                        tracking: Some(-10.0),
                        underline: Some(false),
                        strikethrough: Some(true),
                        fill_color: Some(Color::Rgba(Rgba {
                            r: 0.0,
                            g: 255.0,
                            b: 0.0,
                            a: 128.0,
                        })),
                        ..Default::default()
                    },
                },
            ]),
            paragraph_style: Some(ParagraphStyle {
                first_line_indent: Some(10.0),
                start_indent: Some(20.0),
                end_indent: Some(30.0),
                space_before: Some(40.0),
                space_after: Some(50.0),
                auto_hyphenate: Some(false),
                hyphenated_word_size: Some(7.0),
                pre_hyphen: Some(3.0),
                post_hyphen: Some(4.0),
                consecutive_hyphens: Some(9.0),
                zone: Some(37.0),
                word_spacing: Some(vec![0.9, 1.1, 1.4]),
                letter_spacing: Some(vec![0.1, 0.2, 0.3]),
                glyph_spacing: Some(vec![1.0, 1.1, 1.2]),
                auto_leading: Some(1.3),
                leading_type: Some(1.0),
                hanging: Some(true),
                burasagari: Some(true),
                kinsoku_order: Some(2.0),
                every_line_composer: Some(true),
                ..Default::default()
            }),
            paragraph_style_runs: Some(vec![
                ParagraphStyleRun {
                    length: 5.0,
                    style: ParagraphStyle {
                        justification: Some(Justification::Right),
                        first_line_indent: Some(1.0),
                        start_indent: Some(2.0),
                        end_indent: Some(3.0),
                        hanging: Some(true),
                        ..Default::default()
                    },
                },
                ParagraphStyleRun {
                    length: 6.0,
                    style: ParagraphStyle {
                        justification: Some(Justification::JustifyAll),
                        space_before: Some(8.0),
                        space_after: Some(9.0),
                        ..Default::default()
                    },
                },
            ]),
            superscript_size: Some(8.0),
            superscript_position: Some(30.0),
            subscript_size: Some(9.0),
            subscript_position: Some(-20.0),
            small_cap_size: Some(70.0),
            shape_type: Some(TextShapeType::Box),
            point_base: Some(vec![1.0, 2.0]),
            box_bounds: Some(vec![10.0, 20.0, 30.0, 40.0]),
            bounds: Some(units_bounds(11.0, 12.0, 13.0, 14.0, Units::Pixels)),
            bounding_box: Some(units_bounds(21.0, 22.0, 23.0, 24.0, Units::Millimeters)),
            text_path: Some(TextPath {
                name: Some(vec![1.0, 2.0, 3.0]),
                bezier_curve: Some(TextPathBezierCurve {
                    control_points: vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0],
                }),
                data: TextPathData {
                    path_type: Some(2.0),
                    orientation: Some(1.0),
                    frame_matrix: vec![1.0, 0.0, 0.0, 1.0, 5.0, 6.0],
                    text_range: vec![0.0, 10.0],
                    row_gutter: Some(3.0),
                    column_gutter: Some(4.0),
                    baseline_alignment: Some(TextPathBaselineAlignment {
                        flag: Some(1.0),
                        min: Some(2.0),
                    }),
                    path_data: TextPathPathData {
                        reversed: Some(true),
                        spacing: Some(9.0),
                    },
                },
                uuid: Some("path-uuid".to_owned()),
            }),
            ..Default::default()
        }
    }

    fn graph_target() -> LayerTextData {
        let fill = Color::Rgb(Rgb {
            r: 1.0,
            g: 2.0,
            b: 3.0,
        });
        LayerTextData {
            text: "Graph text".to_owned(),
            transform: Some(vec![1.0, 0.0, 0.0, 1.0, 100.0, 200.0]),
            left: Some(100.0),
            top: Some(200.0),
            right: Some(300.0),
            bottom: Some(400.0),
            shape_type: Some(TextShapeType::Point),
            style: Some(TextStyle {
                font: Some(Font {
                    name: "GraphFont-Regular".to_owned(),
                    script: Some(0.0),
                    font_type: Some(0.0),
                    synthetic: Some(0.0),
                }),
                font_size: Some(20.0),
                faux_bold: Some(true),
                faux_italic: Some(false),
                auto_leading: Some(false),
                leading: Some(28.0),
                tracking: Some(50.0),
                fill_color: Some(fill),
                ..Default::default()
            }),
            paragraph_style: Some(ParagraphStyle {
                justification: Some(Justification::Center),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn empty_extras_are_not_saved() {
        assert_eq!(text_extras_to_data(&LayerTextData::default()), None);
        let graph_only = LayerTextData {
            text: "Only graph fields".to_owned(),
            transform: Some(vec![1.0, 0.0, 0.0, 1.0, 1.0, 2.0]),
            style: Some(TextStyle {
                font: Some(Font::default()),
                font_size: Some(12.0),
                faux_bold: Some(false),
                faux_italic: Some(false),
                auto_leading: Some(true),
                leading: Some(14.0),
                tracking: Some(0.0),
                fill_color: Some(Color::Rgb(Rgb::default())),
                ..Default::default()
            }),
            paragraph_style: Some(ParagraphStyle {
                justification: Some(Justification::Left),
                ..Default::default()
            }),
            style_runs: Some(Vec::new()),
            paragraph_style_runs: Some(Vec::new()),
            ..Default::default()
        };
        assert_eq!(text_extras_to_data(&graph_only), None);
    }

    #[test]
    fn extras_round_trip_preserves_graph_values() {
        let source = rich_text();
        let extras = text_extras_to_data(&source).expect("extras should be serialized");
        let mut target = graph_target();
        apply_text_extras(&mut target, &extras);
        assert_eq!(target.text, "Graph text");
        assert_eq!(
            target.transform,
            Some(vec![1.0, 0.0, 0.0, 1.0, 100.0, 200.0])
        );
        assert_eq!(target.left, Some(100.0));
        assert_eq!(target.top, Some(200.0));
        assert_eq!(target.right, Some(300.0));
        assert_eq!(target.bottom, Some(400.0));
        assert_eq!(target.shape_type, Some(TextShapeType::Point));
        let style = target.style.as_ref().expect("graph style should remain");
        assert_eq!(
            style.font.as_ref().map(|font| font.name.as_str()),
            Some("GraphFont-Regular")
        );
        assert_eq!(style.font_size, Some(20.0));
        assert_eq!(style.faux_bold, Some(true));
        assert_eq!(style.faux_italic, Some(false));
        assert_eq!(style.auto_leading, Some(false));
        assert_eq!(style.leading, Some(28.0));
        assert_eq!(style.tracking, Some(50.0));
        assert_eq!(
            style.fill_color,
            Some(Color::Rgb(Rgb {
                r: 1.0,
                g: 2.0,
                b: 3.0
            }))
        );
        assert_eq!(
            target
                .paragraph_style
                .as_ref()
                .and_then(|paragraph| paragraph.justification),
            Some(Justification::Center)
        );
    }

    #[test]
    fn extras_round_trip_restores_style_and_paragraph_fields() {
        let source = rich_text();
        let extras = text_extras_to_data(&source).expect("extras should be serialized");
        let mut target = graph_target();
        apply_text_extras(&mut target, &extras);
        let style = target.style.as_ref().expect("style should exist");
        assert_eq!(style.horizontal_scale, Some(1.1));
        assert_eq!(style.vertical_scale, Some(0.9));
        assert_eq!(style.auto_kerning, Some(false));
        assert_eq!(style.kerning, Some(12.0));
        assert_eq!(style.baseline_shift, Some(3.0));
        assert_eq!(style.font_caps, Some(2.0));
        assert_eq!(style.font_baseline, Some(1.0));
        assert_eq!(style.underline, Some(true));
        assert_eq!(style.strikethrough, Some(true));
        assert_eq!(style.ligatures, Some(false));
        assert_eq!(style.d_ligatures, Some(true));
        assert_eq!(style.baseline_direction, Some(1.0));
        assert_eq!(style.tsume, Some(0.5));
        assert_eq!(style.style_run_alignment, Some(2.0));
        assert_eq!(style.language, Some(5.0));
        assert_eq!(style.no_break, Some(true));
        assert_eq!(
            style.stroke_color,
            Some(Color::Rgb(Rgb {
                r: 10.0,
                g: 20.0,
                b: 30.0
            }))
        );
        assert_eq!(style.fill_flag, Some(false));
        assert_eq!(style.stroke_flag, Some(true));
        assert_eq!(style.fill_first, Some(false));
        assert_eq!(style.y_underline, Some(2.0));
        assert_eq!(style.outline_width, Some(4.0));
        assert_eq!(style.character_direction, Some(1.0));
        assert_eq!(style.hindi_numbers, Some(true));
        assert_eq!(style.kashida, Some(1.5));
        assert_eq!(style.diacritic_pos, Some(3.0));
        let paragraph = target
            .paragraph_style
            .as_ref()
            .expect("paragraph style should exist");
        assert_eq!(paragraph.first_line_indent, Some(10.0));
        assert_eq!(paragraph.start_indent, Some(20.0));
        assert_eq!(paragraph.end_indent, Some(30.0));
        assert_eq!(paragraph.space_before, Some(40.0));
        assert_eq!(paragraph.space_after, Some(50.0));
        assert_eq!(paragraph.auto_hyphenate, Some(false));
        assert_eq!(paragraph.hyphenated_word_size, Some(7.0));
        assert_eq!(paragraph.pre_hyphen, Some(3.0));
        assert_eq!(paragraph.post_hyphen, Some(4.0));
        assert_eq!(paragraph.consecutive_hyphens, Some(9.0));
        assert_eq!(paragraph.zone, Some(37.0));
        assert_eq!(paragraph.word_spacing, Some(vec![0.9, 1.1, 1.4]));
        assert_eq!(paragraph.letter_spacing, Some(vec![0.1, 0.2, 0.3]));
        assert_eq!(paragraph.glyph_spacing, Some(vec![1.0, 1.1, 1.2]));
        assert_eq!(paragraph.auto_leading, Some(1.3));
        assert_eq!(paragraph.leading_type, Some(1.0));
        assert_eq!(paragraph.hanging, Some(true));
        assert_eq!(paragraph.burasagari, Some(true));
        assert_eq!(paragraph.kinsoku_order, Some(2.0));
        assert_eq!(paragraph.every_line_composer, Some(true));
    }

    #[test]
    fn extras_round_trip_restores_runs() {
        let source = rich_text();
        let extras = text_extras_to_data(&source).expect("extras should be serialized");
        let mut target = graph_target();
        apply_text_extras(&mut target, &extras);
        let runs = target
            .style_runs
            .as_ref()
            .expect("style runs should be restored");
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].length, 5.0);
        assert_eq!(
            runs[0].style.font.as_ref().map(|font| font.name.as_str()),
            Some("Inter-Bold")
        );
        assert_eq!(
            runs[0].style.font.as_ref().and_then(|font| font.script),
            Some(1.0)
        );
        assert_eq!(runs[0].style.font_size, Some(24.0));
        assert_eq!(runs[0].style.faux_bold, Some(true));
        assert_eq!(runs[0].style.faux_italic, Some(true));
        assert_eq!(runs[0].style.auto_leading, Some(false));
        assert_eq!(runs[0].style.leading, Some(30.0));
        assert_eq!(runs[0].style.tracking, Some(20.0));
        assert_eq!(runs[0].style.underline, Some(true));
        assert_eq!(
            runs[0].style.fill_color,
            Some(Color::Rgb(Rgb {
                r: 255.0,
                g: 0.0,
                b: 0.0
            }))
        );
        assert_eq!(runs[1].length, 6.0);
        assert_eq!(
            runs[1].style.font.as_ref().map(|font| font.name.as_str()),
            Some("Inter-Italic")
        );
        assert_eq!(runs[1].style.font_size, Some(18.0));
        assert_eq!(runs[1].style.tracking, Some(-10.0));
        assert_eq!(runs[1].style.underline, Some(false));
        assert_eq!(runs[1].style.strikethrough, Some(true));
        assert_eq!(
            runs[1].style.fill_color,
            Some(Color::Rgba(Rgba {
                r: 0.0,
                g: 255.0,
                b: 0.0,
                a: 128.0
            }))
        );
        let paragraph_runs = target
            .paragraph_style_runs
            .as_ref()
            .expect("paragraph style runs should be restored");
        assert_eq!(paragraph_runs.len(), 2);
        assert_eq!(paragraph_runs[0].length, 5.0);
        assert_eq!(
            paragraph_runs[0].style.justification,
            Some(Justification::Right)
        );
        assert_eq!(paragraph_runs[0].style.first_line_indent, Some(1.0));
        assert_eq!(paragraph_runs[0].style.start_indent, Some(2.0));
        assert_eq!(paragraph_runs[0].style.end_indent, Some(3.0));
        assert_eq!(paragraph_runs[0].style.hanging, Some(true));
        assert_eq!(paragraph_runs[1].length, 6.0);
        assert_eq!(
            paragraph_runs[1].style.justification,
            Some(Justification::JustifyAll)
        );
        assert_eq!(paragraph_runs[1].style.space_before, Some(8.0));
        assert_eq!(paragraph_runs[1].style.space_after, Some(9.0));
    }

    #[test]
    fn extras_round_trip_restores_metadata() {
        let source = rich_text();
        let extras = text_extras_to_data(&source).expect("extras should be serialized");
        let mut target = graph_target();
        apply_text_extras(&mut target, &extras);
        assert_eq!(target.anti_alias, Some(AntiAlias::Sharp));
        assert_eq!(target.gridding, Some(TextGridding::Round));
        assert_eq!(target.orientation, Some(Orientation::Vertical));
        assert_eq!(target.index, Some(3.0));
        assert_eq!(target.use_fractional_glyph_widths, Some(true));
        assert_eq!(target.superscript_size, Some(8.0));
        assert_eq!(target.superscript_position, Some(30.0));
        assert_eq!(target.subscript_size, Some(9.0));
        assert_eq!(target.subscript_position, Some(-20.0));
        assert_eq!(target.small_cap_size, Some(70.0));
        assert_eq!(target.point_base, Some(vec![1.0, 2.0]));
        assert_eq!(target.box_bounds, Some(vec![10.0, 20.0, 30.0, 40.0]));
        let bounds = target.bounds.as_ref().expect("bounds should be restored");
        assert_eq!(bounds.top.units, Units::Pixels);
        assert_eq!(bounds.top.value, 11.0);
        assert_eq!(bounds.left.value, 12.0);
        assert_eq!(bounds.right.units, Units::Pixels);
        assert_eq!(bounds.right.value, 13.0);
        assert_eq!(bounds.bottom.value, 14.0);
        let bounding_box = target
            .bounding_box
            .as_ref()
            .expect("bounding box should be restored");
        assert_eq!(bounding_box.top.units, Units::Millimeters);
        assert_eq!(bounding_box.top.value, 21.0);
        assert_eq!(bounding_box.left.value, 22.0);
        assert_eq!(bounding_box.right.value, 23.0);
        assert_eq!(bounding_box.bottom.value, 24.0);
        let warp = target.warp.as_ref().expect("warp should be restored");
        assert_eq!(warp.style, Some(WarpStyle::Custom));
        assert_eq!(warp.value, Some(15.0));
        assert_eq!(warp.values, Some(vec![1.0, 2.0, 3.0]));
        assert_eq!(warp.perspective, Some(0.5));
        assert_eq!(warp.perspective_other, Some(0.25));
        assert_eq!(warp.rotate, Some(Orientation::Vertical));
        assert_eq!(warp.u_order, Some(4.0));
        assert_eq!(warp.v_order, Some(4.0));
        assert_eq!(warp.deform_num_rows, Some(4.0));
        assert_eq!(warp.deform_num_cols, Some(4.0));
        let warp_bounds = warp
            .bounds
            .as_ref()
            .expect("warp bounds should be restored");
        assert_eq!(warp_bounds.top.units, Units::Points);
        assert_eq!(warp_bounds.bottom.value, 4.0);
        let custom = warp
            .custom_envelope_warp
            .as_ref()
            .expect("custom warp should be restored");
        assert_eq!(custom.quilt_slice_x, Some(vec![10.0, 20.0]));
        assert_eq!(custom.quilt_slice_y, Some(vec![30.0, 40.0]));
        assert_eq!(custom.mesh_points.len(), 3);
        assert_eq!(custom.mesh_points[1].x, 1.0);
        assert_eq!(custom.mesh_points[2].y, 4.0);
        let grid_info = target
            .grid_info
            .as_ref()
            .expect("grid info should be restored");
        assert_eq!(grid_info.is_on, Some(true));
        assert_eq!(grid_info.show, Some(true));
        assert_eq!(grid_info.size, Some(18.0));
        assert_eq!(grid_info.leading, Some(22.0));
        assert_eq!(
            grid_info.color,
            Some(Color::Cmyk(Cmyk {
                c: 1.0,
                m: 2.0,
                y: 3.0,
                k: 4.0
            }))
        );
        assert_eq!(
            grid_info.leading_fill_color,
            Some(Color::Grayscale(Grayscale { k: 128.0 }))
        );
        assert_eq!(grid_info.align_line_height_to_grid_flags, Some(true));
        let path = target
            .text_path
            .as_ref()
            .expect("text path should be restored");
        assert_eq!(path.name, Some(vec![1.0, 2.0, 3.0]));
        assert_eq!(path.uuid.as_deref(), Some("path-uuid"));
        let curve = path
            .bezier_curve
            .as_ref()
            .expect("bezier curve should be restored");
        assert_eq!(
            curve.control_points,
            vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]
        );
        assert_eq!(path.data.path_type, Some(2.0));
        assert_eq!(path.data.orientation, Some(1.0));
        assert_eq!(path.data.frame_matrix, vec![1.0, 0.0, 0.0, 1.0, 5.0, 6.0]);
        assert_eq!(path.data.text_range, vec![0.0, 10.0]);
        assert_eq!(path.data.row_gutter, Some(3.0));
        assert_eq!(path.data.column_gutter, Some(4.0));
        let baseline = path
            .data
            .baseline_alignment
            .as_ref()
            .expect("baseline should be restored");
        assert_eq!(baseline.flag, Some(1.0));
        assert_eq!(baseline.min, Some(2.0));
        assert_eq!(path.data.path_data.reversed, Some(true));
        assert_eq!(path.data.path_data.spacing, Some(9.0));
    }

    #[test]
    fn all_color_variants_round_trip() {
        let colors = [
            Color::Rgba(Rgba {
                r: 1.0,
                g: 2.0,
                b: 3.0,
                a: 4.0,
            }),
            Color::Rgb(Rgb {
                r: 5.0,
                g: 6.0,
                b: 7.0,
            }),
            Color::Frgb(Frgb {
                fr: 0.1,
                fg: 0.2,
                fb: 0.3,
            }),
            Color::Hsb(Hsb {
                h: 0.4,
                s: 0.5,
                b: 0.6,
            }),
            Color::Cmyk(Cmyk {
                c: 8.0,
                m: 9.0,
                y: 10.0,
                k: 11.0,
            }),
            Color::Lab(Lab {
                l: 0.12,
                a: -0.5,
                b: 0.75,
            }),
            Color::Grayscale(Grayscale { k: 42.0 }),
        ];
        for color in colors {
            let data = color_to_data(&color);
            assert_eq!(color_from_data(&data), Some(color));
        }
    }

    #[test]
    fn missing_base_style_and_runs_do_not_panic() {
        let source = rich_text();
        let extras = text_extras_to_data(&source).expect("extras should be serialized");
        let mut target = LayerTextData {
            text: "Text".to_owned(),
            ..Default::default()
        };
        apply_text_extras(&mut target, &extras);
        let style = target
            .style
            .as_ref()
            .expect("style extras should create style");
        assert_eq!(style.underline, Some(true));
        assert_eq!(style.kerning, Some(12.0));
        assert_eq!(target.style_runs.as_ref().map(Vec::len), Some(2));
        assert!(target.paragraph_style.is_some());
        assert_eq!(target.paragraph_style_runs.as_ref().map(Vec::len), Some(2));

        let runs_only = DataValue::Object(DataMap::from([(
            SmolStr::new("style_runs"),
            DataValue::Array(vec![DataValue::Object(DataMap::from([
                (SmolStr::new("length"), DataValue::Number(4.0)),
                (
                    SmolStr::new("style"),
                    DataValue::Object(DataMap::from([(
                        SmolStr::new("underline"),
                        DataValue::Bool(true),
                    )])),
                ),
            ]))]),
        )]));
        let mut target_without_style = graph_target();
        apply_text_extras(&mut target_without_style, &runs_only);
        assert_eq!(
            target_without_style.style_runs.as_ref().map(Vec::len),
            Some(1)
        );
        assert_eq!(
            target_without_style
                .style
                .as_ref()
                .and_then(|style| style.underline),
            None
        );
    }

    #[test]
    fn broken_extras_are_ignored() {
        let expected = graph_target();
        let mut target = graph_target();
        apply_text_extras(&mut target, &DataValue::String("broken".to_owned()));
        assert_eq!(target.text, expected.text);
        assert_eq!(target.style.as_ref().and_then(|s| s.font_size), Some(20.0));
        let broken = DataValue::Object(DataMap::from([
            (SmolStr::new("anti_alias"), DataValue::Number(5.0)),
            (
                SmolStr::new("orientation"),
                DataValue::String("sideways".to_owned()),
            ),
            (SmolStr::new("index"), DataValue::String("nan".to_owned())),
            (
                SmolStr::new("style"),
                DataValue::String("not-object".to_owned()),
            ),
            (
                SmolStr::new("style_runs"),
                DataValue::Array(vec![
                    DataValue::Number(1.0),
                    DataValue::Object(DataMap::from([(
                        SmolStr::new("style"),
                        DataValue::Bool(true),
                    )])),
                ]),
            ),
            (
                SmolStr::new("paragraph_style_runs"),
                DataValue::Array(vec![DataValue::String("bad".to_owned())]),
            ),
            (SmolStr::new("warp"), DataValue::Number(7.0)),
            (
                SmolStr::new("bounds"),
                DataValue::Object(DataMap::from([(
                    SmolStr::new("top"),
                    DataValue::String("up".to_owned()),
                )])),
            ),
            (
                SmolStr::new("point_base"),
                DataValue::String("none".to_owned()),
            ),
            (
                SmolStr::new("text_path"),
                DataValue::Array(vec![DataValue::Bool(true)]),
            ),
            (
                SmolStr::new("style_runs_valid"),
                DataValue::Array(Vec::new()),
            ),
        ]));
        apply_text_extras(&mut target, &broken);
        assert_eq!(target.anti_alias, None);
        assert_eq!(target.orientation, None);
        assert_eq!(target.index, None);
        assert_eq!(target.warp.as_ref().map(|warp| warp.style), None);
        assert!(target.bounds.is_none());
        assert!(target.point_base.is_none());
        assert!(target.text_path.is_none());
        assert!(target.style_runs.is_none());
        assert!(target.paragraph_style_runs.is_none());
        assert_eq!(target.style.as_ref().and_then(|s| s.font_size), Some(20.0));
        assert_eq!(target.text, "Graph text");
        assert!(target.paragraph_style.is_some());
    }
}
