use std::collections::BTreeMap;
use std::sync::Arc;

use open_pencil_graph::{
    Color, DataValue, Document, DocumentKind, GradientStop, ImageAdjustments, ImagePaint,
    ImageScaleMode, NodeId, NodeKind, Paint, PaintKind, Point, Stroke, StrokeCap, StrokeJoin,
    TextAlign, TextPayload, Transaction, Transform,
};
use serde_json::{Map, Value};
use smol_str::SmolStr;

use super::LOTTIE_COMPOSITION_PLUGIN_KEY;
use super::motion::{Easing, Keyframe, MotionProperty, build_behavior};
use crate::{IoError, IoLimits};

struct Asset {
    width: f32,
    height: f32,
    path: String,
    embedded: bool,
    name: Option<String>,
}

struct Geometry {
    kind: NodeKind,
    width: f32,
    height: f32,
    radius: f32,
    offset_x: f32,
    offset_y: f32,
    width_track: Option<Vec<(f32, f32, Easing)>>,
    height_track: Option<Vec<(f32, f32, Easing)>>,
}

struct ShapeSpec {
    kind: NodeKind,
    name: String,
    width: f32,
    height: f32,
    corner_radius: f32,
    fills: Vec<Paint>,
    strokes: Vec<Stroke>,
    text: Option<TextPayload>,
    offset_x: f32,
    offset_y: f32,
    width_track: Option<Vec<(f32, f32, Easing)>>,
    height_track: Option<Vec<(f32, f32, Easing)>>,
}

struct LayerTransform {
    position: Vec<f32>,
    anchor: Vec<f32>,
    rotation: f32,
    opacity: f32,
    scale: Vec<f32>,
    position_keys: Option<Vec<(f32, Vec<f32>, Easing)>>,
    rotation_keys: Option<Vec<(f32, f32, Easing)>>,
    opacity_keys: Option<Vec<(f32, f32, Easing)>>,
    scale_keys: Option<Vec<(f32, Vec<f32>, Easing)>>,
}

struct Property {
    base: Vec<f32>,
    keys: Option<Vec<(f32, Vec<f32>, Easing)>>,
}

pub(super) fn read_json(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    if bytes.is_empty() {
        return Err(IoError::EmptyInput);
    }
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > limits.max_input_bytes {
        return Err(IoError::InputTooLarge {
            actual,
            limit: limits.max_input_bytes,
        });
    }
    let root: Value =
        serde_json::from_slice(bytes).map_err(|_| IoError::InvalidLottie("malformed JSON"))?;
    build_document(&root, limits)
}

fn check_limit(kind: &'static str, actual: usize, limit: usize) -> Result<(), IoError> {
    if actual > limit {
        return Err(IoError::LimitExceeded {
            kind,
            limit: u64::try_from(limit).unwrap_or(u64::MAX),
            actual: u64::try_from(actual).unwrap_or(u64::MAX),
        });
    }
    Ok(())
}

fn check_string(value: &str, limits: &IoLimits) -> Result<(), IoError> {
    check_limit("string bytes", value.len(), limits.max_string_bytes)
}

fn as_f32(value: &Value) -> Option<f32> {
    let number = value.as_f64()?;
    if !number.is_finite() || number < f64::from(f32::MIN) || number > f64::from(f32::MAX) {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the number was validated against the finite f32 range"
    )]
    let result = number as f32;
    Some(result)
}

