use std::collections::BTreeMap;

use open_pencil_graph::{
    Color, DataValue, Document, GradientStop, ImagePaint, Node, NodeId, NodeKind, Paint, PaintKind,
    Rect, Stroke, StrokeCap, StrokeJoin,
};
use serde_json::{Map, Value, json};

use super::LOTTIE_COMPOSITION_PLUGIN_KEY;
use super::motion::{Keyframe, MotionProperty, parse_behavior_tracks, sample_track};
use crate::{IoError, IoLimits};

const DEFAULT_WIDTH: f32 = 512.0;
const DEFAULT_HEIGHT: f32 = 512.0;
const DEFAULT_FRAME_RATE: f32 = 60.0;
const DEFAULT_OUT_FRAME: f32 = 60.0;
const LOTTIE_VERSION: &str = "5.7.4";

struct Composition {
    version: String,
    frame_rate: f32,
    in_point: f32,
    out_point: f32,
    width: f32,
    height: f32,
    name: String,
    offset_x: f32,
    offset_y: f32,
}

struct Builder<'a> {
    document: &'a Document,
    limits: &'a IoLimits,
    composition: Composition,
    assets: Vec<Value>,
    asset_count: usize,
    node_count: usize,
}

pub(super) fn export_json(document: &Document, limits: &IoLimits) -> Result<String, IoError> {
    document.validate()?;
    let page_id = document
        .default_page()
        .ok_or(IoError::InvalidLottie("document has no pages"))?;
    let page = document
        .get(page_id)
        .ok_or(IoError::InvalidLottie("document page is missing"))?;
    let composition = resolve_composition(document, page);
    if !composition.width.is_finite()
        || !composition.height.is_finite()
        || composition.width <= 0.0
        || composition.height <= 0.0
        || composition.width > 1_000_000.0
        || composition.height > 1_000_000.0
    {
        return Err(IoError::InvalidLottie(
            "composition width and height must be positive finite numbers",
        ));
    }
    let mut builder = Builder {
        document,
        limits,
        composition,
        assets: Vec::new(),
        asset_count: 0,
        node_count: 0,
    };
    let mut layers = Vec::new();
    let children: Vec<NodeId> = page.children.clone();
    for child in children {
        builder.collect_layers(child, 1, &mut layers)?;
    }
    let mut root = Map::new();
    root.insert(
        String::from("v"),
        Value::String(builder.composition.version.clone()),
    );
    root.insert(String::from("fr"), number(builder.composition.frame_rate));
    root.insert(String::from("ip"), number(builder.composition.in_point));
    root.insert(String::from("op"), number(builder.composition.out_point));
    root.insert(String::from("w"), number(builder.composition.width));
    root.insert(String::from("h"), number(builder.composition.height));
    root.insert(
        String::from("nm"),
        Value::String(builder.composition.name.clone()),
    );
    root.insert(String::from("ddd"), Value::from(0));
    root.insert(String::from("assets"), Value::Array(builder.assets));
    root.insert(String::from("layers"), Value::Array(layers));
    let text = serde_json::to_string_pretty(&Value::Object(root))
        .map_err(|_| IoError::InvalidLottie("could not serialize Lottie JSON"))?;
    let actual = u64::try_from(text.len()).unwrap_or(u64::MAX);
    if actual > limits.max_output_bytes {
        return Err(IoError::OutputTooLarge {
            actual,
            limit: limits.max_output_bytes,
        });
    }
    Ok(text)
}

