#![cfg(test)]

use std::collections::BTreeMap;
use std::sync::Arc;

use open_pencil_graph::{
    Color, CornerRadii, DataValue, Document, DocumentKind, GradientStop, ImageAdjustments,
    ImagePaint, ImageScaleMode, Node, NodeKind, Paint, PaintKind, Point, Rect, Stroke, StrokeCap,
    StrokeJoin, TextAlign, TextPayload, VerticalAlign,
};
use open_pencil_io::{
    DocumentFormat, IoError, IoLimits, PdfExportOptions, PdfPageSelector, export_pdf,
    export_pdf_with_limits, read_document, write_document_as,
};

const RGBA_PNG_BASE64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAGElEQVR4nGP4z8Dwn+E/QwMDA8N/EGAAAEPTCHlKSuRGAAAAAElFTkSuQmCC";

struct ParsedPdf {
    objects: BTreeMap<usize, Vec<u8>>,
    trailer: String,
    xref_offset: usize,
}

fn find_last(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .rposition(|window| window == needle)
}

fn read_line(bytes: &[u8]) -> (&[u8], &[u8]) {
    match bytes.iter().position(|byte| *byte == b'\n') {
        Some(index) => (&bytes[..index], &bytes[index + 1..]),
        None => (bytes, &[]),
    }
}

fn parse_pdf(bytes: &[u8]) -> ParsedPdf {
    assert!(bytes.starts_with(b"%PDF-1.7"), "header is PDF 1.7");
    assert!(bytes.ends_with(b"%%EOF\n"), "file ends with EOF marker");
    let startxref = find_last(bytes, b"startxref").expect("startxref marker");
    let after = &bytes[startxref + b"startxref".len()..];
    let digits: Vec<u8> = after
        .iter()
        .copied()
        .skip_while(u8::is_ascii_whitespace)
        .take_while(u8::is_ascii_digit)
        .collect();
    let xref_offset: usize = std::str::from_utf8(&digits)
        .expect("utf8 xref offset")
        .parse()
        .expect("numeric xref offset");
    assert!(
        bytes[xref_offset..].starts_with(b"xref\n"),
        "startxref points at xref table"
    );
    let (header, mut rest) = read_line(&bytes[xref_offset + b"xref\n".len()..]);
    let mut cursor = xref_offset + b"xref\n".len() + header.len() + 1;
    let trimmed = std::str::from_utf8(header).expect("utf8 xref header");
    let mut parts = trimmed.split_whitespace();
    assert_eq!(parts.next(), Some("0"));
    let count: usize = parts
        .next()
        .expect("xref count")
        .parse()
        .expect("count value");
    assert!(count > 1);
    let mut entries: BTreeMap<usize, Option<usize>> = BTreeMap::new();
    for id in 0..count {
        let (line, next) = read_line(rest);
        rest = next;
        cursor += line.len() + 1;
        let line = std::str::from_utf8(line).expect("utf8 xref entry");
        let fields: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(fields.len(), 3, "xref entry has three fields: {line:?}");
        let offset: usize = fields[0].parse().expect("entry offset");
        if id == 0 {
            assert_eq!(fields[1], "65535");
            assert_eq!(fields[2], "f");
            assert_eq!(offset, 0);
            entries.insert(0, None);
        } else {
            assert_eq!(fields[1], "00000");
            assert_eq!(fields[2], "n");
            entries.insert(id, Some(offset));
        }
    }
    let trailer_start = cursor;
    let trailer_end = startxref;
    let trailer = String::from_utf8_lossy(&bytes[trailer_start..trailer_end]).to_string();
    assert!(trailer.starts_with("trailer\n"), "trailer follows xref");
    assert!(trailer.contains(&format!("/Size {count}")));
    assert!(trailer.contains("/Root 1 0 R"));
    assert!(trailer.contains("/Info "));

    let mut ordered: Vec<(usize, usize)> = entries
        .iter()
        .filter_map(|(id, offset)| offset.map(|offset| (offset, *id)))
        .collect();
    ordered.sort_unstable();
    let mut objects = BTreeMap::new();
    for (index, (offset, id)) in ordered.iter().enumerate() {
        let expected = format!("{id} 0 obj\n");
        assert!(
            bytes[*offset..].starts_with(expected.as_bytes()),
            "xref offset for object {id} points to its header"
        );
        let end = ordered
            .get(index + 1)
            .map_or(xref_offset, |(next, _)| *next);
        let body = &bytes[offset + expected.len()..end];
        let body = body
            .strip_suffix(b"\nendobj\n")
            .expect("object ends with endobj");
        objects.insert(*id, body.to_vec());
    }
    let root = objects.get(&1).expect("catalog object exists");
    let root_text = String::from_utf8_lossy(root);
    assert!(root_text.contains("/Type /Catalog"));
    assert!(root_text.contains("/Pages 2 0 R"));
    ParsedPdf {
        objects,
        trailer,
        xref_offset,
    }
}