fn as_f64(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

fn array_numbers(value: &Value) -> Option<Vec<f32>> {
    let array = value.as_array()?;
    let mut numbers = Vec::with_capacity(array.len());
    for item in array {
        numbers.push(as_f32(item)?);
    }
    Some(numbers)
}

fn object<'a>(value: &'a Value, message: &'static str) -> Result<&'a Map<String, Value>, IoError> {
    value.as_object().ok_or(IoError::InvalidLottie(message))
}

fn parse_property(value: &Value, default: &[f32]) -> Result<Property, IoError> {
    match value {
        Value::Number(_) => {
            let number =
                as_f32(value).ok_or(IoError::InvalidLottie("property number is invalid"))?;
            Ok(Property {
                base: vec![number],
                keys: None,
            })
        }
        Value::Array(_) => {
            let numbers =
                array_numbers(value).ok_or(IoError::InvalidLottie("property array is invalid"))?;
            Ok(Property {
                base: numbers,
                keys: None,
            })
        }
        Value::Object(map) => {
            let animated = map.get("a").and_then(Value::as_f64).unwrap_or(0.0) != 0.0;
            let Some(k) = map.get("k") else {
                return Ok(Property {
                    base: default.to_vec(),
                    keys: None,
                });
            };
            if animated
                || k.as_array()
                    .is_some_and(|items| items.first().is_some_and(Value::is_object))
            {
                let items = k.as_array().ok_or(IoError::InvalidLottie(
                    "animated property keys must be an array",
                ))?;
                let mut keys = Vec::with_capacity(items.len());
                let mut last_values: Option<Vec<f32>> = None;
                for item in items {
                    let key = object(item, "keyframe must be an object")?;
                    let frame = key
                        .get("t")
                        .and_then(as_f32)
                        .ok_or(IoError::InvalidLottie("keyframe is missing t"))?;
                    let values = match key.get("s") {
                        Some(value) => {
                            let numbers = match value {
                                Value::Array(_) => array_numbers(value),
                                Value::Number(_) => as_f32(value).map(|number| vec![number]),
                                _ => None,
                            }
                            .ok_or(IoError::InvalidLottie("keyframe value is invalid"))?;
                            last_values = Some(numbers.clone());
                            numbers
                        }
                        None => last_values.clone().unwrap_or_else(|| default.to_vec()),
                    };
                    let easing = parse_keyframe_easing(key);
                    keys.push((frame, values, easing));
                }
                let base = keys
                    .first()
                    .map(|(_, values, _)| values.clone())
                    .unwrap_or_else(|| default.to_vec());
                Ok(Property {
                    base,
                    keys: Some(keys),
                })
            } else {
                let base = match k {
                    Value::Array(_) => array_numbers(k)
                        .ok_or(IoError::InvalidLottie("property array is invalid"))?,
                    Value::Number(_) => vec![
                        as_f32(k).ok_or(IoError::InvalidLottie("property number is invalid"))?,
                    ],
                    _ => {
                        return Err(IoError::InvalidLottie("property value is invalid"));
                    }
                };
                Ok(Property { base, keys: None })
            }
        }
        _ => Err(IoError::InvalidLottie("property value is invalid")),
    }
}

fn parse_keyframe_easing(key: &Map<String, Value>) -> Easing {
    let read_tangent = |name: &str| -> Option<(f32, f32)> {
        let tangent = key.get(name)?.as_object()?;
        let x = tangent.get("x").and_then(|value| {
            value
                .as_array()
                .and_then(|items| items.first())
                .and_then(as_f32)
                .or_else(|| as_f32(value))
        })?;
        let y = tangent.get("y").and_then(|value| {
            value
                .as_array()
                .and_then(|items| items.first())
                .and_then(as_f32)
                .or_else(|| as_f32(value))
        })?;
        Some((x, y))
    };
    match (read_tangent("o"), read_tangent("i")) {
        (Some((out_x, out_y)), Some((in_x, in_y))) => {
            Easing::from_tangents(out_x, out_y, in_x, in_y)
        }
        _ => Easing::Linear,
    }
}

fn parse_transform(ks: &Value) -> Result<LayerTransform, IoError> {
    let map = object(ks, "layer transform must be an object")?;
    let opacity = map
        .get("o")
        .map(|value| parse_property(value, &[100.0]))
        .transpose()?
        .unwrap_or(Property {
            base: vec![100.0],
            keys: None,
        });
    let rotation = map
        .get("r")
        .map(|value| parse_property(value, &[0.0]))
        .transpose()?
        .unwrap_or(Property {
            base: vec![0.0],
            keys: None,
        });
    let position = map
        .get("p")
        .map(|value| parse_property(value, &[0.0, 0.0]))
        .transpose()?
        .unwrap_or(Property {
            base: vec![0.0, 0.0],
            keys: None,
        });
    let anchor = map
        .get("a")
        .map(|value| parse_property(value, &[0.0, 0.0]))
        .transpose()?
        .unwrap_or(Property {
            base: vec![0.0, 0.0],
            keys: None,
        });
    let scale = map
        .get("s")
        .map(|value| parse_property(value, &[100.0, 100.0]))
        .transpose()?
        .unwrap_or(Property {
            base: vec![100.0, 100.0],
            keys: None,
        });
    Ok(LayerTransform {
        position: position.base,
        anchor: anchor.base,
        rotation: rotation.base.first().copied().unwrap_or(0.0),
        opacity: opacity.base.first().copied().unwrap_or(100.0),
        scale: scale.base,
        position_keys: position.keys,
        rotation_keys: rotation.keys.map(|keys| {
            keys.into_iter()
                .map(|(frame, values, easing)| {
                    (frame, values.first().copied().unwrap_or(0.0), easing)
                })
                .collect()
        }),
        opacity_keys: opacity.keys.map(|keys| {
            keys.into_iter()
                .map(|(frame, values, easing)| {
                    (frame, values.first().copied().unwrap_or(100.0), easing)
                })
                .collect()
        }),
        scale_keys: scale.keys,
    })
}

fn color_from_numbers(numbers: &[f32]) -> Option<Color> {
    if numbers.len() < 3 {
        return None;
    }
    let normalize = |channel: f32| -> f32 {
        if channel > 1.0 {
            (channel / 255.0).clamp(0.0, 1.0)
        } else {
            channel.clamp(0.0, 1.0)
        }
    };
    let alpha = numbers.get(3).map_or(1.0, |value| normalize(*value));
    Some(Color::new(
        normalize(numbers[0]),
        normalize(numbers[1]),
        normalize(numbers[2]),
        alpha,
    ))
}

fn resolve_color(value: &Value) -> Option<Color> {
    let numbers = array_numbers(value)?;
    color_from_numbers(&numbers)
}

fn color_from_value(value: &Value) -> Result<Color, IoError> {
    match value {
        Value::String(text) => {
            crate::svg::parse_color(text).ok_or(IoError::InvalidLottie("invalid color value"))
        }
        Value::Array(_) => {
            resolve_color(value).ok_or(IoError::InvalidLottie("invalid color value"))
        }
        Value::Object(_) => {
            let property = parse_property(value, &[0.0, 0.0, 0.0])?;
            color_from_numbers(&property.base).ok_or(IoError::InvalidLottie("invalid color value"))
        }
        _ => Err(IoError::InvalidLottie("invalid color value")),
    }
}

fn parse_solid_paint(item: &Map<String, Value>) -> Result<Option<Paint>, IoError> {
    let Some(color_value) = item.get("c") else {
        return Ok(None);
    };
    let color = color_from_value(color_value)?;
    let opacity = item
        .get("o")
        .map(|value| parse_property(value, &[100.0]))
        .transpose()?
        .map_or(100.0, |property| {
            property.base.first().copied().unwrap_or(100.0)
        })
        / 100.0;
    Ok(Some(Paint {
        kind: PaintKind::Solid(Color::new(color.r, color.g, color.b, 1.0)),
        opacity: opacity.clamp(0.0, 1.0),
        visible: true,
    }))
}

fn parse_gradient(
    item: &Map<String, Value>,
    width: f32,
    height: f32,
) -> Result<Option<Paint>, IoError> {
    let Some(gradient) = item.get("g").and_then(Value::as_object) else {
        return Ok(None);
    };
    let stop_count = gradient
        .get("p")
        .and_then(as_f64)
        .map_or(0.0, |value| value.max(0.0));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the gradient stop count is non-negative and bounded by the stop array"
    )]
    let stop_count = stop_count as usize;
    let Some(k) = gradient.get("k") else {
        return Ok(None);
    };
    let numbers = if let Some(map) = k.as_object() {
        map.get("k")
            .and_then(array_numbers)
            .ok_or(IoError::InvalidLottie("gradient stops are invalid"))?
    } else {
        array_numbers(k).ok_or(IoError::InvalidLottie("gradient stops are invalid"))?
    };
    if stop_count == 0 || numbers.len() < stop_count * 4 {
        return Err(IoError::InvalidLottie("gradient stops are invalid"));
    }
    let mut stops = Vec::with_capacity(stop_count);
    for index in 0..stop_count {
        let offset = index.saturating_mul(4);
        let position = numbers[offset].clamp(0.0, 1.0);
        let red = numbers[offset + 1].clamp(0.0, 1.0);
        let green = numbers[offset + 2].clamp(0.0, 1.0);
        let blue = numbers[offset + 3].clamp(0.0, 1.0);
        stops.push(GradientStop {
            position,
            color: Color::new(red, green, blue, 1.0),
        });
    }
    let opacity = item
        .get("o")
        .map(|value| parse_property(value, &[100.0]))
        .transpose()?
        .map_or(100.0, |property| {
            property.base.first().copied().unwrap_or(100.0)
        })
        / 100.0;
    let start = item
        .get("s")
        .map(|value| parse_property(value, &[0.0, 0.0]))
        .transpose()?
        .map(|property| property.base)
        .unwrap_or_default();
    let end = item
        .get("e")
        .map(|value| parse_property(value, &[0.0, 0.0]))
        .transpose()?
        .map(|property| property.base)
        .unwrap_or_default();
    let start_point = Point::new(
        start.first().copied().unwrap_or(-width * 0.5) + width * 0.5,
        start.get(1).copied().unwrap_or(0.0) + height * 0.5,
    );
    let end_point = Point::new(
        end.first().copied().unwrap_or(width * 0.5) + width * 0.5,
        end.get(1).copied().unwrap_or(0.0) + height * 0.5,
    );
    let gradient_type = item.get("t").and_then(as_f64).unwrap_or(1.0);
    let kind = if gradient_type >= 2.0 {
        let dx = end_point.x - start_point.x;
        let dy = end_point.y - start_point.y;
        let radius = (dx * dx + dy * dy).sqrt().max(0.0);
        PaintKind::RadialGradient {
            stops,
            center: start_point,
            radius,
        }
    } else {
        PaintKind::LinearGradient {
            stops,
            from: start_point,
            to: end_point,
        }
    };
    Ok(Some(Paint {
        kind,
        opacity: opacity.clamp(0.0, 1.0),
        visible: true,
    }))
}

