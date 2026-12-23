#![cfg(test)]

use std::collections::BTreeMap;

use open_pencil_graph::{
    Behavior, Color, DataValue, Document, DocumentKind, GradientStop, ImageAdjustments, ImagePaint,
    ImageScaleMode, NodeKind, Paint, PaintKind, Point, Stroke, StrokeAlign, StrokeCap, StrokeJoin,
    TextAlign, TextPayload, TextWrap,
};
use open_pencil_io::{
    DocumentFormat, IoError, IoLimits, export_dotlottie, export_dotlottie_with_limits,
    export_lottie_bytes, export_lottie_json, export_lottie_json_with_limits, read_document,
    read_document_with_format, read_dotlottie_bytes, read_lottie_bytes,
    read_lottie_bytes_with_limits, write_document_as,
};
use serde_json::{Value, json};
use smol_str::SmolStr;

const RGBA_PNG_BASE64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAGElEQVR4nGP4z8Dwn+E/QwMDA8N/EGAAAEPTCHlKSuRGAAAAAElFTkSuQmCC";

fn motion_behavior() -> Behavior {
    let mut opacity_frames = Vec::new();
    for (frame, value, easing) in [(0.0, 0.8, "linear"), (30.0, 1.0, "ease-out")] {
        let mut object = BTreeMap::new();
        object.insert(SmolStr::new("t"), DataValue::Number(frame));
        object.insert(SmolStr::new("value"), DataValue::Number(value));
        object.insert(
            SmolStr::new("easing"),
            DataValue::String(String::from(easing)),
        );
        opacity_frames.push(DataValue::Object(object));
    }
    let mut tracks = BTreeMap::new();
    tracks.insert(SmolStr::new("opacity"), DataValue::Array(opacity_frames));
    let mut behavior = Behavior::new("lottie.motion", "Motion", "load", "motion");
    behavior
        .parameters
        .insert(SmolStr::new("tracks"), DataValue::Object(tracks));
    behavior
}

fn sample_document() -> Document {
    let mut document = Document::new_named(DocumentKind::Design, "Motion Demo");
    let page = document.default_page().expect("page");
    let rect = document
        .create_node(Some(page), NodeKind::Rectangle, "Hero")
        .expect("rect")
        .0;
    document
        .set_transform(
            rect,
            open_pencil_graph::Transform::new(20.0, 30.0, 120.0, 80.0).with_rotation(15.0),
        )
        .expect("transform");
    document.set_opacity(rect, 0.8).expect("opacity");
    document
        .set_corner_radius(rect, open_pencil_graph::CornerRadii::uniform(12.0))
        .expect("radius");
    document
        .set_fills(
            rect,
            vec![Paint {
                kind: PaintKind::Solid(Color::from_rgb8(0x25, 0x63, 0xEB)),
                opacity: 0.9,
                visible: true,
            }],
        )
        .expect("fills");
    document
        .set_strokes(
            rect,
            vec![Stroke {
                paint: Paint {
                    kind: PaintKind::Solid(Color::from_rgb8(0x11, 0x11, 0x11)),
                    opacity: 1.0,
                    visible: true,
                },
                weight: 2.0,
                align: StrokeAlign::Center,
                cap: StrokeCap::Round,
                join: StrokeJoin::Round,
                dash_pattern: Vec::new(),
                visible: true,
            }],
        )
        .expect("strokes");
    document
        .set_behaviors(rect, vec![motion_behavior()])
        .expect("behavior");

    let ellipse = document
        .create_node(Some(page), NodeKind::Ellipse, "Glow")
        .expect("ellipse")
        .0;
    document
        .set_transform(
            ellipse,
            open_pencil_graph::Transform::new(160.0, 40.0, 80.0, 80.0),
        )
        .expect("ellipse transform");
    document
        .set_fills(
            ellipse,
            vec![Paint {
                kind: PaintKind::LinearGradient {
                    stops: vec![
                        GradientStop {
                            position: 0.0,
                            color: Color::from_rgb8(0xFF, 0x00, 0x00),
                        },
                        GradientStop {
                            position: 1.0,
                            color: Color::from_rgb8(0x00, 0x00, 0xFF),
                        },
                    ],
                    from: Point::new(0.0, 0.0),
                    to: Point::new(80.0, 0.0),
                },
                opacity: 1.0,
                visible: true,
            }],
        )
        .expect("ellipse fills");

    let text = document
        .create_node(Some(page), NodeKind::Text, "Title")
        .expect("text")
        .0;
    document
        .set_transform(
            text,
            open_pencil_graph::Transform::new(24.0, 140.0, 240.0, 48.0),
        )
        .expect("text transform");
    document
        .set_fills(
            text,
            vec![Paint {
                kind: PaintKind::Solid(Color::from_rgb8(0x10, 0x20, 0x30)),
                opacity: 1.0,
                visible: true,
            }],
        )
        .expect("text fill");
    document
        .set_text(
            text,
            TextPayload {
                content: std::sync::Arc::from("Hello Lottie"),
                font_family: SmolStr::new("Inter"),
                font_size: 32.0,
                font_weight: 700,
                letter_spacing: 1.0,
                line_height: Some(40.0),
                align: TextAlign::Center,
                wrap: TextWrap::Word,
                ..TextPayload::default()
            },
        )
        .expect("text payload");

    let image = document
        .create_node(Some(page), NodeKind::Rectangle, "Photo")
        .expect("image")
        .0;
    document
        .set_transform(
            image,
            open_pencil_graph::Transform::new(280.0, 40.0, 64.0, 64.0),
        )
        .expect("image transform");
    document
        .set_fills(
            image,
            vec![Paint {
                kind: PaintKind::Image(ImagePaint {
                    image_ref: SmolStr::new(format!("data:image/png;base64,{RGBA_PNG_BASE64}")),
                    scale_mode: ImageScaleMode::Fill,
                    adjustments: ImageAdjustments::default(),
                }),
                opacity: 1.0,
                visible: true,
            }],
        )
        .expect("image fill");
    document
}