fn object_text(pdf: &ParsedPdf, id: usize) -> String {
    let body = pdf
        .objects
        .get(&id)
        .unwrap_or_else(|| panic!("object {id} exists"));
    String::from_utf8_lossy(body).to_string()
}

fn object_stream(pdf: &ParsedPdf, id: usize) -> (String, Vec<u8>) {
    let body = pdf
        .objects
        .get(&id)
        .unwrap_or_else(|| panic!("object {id} exists"));
    let marker = b"\nstream\n";
    let start = body
        .windows(marker.len())
        .position(|window| window == marker)
        .expect("stream start marker")
        + marker.len();
    let end = body[start..]
        .windows(b"\nendstream".len())
        .position(|window| window == b"\nendstream")
        .expect("stream end marker")
        + start;
    let dictionary = String::from_utf8_lossy(&body[..start]).to_string();
    let data = &body[start..end];
    let decoded = if dictionary.contains("/Filter /FlateDecode") {
        miniz_oxide::inflate::decompress_to_vec_zlib(data).expect("valid FlateDecode stream")
    } else {
        data.to_vec()
    };
    (dictionary, decoded)
}

fn page_ids(pdf: &ParsedPdf) -> Vec<usize> {
    let pages = object_text(pdf, 2);
    assert!(pages.contains("/Type /Pages"));
    let kids_start = pages.find("/Kids [").expect("kids array") + "/Kids [".len();
    let kids_end = pages[kids_start..].find(']').expect("kids array end") + kids_start;
    let kids = &pages[kids_start..kids_end];
    let ids: Vec<usize> = kids
        .split_whitespace()
        .filter_map(|token| {
            if token == "0" || token == "R" {
                None
            } else {
                token.parse().ok()
            }
        })
        .collect();
    let count_text = pages
        .split("/Count ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .expect("page count");
    let count: usize = count_text.parse().expect("numeric page count");
    assert_eq!(ids.len(), count);
    for id in &ids {
        let page = object_text(pdf, *id);
        assert!(page.contains("/Type /Page "), "page object {id}");
        assert!(page.contains("/MediaBox [0 0 "));
        assert!(page.contains("/Resources "));
        assert!(page.contains("/Contents "));
    }
    ids
}

fn page_content(pdf: &ParsedPdf, page_id: usize) -> String {
    let page = object_text(pdf, page_id);
    let contents = page
        .split("/Contents ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|value| value.parse::<usize>().ok())
        .expect("page content reference");
    let (_, data) = object_stream(pdf, contents);
    String::from_utf8(data).expect("content stream is ASCII")
}

fn all_content(pdf: &ParsedPdf) -> String {
    page_ids(pdf)
        .into_iter()
        .map(|id| page_content(pdf, id))
        .collect::<Vec<_>>()
        .join("\n")
}

fn find_named<'a>(document: &'a Document, name: &str) -> &'a Node {
    document
        .nodes()
        .find(|node| node.name.as_str() == name)
        .unwrap_or_else(|| panic!("node {name} exists"))
}