fn resolve_composition(document: &Document, page: &Node) -> Composition {
    let meta = page
        .plugin_data
        .get(LOTTIE_COMPOSITION_PLUGIN_KEY)
        .and_then(|value| match value {
            DataValue::Object(object) => Some(object),
            _ => None,
        });
    let meta_str = |key: &str| -> Option<&str> {
        meta.and_then(|object| object.get(key))
            .and_then(|value| match value {
                DataValue::String(text) => Some(text.as_str()),
                _ => None,
            })
    };
    let meta_num = |key: &str| -> Option<f32> {
        meta.and_then(|object| object.get(key))
            .and_then(|value| match value {
                DataValue::Number(number) if number.is_finite() => {
                    #[expect(
                        clippy::cast_possible_truncation,
                        reason = "composition metadata numbers are finite Lottie values"
                    )]
                    let result = *number as f32;
                    Some(result)
                }
                _ => None,
            })
    };
    let bounds = page_bounds(document, page.id);
    let has_meta = meta.is_some_and(|object| {
        object.contains_key("w") && object.contains_key("h") && object.contains_key("v")
    });
    let width = meta_num("w")
        .filter(|value| *value > 0.0)
        .unwrap_or_else(|| {
            if has_meta {
                DEFAULT_WIDTH
            } else {
                (bounds.x + bounds.width).ceil().max(1.0)
            }
        });
    let height = meta_num("h")
        .filter(|value| *value > 0.0)
        .unwrap_or_else(|| {
            if has_meta {
                DEFAULT_HEIGHT
            } else {
                (bounds.y + bounds.height).ceil().max(1.0)
            }
        });
    let (offset_x, offset_y) = (0.0, 0.0);
    let name = meta_str("nm")
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            if document.name().is_empty() {
                None
            } else {
                Some(document.name().to_owned())
            }
        })
        .unwrap_or_else(|| page.name.to_string());
    Composition {
        version: meta_str("v").unwrap_or(LOTTIE_VERSION).to_owned(),
        frame_rate: meta_num("fr")
            .filter(|value| *value > 0.0)
            .unwrap_or(DEFAULT_FRAME_RATE),
        in_point: meta_num("ip").unwrap_or(0.0),
        out_point: meta_num("op")
            .filter(|value| *value > 0.0)
            .unwrap_or(DEFAULT_OUT_FRAME),
        width,
        height,
        name,
        offset_x,
        offset_y,
    }
}

fn page_bounds(document: &Document, page: NodeId) -> Rect {
    let mut union: Option<Rect> = None;
    for child in document.children(page).unwrap_or(&[]) {
        let Some(node) = document.get(*child) else {
            continue;
        };
        if !node.visible {
            continue;
        }
        let Some(transform) = document.absolute_transform(*child) else {
            continue;
        };
        let candidate = transform.bounds();
        if !candidate.x.is_finite()
            || !candidate.y.is_finite()
            || !candidate.width.is_finite()
            || !candidate.height.is_finite()
        {
            continue;
        }
        union = Some(match union {
            Some(existing) => existing.union(candidate),
            None => candidate,
        });
    }
    union.unwrap_or(Rect::new(0.0, 0.0, DEFAULT_WIDTH, DEFAULT_HEIGHT))
}