fn zip_entries(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let archive = rawzip::ZipArchive::from_slice(bytes).expect("zip archive");
    let mut entries = BTreeMap::new();
    for entry in archive.entries() {
        let header = entry.expect("zip header");
        let name = std::str::from_utf8(header.file_path().as_bytes())
            .expect("utf8 entry")
            .to_owned();
        let data = archive
            .get_entry(header.wayfinder())
            .expect("zip data")
            .data()
            .to_vec();
        entries.insert(name, data);
    }
    entries
}

fn layer<'a>(root: &'a Value, name: &str) -> &'a Value {
    root["layers"]
        .as_array()
        .expect("layers")
        .iter()
        .find(|layer| layer["nm"] == name)
        .unwrap_or_else(|| panic!("layer {name} exists"))
}

fn node_by_name<'a>(document: &'a Document, name: &str) -> &'a open_pencil_graph::Node {
    document
        .nodes()
        .find(|node| node.name.as_str() == name)
        .unwrap_or_else(|| panic!("node {name} exists"))
}

fn solid_color(paint: &Paint) -> Color {
    match paint.kind {
        PaintKind::Solid(color) => color,
        ref other => panic!("expected solid paint, got {other:?}"),
    }
}

fn assert_color(actual: Color, expected: Color) {
    assert!((actual.r - expected.r).abs() < 1.0e-3);
    assert!((actual.g - expected.g).abs() < 1.0e-3);
    assert!((actual.b - expected.b).abs() < 1.0e-3);
    assert!((actual.a - expected.a).abs() < 1.0e-3);
}