fn build_sample_document() -> Document {
    let mut document = Document::new(DocumentKind::Design);
    let page = document.default_page().unwrap();
    {
        let mut tx = document.transaction();

        let card = tx
            .create_node(Some(page), NodeKind::Rectangle, "Card")
            .unwrap();
        tx.set_transform(
            card,
            open_pencil_graph::Transform::new(10.0, 20.0, 100.0, 50.0),
        )
        .unwrap();
        tx.set_corner_radius(card, CornerRadii::uniform(8.0))
            .unwrap();
        tx.set_fills(
            card,
            vec![Paint {
                kind: PaintKind::Solid(Color::from_rgba8(255, 0, 0, 128)),
                opacity: 0.5,
                visible: true,
            }],
        )
        .unwrap();
        let mut stroke = Stroke::solid(Color::from_rgb8(0, 0, 255), 2.0);
        stroke.dash_pattern = vec![4.0, 2.0];
        stroke.cap = StrokeCap::Round;
        stroke.join = StrokeJoin::Round;
        tx.set_strokes(card, vec![stroke]).unwrap();

        let ellipse = tx
            .create_node(Some(page), NodeKind::Ellipse, "Gradient")
            .unwrap();
        tx.set_transform(
            ellipse,
            open_pencil_graph::Transform::new(130.0, 20.0, 80.0, 80.0),
        )
        .unwrap();
        tx.set_fills(
            ellipse,
            vec![Paint {
                kind: PaintKind::LinearGradient {
                    stops: vec![
                        GradientStop {
                            position: 0.0,
                            color: Color::from_rgb8(255, 0, 0),
                        },
                        GradientStop {
                            position: 0.5,
                            color: Color::from_rgb8(0, 255, 0),
                        },
                        GradientStop {
                            position: 1.0,
                            color: Color::new(0.0, 0.0, 1.0, 0.5),
                        },
                    ],
                    from: Point::new(0.0, 0.0),
                    to: Point::new(80.0, 0.0),
                },
                opacity: 0.9,
                visible: true,
            }],
        )
        .unwrap();

        let radial = tx
            .create_node(Some(page), NodeKind::Ellipse, "Radial")
            .unwrap();
        tx.set_transform(
            radial,
            open_pencil_graph::Transform::new(220.0, 20.0, 40.0, 40.0),
        )
        .unwrap();
        tx.set_fills(
            radial,
            vec![Paint {
                kind: PaintKind::RadialGradient {
                    stops: vec![
                        GradientStop {
                            position: 0.0,
                            color: Color::from_rgb8(255, 255, 0),
                        },
                        GradientStop {
                            position: 1.0,
                            color: Color::from_rgb8(255, 128, 0),
                        },
                    ],
                    center: Point::new(20.0, 20.0),
                    radius: 20.0,
                },
                opacity: 1.0,
                visible: true,
            }],
        )
        .unwrap();

        let line = tx.create_node(Some(page), NodeKind::Line, "Rule").unwrap();
        tx.set_transform(
            line,
            open_pencil_graph::Transform::new(10.0, 105.0, 100.0, 0.0),
        )
        .unwrap();
        tx.set_strokes(line, vec![Stroke::solid(Color::from_rgb8(0, 128, 0), 3.0)])
            .unwrap();

        let group = tx
            .create_node(Some(page), NodeKind::Group, "Clipped Group")
            .unwrap();
        tx.set_transform(
            group,
            open_pencil_graph::Transform::new(200.0, 10.0, 80.0, 80.0).with_rotation(15.0),
        )
        .unwrap();
        tx.set_opacity(group, 0.5).unwrap();
        tx.set_clip_content(group, true).unwrap();
        let polygon = tx
            .create_node(Some(group), NodeKind::Polygon, "Polygon")
            .unwrap();
        tx.set_transform(
            polygon,
            open_pencil_graph::Transform::new(5.0, 5.0, 30.0, 30.0),
        )
        .unwrap();
        tx.set_fills(polygon, vec![Paint::solid(Color::from_rgb8(0, 255, 0))])
            .unwrap();
        let star = tx.create_node(Some(group), NodeKind::Star, "Star").unwrap();
        tx.set_transform(
            star,
            open_pencil_graph::Transform::new(40.0, 40.0, 30.0, 30.0),
        )
        .unwrap();
        tx.set_fills(star, vec![Paint::solid(Color::from_rgb8(255, 255, 0))])
            .unwrap();

        let vector = tx
            .create_node(Some(page), NodeKind::Vector, "Triangle")
            .unwrap();
        tx.set_transform(
            vector,
            open_pencil_graph::Transform::new(10.0, 120.0, 50.0, 40.0),
        )
        .unwrap();
        tx.set_fills(vector, vec![Paint::solid(Color::from_rgb8(128, 0, 128))])
            .unwrap();
        tx.set_plugin_value(
            vector,
            "svg.path",
            DataValue::String(String::from("M 0 0 L 50 0 L 25 40 Z")),
        )
        .unwrap();
        tx.set_plugin_value(
            vector,
            "svg.fill_rule",
            DataValue::String(String::from("evenodd")),
        )
        .unwrap();

        let image = tx
            .create_node(Some(page), NodeKind::Rectangle, "Photo")
            .unwrap();
        tx.set_transform(
            image,
            open_pencil_graph::Transform::new(80.0, 120.0, 64.0, 48.0),
        )
        .unwrap();
        tx.set_fills(
            image,
            vec![Paint {
                kind: PaintKind::Image(ImagePaint {
                    image_ref: format!("data:image/png;base64,{RGBA_PNG_BASE64}").into(),
                    scale_mode: ImageScaleMode::Fill,
                    adjustments: ImageAdjustments::IDENTITY,
                }),
                opacity: 1.0,
                visible: true,
            }],
        )
        .unwrap();

        tx.commit().unwrap();
    }
    let (second_page, _) = document.create_page("Second").expect("second page created");
    {
        let mut tx = document.transaction();
        let rect = tx
            .create_node(Some(second_page), NodeKind::Rectangle, "Cover")
            .unwrap();
        tx.set_transform(
            rect,
            open_pencil_graph::Transform::new(0.0, 0.0, 200.0, 100.0),
        )
        .unwrap();
        tx.set_fills(rect, vec![Paint::solid(Color::from_rgb8(0, 64, 128))])
            .unwrap();
        tx.commit().unwrap();
    }
    document
}