impl Builder<'_> {
    fn collect_layers(
        &mut self,
        id: NodeId,
        depth: usize,
        layers: &mut Vec<Value>,
    ) -> Result<(), IoError> {
        if depth > self.limits.max_depth {
            return Err(IoError::LimitExceeded {
                kind: "depth",
                limit: u64::try_from(self.limits.max_depth).unwrap_or(u64::MAX),
                actual: u64::try_from(depth).unwrap_or(u64::MAX),
            });
        }
        let Some(node) = self.document.get(id) else {
            return Ok(());
        };
        self.node_count = self.node_count.saturating_add(1);
        if self.node_count > self.limits.max_nodes {
            return Err(IoError::LimitExceeded {
                kind: "nodes",
                limit: u64::try_from(self.limits.max_nodes).unwrap_or(u64::MAX),
                actual: u64::try_from(self.node_count).unwrap_or(u64::MAX),
            });
        }
        self.check_string(node.name.as_str())?;
        if let Some(payload) = node.text.as_deref() {
            self.check_string(payload.content.as_ref())?;
            self.check_string(payload.font_family.as_str())?;
        }
        if node.fills.len() > self.limits.max_style_entries
            || node.strokes.len() > self.limits.max_style_entries
        {
            return Err(IoError::LimitExceeded {
                kind: "style entries",
                limit: u64::try_from(self.limits.max_style_entries).unwrap_or(u64::MAX),
                actual: u64::try_from(node.fills.len().max(node.strokes.len())).unwrap_or(u64::MAX),
            });
        }
        if let Some(layer) = self.build_layer(node, layers.len())? {
            layers.push(layer);
        }
        let children: Vec<NodeId> = node.children.clone();
        for child in children {
            self.collect_layers(child, depth.saturating_add(1), layers)?;
        }
        Ok(())
    }

    fn build_layer(&mut self, node: &Node, index: usize) -> Result<Option<Value>, IoError> {
        let transform = self
            .document
            .absolute_transform(node.id)
            .unwrap_or(node.transform);
        let width = node.transform.width.max(0.0);
        let height = node.transform.height.max(0.0);
        let x = transform.x - self.composition.offset_x;
        let y = transform.y - self.composition.offset_y;
        let tracks =
            parse_behavior_tracks(&node.behaviors, self.composition.frame_rate, self.limits)?;
        let image = node.fills.iter().find_map(|paint| {
            if !paint.visible || paint.opacity <= 0.0 {
                return None;
            }
            match &paint.kind {
                PaintKind::Image(image) => Some(image),
                _ => None,
            }
        });
        let has_visual =
            !node.fills.is_empty() || !node.strokes.is_empty() || node.kind == NodeKind::Line;
        let kind: u8 = if image.is_some() {
            2
        } else if node.text.is_some() && node.kind.supports_text() {
            5
        } else if has_visual {
            4
        } else {
            return Ok(None);
        };
        let mut layer = Map::new();
        layer.insert(String::from("ddd"), Value::from(0));
        layer.insert(
            String::from("ind"),
            Value::from(u32::try_from(index).unwrap_or(u32::MAX).saturating_add(1)),
        );
        layer.insert(String::from("ty"), Value::from(kind));
        layer.insert(String::from("nm"), Value::String(node.name.to_string()));
        layer.insert(String::from("sr"), Value::from(1));
        layer.insert(
            String::from("ks"),
            transform_json(node, x, y, transform.rotation, width, height, &tracks),
        );
        layer.insert(String::from("ao"), Value::from(0));
        layer.insert(String::from("ip"), number(self.composition.in_point));
        layer.insert(String::from("op"), number(self.composition.out_point));
        layer.insert(String::from("st"), Value::from(0));
        layer.insert(String::from("bm"), Value::from(0));
        if !node.visible {
            layer.insert(String::from("hd"), Value::Bool(true));
        }
        match kind {
            2 => {
                let Some(image) = image else {
                    return Ok(None);
                };
                let asset_id = self.add_image_asset(image, width, height)?;
                layer.insert(String::from("refId"), Value::String(asset_id));
            }
            5 => {
                let Some(payload) = node.text.as_deref() else {
                    return Ok(None);
                };
                let color = first_solid_color(node).unwrap_or(Color::BLACK);
                let alignment = match payload.align {
                    open_pencil_graph::TextAlign::Left => 0,
                    open_pencil_graph::TextAlign::Right => 1,
                    open_pencil_graph::TextAlign::Center => 2,
                    open_pencil_graph::TextAlign::Justified => 3,
                };
                let mut document = Map::new();
                document.insert(String::from("s"), number(payload.font_size));
                document.insert(
                    String::from("f"),
                    Value::String(payload.font_family.to_string()),
                );
                document.insert(
                    String::from("t"),
                    Value::String(payload.content.to_string()),
                );
                document.insert(String::from("j"), Value::from(alignment));
                document.insert(String::from("tr"), number(payload.letter_spacing));
                if let Some(line_height) = payload.line_height {
                    document.insert(String::from("lh"), number(line_height));
                }
                document.insert(
                    String::from("fc"),
                    Value::Array(vec![number(color.r), number(color.g), number(color.b)]),
                );
                document.insert(
                    String::from("box"),
                    Value::Array(vec![number(width), number(height)]),
                );
                let text_document = json!({"s": Value::Object(document), "t": 0});
                let text_data = json!({
                    "d": {"k": [text_document]},
                    "p": {},
                    "m": {"g": 1, "a": {"a": 0, "k": [0, 0]}},
                    "a": []
                });
                layer.insert(String::from("t"), text_data);
            }
            4 => {
                let shapes = self.build_shapes(node, width, height, &tracks)?;
                layer.insert(String::from("shapes"), Value::Array(shapes));
            }
            _ => return Ok(None),
        }
        Ok(Some(Value::Object(layer)))
    }

    fn build_shapes(
        &self,
        node: &Node,
        width: f32,
        height: f32,
        tracks: &BTreeMap<MotionProperty, Vec<Keyframe>>,
    ) -> Result<Vec<Value>, IoError> {
        let width_track = tracks.get(&MotionProperty::Width).map(Vec::as_slice);
        let height_track = tracks.get(&MotionProperty::Height).map(Vec::as_slice);
        let size_property = if width_track.is_some() || height_track.is_some() {
            let frames = pair_frames(width_track, width, height_track, height);
            animated_property(
                frames
                    .iter()
                    .map(|frame| (frame.0, vec![frame.1, frame.2], frame.3)),
            )
        } else {
            static_property(Value::Array(vec![number(width), number(height)]))
        };
        let geometry = match node.kind {
            NodeKind::Ellipse => json!({
                "ty": "el",
                "d": 1,
                "s": size_property,
                "p": static_property(Value::Array(vec![number(0.0), number(0.0)])),
                "nm": node.name.as_str()
            }),
            NodeKind::Line => {
                let half = width * 0.5;
                json!({
                    "ty": "sh",
                    "d": 1,
                    "ks": static_property(json!({
                        "i": [[0.0, 0.0], [0.0, 0.0]],
                        "o": [[0.0, 0.0], [0.0, 0.0]],
                        "v": [[-half, 0.0], [half, 0.0]],
                        "c": false
                    })),
                    "nm": node.name.as_str()
                })
            }
            _ => {
                let radius = node.corner_radius.top_left.max(0.0);
                json!({
                    "ty": "rc",
                    "d": 1,
                    "s": size_property,
                    "p": static_property(Value::Array(vec![number(0.0), number(0.0)])),
                    "r": static_property(number(radius)),
                    "nm": node.name.as_str()
                })
            }
        };
        let mut items = vec![geometry];
        for paint in node.fills.iter().filter(|paint| paint.visible) {
            if let Some(item) = paint_item(paint, width, height) {
                items.push(item);
            }
        }
        for stroke in node.strokes.iter().filter(|stroke| stroke.visible) {
            if let Some(item) = stroke_item(stroke) {
                items.push(item);
            }
        }
        items.push(group_transform());
        Ok(vec![json!({
            "ty": "gr",
            "nm": node.name.as_str(),
            "it": items
        })])
    }

    fn add_image_asset(
        &mut self,
        image: &ImagePaint,
        width: f32,
        height: f32,
    ) -> Result<String, IoError> {
        self.check_string(image.image_ref.as_str())?;
        let count = self.asset_count.saturating_add(1);
        if count > self.limits.max_assets {
            return Err(IoError::LimitExceeded {
                kind: "assets",
                limit: u64::try_from(self.limits.max_assets).unwrap_or(u64::MAX),
                actual: u64::try_from(count).unwrap_or(u64::MAX),
            });
        }
        let asset_bytes = u64::try_from(image.image_ref.len()).unwrap_or(u64::MAX);
        let limit = u64::try_from(self.limits.max_asset_bytes).unwrap_or(u64::MAX);
        if asset_bytes > limit {
            return Err(IoError::LimitExceeded {
                kind: "asset bytes",
                limit,
                actual: asset_bytes,
            });
        }
        let asset_index = self.asset_count;
        self.asset_count = count;
        let id = format!("image_{asset_index}");
        let reference = image.image_ref.as_str();
        let (source, embedded) = if reference.starts_with("data:") {
            (reference.to_owned(), 1)
        } else if let Some(payload) = reference.strip_prefix("base64:") {
            (format!("data:image/png;base64,{payload}"), 1)
        } else {
            (reference.to_owned(), 0)
        };
        self.assets.push(json!({
            "id": id,
            "w": number(width.max(1.0)),
            "h": number(height.max(1.0)),
            "u": "",
            "p": source,
            "e": embedded
        }));
        Ok(id)
    }

    fn check_string(&self, value: &str) -> Result<(), IoError> {
        if value.len() > self.limits.max_string_bytes {
            return Err(IoError::LimitExceeded {
                kind: "string bytes",
                limit: u64::try_from(self.limits.max_string_bytes).unwrap_or(u64::MAX),
                actual: u64::try_from(value.len()).unwrap_or(u64::MAX),
            });
        }
        Ok(())
    }
}