#[test]
fn exports_valid_lottie_structure_and_roundtrips() {
    let document = sample_document();
    let json = export_lottie_json(&document).expect("export");
    let root: Value = serde_json::from_str(&json).expect("valid JSON");
    assert!(root["v"].is_string());
    assert_eq!(root["fr"], 60.0);
    assert_eq!(root["ip"], 0.0);
    assert_eq!(root["op"], 60.0);
    assert!(root["w"].as_f64().unwrap() >= 344.0);
    assert_eq!(root["nm"], "Motion Demo");
    assert_eq!(root["layers"].as_array().expect("layers").len(), 4);
    assert_eq!(root["assets"].as_array().expect("assets").len(), 1);

    let hero = layer(&root, "Hero");
    assert_eq!(hero["ty"], 4);
    let shapes = hero["shapes"].as_array().expect("shapes");
    let items = shapes[0]["it"].as_array().expect("items");
    assert!(items.iter().any(|item| item["ty"] == "rc"));
    assert!(items.iter().any(|item| item["ty"] == "fl"));
    assert!(items.iter().any(|item| item["ty"] == "st"));
    assert_eq!(hero["ks"]["o"]["a"], 1);
    assert_eq!(hero["ks"]["o"]["k"].as_array().expect("keys").len(), 2);
    assert!(hero["ks"]["o"]["k"][0]["i"].is_object());
    assert!(hero["ks"]["o"]["k"][0]["o"].is_object());
    assert_eq!(hero["ks"]["p"]["a"], 0);
    assert!((hero["ks"]["r"]["k"].as_f64().unwrap() - 15.0).abs() < 1e-4);

    let glow = layer(&root, "Glow");
    let glow_items = glow["shapes"][0]["it"].as_array().expect("glow items");
    assert!(glow_items.iter().any(|item| item["ty"] == "el"));
    let gradient = glow_items
        .iter()
        .find(|item| item["ty"] == "gf")
        .expect("gradient");
    assert_eq!(gradient["t"], 1);
    assert_eq!(gradient["g"]["p"], 2);

    let title = layer(&root, "Title");
    assert_eq!(title["ty"], 5);
    let text_document = &title["t"]["d"]["k"][0]["s"];
    assert_eq!(text_document["t"], "Hello Lottie");
    assert_eq!(text_document["f"], "Inter");
    assert_eq!(text_document["s"], 32.0);
    assert_eq!(text_document["j"], 2);

    let photo = layer(&root, "Photo");
    assert_eq!(photo["ty"], 2);
    let asset_id = photo["refId"].as_str().expect("asset ref");
    let asset = root["assets"]
        .as_array()
        .expect("assets")
        .iter()
        .find(|asset| asset["id"] == asset_id)
        .expect("asset");
    assert_eq!(asset["e"], 1);
    assert!(
        asset["p"]
            .as_str()
            .expect("asset path")
            .starts_with("data:image/png;base64,")
    );

    let restored = read_lottie_bytes(json.as_bytes()).expect("read lottie");
    restored.validate().expect("valid document");
    assert_eq!(restored.name(), "Motion Demo");
    assert_eq!(restored.nodes().filter(|node| !node.is_page()).count(), 4);

    let hero_node = node_by_name(&restored, "Hero");
    assert_eq!(hero_node.kind, NodeKind::Rectangle);
    assert!((hero_node.transform.x - 20.0).abs() < 0.1);
    assert!((hero_node.transform.y - 30.0).abs() < 0.1);
    assert!((hero_node.transform.width - 120.0).abs() < 0.1);
    assert!((hero_node.transform.height - 80.0).abs() < 0.1);
    assert!((hero_node.transform.rotation - 15.0).abs() < 0.1);
    assert!((hero_node.opacity - 0.8).abs() < 1e-3);
    assert!((hero_node.corner_radius.top_left - 12.0).abs() < 0.1);
    assert_color(
        solid_color(&hero_node.fills[0]),
        Color::from_rgb8(0x25, 0x63, 0xEB),
    );
    assert_eq!(hero_node.strokes.len(), 1);
    assert!((hero_node.strokes[0].weight - 2.0).abs() < 0.1);
    assert_eq!(hero_node.behaviors.len(), 1);
    let motion = hero_node
        .behaviors
        .iter()
        .find(|behavior| behavior.action == "motion")
        .expect("motion behavior");
    let tracks = match motion.parameters.get("tracks") {
        Some(DataValue::Object(tracks)) => tracks,
        other => panic!("tracks parameter missing: {other:?}"),
    };
    let opacity_frames = match tracks.get("opacity") {
        Some(DataValue::Array(frames)) => frames,
        other => panic!("opacity track missing: {other:?}"),
    };
    assert_eq!(opacity_frames.len(), 2);

    let glow_node = node_by_name(&restored, "Glow");
    assert_eq!(glow_node.kind, NodeKind::Ellipse);
    match &glow_node.fills[0].kind {
        PaintKind::LinearGradient { stops, from, to } => {
            assert_eq!(stops.len(), 2);
            assert_color(stops[0].color, Color::from_rgb8(0xFF, 0x00, 0x00));
            assert_color(stops[1].color, Color::from_rgb8(0x00, 0x00, 0xFF));
            assert!(from.x.is_finite() && to.x.is_finite());
        }
        other => panic!("expected linear gradient, got {other:?}"),
    }

    let text_node = node_by_name(&restored, "Title");
    let payload = text_node.text.as_deref().expect("text payload");
    assert_eq!(payload.content.as_ref(), "Hello Lottie");
    assert_eq!(payload.font_family.as_str(), "Inter");
    assert!((payload.font_size - 32.0).abs() < 0.1);
    assert_eq!(payload.align, TextAlign::Center);
    assert!((text_node.transform.width - 240.0).abs() < 0.1);

    let image_node = node_by_name(&restored, "Photo");
    match &image_node.fills[0].kind {
        PaintKind::Image(image) => {
            assert!(image.image_ref.starts_with("data:image/png;base64,"));
        }
        other => panic!("expected image fill, got {other:?}"),
    }

    let second = export_lottie_json(&restored).expect("re-export");
    let second_root: Value = serde_json::from_str(&second).expect("re-export JSON");
    assert_eq!(second_root["w"], 344.0);
    assert_eq!(
        layer(&second_root, "Hero")["ks"]["o"]["a"],
        1,
        "motion keyframes survive roundtrip"
    );
}