fn add_text(
    document: &mut Document,
    page: open_pencil_graph::NodeId,
    name: &str,
    transform: open_pencil_graph::Transform,
    payload: TextPayload,
) {
    let mut tx = document.transaction();
    let text = tx.create_node(Some(page), NodeKind::Text, name).unwrap();
    tx.set_transform(text, transform).unwrap();
    tx.set_fills(text, vec![Paint::solid(Color::from_rgb8(17, 34, 51))])
        .unwrap();
    tx.set_text(text, payload).unwrap();
    tx.commit().unwrap();
}

fn parse_tounicode(pdf: &ParsedPdf) -> BTreeMap<u16, char> {
    let mut map = BTreeMap::new();
    let type0_id = pdf
        .objects
        .iter()
        .find_map(|(id, body)| {
            String::from_utf8_lossy(body)
                .contains("/Subtype /Type0")
                .then_some(*id)
        })
        .expect("Type0 font object");
    let type0 = object_text(pdf, type0_id);
    let tounicode_id: usize = type0
        .split("/ToUnicode ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|value| value.parse().ok())
        .expect("ToUnicode stream reference");
    let (_, data) = object_stream(pdf, tounicode_id);
    let cmap = String::from_utf8(data).expect("CMap is ASCII");
    let mut inside = false;
    for line in cmap.lines() {
        let trimmed = line.trim();
        if trimmed.ends_with("beginbfchar") {
            inside = true;
            continue;
        }
        if trimmed.ends_with("endbfchar") {
            inside = false;
            continue;
        }
        if !inside {
            continue;
        }
        let cleaned = trimmed.replace(['<', '>'], " ");
        let parts: Vec<&str> = cleaned.split_whitespace().collect();
        if parts.len() != 2 {
            continue;
        }
        let gid = u16::from_str_radix(parts[0], 16).expect("gid hex");
        let units = decode_utf16_hex(parts[1]);
        if let Some(character) = units.chars().next() {
            map.insert(gid, character);
        }
    }
    map
}

fn decode_utf16_hex(hex: &str) -> String {
    let mut units = Vec::new();
    let mut index = 0;
    while index + 4 <= hex.len() {
        let value = u16::from_str_radix(&hex[index..index + 4], 16).expect("utf16 hex");
        units.push(value);
        index += 4;
    }
    String::from_utf16(&units).expect("valid utf16")
}

fn text_runs(content: &str) -> Vec<(String, String)> {
    let mut runs = Vec::new();
    let mut current_font = String::new();
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix('/')
            && let Some(name) = rest.split_whitespace().next()
            && line.ends_with(" Tf")
        {
            current_font = name.to_owned();
        }
        if let Some(rest) = line.strip_prefix('<')
            && let Some(hex) = rest.strip_suffix("> Tj")
        {
            runs.push((current_font.clone(), hex.to_owned()));
        }
    }
    runs
}

fn decode_base14_hex(hex: &str) -> String {
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .filter_map(|index| u8::from_str_radix(&hex[index..index + 2], 16).ok())
        .collect();
    String::from_utf8(bytes).expect("base14 text is ASCII")
}

fn decode_embedded_hex(hex: &str, cmap: &BTreeMap<u16, char>) -> String {
    let mut output = String::new();
    let mut index = 0;
    while index + 4 <= hex.len() {
        let gid = u16::from_str_radix(&hex[index..index + 4], 16).expect("gid hex");
        if let Some(character) = cmap.get(&gid) {
            output.push(*character);
        }
        index += 4;
    }
    output
}