fn parse_stroke(item: &Map<String, Value>) -> Result<Option<Stroke>, IoError> {
    let Some(color_value) = item.get("c") else {
        return Ok(None);
    };
    let color = color_from_value(color_value)?;
    let opacity = item
        .get("o")
        .map(|value| parse_property(value, &[100.0]))
        .transpose()?
        .map_or(100.0, |property| {
            property.base.first().copied().unwrap_or(100.0)
        })
        / 100.0;
    let weight = item
        .get("w")
        .map(|value| parse_property(value, &[1.0]))
        .transpose()?
        .map_or(1.0, |property| {
            property.base.first().copied().unwrap_or(1.0)
        })
        .max(0.0);
    let cap_code = number_to_i32(item.get("lc").and_then(as_f64).unwrap_or(1.0));
    let cap = match cap_code {
        2 => StrokeCap::Round,
        3 => StrokeCap::Square,
        _ => StrokeCap::Butt,
    };
    let join_code = number_to_i32(item.get("lj").and_then(as_f64).unwrap_or(1.0));
    let join = match join_code {
        2 => StrokeJoin::Round,
        3 => StrokeJoin::Bevel,
        _ => StrokeJoin::Miter,
    };
    let paint = Paint {
        kind: PaintKind::Solid(Color::new(color.r, color.g, color.b, 1.0)),
        opacity: opacity.clamp(0.0, 1.0),
        visible: true,
    };
    Ok(Some(Stroke {
        paint,
        weight,
        align: open_pencil_graph::StrokeAlign::Center,
        cap,
        join,
        dash_pattern: Vec::new(),
        visible: true,
    }))
}