fn transform_json(
    node: &Node,
    x: f32,
    y: f32,
    rotation: f32,
    width: f32,
    height: f32,
    tracks: &BTreeMap<MotionProperty, Vec<Keyframe>>,
) -> Value {
    let opacity_frames = tracks.get(&MotionProperty::Opacity).map(Vec::as_slice);
    let rotation_frames = tracks.get(&MotionProperty::Rotation).map(Vec::as_slice);
    let scale_frames = tracks.get(&MotionProperty::Scale).map(Vec::as_slice);
    let x_frames = tracks.get(&MotionProperty::X).map(Vec::as_slice);
    let y_frames = tracks.get(&MotionProperty::Y).map(Vec::as_slice);
    let opacity = if let Some(frames) = opacity_frames {
        animated_property(frames.iter().map(|frame| {
            (
                frame.frame,
                vec![frame.value.clamp(0.0, 1.0) * 100.0],
                frame.easing,
            )
        }))
    } else {
        static_property(number(node.opacity.clamp(0.0, 1.0) * 100.0))
    };
    let rotation = if let Some(frames) = rotation_frames {
        animated_property(
            frames
                .iter()
                .map(|frame| (frame.frame, vec![frame.value], frame.easing)),
        )
    } else {
        static_property(number(rotation))
    };
    let position = if x_frames.is_some() || y_frames.is_some() {
        let frames = pair_frames(x_frames, x, y_frames, y);
        animated_property(frames.iter().map(|frame| {
            (
                frame.0,
                vec![frame.1 + width * 0.5, frame.2 + height * 0.5, 0.0],
                frame.3,
            )
        }))
    } else {
        static_property(Value::Array(vec![
            number(x + width * 0.5),
            number(y + height * 0.5),
            number(0.0),
        ]))
    };
    let scale = if let Some(frames) = scale_frames {
        animated_property(frames.iter().map(|frame| {
            let value = frame.value * 100.0;
            (frame.frame, vec![value, value, 100.0], frame.easing)
        }))
    } else {
        static_property(Value::Array(vec![
            number(100.0),
            number(100.0),
            number(100.0),
        ]))
    };
    json!({
        "o": opacity,
        "r": rotation,
        "p": position,
        "a": static_property(Value::Array(vec![number(0.0), number(0.0), number(0.0)])),
        "s": scale
    })
}

