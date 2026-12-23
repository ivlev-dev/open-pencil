#![cfg(test)]

use std::collections::BTreeMap;

use open_pencil_graph::{
    Color, CornerRadii, Document, DocumentKind, GradientStop, ImageAdjustments, ImagePaint,
    ImageScaleMode, NodeKind, Paint, PaintKind, Point, Stroke, StrokeAlign, StrokeCap, StrokeJoin,
    TextAlign, TextPayload,
};
use open_pencil_io::{
    DocumentFormat, IoError, IoLimits, export_pptx, export_pptx_with_limits, read_document,
    read_document_with_format, write_document_as,
};
use smol_str::SmolStr;

const RGBA_PNG_BASE64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAGElEQVR4nGP4z8Dwn+E/QwMDA8N/EGAAAEPTCHlKSuRGAAAAAElFTkSuQmCC";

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

fn sample_slides() -> Document {
    let mut document = Document::new_named(DocumentKind::Slides, "Quarterly Review");
    let first = document.default_page().expect("page");
    document
        .set_fills(
            first,
            vec![Paint {
                kind: PaintKind::Solid(Color::from_rgb8(0x10, 0x20, 0x30)),
                opacity: 1.0,
                visible: true,
            }],
        )
        .expect("page background");

    let rect = document
        .create_node(Some(first), NodeKind::Rectangle, "Card")
        .expect("rect")
        .0;
    document
        .set_transform(
            rect,
            open_pencil_graph::Transform::new(40.0, 60.0, 200.0, 100.0).with_rotation(15.0),
        )
        .expect("rect transform");
    document
        .set_corner_radius(rect, CornerRadii::uniform(12.0))
        .expect("radius");
    document
        .set_fills(
            rect,
            vec![Paint {
                kind: PaintKind::Solid(Color::from_rgb8(0xFF, 0x00, 0x00)),
                opacity: 0.5,
                visible: true,
            }],
        )
        .expect("rect fill");
    document
        .set_strokes(
            rect,
            vec![Stroke {
                paint: Paint::solid(Color::from_rgb8(0x22, 0x44, 0x66)),
                weight: 3.0,
                align: StrokeAlign::Center,
                cap: StrokeCap::Round,
                join: StrokeJoin::Round,
                dash_pattern: vec![4.0, 2.0],
                visible: true,
            }],
        )
        .expect("rect stroke");

    let ellipse = document
        .create_node(Some(first), NodeKind::Ellipse, "Gradient")
        .expect("ellipse")
        .0;
    document
        .set_transform(
            ellipse,
            open_pencil_graph::Transform::new(300.0, 80.0, 120.0, 80.0),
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
                            color: Color::from_rgb8(0x00, 0x00, 0xFF),
                        },
                        GradientStop {
                            position: 1.0,
                            color: Color::from_rgb8(0x00, 0xFF, 0x00),
                        },
                    ],
                    from: Point::new(0.0, 0.0),
                    to: Point::new(120.0, 0.0),
                },
                opacity: 1.0,
                visible: true,
            }],
        )
        .expect("ellipse fills");

    let line = document
        .create_node(Some(first), NodeKind::Line, "Rule")
        .expect("line")
        .0;
    document
        .set_transform(
            line,
            open_pencil_graph::Transform::new(40.0, 220.0, 380.0, 0.0),
        )
        .expect("line transform");
    document
        .set_strokes(
            line,
            vec![Stroke::solid(Color::from_rgb8(0xAA, 0xBB, 0xCC), 1.5)],
        )
        .expect("line stroke");

    let text = document
        .create_node(Some(first), NodeKind::Text, "Headline")
        .expect("text")
        .0;
    document
        .set_transform(
            text,
            open_pencil_graph::Transform::new(40.0, 260.0, 400.0, 48.0),
        )
        .expect("text transform");
    document
        .set_fills(text, vec![Paint::solid(Color::from_rgb8(0xF0, 0xF0, 0xF0))])
        .expect("text fill");
    document
        .set_text(
            text,
            TextPayload {
                content: std::sync::Arc::from("A & B <C>"),
                font_family: SmolStr::new("Inter"),
                font_size: 32.0,
                font_weight: 700,
                italic: true,
                letter_spacing: 0.5,
                line_height: Some(40.0),
                align: TextAlign::Center,
                ..TextPayload::default()
            },
        )
        .expect("text payload");

    let second = document.create_page("Slide Two").expect("second page").0;
    let image = document
        .create_node(Some(second), NodeKind::Rectangle, "Photo")
        .expect("image")
        .0;
    document
        .set_transform(
            image,
            open_pencil_graph::Transform::new(100.0, 50.0, 64.0, 64.0),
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
    let caption = document
        .create_node(Some(second), NodeKind::Text, "Caption")
        .expect("caption")
        .0;
    document
        .set_transform(
            caption,
            open_pencil_graph::Transform::new(100.0, 130.0, 220.0, 24.0),
        )
        .expect("caption transform");
    document
        .set_text(
            caption,
            TextPayload {
                content: std::sync::Arc::from("Second slide"),
                font_size: 16.0,
                ..TextPayload::default()
            },
        )
        .expect("caption text");
    document
}