fn number_to_i32(value: f64) -> i32 {
    let rounded = value.round().clamp(-2_147_483_648.0, 2_147_483_647.0);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the number is clamped to the i32 range before conversion"
    )]
    let result = rounded as i32;
    result
}

fn parse_geometry(item: &Map<String, Value>) -> Result<Option<Geometry>, IoError> {
    let ty = item.get("ty").and_then(Value::as_str).unwrap_or("");
    match ty {
        "rc" | "el" => {
            let size = item
                .get("s")
                .map(|value| parse_property(value, &[100.0, 100.0]))
                .transpose()?
                .unwrap_or(Property {
                    base: vec![100.0, 100.0],
                    keys: None,
                });
            let width = size.base.first().copied().unwrap_or(100.0).max(0.0);
            let height = size.base.get(1).copied().unwrap_or(100.0).max(0.0);
            let position = item
                .get("p")
                .map(|value| parse_property(value, &[0.0, 0.0]))
                .transpose()?
                .map(|property| property.base)
                .unwrap_or_default();
            let radius = if ty == "rc" {
                item.get("r")
                    .map(|value| parse_property(value, &[0.0]))
                    .transpose()?
                    .map_or(0.0, |property| property.base[0])
                    .max(0.0)
            } else {
                0.0
            };
            let width_track = size.keys.as_ref().map(|keys| {
                keys.iter()
                    .map(|(frame, values, easing)| {
                        (*frame, values.first().copied().unwrap_or(100.0), *easing)
                    })
                    .collect()
            });
            let height_track = size.keys.as_ref().map(|keys| {
                keys.iter()
                    .map(|(frame, values, easing)| {
                        (*frame, values.get(1).copied().unwrap_or(100.0), *easing)
                    })
                    .collect()
            });
            Ok(Some(Geometry {
                kind: if ty == "el" {
                    NodeKind::Ellipse
                } else {
                    NodeKind::Rectangle
                },
                width,
                height,
                radius,
                offset_x: position.first().copied().unwrap_or(0.0),
                offset_y: position.get(1).copied().unwrap_or(0.0),
                width_track,
                height_track,
            }))
        }
        "sh" => {
            let mut min_x = f32::INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            let mut closed = false;
            let mut vertex_count = 0usize;
            if let Some(vertices) = item
                .get("ks")
                .and_then(Value::as_object)
                .and_then(|ks| ks.get("k"))
                .and_then(Value::as_object)
            {
                closed = vertices.get("c").and_then(Value::as_bool).unwrap_or(false);
                if let Some(list) = vertices.get("v").and_then(Value::as_array) {
                    vertex_count = list.len();
                    for vertex in list {
                        let Some(numbers) = array_numbers(vertex) else {
                            continue;
                        };
                        let x = numbers.first().copied().unwrap_or(0.0);
                        let y = numbers.get(1).copied().unwrap_or(0.0);
                        min_x = min_x.min(x);
                        min_y = min_y.min(y);
                        max_x = max_x.max(x);
                        max_y = max_y.max(y);
                    }
                }
            }
            if !min_x.is_finite() {
                min_x = 0.0;
                max_x = 100.0;
                min_y = 0.0;
                max_y = 0.0;
            }
            let is_line = !closed && vertex_count == 2 && (max_y - min_y).abs() < 0.001;
            Ok(Some(Geometry {
                kind: if is_line {
                    NodeKind::Line
                } else {
                    NodeKind::Vector
                },
                width: (max_x - min_x).max(0.0),
                height: (max_y - min_y).max(0.0),
                radius: 0.0,
                offset_x: 0.0,
                offset_y: 0.0,
                width_track: None,
                height_track: None,
            }))
        }
        _ => Ok(None),
    }
}