fn pair_frames(
    track_a: Option<&[Keyframe]>,
    base_a: f32,
    track_b: Option<&[Keyframe]>,
    base_b: f32,
) -> Vec<(f32, f32, f32, super::motion::Easing)> {
    let mut times: Vec<f32> = Vec::new();
    if let Some(frames) = track_a {
        times.extend(frames.iter().map(|frame| frame.frame));
    }
    if let Some(frames) = track_b {
        times.extend(frames.iter().map(|frame| frame.frame));
    }
    times.sort_by(|left, right| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal));
    times.dedup_by(|left, right| (*left - *right).abs() < f32::EPSILON);
    times
        .into_iter()
        .map(|time| {
            let a = track_a.map_or(base_a, |frames| sample_track(frames, base_a, time));
            let b = track_b.map_or(base_b, |frames| sample_track(frames, base_b, time));
            let easing = track_a
                .and_then(|frames| {
                    frames
                        .iter()
                        .find(|frame| (frame.frame - time).abs() < f32::EPSILON)
                })
                .or_else(|| {
                    track_b.and_then(|frames| {
                        frames
                            .iter()
                            .find(|frame| (frame.frame - time).abs() < f32::EPSILON)
                    })
                })
                .map(|frame| frame.easing)
                .unwrap_or(super::motion::Easing::Linear);
            (time, a, b, easing)
        })
        .collect()
}