#[test]
fn reads_handcrafted_lottie_shapes_text_images_and_keyframes() {
    let lottie = json!({
        "v": "5.7.4",
        "fr": 30,
        "ip": 0,
        "op": 60,
        "w": 300,
        "h": 200,
        "nm": "Handcrafted",
        "assets": [{
            "id": "image_0",
            "w": 40,
            "h": 30,
            "u": "",
            "p": "iVBORw0KGgo=",
            "e": 1
        }],
        "layers": [
            {
                "ddd": 0,
                "ind": 1,
                "ty": 4,
                "nm": "Box",
                "ks": {
                    "o": {
                        "a": 1,
                        "k": [
                            {"t": 0, "s": [100], "i": {"x": [0.58], "y": [1]}, "o": {"x": [0.0], "y": [0.0]}},
                            {"t": 30, "s": [25]}
                        ]
                    },
                    "r": {"a": 0, "k": 30},
                    "p": {"a": 0, "k": [100, 80, 0]},
                    "a": {"a": 0, "k": [0, 0, 0]},
                    "s": {"a": 0, "k": [100, 100, 100]}
                },
                "shapes": [{
                    "ty": "gr",
                    "nm": "Group",
                    "it": [
                        {"ty": "rc", "d": 1, "s": {"a": 0, "k": [80, 40]}, "p": {"a": 0, "k": [0, 0]}, "r": {"a": 0, "k": 6}},
                        {"ty": "fl", "c": {"a": 0, "k": [1, 0, 0]}, "o": {"a": 0, "k": 100}},
                        {"ty": "st", "c": {"a": 0, "k": [0, 0, 1]}, "o": {"a": 0, "k": 100}, "w": {"a": 0, "k": 3}, "lc": 2, "lj": 2},
                        {"ty": "tr", "p": {"a": 0, "k": [0, 0]}}
                    ]
                }]
            },
            {
                "ty": 5,
                "nm": "Label",
                "ks": {
                    "o": {"a": 0, "k": 100},
                    "r": {"a": 0, "k": 0},
                    "p": {"a": 0, "k": [100, 140, 0]},
                    "a": {"a": 0, "k": [0, 0]},
                    "s": {"a": 0, "k": [100, 100]}
                },
                "t": {
                    "d": {"k": [{"s": {"s": 24, "f": "Roboto", "t": "Crafted", "j": 1, "tr": 2, "lh": 30, "fc": [0, 0.5, 1], "box": [120, 32]}}]},
                    "p": {},
                    "m": {"g": 1, "a": {"a": 0, "k": [0, 0]}},
                    "a": []
                }
            },
            {
                "ty": 2,
                "nm": "Bitmap",
                "ks": {
                    "o": {"a": 0, "k": 50},
                    "r": {"a": 0, "k": 0},
                    "p": {"a": 0, "k": [200, 100, 0]},
                    "a": {"a": 0, "k": [0, 0]},
                    "s": {"a": 0, "k": [100, 100]}
                },
                "refId": "image_0"
            },
            {
                "ty": 3,
                "nm": "Null",
                "ks": {}
            }
        ]
    });
    let bytes = serde_json::to_vec(&lottie).expect("json");
    assert_eq!(DocumentFormat::detect(&bytes), DocumentFormat::Lottie);
    let document = read_lottie_bytes(&bytes).expect("read");
    document.validate().expect("valid");
    assert_eq!(document.name(), "Handcrafted");
    assert_eq!(document.nodes().filter(|node| !node.is_page()).count(), 3);

    let box_node = node_by_name(&document, "Box");
    assert_eq!(box_node.kind, NodeKind::Rectangle);
    assert!((box_node.transform.width - 80.0).abs() < 0.1);
    assert!((box_node.transform.height - 40.0).abs() < 0.1);
    assert!((box_node.transform.x - 60.0).abs() < 0.1);
    assert!((box_node.transform.y - 60.0).abs() < 0.1);
    assert!((box_node.transform.rotation - 30.0).abs() < 0.1);
    assert!((box_node.opacity - 1.0).abs() < 1e-3);
    assert_color(solid_color(&box_node.fills[0]), Color::from_rgb8(255, 0, 0));
    assert_eq!(box_node.strokes.len(), 1);
    assert_eq!(box_node.strokes[0].cap, StrokeCap::Round);
    assert_eq!(box_node.strokes[0].join, StrokeJoin::Round);
    let behavior = box_node
        .behaviors
        .iter()
        .find(|behavior| behavior.action == "motion")
        .expect("motion");
    assert!(matches!(
        behavior.parameters.get("tracks"),
        Some(DataValue::Object(tracks)) if tracks.contains_key("opacity")
    ));

    let label = node_by_name(&document, "Label");
    let payload = label.text.as_deref().expect("text");
    assert_eq!(payload.content.as_ref(), "Crafted");
    assert_eq!(payload.font_family.as_str(), "Roboto");
    assert!((payload.font_size - 24.0).abs() < 0.1);
    assert_eq!(payload.align, TextAlign::Right);
    assert!((label.transform.width - 120.0).abs() < 0.1);

    let bitmap = node_by_name(&document, "Bitmap");
    assert!((bitmap.opacity - 0.5).abs() < 1e-3);
    assert!((bitmap.transform.width - 40.0).abs() < 0.1);
    match &bitmap.fills[0].kind {
        PaintKind::Image(image) => {
            assert!(image.image_ref.starts_with("data:image/png;base64,"));
        }
        other => panic!("expected image, got {other:?}"),
    }

    let exported = export_lottie_json(&document).expect("export");
    let root: Value = serde_json::from_str(&exported).expect("json");
    assert_eq!(root["fr"], 30.0);
    assert_eq!(root["op"], 60.0);
    assert_eq!(layer(&root, "Box")["ks"]["o"]["a"], 1);
}