fn parse_shape_items(
    items: &[Value],
    name: &str,
    limits: &IoLimits,
) -> Result<Option<ShapeSpec>, IoError> {
    let mut geometry: Option<Geometry> = None;
    let mut fills = Vec::new();
    let mut strokes = Vec::new();
    let mut offset_x = 0.0;
    let mut offset_y = 0.0;
    let mut count = 0usize;
    for item in items {
        let Some(map) = item.as_object() else {
            continue;
        };
        count = count.saturating_add(1);
        check_limit("shape items", count, limits.max_style_entries)?;
        match map.get("ty").and_then(Value::as_str).unwrap_or("") {
            "rc" | "el" | "sh" => {
                if let Some(parsed) = parse_geometry(map)? {
                    geometry = Some(parsed);
                }
            }
            "fl" => {
                if let Some(paint) = parse_solid_paint(map)? {
                    if fills.len() >= limits.max_style_entries {
                        return Err(IoError::LimitExceeded {
                            kind: "style entries",
                            limit: u64::try_from(limits.max_style_entries).unwrap_or(u64::MAX),
                            actual: u64::try_from(fills.len().saturating_add(1))
                                .unwrap_or(u64::MAX),
                        });
                    }
                    fills.push(paint);
                }
            }
            "gf" => {
                let width = geometry.as_ref().map_or(100.0, |geometry| geometry.width);
                let height = geometry.as_ref().map_or(100.0, |geometry| geometry.height);
                if let Some(paint) = parse_gradient(map, width, height)? {
                    if fills.len() >= limits.max_style_entries {
                        return Err(IoError::LimitExceeded {
                            kind: "style entries",
                            limit: u64::try_from(limits.max_style_entries).unwrap_or(u64::MAX),
                            actual: u64::try_from(fills.len().saturating_add(1))
                                .unwrap_or(u64::MAX),
                        });
                    }
                    fills.push(paint);
                }
            }
            "st" => {
                if let Some(stroke) = parse_stroke(map)? {
                    if strokes.len() >= limits.max_style_entries {
                        return Err(IoError::LimitExceeded {
                            kind: "style entries",
                            limit: u64::try_from(limits.max_style_entries).unwrap_or(u64::MAX),
                            actual: u64::try_from(strokes.len().saturating_add(1))
                                .unwrap_or(u64::MAX),
                        });
                    }
                    strokes.push(stroke);
                }
            }
            "tr" => {
                if let Some(position) = map
                    .get("p")
                    .map(|value| parse_property(value, &[0.0, 0.0]))
                    .transpose()?
                {
                    offset_x += position.base.first().copied().unwrap_or(0.0);
                    offset_y += position.base.get(1).copied().unwrap_or(0.0);
                }
            }
            _ => {}
        }
    }
    let Some(geometry) = geometry else {
        return Ok(None);
    };
    let group_name = if name.is_empty() {
        geometry.kind.default_name().to_owned()
    } else {
        name.to_owned()
    };
    Ok(Some(ShapeSpec {
        kind: geometry.kind,
        name: group_name,
        width: geometry.width,
        height: geometry.height,
        corner_radius: geometry.radius,
        fills,
        strokes,
        text: None,
        offset_x: geometry.offset_x + offset_x,
        offset_y: geometry.offset_y + offset_y,
        width_track: geometry.width_track,
        height_track: geometry.height_track,
    }))
}

fn parse_shapes_layer(
    layer: &Map<String, Value>,
    layer_name: &str,
    limits: &IoLimits,
) -> Result<Vec<ShapeSpec>, IoError> {
    let Some(shapes) = layer.get("shapes").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut specs = Vec::new();
    let mut direct_items: Vec<Value> = Vec::new();
    for item in shapes {
        let Some(map) = item.as_object() else {
            continue;
        };
        if map.get("ty").and_then(Value::as_str) == Some("gr") {
            if let Some(it) = map.get("it").and_then(Value::as_array) {
                check_string(layer_name, limits)?;
                if let Some(spec) = parse_shape_items(it, layer_name, limits)? {
                    specs.push(spec);
                }
            }
        } else {
            direct_items.push(item.clone());
        }
    }
    if !direct_items.is_empty()
        && let Some(spec) = parse_shape_items(&direct_items, layer_name, limits)?
    {
        specs.push(spec);
    }
    Ok(specs)
}

fn parse_text_layer(
    layer: &Map<String, Value>,
    layer_name: &str,
    limits: &IoLimits,
) -> Result<Option<ShapeSpec>, IoError> {
    let Some(text) = layer.get("t").and_then(Value::as_object) else {
        return Ok(None);
    };
    let Some(document) = text
        .get("d")
        .and_then(Value::as_object)
        .and_then(|d| d.get("k"))
        .and_then(Value::as_array)
        .and_then(|k| k.first())
        .and_then(Value::as_object)
        .and_then(|entry| entry.get("s"))
        .and_then(Value::as_object)
    else {
        return Ok(None);
    };
    let content = document
        .get("t")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    check_string(&content, limits)?;
    let font_family = document
        .get("f")
        .and_then(Value::as_str)
        .unwrap_or("Inter")
        .to_owned();
    check_string(&font_family, limits)?;
    let font_size = document
        .get("s")
        .and_then(as_f32)
        .filter(|size| *size > 0.0)
        .unwrap_or(16.0);
    let align = match number_to_i32(document.get("j").and_then(as_f64).unwrap_or(0.0)) {
        1 => TextAlign::Right,
        2 => TextAlign::Center,
        3 => TextAlign::Justified,
        _ => TextAlign::Left,
    };
    let letter_spacing = document.get("tr").and_then(as_f32).unwrap_or(0.0);
    let line_height = document
        .get("lh")
        .and_then(as_f32)
        .filter(|height| *height > 0.0);
    let color = document
        .get("fc")
        .and_then(resolve_color)
        .map(|color| Color::new(color.r, color.g, color.b, 1.0))
        .unwrap_or(Color::BLACK);
    let (width, height) = document
        .get("box")
        .and_then(array_numbers)
        .filter(|values| values.len() >= 2)
        .map_or_else(
            || {
                let approximate =
                    u32::try_from(content.chars().count().max(1)).unwrap_or(u32::MAX) as f32;
                (
                    (approximate * font_size * 0.6).max(1.0),
                    line_height.unwrap_or(font_size * 1.2).max(1.0),
                )
            },
            |values| (values[0].max(1.0), values[1].max(1.0)),
        );
    let payload = TextPayload {
        content: Arc::from(content.as_str()),
        font_family: SmolStr::new(font_family.as_str()),
        font_size,
        font_weight: 400,
        italic: false,
        letter_spacing,
        line_height,
        align,
        vertical_align: open_pencil_graph::VerticalAlign::Top,
        wrap: open_pencil_graph::TextWrap::Word,
        auto_resize: open_pencil_graph::TextAutoResize::None,
        ..TextPayload::default()
    };
    let fills = vec![Paint {
        kind: PaintKind::Solid(color),
        opacity: 1.0,
        visible: true,
    }];
    Ok(Some(ShapeSpec {
        kind: NodeKind::Text,
        name: layer_name.to_owned(),
        width,
        height,
        corner_radius: 0.0,
        fills,
        strokes: Vec::new(),
        text: Some(payload),
        offset_x: 0.0,
        offset_y: 0.0,
        width_track: None,
        height_track: None,
    }))
}