fn paint_item(paint: &Paint, width: f32, height: f32) -> Option<Value> {
    match &paint.kind {
        PaintKind::Solid(color) => Some(solid_fill_item(*color, paint.opacity)),
        PaintKind::LinearGradient { stops, from, to } => Some(json!({
            "ty": "gf",
            "o": number(paint.opacity * 100.0),
            "r": 1,
            "bm": 0,
            "g": gradient_stops(stops),
            "s": static_property(Value::Array(vec![
                number(from.x - width * 0.5),
                number(from.y - height * 0.5)
            ])),
            "e": static_property(Value::Array(vec![
                number(to.x - width * 0.5),
                number(to.y - height * 0.5)
            ])),
            "t": 1,
            "nm": "Gradient"
        })),
        PaintKind::RadialGradient {
            stops,
            center,
            radius,
        } => Some(json!({
            "ty": "gf",
            "o": number(paint.opacity * 100.0),
            "r": 1,
            "bm": 0,
            "g": gradient_stops(stops),
            "s": static_property(Value::Array(vec![
                number(center.x - width * 0.5),
                number(center.y - height * 0.5)
            ])),
            "e": static_property(Value::Array(vec![
                number(center.x - width * 0.5 + radius.max(0.0)),
                number(center.y - height * 0.5)
            ])),
            "t": 2,
            "nm": "Gradient"
        })),
        PaintKind::Image(_) => None,
        PaintKind::MeshGradient(mesh) => mesh
            .points
            .first()
            .map(|point| solid_fill_item(point.color, paint.opacity)),
        PaintKind::Shader(shader) => Some(solid_fill_item(shader.fallback, paint.opacity)),
    }
    .map(|mut value| {
        if let Value::Object(object) = &mut value {
            let opacity = match &paint.kind {
                PaintKind::Solid(color) => paint.opacity * color.a,
                PaintKind::Shader(shader) => paint.opacity * shader.fallback.a,
                PaintKind::MeshGradient(mesh) => mesh
                    .points
                    .first()
                    .map_or(paint.opacity, |point| paint.opacity * point.color.a),
                _ => paint.opacity,
            };
            if let Some(entry) = object.get_mut("o") {
                *entry = number(opacity * 100.0);
            }
        }
        value
    })
}

fn solid_fill_item(color: Color, opacity: f32) -> Value {
    json!({
        "ty": "fl",
        "c": static_property(Value::Array(vec![
            number(color.r),
            number(color.g),
            number(color.b)
        ])),
        "o": number(opacity * color.a * 100.0),
        "r": 1,
        "bm": 0,
        "nm": "Fill"
    })
}