#[test]
fn dotlottie_roundtrip_and_detection() {
    let document = sample_document();
    let bytes = export_dotlottie(&document).expect("dotlottie");
    assert_eq!(&bytes[..4], b"PK\x03\x04");
    let entries = zip_entries(&bytes);
    assert!(entries.contains_key("manifest.json"));
    assert!(entries.contains_key("animations/animation.json"));
    let manifest: Value =
        serde_json::from_slice(entries.get("manifest.json").expect("manifest")).expect("json");
    assert_eq!(manifest["animations"][0]["id"], "animation");
    let animation: Value =
        serde_json::from_slice(entries.get("animations/animation.json").expect("animation"))
            .expect("json");
    assert_eq!(animation["nm"], "Motion Demo");
    let restored = read_dotlottie_bytes(&bytes).expect("read dotlottie");
    assert_eq!(restored.name(), "Motion Demo");
    assert_eq!(restored.nodes().filter(|node| !node.is_page()).count(), 4);
    assert_eq!(DocumentFormat::detect(&bytes), DocumentFormat::DotLottie);
    assert_eq!(
        DocumentFormat::from_path(std::path::Path::new("anim.lottie")),
        Some(DocumentFormat::DotLottie)
    );
    assert_eq!(
        DocumentFormat::from_path(std::path::Path::new("anim.json")),
        None
    );

    let auto = read_document(&bytes).expect("auto read dotlottie");
    assert_eq!(auto.name(), "Motion Demo");
    let explicit =
        read_document_with_format(&bytes, DocumentFormat::DotLottie).expect("explicit dotlottie");
    assert_eq!(explicit.name(), "Motion Demo");
    let json_bytes = write_document_as(&document, DocumentFormat::Lottie).expect("lottie as");
    assert_eq!(DocumentFormat::detect(&json_bytes), DocumentFormat::Lottie);
    let auto_json = read_document(&json_bytes).expect("auto read lottie");
    assert_eq!(auto_json.name(), "Motion Demo");
    let written_dot = write_document_as(&document, DocumentFormat::DotLottie).expect("dot as");
    assert_eq!(
        DocumentFormat::detect(&written_dot),
        DocumentFormat::DotLottie
    );
    let json = export_lottie_json(&document).expect("json");
    let parsed = read_lottie_bytes(json.as_bytes()).expect("direct");
    assert_eq!(parsed.name(), "Motion Demo");
    let bytes = export_lottie_bytes(&document).expect("bytes");
    assert_eq!(bytes, json.as_bytes());
}