fn parse_assets(
    root: &Map<String, Value>,
    limits: &IoLimits,
) -> Result<BTreeMap<String, Asset>, IoError> {
    let mut assets = BTreeMap::new();
    let Some(list) = root.get("assets").and_then(Value::as_array) else {
        return Ok(assets);
    };
    if list.len() > limits.max_assets {
        return Err(IoError::LimitExceeded {
            kind: "assets",
            limit: u64::try_from(limits.max_assets).unwrap_or(u64::MAX),
            actual: u64::try_from(list.len()).unwrap_or(u64::MAX),
        });
    }
    for item in list {
        let Some(map) = item.as_object() else {
            continue;
        };
        let Some(id) = map.get("id").and_then(Value::as_str) else {
            continue;
        };
        check_string(id, limits)?;
        let width = map
            .get("w")
            .and_then(as_f32)
            .filter(|value| *value > 0.0)
            .unwrap_or(1.0);
        let height = map
            .get("h")
            .and_then(as_f32)
            .filter(|value| *value > 0.0)
            .unwrap_or(1.0);
        let path = map
            .get("p")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        check_string(&path, limits)?;
        let directory = map.get("u").and_then(Value::as_str).unwrap_or("");
        check_string(directory, limits)?;
        let embedded = map.get("e").and_then(Value::as_f64).unwrap_or(0.0) != 0.0;
        let name = map.get("nm").and_then(Value::as_str).map(str::to_owned);
        assets.insert(
            id.to_owned(),
            Asset {
                width,
                height,
                path: if directory.is_empty() || path.starts_with("data:") {
                    path
                } else {
                    format!("{directory}{path}")
                },
                embedded,
                name,
            },
        );
    }
    Ok(assets)
}

fn image_ref(asset: &Asset) -> String {
    if asset.path.starts_with("data:") || asset.path.starts_with("base64:") {
        return asset.path.clone();
    }
    if asset.embedded {
        format!("data:image/png;base64,{}", asset.path)
    } else {
        asset.path.clone()
    }
}

fn parse_image_layer(
    layer: &Map<String, Value>,
    layer_name: &str,
    assets: &BTreeMap<String, Asset>,
) -> Option<ShapeSpec> {
    let ref_id = layer.get("refId").and_then(Value::as_str)?;
    let asset = assets.get(ref_id)?;
    let image = ImagePaint {
        image_ref: SmolStr::new(image_ref(asset).as_str()),
        scale_mode: ImageScaleMode::Fill,
        adjustments: ImageAdjustments::default(),
    };
    Some(ShapeSpec {
        kind: NodeKind::Rectangle,
        name: asset.name.clone().unwrap_or_else(|| layer_name.to_owned()),
        width: asset.width,
        height: asset.height,
        corner_radius: 0.0,
        fills: vec![Paint {
            kind: PaintKind::Image(image),
            opacity: 1.0,
            visible: true,
        }],
        strokes: Vec::new(),
        text: None,
        offset_x: 0.0,
        offset_y: 0.0,
        width_track: None,
        height_track: None,
    })
}

fn parse_solid_layer(
    layer: &Map<String, Value>,
    layer_name: &str,
) -> Result<Option<ShapeSpec>, IoError> {
    let Some(color_value) = layer.get("sc") else {
        return Ok(None);
    };
    let color = color_from_value(color_value)?;
    let width = layer
        .get("sw")
        .and_then(as_f32)
        .filter(|value| *value > 0.0)
        .unwrap_or(100.0);
    let height = layer
        .get("sh")
        .and_then(as_f32)
        .filter(|value| *value > 0.0)
        .unwrap_or(100.0);
    Ok(Some(ShapeSpec {
        kind: NodeKind::Rectangle,
        name: layer_name.to_owned(),
        width,
        height,
        corner_radius: 0.0,
        fills: vec![Paint {
            kind: PaintKind::Solid(Color::new(color.r, color.g, color.b, 1.0)),
            opacity: color.a.clamp(0.0, 1.0),
            visible: true,
        }],
        strokes: Vec::new(),
        text: None,
        offset_x: 0.0,
        offset_y: 0.0,
        width_track: None,
        height_track: None,
    }))
}