#[test]
fn exports_valid_deterministic_pdf_with_xref_trailer_and_pages() {
    let document = build_sample_document();
    let options = PdfExportOptions::default();
    let bytes = export_pdf(&document, &options).expect("PDF exports");
    let again = export_pdf(&document, &options).expect("PDF exports deterministically");
    assert_eq!(bytes, again);
    let pdf = parse_pdf(&bytes);
    assert_eq!(page_ids(&pdf).len(), 2);
    assert!(pdf.trailer.contains("/Root 1 0 R"));
    assert!(pdf.xref_offset > 0);
    let info = pdf
        .objects
        .values()
        .map(|body| String::from_utf8_lossy(body))
        .find(|body| body.contains("/Producer (OpenPencil)"))
        .expect("info dictionary");
    assert!(info.contains("/CreationDate (D:20240101000000Z)"));
    assert!(info.contains("/Title (Untitled)"));

    let pages = object_text(&pdf, 2);
    assert!(pages.contains("/Type /Pages"));
    assert!(pages.contains("/Count 2"));
    let fonts: Vec<String> = pdf
        .objects
        .values()
        .map(|body| String::from_utf8_lossy(body).to_string())
        .filter(|body| body.contains("/Type /Font"))
        .collect();
    for base in [
        "Helvetica",
        "Times-Roman",
        "Courier",
        "Helvetica-BoldOblique",
        "Times-Italic",
        "Courier-Bold",
    ] {
        assert!(
            fonts
                .iter()
                .any(|font| font.contains(&format!("/BaseFont /{base}"))
                    && font.contains("/WinAnsiEncoding")),
            "base14 font {base} with WinAnsiEncoding is present"
        );
    }
}

#[test]
fn supports_page_selectors_and_multiple_page_media_boxes() {
    let document = build_sample_document();
    let pdf = parse_pdf(&export_pdf(&document, &PdfExportOptions::default()).unwrap());
    let ids = page_ids(&pdf);
    assert_eq!(ids.len(), 2);
    let first = object_text(&pdf, ids[0]);
    let second = object_text(&pdf, ids[1]);
    assert!(second.contains("/MediaBox [0 0 200 100]"));
    assert!(first.contains("/MediaBox [0 0 "));
    assert!(!first.contains("/MediaBox [0 0 200 100]"));

    let second_page = document.pages()[1];
    let selected = export_pdf(
        &document,
        &PdfExportOptions {
            page: Some(PdfPageSelector::Index(1)),
            ..PdfExportOptions::default()
        },
    )
    .unwrap();
    let pdf = parse_pdf(&selected);
    assert_eq!(page_ids(&pdf).len(), 1);
    assert!(object_text(&pdf, page_ids(&pdf)[0]).contains("/MediaBox [0 0 200 100]"));

    let by_name = export_pdf(
        &document,
        &PdfExportOptions {
            page: Some(PdfPageSelector::Name(String::from("Second"))),
            ..PdfExportOptions::default()
        },
    )
    .unwrap();
    let pdf = parse_pdf(&by_name);
    assert_eq!(page_ids(&pdf).len(), 1);
    assert!(all_content(&pdf).contains("0 0.25098 0.50196 rg") || all_content(&pdf).contains("rg"));

    let by_id = export_pdf(
        &document,
        &PdfExportOptions {
            page: Some(PdfPageSelector::Id(second_page)),
            ..PdfExportOptions::default()
        },
    )
    .unwrap();
    let pdf = parse_pdf(&by_id);
    assert_eq!(page_ids(&pdf).len(), 1);

    let listed = export_pdf(
        &document,
        &PdfExportOptions {
            pages: Some(vec![PdfPageSelector::Index(1), PdfPageSelector::Index(0)]),
            ..PdfExportOptions::default()
        },
    )
    .unwrap();
    let pdf = parse_pdf(&listed);
    let ids = page_ids(&pdf);
    assert_eq!(ids.len(), 2);
    assert!(object_text(&pdf, ids[0]).contains("/MediaBox [0 0 200 100]"));

    for selector in [
        PdfPageSelector::Index(5),
        PdfPageSelector::Name(String::from("Missing")),
        PdfPageSelector::Id(open_pencil_graph::NodeId::new(99, 0)),
    ] {
        assert!(matches!(
            export_pdf(
                &document,
                &PdfExportOptions {
                    page: Some(selector),
                    ..PdfExportOptions::default()
                }
            ),
            Err(IoError::InvalidPdf(_))
        ));
    }
}

#[test]
fn renders_shapes_strokes_opacity_clip_gradients_and_paths() {
    let document = build_sample_document();
    let bytes = export_pdf(&document, &PdfExportOptions::default()).unwrap();
    let pdf = parse_pdf(&bytes);
    let content = all_content(&pdf);
    let resources = pdf
        .objects
        .values()
        .map(|body| String::from_utf8_lossy(body).to_string())
        .find(|body| body.contains("/ProcSet"))
        .expect("resources dictionary");
    assert!(resources.contains("/ExtGState <<"));
    assert!(resources.contains("/Shading <<"));
    assert!(resources.contains("/XObject <<"));
    assert!(content.contains(" rg"));
    assert!(content.contains(" RG"));
    assert!(content.contains("1 0 0 -1 "));
    assert!(content.contains("W n"));
    assert!(content.contains("[4 2] 0 d"));
    assert!(content.contains("1 J"));
    assert!(content.contains("1 j"));
    assert!(content.contains("\nf\n"));
    assert!(content.contains("\nS\n"));
    assert!(content.contains("f*\n"));
    assert!(content.contains(" sh\n"));
    assert!(content.contains(" cm\n"));
    assert!(
        pdf.objects
            .values()
            .any(|body| String::from_utf8_lossy(body).contains("/ExtGState /ca"))
    );
    let shading_types: Vec<String> = pdf
        .objects
        .values()
        .map(|body| String::from_utf8_lossy(body).to_string())
        .filter(|body| body.contains("/ShadingType"))
        .collect();
    assert!(
        shading_types
            .iter()
            .any(|body| body.contains("/ShadingType 2"))
    );
    assert!(
        shading_types
            .iter()
            .any(|body| body.contains("/ShadingType 3"))
    );
    assert!(
        pdf.objects
            .values()
            .any(|body| String::from_utf8_lossy(body).contains("/FunctionType 3"))
    );
}