#[test]
fn lottie_errors_and_limits() {
    assert!(matches!(read_lottie_bytes(b""), Err(IoError::EmptyInput)));
    assert!(matches!(
        read_lottie_bytes(b"{"),
        Err(IoError::InvalidLottie(_))
    ));
    assert!(matches!(
        read_lottie_bytes(br#"{"v":"5.7.4","w":100,"h":100}"#),
        Err(IoError::InvalidLottie(_))
    ));
    assert!(matches!(
        read_lottie_bytes(br#"{"w":100,"h":100,"layers":[]}"#),
        Err(IoError::InvalidLottie(_))
    ));
    assert!(matches!(
        read_lottie_bytes(br#"{"v":"5.7.4","w":0,"h":100,"layers":[]}"#),
        Err(IoError::InvalidLottie(_))
    ));
    assert!(matches!(
        read_lottie_bytes(br#"{"v":"5.7.4","w":100,"h":100,"layers":{}}"#),
        Err(IoError::InvalidLottie(_))
    ));
    assert!(matches!(
        read_dotlottie_bytes(b"not a zip"),
        Err(IoError::InvalidLottie(_))
    ));
    assert!(matches!(
        read_dotlottie_bytes(b""),
        Err(IoError::EmptyInput)
    ));

    let document = sample_document();
    let json = export_lottie_json(&document).expect("export");
    let small_input = IoLimits {
        max_input_bytes: 4,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_lottie_bytes_with_limits(json.as_bytes(), &small_input),
        Err(IoError::InputTooLarge { .. })
    ));
    let small_output = IoLimits {
        max_output_bytes: 8,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_lottie_json_with_limits(&document, &small_output),
        Err(IoError::OutputTooLarge { .. })
    ));
    assert!(matches!(
        export_dotlottie_with_limits(&document, &small_output),
        Err(IoError::OutputTooLarge { .. })
    ));
    let small_nodes = IoLimits {
        max_nodes: 2,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_lottie_json_with_limits(&document, &small_nodes),
        Err(IoError::LimitExceeded { .. })
    ));
    assert!(matches!(
        read_lottie_bytes_with_limits(json.as_bytes(), &small_nodes),
        Err(IoError::LimitExceeded { .. })
    ));
    let small_strings = IoLimits {
        max_string_bytes: 2,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_lottie_json_with_limits(&document, &small_strings),
        Err(IoError::LimitExceeded { .. })
    ));
    let small_meta = IoLimits {
        max_meta_bytes: 4,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_dotlottie_with_limits(&document, &small_meta),
        Err(IoError::LimitExceeded { .. })
    ));
    let small_assets = IoLimits {
        max_assets: 0,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_lottie_json_with_limits(&document, &small_assets),
        Err(IoError::LimitExceeded { .. })
    ));
    assert!(matches!(
        read_lottie_bytes_with_limits(
            br#"{"v":"5.7.4","w":100,"h":100,"layers":[{"ty":3,"nm":"Null","ks":{}}]}"#,
            &IoLimits {
                max_nodes: 0,
                ..IoLimits::default()
            }
        ),
        Err(IoError::LimitExceeded { .. })
    ));
}