fn xml_entry(entries: &BTreeMap<String, Vec<u8>>, name: &str) -> String {
    let bytes = entries
        .get(name)
        .unwrap_or_else(|| panic!("entry {name} exists"));
    let text = std::str::from_utf8(bytes).expect("utf8 xml").to_owned();
    roxmltree::Document::parse(&text)
        .unwrap_or_else(|error| panic!("{name} is well-formed XML: {error}"));
    text
}

#[test]
fn exports_openxml_package_with_shapes_text_gradients_and_images() {
    let document = sample_slides();
    let bytes = export_pptx(&document).expect("pptx export");
    assert_eq!(&bytes[..4], b"PK\x03\x04");
    let entries = zip_entries(&bytes);
    for name in [
        "[Content_Types].xml",
        "_rels/.rels",
        "ppt/presentation.xml",
        "ppt/_rels/presentation.xml.rels",
        "ppt/slides/slide1.xml",
        "ppt/slides/slide2.xml",
        "ppt/slides/_rels/slide1.xml.rels",
        "ppt/slides/_rels/slide2.xml.rels",
        "ppt/slideLayouts/slideLayout1.xml",
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
        "ppt/slideMasters/slideMaster1.xml",
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        "ppt/theme/theme1.xml",
        "ppt/media/image1.png",
        "docProps/core.xml",
        "docProps/app.xml",
    ] {
        assert!(entries.contains_key(name), "package has {name}");
    }
    let content_types = xml_entry(&entries, "[Content_Types].xml");
    assert!(content_types.contains("/ppt/slides/slide1.xml"));
    assert!(content_types.contains("/ppt/slides/slide2.xml"));
    assert!(content_types.contains("slideMaster1.xml"));
    assert!(content_types.contains("theme1.xml"));
    let root_rels = xml_entry(&entries, "_rels/.rels");
    assert!(root_rels.contains("ppt/presentation.xml"));

    let presentation = xml_entry(&entries, "ppt/presentation.xml");
    assert!(presentation.contains("<p:sldIdLst>"));
    assert!(presentation.contains("<p:sldId id=\"256\" r:id=\"rId2\"/>"));
    assert!(presentation.contains("<p:sldId id=\"257\" r:id=\"rId3\"/>"));
    assert!(presentation.contains("<p:sldSz "));
    assert!(presentation.contains("cx=\"3810000\""));
    let presentation_rels = xml_entry(&entries, "ppt/_rels/presentation.xml.rels");
    assert!(presentation_rels.contains("slideMasters/slideMaster1.xml"));
    assert!(presentation_rels.contains("slides/slide1.xml"));
    assert!(presentation_rels.contains("slides/slide2.xml"));

    let slide1 = xml_entry(&entries, "ppt/slides/slide1.xml");
    assert!(slide1.contains("<p:bg><p:bgPr><a:solidFill><a:srgbClr val=\"102030\"/>"));
    assert!(slide1.contains("<a:prstGeom prst=\"rect\">"));
    assert!(slide1.contains("<a:prstGeom prst=\"roundRect\">"));
    assert!(slide1.contains("<a:prstGeom prst=\"ellipse\">"));
    assert!(slide1.contains("<a:prstGeom prst=\"line\">"));
    assert!(slide1.contains("<a:gradFill"));
    assert!(slide1.contains("rot=\"900000\""));
    assert!(slide1.contains("<a:srgbClr val=\"FF0000\"><a:alpha val=\"50000\"/>"));
    assert!(slide1.contains("<a:ln w=\"28575\" cap=\"rnd\">"));
    assert!(slide1.contains("<a:prstDash val=\"dash\"/>"));
    assert!(slide1.contains("<p:txBody>"));
    assert!(slide1.contains("A &amp; B &lt;C&gt;"));
    assert!(slide1.contains("sz=\"2400\""));
    assert!(slide1.contains("b=\"1\""));
    assert!(slide1.contains("i=\"1\""));
    assert!(slide1.contains("algn=\"ctr\""));
    assert!(slide1.contains("typeface=\"Inter\""));
    assert!(slide1.contains("<a:srgbClr val=\"F0F0F0\"/>"));

    let slide2 = xml_entry(&entries, "ppt/slides/slide2.xml");
    assert!(slide2.contains("<p:pic>"));
    assert!(slide2.contains("<a:blip r:embed=\"rId2\"/>"));
    assert!(slide2.contains("Second slide"));
    let slide2_rels = xml_entry(&entries, "ppt/slides/_rels/slide2.xml.rels");
    assert!(slide2_rels.contains("Target=\"../media/image1.png\""));
    assert!(slide2_rels.contains("slideLayouts/slideLayout1.xml"));
    let media = entries.get("ppt/media/image1.png").expect("media");
    assert_eq!(&media[..8], b"\x89PNG\r\n\x1a\n");

    let layout = xml_entry(&entries, "ppt/slideLayouts/slideLayout1.xml");
    assert!(layout.contains("type=\"blank\""));
    let master = xml_entry(&entries, "ppt/slideMasters/slideMaster1.xml");
    assert!(master.contains("<p:clrMap "));
    let theme = xml_entry(&entries, "ppt/theme/theme1.xml");
    assert!(theme.contains("<a:themeElements>"));

    let second = export_pptx(&document).expect("deterministic export");
    assert_eq!(bytes, second);
}