#[test]
fn renders_ascii_text_with_base14_and_wrapping_alignment() {
    let mut document = Document::new(DocumentKind::Design);
    let page = document.default_page().unwrap();
    add_text(
        &mut document,
        page,
        "Heading",
        open_pencil_graph::Transform::new(20.0, 20.0, 220.0, 80.0),
        TextPayload {
            content: Arc::from("Hello PDF wrapping world"),
            font_family: "Inter".into(),
            font_size: 20.0,
            font_weight: 700,
            line_height: Some(26.0),
            align: TextAlign::Center,
            vertical_align: VerticalAlign::Center,
            ..TextPayload::default()
        },
    );
    add_text(
        &mut document,
        page,
        "Serif",
        open_pencil_graph::Transform::new(20.0, 120.0, 220.0, 40.0),
        TextPayload {
            content: Arc::from("Times"),
            font_family: "Times New Roman".into(),
            font_size: 16.0,
            ..TextPayload::default()
        },
    );
    add_text(
        &mut document,
        page,
        "Mono",
        open_pencil_graph::Transform::new(20.0, 170.0, 220.0, 40.0),
        TextPayload {
            content: Arc::from("Courier"),
            font_family: "JetBrains Mono".into(),
            font_size: 16.0,
            italic: true,
            ..TextPayload::default()
        },
    );
    let bytes = export_pdf(&document, &PdfExportOptions::default()).unwrap();
    let pdf = parse_pdf(&bytes);
    let content = all_content(&pdf);
    let runs = text_runs(&content);
    let f2: Vec<String> = runs
        .iter()
        .filter(|(font, _)| font == "F2")
        .map(|(_, hex)| decode_base14_hex(hex))
        .collect();
    assert!(f2.len() >= 2, "wrapped text produces multiple lines");
    let joined = f2.join(" ");
    assert!(joined.contains("Hello PDF"));
    assert!(joined.contains("wrapping"));
    assert!(joined.contains("world"));
    assert!(
        runs.iter()
            .any(|(font, hex)| font == "F5" && decode_base14_hex(hex) == "Times")
    );
    assert!(
        runs.iter()
            .any(|(font, hex)| font == "F11" && decode_base14_hex(hex) == "Courier")
    );
    assert!(content.contains("26 Tf") || content.contains("20 Tf"));
    let center_lines: Vec<&str> = content
        .lines()
        .filter(|line| line.contains(" Tm") && line.starts_with("1 0 0 -1 "))
        .collect();
    assert!(center_lines.len() >= 2);
    assert!(center_lines.iter().any(|line| {
        let x: f64 = line
            .split_whitespace()
            .nth(4)
            .and_then(|value| value.parse().ok())
            .unwrap_or(0.0);
        x > 0.0
    }));
}

#[test]
fn renders_cyrillic_text_with_embedded_identity_h_font() {
    let mut document = Document::new(DocumentKind::Design);
    let page = document.default_page().unwrap();
    add_text(
        &mut document,
        page,
        "Cyrillic",
        open_pencil_graph::Transform::new(10.0, 10.0, 260.0, 60.0),
        TextPayload {
            content: Arc::from("Привет, мир!"),
            font_family: "Inter".into(),
            font_size: 18.0,
            ..TextPayload::default()
        },
    );
    let bytes = export_pdf(&document, &PdfExportOptions::default()).unwrap();
    let pdf = parse_pdf(&bytes);
    let type0 = pdf
        .objects
        .values()
        .map(|body| String::from_utf8_lossy(body).to_string())
        .find(|body| body.contains("/Subtype /Type0"))
        .expect("Type0 font exists");
    assert!(type0.contains("/Encoding /Identity-H"));
    assert!(type0.contains("/ToUnicode"));
    assert!(type0.contains("/DescendantFonts"));
    let cid = object_text(
        &pdf,
        pdf.objects
            .iter()
            .find_map(|(id, body)| {
                String::from_utf8_lossy(body)
                    .contains("/Subtype /CIDFontType2")
                    .then_some(*id)
            })
            .expect("CID font"),
    );
    assert!(cid.contains("/CIDToGIDMap /Identity"));
    assert!(cid.contains("/W ["));
    assert!(
        pdf.objects
            .values()
            .any(|body| { String::from_utf8_lossy(body).contains("/FontFile2") })
    );
    let cmap = parse_tounicode(&pdf);
    let content = all_content(&pdf);
    let runs = text_runs(&content);
    let decoded: String = runs
        .iter()
        .filter(|(font, _)| font == "F13")
        .map(|(_, hex)| decode_embedded_hex(hex, &cmap))
        .collect();
    assert_eq!(decoded, "Привет, мир!");
}