fn gradient_stops(stops: &[GradientStop]) -> Value {
    let mut values = Vec::with_capacity(stops.len() * 4);
    for stop in stops {
        values.push(number(stop.position.clamp(0.0, 1.0)));
        values.push(number(stop.color.r));
        values.push(number(stop.color.g));
        values.push(number(stop.color.b));
    }
    json!({
        "p": stops.len(),
        "k": static_property(Value::Array(values))
    })
}

fn stroke_item(stroke: &Stroke) -> Option<Value> {
    let (color, opacity) = match &stroke.paint.kind {
        PaintKind::Solid(color) => (*color, stroke.paint.opacity * color.a),
        PaintKind::Shader(shader) => (shader.fallback, stroke.paint.opacity * shader.fallback.a),
        PaintKind::MeshGradient(mesh) => {
            let point = mesh.points.first()?;
            (point.color, stroke.paint.opacity * point.color.a)
        }
        _ => (Color::BLACK, stroke.paint.opacity),
    };
    let cap = match stroke.cap {
        StrokeCap::Butt => 1,
        StrokeCap::Round => 2,
        StrokeCap::Square => 3,
    };
    let join = match stroke.join {
        StrokeJoin::Miter => 1,
        StrokeJoin::Round => 2,
        StrokeJoin::Bevel => 3,
    };
    Some(json!({
        "ty": "st",
        "c": static_property(Value::Array(vec![
            number(color.r),
            number(color.g),
            number(color.b)
        ])),
        "o": number(opacity * 100.0),
        "w": static_property(number(stroke.weight.max(0.0))),
        "lc": cap,
        "lj": join,
        "bm": 0,
        "nm": "Stroke"
    }))
}

fn group_transform() -> Value {
    json!({
        "ty": "tr",
        "p": static_property(Value::Array(vec![number(0.0), number(0.0)])),
        "a": static_property(Value::Array(vec![number(0.0), number(0.0)])),
        "s": static_property(Value::Array(vec![number(100.0), number(100.0)])),
        "r": static_property(number(0.0)),
        "o": static_property(number(100.0)),
        "sk": static_property(number(0.0)),
        "sa": static_property(number(0.0))
    })
}

fn first_solid_color(node: &Node) -> Option<Color> {
    node.fills.iter().find_map(|paint| {
        if !paint.visible {
            return None;
        }
        match &paint.kind {
            PaintKind::Solid(color) => Some(*color),
            PaintKind::Shader(shader) => Some(shader.fallback),
            _ => None,
        }
    })
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "callers build serde_json values inline for the property wrapper"
)]
fn static_property(value: Value) -> Value {
    json!({"a": 0, "k": value})
}

fn animated_property(
    values: impl Iterator<Item = (f32, Vec<f32>, super::motion::Easing)>,
) -> Value {
    let items: Vec<(f32, Vec<f32>, super::motion::Easing)> = values.collect();
    let mut keyframes = Vec::with_capacity(items.len());
    for (index, (frame, values, easing)) in items.iter().enumerate() {
        let mut object = Map::new();
        object.insert(String::from("t"), number(*frame));
        object.insert(
            String::from("s"),
            Value::Array(values.iter().map(|value| number(*value)).collect()),
        );
        if index + 1 < items.len() {
            let (out_x, out_y) = easing.out_tangent();
            let (in_x, in_y) = easing.in_tangent();
            object.insert(String::from("i"), json!({"x": [in_x], "y": [in_y]}));
            object.insert(String::from("o"), json!({"x": [out_x], "y": [out_y]}));
        }
        keyframes.push(Value::Object(object));
    }
    json!({"a": 1, "k": keyframes})
}

fn number(value: f32) -> Value {
    let finite = if value.is_finite() {
        f64::from(value)
    } else {
        0.0
    };
    Value::Number(
        serde_json::Number::from_f64(finite).unwrap_or_else(|| serde_json::Number::from(0)),
    )
}