#[test]
fn pptx_format_plumbing_and_design_documents() {
    let document = sample_slides();
    assert_eq!(
        DocumentFormat::from_path(std::path::Path::new("deck.pptx")),
        Some(DocumentFormat::Pptx)
    );
    assert!(DocumentFormat::Pptx.is_supported());
    let bytes = export_pptx(&document).expect("pptx");
    assert_eq!(DocumentFormat::detect(&bytes), DocumentFormat::Pptx);
    let written = write_document_as(&document, DocumentFormat::Pptx).expect("write as pptx");
    assert_eq!(DocumentFormat::detect(&written), DocumentFormat::Pptx);
    assert!(matches!(
        read_document_with_format(&bytes, DocumentFormat::Pptx),
        Err(IoError::UnsupportedFormat(DocumentFormat::Pptx))
    ));
    assert!(matches!(
        read_document(&bytes),
        Err(IoError::UnsupportedFormat(DocumentFormat::Pptx))
    ));

    let mut design = Document::new_named(DocumentKind::Design, "Design");
    let page = design.default_page().expect("page");
    let rect = design
        .create_node(Some(page), NodeKind::Rectangle, "R")
        .expect("rect")
        .0;
    design
        .set_fills(rect, vec![Paint::solid(Color::from_rgb8(0xAA, 0x55, 0x00))])
        .expect("fill");
    let bytes = export_pptx(&design).expect("design export");
    let entries = zip_entries(&bytes);
    let slide = xml_entry(&entries, "ppt/slides/slide1.xml");
    assert!(slide.contains("AA5500"));
}

#[test]
fn pptx_errors_and_limits() {
    let document = sample_slides();
    let too_small = IoLimits {
        max_output_bytes: 32,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_pptx_with_limits(&document, &too_small),
        Err(IoError::OutputTooLarge { .. })
    ));
    let one_page = IoLimits {
        max_pages: 1,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_pptx_with_limits(&document, &one_page),
        Err(IoError::LimitExceeded { .. })
    ));
    let few_nodes = IoLimits {
        max_nodes: 2,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_pptx_with_limits(&document, &few_nodes),
        Err(IoError::LimitExceeded { .. })
    ));
    let no_assets = IoLimits {
        max_assets: 0,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_pptx_with_limits(&document, &no_assets),
        Err(IoError::LimitExceeded { .. })
    ));
    let short_strings = IoLimits {
        max_string_bytes: 2,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_pptx_with_limits(&document, &short_strings),
        Err(IoError::LimitExceeded { .. })
    ));

    let mut broken = Document::new_named(DocumentKind::Slides, "Broken");
    let page = broken.default_page().expect("page");
    let image = broken
        .create_node(Some(page), NodeKind::Rectangle, "Bad Image")
        .expect("image")
        .0;
    broken
        .set_fills(
            image,
            vec![Paint {
                kind: PaintKind::Image(ImagePaint {
                    image_ref: SmolStr::new("data:image/png;base64,AAAAAAAAAAAAAAAA"),
                    scale_mode: ImageScaleMode::Fit,
                    adjustments: ImageAdjustments::default(),
                }),
                opacity: 1.0,
                visible: true,
            }],
        )
        .expect("fill");
    assert!(matches!(export_pptx(&broken), Err(IoError::InvalidPptx(_))));
}