#[test]
fn embeds_images_as_xobjects_with_alpha_smask() {
    let document = build_sample_document();
    let bytes = export_pdf(&document, &PdfExportOptions::default()).unwrap();
    let pdf = parse_pdf(&bytes);
    let image_entries: Vec<(usize, String)> = pdf
        .objects
        .iter()
        .map(|(id, body)| (*id, String::from_utf8_lossy(body).to_string()))
        .filter(|(_, body)| body.contains("/Subtype /Image"))
        .collect();
    assert!(image_entries.len() >= 2, "color image and its SMask exist");
    let color = image_entries
        .iter()
        .find(|(_, body)| {
            body.contains("/ColorSpace /DeviceRGB")
                && body.contains("/Width 2")
                && body.contains("/Height 2")
                && body.contains("/SMask")
        })
        .expect("RGB image with SMask");
    let (_, rgb) = object_stream(&pdf, color.0);
    assert_eq!(rgb, vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
    let mask = image_entries
        .iter()
        .find(|(_, body)| body.contains("/ColorSpace /DeviceGray"))
        .expect("alpha mask image");
    let (_, alpha) = object_stream(&pdf, mask.0);
    assert_eq!(alpha, vec![255, 128, 255, 0]);
    let content = all_content(&pdf);
    assert!(content.contains("/Im1 Do"));
    assert!(content.contains("W n"));

    let mut unresolved = Document::new(DocumentKind::Design);
    let page = unresolved.default_page().unwrap();
    {
        let mut tx = unresolved.transaction();
        let rect = tx
            .create_node(Some(page), NodeKind::Rectangle, "Broken photo")
            .unwrap();
        tx.set_transform(
            rect,
            open_pencil_graph::Transform::new(0.0, 0.0, 10.0, 10.0),
        )
        .unwrap();
        tx.set_fills(
            rect,
            vec![Paint {
                kind: PaintKind::Image(ImagePaint {
                    image_ref: "a3f6c8d5e7b91234567890abcdef1234567890abcdef1234567890abcdef0011"
                        .into(),
                    scale_mode: ImageScaleMode::Fill,
                    adjustments: ImageAdjustments::IDENTITY,
                }),
                opacity: 1.0,
                visible: true,
            }],
        )
        .unwrap();
        tx.commit().unwrap();
    }
    assert!(export_pdf(&unresolved, &PdfExportOptions::default()).is_ok());
}

#[test]
fn empty_document_exports_one_blank_page() {
    let document = Document::new(DocumentKind::Design);
    let bytes = export_pdf(&document, &PdfExportOptions::default()).unwrap();
    let pdf = parse_pdf(&bytes);
    let ids = page_ids(&pdf);
    assert_eq!(ids.len(), 1);
    assert!(object_text(&pdf, ids[0]).contains("/MediaBox [0 0 640 480]"));
    let content = all_content(&pdf);
    assert!(content.contains("1 0 0 -1 0 480 cm"));
    assert!(!content.contains(" Tj"));
}

#[test]
fn compressed_content_streams_use_flate_decode() {
    let mut document = Document::new(DocumentKind::Design);
    let page = document.default_page().unwrap();
    add_text(
        &mut document,
        page,
        "Text",
        open_pencil_graph::Transform::new(10.0, 10.0, 200.0, 30.0),
        TextPayload {
            content: Arc::from("Compressed PDF content"),
            font_size: 14.0,
            ..TextPayload::default()
        },
    );
    let bytes = export_pdf(
        &document,
        &PdfExportOptions {
            compress: true,
            ..PdfExportOptions::default()
        },
    )
    .unwrap();
    let pdf = parse_pdf(&bytes);
    let page_id = page_ids(&pdf)[0];
    let page_text = object_text(&pdf, page_id);
    let content_id: usize = page_text
        .split("/Contents ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|value| value.parse().ok())
        .expect("content id");
    let (dictionary, decoded) = object_stream(&pdf, content_id);
    assert!(dictionary.contains("/Filter /FlateDecode"));
    let content = String::from_utf8(decoded).expect("ASCII content");
    assert!(content.contains("Tj"));
    let runs = text_runs(&content);
    assert!(
        runs.iter()
            .any(|(font, hex)| font == "F1" && decode_base14_hex(hex) == "Compressed PDF content")
    );
}

#[test]
fn enforces_limits_and_rejects_invalid_requests() {
    let document = build_sample_document();
    let page_limits = IoLimits {
        max_pages: 1,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_pdf_with_limits(&document, &PdfExportOptions::default(), &page_limits),
        Err(IoError::LimitExceeded { kind: "pages", .. })
    ));
    let pixel_limits = IoLimits {
        max_pixels: 100,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_pdf_with_limits(&document, &PdfExportOptions::default(), &pixel_limits),
        Err(IoError::LimitExceeded { kind: "pixels", .. })
    ));
    let node_limits = IoLimits {
        max_nodes: 2,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_pdf_with_limits(&document, &PdfExportOptions::default(), &node_limits),
        Err(IoError::LimitExceeded { kind: "nodes", .. })
    ));
    let depth_limits = IoLimits {
        max_depth: 1,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_pdf_with_limits(&document, &PdfExportOptions::default(), &depth_limits),
        Err(IoError::LimitExceeded { kind: "depth", .. })
    ));
    let output_limits = IoLimits {
        max_output_bytes: 64,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_pdf_with_limits(&document, &PdfExportOptions::default(), &output_limits),
        Err(IoError::OutputTooLarge { .. })
    ));
    let asset_limits = IoLimits {
        max_asset_bytes: 16,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_pdf_with_limits(&document, &PdfExportOptions::default(), &asset_limits),
        Err(IoError::LimitExceeded {
            kind: "asset bytes",
            ..
        })
    ));
    let small_bounds = PdfExportOptions {
        bounds: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
        ..PdfExportOptions::default()
    };
    let bounds_pixel_limits = IoLimits {
        max_pixels: 50,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_pdf_with_limits(&document, &small_bounds, &bounds_pixel_limits),
        Err(IoError::LimitExceeded { kind: "pixels", .. })
    ));
    assert!(matches!(
        export_pdf(
            &document,
            &PdfExportOptions {
                padding: -1.0,
                ..PdfExportOptions::default()
            }
        ),
        Err(IoError::InvalidPdf(_))
    ));
    assert!(matches!(
        export_pdf(
            &document,
            &PdfExportOptions {
                bounds: Some(Rect::new(0.0, 0.0, 0.0, 10.0)),
                ..PdfExportOptions::default()
            }
        ),
        Err(IoError::InvalidPdf(_))
    ));
    assert!(matches!(
        export_pdf(
            &document,
            &PdfExportOptions {
                background: Some(Color::new(f32::NAN, 0.0, 0.0, 1.0)),
                ..PdfExportOptions::default()
            }
        ),
        Err(IoError::InvalidPdf(_))
    ));
}