fn build_document(root: &Value, limits: &IoLimits) -> Result<Document, IoError> {
    let map = object(root, "Lottie root must be an object")?;
    let version = map
        .get("v")
        .and_then(Value::as_str)
        .ok_or(IoError::InvalidLottie("Lottie document is missing v"))?
        .to_owned();
    check_string(&version, limits)?;
    let width = map
        .get("w")
        .and_then(as_f32)
        .filter(|value| value.is_finite() && *value > 0.0)
        .ok_or(IoError::InvalidLottie("Lottie width must be positive"))?;
    let height = map
        .get("h")
        .and_then(as_f32)
        .filter(|value| value.is_finite() && *value > 0.0)
        .ok_or(IoError::InvalidLottie("Lottie height must be positive"))?;
    let frame_rate = map
        .get("fr")
        .and_then(as_f32)
        .filter(|value| *value > 0.0)
        .unwrap_or(60.0);
    let in_point = map.get("ip").and_then(as_f32).unwrap_or(0.0);
    let out_point = map.get("op").and_then(as_f32).unwrap_or(60.0);
    let name = map
        .get("nm")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("Lottie")
        .to_owned();
    check_string(&name, limits)?;
    let layers = map
        .get("layers")
        .and_then(Value::as_array)
        .ok_or(IoError::InvalidLottie("Lottie document is missing layers"))?;
    if layers.len() > limits.max_nodes {
        return Err(IoError::LimitExceeded {
            kind: "nodes",
            limit: u64::try_from(limits.max_nodes).unwrap_or(u64::MAX),
            actual: u64::try_from(layers.len()).unwrap_or(u64::MAX),
        });
    }
    let assets = parse_assets(map, limits)?;
    let mut document = Document::new_named(DocumentKind::Design, name.as_str());
    let page = document
        .default_page()
        .ok_or(IoError::InvalidLottie("document has no pages"))?;
    let mut node_count = 1usize;
    {
        let mut transaction = document.transaction();
        transaction.rename(page, name.as_str())?;
        transaction.set_transform(page, Transform::new(0.0, 0.0, width, height))?;
        let mut meta = BTreeMap::new();
        meta.insert(SmolStr::new("v"), DataValue::String(version.clone()));
        meta.insert(SmolStr::new("fr"), DataValue::Number(f64::from(frame_rate)));
        meta.insert(SmolStr::new("ip"), DataValue::Number(f64::from(in_point)));
        meta.insert(SmolStr::new("op"), DataValue::Number(f64::from(out_point)));
        meta.insert(SmolStr::new("w"), DataValue::Number(f64::from(width)));
        meta.insert(SmolStr::new("h"), DataValue::Number(f64::from(height)));
        meta.insert(SmolStr::new("nm"), DataValue::String(name.clone()));
        transaction.set_plugin_value(
            page,
            LOTTIE_COMPOSITION_PLUGIN_KEY,
            DataValue::Object(meta),
        )?;
        for (index, layer) in layers.iter().enumerate() {
            let Some(layer_map) = layer.as_object() else {
                continue;
            };
            let layer_name = layer_map
                .get("nm")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Layer {}", index.saturating_add(1)));
            check_string(&layer_name, limits)?;
            let ty = number_to_i32(layer_map.get("ty").and_then(as_f64).map_or(4.0, f64::round));
            let hidden = layer_map
                .get("hd")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let ks = layer_map
                .get("ks")
                .ok_or(IoError::InvalidLottie("layer is missing ks transform"))?;
            let transform = parse_transform(ks)?;
            let mut specs = match ty {
                4 => parse_shapes_layer(layer_map, &layer_name, limits)?,
                5 => parse_text_layer(layer_map, &layer_name, limits)?
                    .into_iter()
                    .collect(),
                2 => parse_image_layer(layer_map, &layer_name, &assets)
                    .into_iter()
                    .collect(),
                1 => parse_solid_layer(layer_map, &layer_name)?
                    .into_iter()
                    .collect(),
                _ => Vec::new(),
            };
            if specs.is_empty() {
                continue;
            }
            if specs.len() > 1 {
                for (offset, spec) in specs.iter_mut().enumerate() {
                    if offset > 0 {
                        spec.name = format!("{} {}", spec.name, offset.saturating_add(1));
                    }
                }
            }
            for spec in specs {
                node_count = node_count.saturating_add(1);
                if node_count > limits.max_nodes {
                    return Err(IoError::LimitExceeded {
                        kind: "nodes",
                        limit: u64::try_from(limits.max_nodes).unwrap_or(u64::MAX),
                        actual: u64::try_from(node_count).unwrap_or(u64::MAX),
                    });
                }
                create_layer_node(&mut transaction, page, &spec, &transform, hidden)?;
            }
        }
        transaction.commit()?;
    }
    document.validate()?;
    Ok(document)
}

