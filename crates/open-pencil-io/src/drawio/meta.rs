use std::collections::BTreeMap;

use open_pencil_graph::{DataValue, Node};
use smol_str::SmolStr;

use super::model::{DrawioGeometry, DrawioPoint};

pub(super) const ROLE_KEY: &str = "drawio.role";
pub(super) const ROLE_LAYER: &str = "layer";
pub(super) const ROLE_VERTEX_LABEL: &str = "vertex_label";
pub(super) const ROLE_EDGE_LABEL: &str = "edge_label";
pub(super) const PAGE_KEY: &str = "drawio.page";
pub(super) const LAYER_KEY: &str = "drawio.layer";
pub(super) const SHAPE_KEY: &str = "drawio.shape";
pub(super) const EDGE_KEY: &str = "drawio.edge";
pub(super) const LABEL_OF_KEY: &str = "drawio.label_of";
pub(super) const EDGE_LABEL_OF_KEY: &str = "drawio.edge_label_of";
pub(super) const GEOMETRY_KEY: &str = "drawio.geometry";
pub(super) const ATTRIBUTES_KEY: &str = "drawio.attributes";
pub(super) const FONT_COLOR_KEY: &str = "drawio.font_color";

pub(super) fn object(entries: impl IntoIterator<Item = (&'static str, DataValue)>) -> DataValue {
    DataValue::Object(
        entries
            .into_iter()
            .map(|(key, value)| (SmolStr::new(key), value))
            .collect(),
    )
}

pub(super) fn data_str(value: &DataValue) -> Option<&str> {
    match value {
        DataValue::String(text) => Some(text),
        _ => None,
    }
}

pub(super) fn data_bool(value: &DataValue) -> Option<bool> {
    match value {
        DataValue::Bool(flag) => Some(*flag),
        _ => None,
    }
}

pub(super) fn data_number(value: &DataValue) -> Option<f64> {
    match value {
        DataValue::Number(number) => Some(*number),
        _ => None,
    }
}

pub(super) fn data_object(value: &DataValue) -> Option<&BTreeMap<SmolStr, DataValue>> {
    match value {
        DataValue::Object(map) => Some(map),
        _ => None,
    }
}

pub(super) fn data_array(value: &DataValue) -> Option<&[DataValue]> {
    match value {
        DataValue::Array(items) => Some(items),
        _ => None,
    }
}

pub(super) fn field<'a>(
    object: &'a BTreeMap<SmolStr, DataValue>,
    key: &str,
) -> Option<&'a DataValue> {
    object.get(key)
}

pub(super) fn plugin<'a>(node: &'a Node, key: &str) -> Option<&'a DataValue> {
    node.plugin_data.get(key)
}

pub(super) fn plugin_str<'a>(node: &'a Node, key: &str) -> Option<&'a str> {
    plugin(node, key).and_then(data_str)
}

pub(super) fn external_id(node: &Node) -> Option<&str> {
    node.source
        .as_deref()
        .filter(|source| source.format.as_str() == "drawio")
        .and_then(|source| source.external_id.as_deref())
}

pub(super) fn strings_to_data(values: &BTreeMap<String, String>) -> DataValue {
    DataValue::Object(
        values
            .iter()
            .map(|(key, value)| (SmolStr::new(key.as_str()), DataValue::String(value.clone())))
            .collect(),
    )
}

pub(super) fn strings_from_data(value: &DataValue) -> BTreeMap<String, String> {
    data_object(value)
        .map(|map| {
            map.iter()
                .filter_map(|(key, value)| {
                    data_str(value).map(|text| (key.to_string(), text.to_owned()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn point_to_data(point: Option<&DrawioPoint>) -> DataValue {
    match point {
        Some(point) => object([
            ("x", DataValue::Number(point.x)),
            ("y", DataValue::Number(point.y)),
        ]),
        None => DataValue::Null,
    }
}

fn point_from_data(value: &DataValue) -> Option<DrawioPoint> {
    let map = data_object(value)?;
    let x = field(map, "x").and_then(data_number)?;
    let y = field(map, "y").and_then(data_number)?;
    (x.is_finite() && y.is_finite()).then_some(DrawioPoint { x, y })
}

pub(super) fn geometry_to_data(geometry: &DrawioGeometry) -> DataValue {
    object([
        ("x", DataValue::Number(geometry.x)),
        ("y", DataValue::Number(geometry.y)),
        ("width", DataValue::Number(geometry.width)),
        ("height", DataValue::Number(geometry.height)),
        ("relative", DataValue::Bool(geometry.relative)),
        (
            "points",
            DataValue::Array(
                geometry
                    .points
                    .iter()
                    .map(|point| point_to_data(Some(point)))
                    .collect(),
            ),
        ),
        (
            "source_point",
            point_to_data(geometry.source_point.as_ref()),
        ),
        (
            "target_point",
            point_to_data(geometry.target_point.as_ref()),
        ),
        ("offset", point_to_data(geometry.offset.as_ref())),
    ])
}

pub(super) fn geometry_from_data(value: &DataValue) -> Option<DrawioGeometry> {
    let map = data_object(value)?;
    let number = |key: &str| {
        field(map, key)
            .and_then(data_number)
            .filter(|value| value.is_finite())
            .unwrap_or(0.0)
    };
    let points = field(map, "points")
        .and_then(data_array)
        .map(|items| items.iter().filter_map(point_from_data).collect())
        .unwrap_or_default();
    Some(DrawioGeometry {
        x: number("x"),
        y: number("y"),
        width: number("width"),
        height: number("height"),
        relative: field(map, "relative").and_then(data_bool).unwrap_or(false),
        points,
        source_point: field(map, "source_point").and_then(point_from_data),
        target_point: field(map, "target_point").and_then(point_from_data),
        offset: field(map, "offset").and_then(point_from_data),
    })
}