#[test]
fn writes_pdf_through_format_registry_and_rejects_pdf_import() {
    let mut document = Document::new(DocumentKind::Design);
    let page = document.default_page().unwrap();
    let mut tx = document.transaction();
    let rect = tx
        .create_node(Some(page), NodeKind::Rectangle, "Rectangle")
        .unwrap();
    tx.set_transform(
        rect,
        open_pencil_graph::Transform::new(0.0, 0.0, 50.0, 50.0),
    )
    .unwrap();
    tx.set_fills(rect, vec![Paint::solid(Color::from_rgb8(10, 20, 30))])
        .unwrap();
    tx.commit().unwrap();

    assert_eq!(DocumentFormat::Pdf.extension(), "pdf");
    assert_eq!(
        DocumentFormat::from_extension("PDF"),
        Some(DocumentFormat::Pdf)
    );
    assert_eq!(
        DocumentFormat::from_path("export/file.pdf"),
        Some(DocumentFormat::Pdf)
    );
    assert!(DocumentFormat::Pdf.is_supported());
    let bytes = write_document_as(&document, DocumentFormat::Pdf).unwrap();
    assert!(bytes.starts_with(b"%PDF-1.7"));
    assert_eq!(DocumentFormat::detect(&bytes), DocumentFormat::Pdf);
    assert!(matches!(
        read_document(&bytes),
        Err(IoError::UnsupportedFormat(DocumentFormat::Pdf))
    ));
    assert!(find_named(&document, "Rectangle").visible);
}