fn create_layer_node(
    transaction: &mut Transaction<'_>,
    page: NodeId,
    spec: &ShapeSpec,
    transform: &LayerTransform,
    hidden: bool,
) -> Result<NodeId, IoError> {
    let width = spec.width.max(0.0);
    let height = spec.height.max(0.0);
    let position_x = transform.position.first().copied().unwrap_or(0.0);
    let position_y = transform.position.get(1).copied().unwrap_or(0.0);
    let anchor_x = transform.anchor.first().copied().unwrap_or(0.0);
    let anchor_y = transform.anchor.get(1).copied().unwrap_or(0.0);
    let base_x = position_x - anchor_x - width * 0.5 + spec.offset_x;
    let base_y = position_y - anchor_y - height * 0.5 + spec.offset_y;
    let mut tracks: BTreeMap<MotionProperty, Vec<Keyframe>> = BTreeMap::new();
    if let Some(keys) = &transform.opacity_keys {
        let frames: Vec<Keyframe> = keys
            .iter()
            .map(|(frame, value, easing)| Keyframe {
                frame: *frame,
                value: (value / 100.0).clamp(0.0, 1.0),
                easing: *easing,
            })
            .collect();
        if !frames.is_empty() {
            tracks.insert(MotionProperty::Opacity, frames);
        }
    }
    if let Some(keys) = &transform.rotation_keys {
        let frames: Vec<Keyframe> = keys
            .iter()
            .map(|(frame, value, easing)| Keyframe {
                frame: *frame,
                value: *value,
                easing: *easing,
            })
            .collect();
        if !frames.is_empty() {
            tracks.insert(MotionProperty::Rotation, frames);
        }
    }
    if let Some(keys) = &transform.position_keys {
        let x_frames: Vec<Keyframe> = keys
            .iter()
            .map(|(frame, values, easing)| Keyframe {
                frame: *frame,
                value: values.first().copied().unwrap_or(position_x) - anchor_x - width * 0.5
                    + spec.offset_x,
                easing: *easing,
            })
            .collect();
        let y_frames: Vec<Keyframe> = keys
            .iter()
            .map(|(frame, values, easing)| Keyframe {
                frame: *frame,
                value: values.get(1).copied().unwrap_or(position_y) - anchor_y - height * 0.5
                    + spec.offset_y,
                easing: *easing,
            })
            .collect();
        if !x_frames.is_empty() {
            tracks.insert(MotionProperty::X, x_frames);
        }
        if !y_frames.is_empty() {
            tracks.insert(MotionProperty::Y, y_frames);
        }
    }
    let base_scale_x = transform.scale.first().copied().unwrap_or(100.0) / 100.0;
    let base_scale_y = transform
        .scale
        .get(1)
        .copied()
        .unwrap_or(transform.scale.first().copied().unwrap_or(100.0))
        / 100.0;
    match &transform.scale_keys {
        Some(keys) if !keys.is_empty() => {
            let frames: Vec<Keyframe> = keys
                .iter()
                .map(|(frame, values, easing)| {
                    let sx = values.first().copied().unwrap_or(100.0) / 100.0;
                    Keyframe {
                        frame: *frame,
                        value: sx,
                        easing: *easing,
                    }
                })
                .collect();
            tracks.insert(MotionProperty::Scale, frames);
        }
        _ => {
            if (base_scale_x - 1.0).abs() > 0.001 || (base_scale_y - 1.0).abs() > 0.001 {
                tracks.insert(
                    MotionProperty::Scale,
                    vec![Keyframe {
                        frame: 0.0,
                        value: base_scale_x,
                        easing: Easing::Linear,
                    }],
                );
            }
        }
    }
    if let Some(frames) = &spec.width_track
        && !frames.is_empty()
    {
        tracks.insert(
            MotionProperty::Width,
            frames
                .iter()
                .map(|(frame, value, easing)| Keyframe {
                    frame: *frame,
                    value: *value,
                    easing: *easing,
                })
                .collect(),
        );
    }
    if let Some(frames) = &spec.height_track
        && !frames.is_empty()
    {
        tracks.insert(
            MotionProperty::Height,
            frames
                .iter()
                .map(|(frame, value, easing)| Keyframe {
                    frame: *frame,
                    value: *value,
                    easing: *easing,
                })
                .collect(),
        );
    }
    let node = transaction.create_node(Some(page), spec.kind, spec.name.as_str())?;
    let rotation = transform.rotation;
    let opacity = (transform.opacity / 100.0).clamp(0.0, 1.0);
    transaction.set_transform(
        node,
        Transform {
            x: base_x,
            y: base_y,
            width,
            height,
            rotation,
        },
    )?;
    transaction.set_opacity(node, opacity)?;
    if !spec.fills.is_empty() {
        transaction.set_fills(node, spec.fills.clone())?;
    }
    if !spec.strokes.is_empty() {
        transaction.set_strokes(node, spec.strokes.clone())?;
    }
    if spec.corner_radius > 0.0 {
        transaction.set_corner_radius(
            node,
            open_pencil_graph::CornerRadii::uniform(spec.corner_radius),
        )?;
    }
    if let Some(payload) = &spec.text {
        transaction.set_text(node, payload.clone())?;
    }
    if hidden {
        transaction.set_visible(node, false)?;
    }
    if let Some(behavior) = build_behavior(&tracks) {
        transaction.set_behaviors(node, vec![behavior])?;
    }
    Ok(node)
}
