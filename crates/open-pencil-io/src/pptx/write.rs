use std::collections::BTreeMap;
use std::io::Cursor;

use open_pencil_graph::{
    Color, Document, GradientStop, ImagePaint, Node, NodeId, NodeKind, Paint, PaintKind, Rect,
    Stroke, StrokeCap, StrokeJoin, TextAlign, TextPayload, VerticalAlign,
};

use super::package::{MediaPart, SlidePart, write_package};
use super::xml::{
    alpha_percent, color_hex, escape_attr, escape_text, hundredths_of_point, px_to_emu,
    rotation_value,
};
use crate::{IoError, IoLimits};

const DEFAULT_SLIDE_WIDTH: f32 = 1280.0;
const DEFAULT_SLIDE_HEIGHT: f32 = 720.0;

pub(super) fn export(document: &Document, limits: &IoLimits) -> Result<Vec<u8>, IoError> {
    document.validate()?;
    let page_count = u64::try_from(document.pages().len()).unwrap_or(u64::MAX);
    let page_limit = u64::try_from(limits.max_pages).unwrap_or(u64::MAX);
    if page_count > page_limit {
        return Err(IoError::LimitExceeded {
            kind: "pages",
            limit: page_limit,
            actual: page_count,
        });
    }
    let title = if document.name().is_empty() {
        String::from("OpenPencil")
    } else {
        document.name().to_owned()
    };
    let title_bytes = u64::try_from(title.len()).unwrap_or(u64::MAX);
    let string_limit = u64::try_from(limits.max_string_bytes).unwrap_or(u64::MAX);
    if title_bytes > string_limit {
        return Err(IoError::LimitExceeded {
            kind: "string bytes",
            limit: string_limit,
            actual: title_bytes,
        });
    }
    let mut bounds_by_page: BTreeMap<NodeId, Rect> = BTreeMap::new();
    let mut slide_width = 0.0_f32;
    let mut slide_height = 0.0_f32;
    for page in document.pages() {
        let bounds = page_bounds(document, *page);
        slide_width = slide_width.max(bounds.width);
        slide_height = slide_height.max(bounds.height);
        bounds_by_page.insert(*page, bounds);
    }
    if slide_width <= 0.0 {
        slide_width = DEFAULT_SLIDE_WIDTH;
    }
    if slide_height <= 0.0 {
        slide_height = DEFAULT_SLIDE_HEIGHT;
    }
    let mut package = Package::new(document, limits);
    let mut slides = Vec::with_capacity(document.pages().len());
    for page in document.pages() {
        let bounds = bounds_by_page
            .get(page)
            .copied()
            .unwrap_or_else(|| Rect::new(0.0, 0.0, slide_width, slide_height));
        let slide = package.render_slide(*page, bounds)?;
        slides.push(slide);
    }
    let media = std::mem::take(&mut package.media);
    write_package(&title, slide_width, slide_height, &slides, &media, limits)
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
    let bounds = union.unwrap_or(Rect::new(
        0.0,
        0.0,
        DEFAULT_SLIDE_WIDTH,
        DEFAULT_SLIDE_HEIGHT,
    ));
    if bounds.width > 0.0 && bounds.height > 0.0 {
        bounds
    } else {
        Rect::new(
            bounds.x,
            bounds.y,
            bounds.width.max(1.0),
            bounds.height.max(1.0),
        )
    }
}

struct Package<'a> {
    document: &'a Document,
    limits: &'a IoLimits,
    media: Vec<MediaPart>,
    media_index: BTreeMap<String, usize>,
    total_asset_bytes: u64,
    visited: usize,
}

impl<'a> Package<'a> {
    fn new(document: &'a Document, limits: &'a IoLimits) -> Self {
        Self {
            document,
            limits,
            media: Vec::new(),
            media_index: BTreeMap::new(),
            total_asset_bytes: 0,
            visited: 0,
        }
    }

    fn register_image(&mut self, reference: &str) -> Result<Option<usize>, IoError> {
        if let Some(index) = self.media_index.get(reference) {
            return Ok(Some(*index));
        }
        let decoded = match crate::pdf::image::decode_image_reference(reference, self.limits) {
            Ok(Some(decoded)) => decoded,
            Ok(None) => return Ok(None),
            Err(IoError::LimitExceeded {
                kind,
                limit,
                actual,
            }) => {
                return Err(IoError::LimitExceeded {
                    kind,
                    limit,
                    actual,
                });
            }
            Err(_) => return Err(IoError::InvalidPptx("invalid image paint reference")),
        };
        let rgba = image::RgbaImage::from_raw(decoded.width, decoded.height, decoded.pixels)
            .ok_or(IoError::InvalidPptx(
                "image dimensions do not match pixel data",
            ))?;
        let mut cursor = Cursor::new(Vec::new());
        rgba.write_to(&mut cursor, image::ImageFormat::Png)
            .map_err(|_| IoError::InvalidPptx("could not encode image asset"))?;
        let bytes = cursor.into_inner();
        let asset_bytes = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let asset_limit = u64::try_from(self.limits.max_asset_bytes).unwrap_or(u64::MAX);
        if asset_bytes > asset_limit {
            return Err(IoError::LimitExceeded {
                kind: "asset bytes",
                limit: asset_limit,
                actual: asset_bytes,
            });
        }
        let count = u64::try_from(self.media.len().saturating_add(1)).unwrap_or(u64::MAX);
        let count_limit = u64::try_from(self.limits.max_assets).unwrap_or(u64::MAX);
        if count > count_limit {
            return Err(IoError::LimitExceeded {
                kind: "assets",
                limit: count_limit,
                actual: count,
            });
        }
        self.total_asset_bytes = self.total_asset_bytes.saturating_add(asset_bytes);
        if self.total_asset_bytes > self.limits.max_total_assets_bytes {
            return Err(IoError::LimitExceeded {
                kind: "asset bytes",
                limit: self.limits.max_total_assets_bytes,
                actual: self.total_asset_bytes,
            });
        }
        let number = self.media.len().saturating_add(1);
        let name = format!("ppt/media/image{number}.png");
        let index = self.media.len();
        self.media.push(MediaPart { name, bytes });
        self.media_index.insert(reference.to_owned(), index);
        Ok(Some(index))
    }

    fn render_slide(&mut self, page: NodeId, bounds: Rect) -> Result<SlidePart, IoError> {
        let page_node = self
            .document
            .get(page)
            .ok_or(IoError::InvalidPptx("document page is missing"))?;
        let mut renderer = SlideRenderer {
            package: self,
            xml: String::new(),
            relationships: Vec::new(),
            next_shape: 2,
            next_rel: 2,
            bounds,
        };
        renderer.render(page_node)
    }
}

struct SlideRenderer<'a, 'b> {
    package: &'b mut Package<'a>,
    xml: String,
    relationships: Vec<(String, String)>,
    next_shape: u32,
    next_rel: u32,
    bounds: Rect,
}

impl SlideRenderer<'_, '_> {
    fn render(&mut self, page: &Node) -> Result<SlidePart, IoError> {
        self.xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<p:sld xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"><p:cSld>");
        if let Some(background) = background_xml(page)? {
            self.xml.push_str("<p:bg><p:bgPr>");
            self.xml.push_str(&background);
            self.xml.push_str("<a:effectLst/></p:bgPr></p:bg>");
        }
        self.xml.push_str("<p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>");
        let children: Vec<NodeId> = page.children.clone();
        for child in children {
            self.render_node(child, 1)?;
        }
        self.xml.push_str(
            "</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>",
        );
        Ok(SlidePart {
            xml: self.xml.clone(),
            relationships: self.relationships.clone(),
        })
    }

    fn render_node(&mut self, id: NodeId, depth: usize) -> Result<(), IoError> {
        let limits = self.package.limits;
        if depth > limits.max_depth {
            return Err(IoError::LimitExceeded {
                kind: "depth",
                limit: u64::try_from(limits.max_depth).unwrap_or(u64::MAX),
                actual: u64::try_from(depth).unwrap_or(u64::MAX),
            });
        }
        let Some(node) = self.package.document.get(id) else {
            return Ok(());
        };
        if !node.visible {
            return Ok(());
        }
        self.package.visited = self.package.visited.saturating_add(1);
        let visited = u64::try_from(self.package.visited).unwrap_or(u64::MAX);
        if visited > u64::try_from(limits.max_nodes).unwrap_or(u64::MAX) {
            return Err(IoError::LimitExceeded {
                kind: "nodes",
                limit: u64::try_from(limits.max_nodes).unwrap_or(u64::MAX),
                actual: visited,
            });
        }
        let name_bytes = node.name.len();
        if name_bytes > limits.max_string_bytes {
            return Err(IoError::LimitExceeded {
                kind: "string bytes",
                limit: u64::try_from(limits.max_string_bytes).unwrap_or(u64::MAX),
                actual: u64::try_from(name_bytes).unwrap_or(u64::MAX),
            });
        }
        let connection = self
            .package
            .document
            .absolute_transform(id)
            .unwrap_or(node.transform);
        let x = connection.x - self.bounds.x;
        let y = connection.y - self.bounds.y;
        let rotation = connection.rotation;
        let text_payload = node.text.as_deref();
        match node.kind {
            NodeKind::Text => {
                if let Some(payload) = text_payload {
                    self.render_text(node, payload, x, y, rotation)?;
                } else {
                    self.render_shape(node, x, y, rotation, "rect")?;
                }
            }
            NodeKind::Rectangle
            | NodeKind::Ellipse
            | NodeKind::Line
            | NodeKind::Polygon
            | NodeKind::Star
            | NodeKind::Vector
            | NodeKind::Connector => {
                if let Some(payload) = text_payload {
                    self.render_text(node, payload, x, y, rotation)?;
                }
                if node.kind == NodeKind::Line || !node.fills.is_empty() || !node.strokes.is_empty()
                {
                    self.render_shape(node, x, y, rotation, shape_preset(node))?;
                }
            }
            NodeKind::Sticky | NodeKind::ShapeWithText | NodeKind::Spec => {
                if !node.fills.is_empty() || !node.strokes.is_empty() {
                    self.render_shape(node, x, y, rotation, shape_preset(node))?;
                }
                if let Some(payload) = text_payload {
                    self.render_text(node, payload, x, y, rotation)?;
                }
            }
            _ => {
                if !node.fills.is_empty() || !node.strokes.is_empty() {
                    self.render_shape(node, x, y, rotation, "rect")?;
                }
            }
        }
        let children: Vec<NodeId> = node.children.clone();
        for child in children {
            self.render_node(child, depth.saturating_add(1))?;
        }
        Ok(())
    }

    fn allocate_shape(&mut self) -> u32 {
        let id = self.next_shape;
        self.next_shape = self.next_shape.saturating_add(1);
        id
    }

    fn render_shape(
        &mut self,
        node: &Node,
        x: f32,
        y: f32,
        rotation: f32,
        preset: &str,
    ) -> Result<(), IoError> {
        if let Some(image) = first_image_paint(node) {
            return self.render_picture(node, image, x, y, rotation);
        }
        let fill = first_fill(node)
            .map(|paint| paint_fill_xml(paint, node.opacity))
            .transpose()?
            .unwrap_or_else(|| String::from("<a:noFill/>"));
        let line = stroke_xml(node)?;
        let shape_id = self.allocate_shape();
        let transform = transform_xml(x, y, node.transform.width, node.transform.height, rotation);
        self.xml.push_str("<p:sp><p:nvSpPr><p:cNvPr id=\"");
        self.xml.push_str(&shape_id.to_string());
        self.xml.push_str("\" name=\"");
        self.xml.push_str(&escape_attr(node.name.as_str()));
        self.xml
            .push_str("\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr>");
        self.xml.push_str(&transform);
        self.xml.push_str("<a:prstGeom prst=\"");
        self.xml.push_str(preset);
        self.xml.push_str("\"><a:avLst/></a:prstGeom>");
        self.xml.push_str(&fill);
        self.xml.push_str(&line);
        self.xml.push_str("</p:spPr></p:sp>");
        Ok(())
    }

    fn render_picture(
        &mut self,
        node: &Node,
        image: &ImagePaint,
        x: f32,
        y: f32,
        rotation: f32,
    ) -> Result<(), IoError> {
        let Some(media_index) = self.package.register_image(image.image_ref.as_str())? else {
            return Ok(());
        };
        let relationship_id = format!("rId{}", self.next_rel);
        self.next_rel = self.next_rel.saturating_add(1);
        self.relationships.push((
            relationship_id.clone(),
            format!("../media/image{}.png", media_index.saturating_add(1)),
        ));
        let shape_id = self.allocate_shape();
        let transform = transform_xml(x, y, node.transform.width, node.transform.height, rotation);
        let line = stroke_xml(node)?;
        self.xml.push_str("<p:pic><p:nvPicPr><p:cNvPr id=\"");
        self.xml.push_str(&shape_id.to_string());
        self.xml.push_str("\" name=\"");
        self.xml.push_str(&escape_attr(node.name.as_str()));
        self.xml.push_str("\"/><p:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"");
        self.xml.push_str(&relationship_id);
        self.xml
            .push_str("\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>");
        self.xml.push_str(&transform);
        self.xml
            .push_str("<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>");
        self.xml.push_str(&line);
        self.xml.push_str("</p:spPr></p:pic>");
        Ok(())
    }

    fn render_text(
        &mut self,
        node: &Node,
        payload: &TextPayload,
        x: f32,
        y: f32,
        rotation: f32,
    ) -> Result<(), IoError> {
        let limits = self.package.limits;
        let content_len = payload.content.len();
        if content_len > limits.max_string_bytes {
            return Err(IoError::LimitExceeded {
                kind: "string bytes",
                limit: u64::try_from(limits.max_string_bytes).unwrap_or(u64::MAX),
                actual: u64::try_from(content_len).unwrap_or(u64::MAX),
            });
        }
        if payload.font_family.len() > limits.max_string_bytes {
            return Err(IoError::LimitExceeded {
                kind: "string bytes",
                limit: u64::try_from(limits.max_string_bytes).unwrap_or(u64::MAX),
                actual: u64::try_from(payload.font_family.len()).unwrap_or(u64::MAX),
            });
        }
        let (color, fill_opacity) = first_fill(node)
            .and_then(paint_color)
            .map(|(color, opacity)| (color, opacity * node.opacity))
            .unwrap_or((Color::BLACK, node.opacity));
        let shape_id = self.allocate_shape();
        let transform = transform_xml(x, y, node.transform.width, node.transform.height, rotation);
        let anchor = match payload.vertical_align {
            VerticalAlign::Top => "t",
            VerticalAlign::Center => "ctr",
            VerticalAlign::Bottom => "b",
        };
        let alignment = match payload.align {
            TextAlign::Left => "l",
            TextAlign::Center => "ctr",
            TextAlign::Right => "r",
            TextAlign::Justified => "just",
        };
        let wrap = if payload.wrap == open_pencil_graph::TextWrap::NoWrap {
            "none"
        } else {
            "square"
        };
        let size = hundredths_of_point(payload.font_size).clamp(100, 400_000);
        let spacing = hundredths_of_point(payload.letter_spacing);
        let bold = if payload.font_weight >= 600 { "1" } else { "0" };
        let italic = if payload.italic { "1" } else { "0" };
        let font = escape_attr(payload.font_family.as_str());
        self.xml.push_str("<p:sp><p:nvSpPr><p:cNvPr id=\"");
        self.xml.push_str(&shape_id.to_string());
        self.xml.push_str("\" name=\"");
        self.xml.push_str(&escape_attr(node.name.as_str()));
        self.xml
            .push_str("\"/><p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr><p:spPr>");
        self.xml.push_str(&transform);
        self.xml.push_str("<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/></p:spPr><p:txBody><a:bodyPr wrap=\"");
        self.xml.push_str(wrap);
        self.xml
            .push_str("\" lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\" anchor=\"");
        self.xml.push_str(anchor);
        self.xml.push_str("\"/><a:lstStyle/><a:p><a:pPr algn=\"");
        self.xml.push_str(alignment);
        self.xml.push_str("\"/><a:r><a:rPr lang=\"en-US\" sz=\"");
        self.xml.push_str(&size.to_string());
        self.xml.push_str("\" b=\"");
        self.xml.push_str(bold);
        self.xml.push_str("\" i=\"");
        self.xml.push_str(italic);
        self.xml.push_str("\" spc=\"");
        self.xml.push_str(&spacing.to_string());
        self.xml.push_str("\">");
        self.xml
            .push_str(&solid_fill_xml(color, color.a * fill_opacity));
        self.xml.push_str("<a:latin typeface=\"");
        self.xml.push_str(&font);
        self.xml.push_str("\"/><a:ea typeface=\"");
        self.xml.push_str(&font);
        self.xml.push_str("\"/><a:cs typeface=\"");
        self.xml.push_str(&font);
        self.xml.push_str("\"/></a:rPr><a:t>");
        self.xml.push_str(&escape_text(payload.content.as_ref()));
        self.xml.push_str("</a:t></a:r></a:p></p:txBody></p:sp>");
        Ok(())
    }
}

fn shape_preset(node: &Node) -> &'static str {
    match node.kind {
        NodeKind::Ellipse => "ellipse",
        NodeKind::Line => "line",
        NodeKind::Rectangle
            if node.corner_radius.top_left > 0.0
                || node.corner_radius.top_right > 0.0
                || node.corner_radius.bottom_right > 0.0
                || node.corner_radius.bottom_left > 0.0 =>
        {
            "roundRect"
        }
        _ => "rect",
    }
}

fn transform_xml(x: f32, y: f32, width: f32, height: f32, rotation: f32) -> String {
    let rotation = rotation_value(rotation);
    let rotation_attr = if rotation == 0 {
        String::new()
    } else {
        format!(" rot=\"{rotation}\"")
    };
    format!(
        "<a:xfrm{rotation_attr}><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm>",
        px_to_emu(x),
        px_to_emu(y),
        px_to_emu(width.max(0.0)),
        px_to_emu(height.max(0.0))
    )
}

fn first_fill(node: &Node) -> Option<&Paint> {
    node.fills
        .iter()
        .find(|paint| paint.visible && paint.opacity > 0.0)
}

fn first_image_paint(node: &Node) -> Option<&ImagePaint> {
    node.fills.iter().find_map(|paint| {
        if !paint.visible || paint.opacity <= 0.0 {
            return None;
        }
        match &paint.kind {
            PaintKind::Image(image) => Some(image),
            _ => None,
        }
    })
}

fn paint_color(paint: &Paint) -> Option<(Color, f32)> {
    match &paint.kind {
        PaintKind::Solid(color) => Some((*color, paint.opacity)),
        _ => None,
    }
}

fn paint_fill_xml(paint: &Paint, layer_opacity: f32) -> Result<String, IoError> {
    match &paint.kind {
        PaintKind::Solid(color) => {
            let alpha = color.a * paint.opacity * layer_opacity;
            Ok(solid_fill_xml(*color, alpha))
        }
        PaintKind::LinearGradient { stops, from, to } => {
            let dx = to.x - from.x;
            let dy = to.y - from.y;
            let angle = f64::from(dy).atan2(f64::from(dx)).to_degrees();
            Ok(gradient_fill_xml(
                stops,
                paint.opacity * layer_opacity,
                Some(angle),
            ))
        }
        PaintKind::RadialGradient { stops, .. } => Ok(gradient_fill_xml(
            stops,
            paint.opacity * layer_opacity,
            None,
        )),
        PaintKind::Image(_) => Ok(String::from("<a:noFill/>")),
        PaintKind::MeshGradient(mesh) => {
            if let Some(point) = mesh.points.first() {
                Ok(solid_fill_xml(
                    point.color,
                    point.color.a * paint.opacity * layer_opacity,
                ))
            } else {
                Ok(String::from("<a:noFill/>"))
            }
        }
        PaintKind::Shader(shader) => Ok(solid_fill_xml(
            shader.fallback,
            shader.fallback.a * paint.opacity * layer_opacity,
        )),
    }
}

fn solid_fill_xml(color: Color, alpha: f32) -> String {
    let alpha = alpha.clamp(0.0, 1.0);
    if alpha >= 0.999 {
        format!(
            "<a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill>",
            color_hex(color)
        )
    } else {
        format!(
            "<a:solidFill><a:srgbClr val=\"{}\"><a:alpha val=\"{}\"/></a:srgbClr></a:solidFill>",
            color_hex(color),
            alpha_percent(alpha)
        )
    }
}

fn gradient_fill_xml(stops: &[GradientStop], opacity: f32, angle: Option<f64>) -> String {
    let mut xml = String::from("<a:gradFill rotWithShape=\"1\"><a:gsLst>");
    for stop in stops {
        let alpha = stop.color.a * opacity;
        let position = (f64::from(stop.position.clamp(0.0, 1.0)) * 100_000.0)
            .round()
            .clamp(0.0, 100_000.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the gradient stop position is clamped within 0..=100000"
        )]
        let position = position as u32;
        xml.push_str(&format!("<a:gs pos=\"{position}\">"));
        if alpha >= 0.999 {
            xml.push_str(&format!("<a:srgbClr val=\"{}\"/>", color_hex(stop.color)));
        } else {
            xml.push_str(&format!(
                "<a:srgbClr val=\"{}\"><a:alpha val=\"{}\"/></a:srgbClr>",
                color_hex(stop.color),
                alpha_percent(alpha)
            ));
        }
        xml.push_str("</a:gs>");
    }
    xml.push_str("</a:gsLst>");
    match angle {
        Some(degrees) => {
            let normalized = degrees.rem_euclid(360.0);
            let angle = (normalized * 60_000.0).round().clamp(0.0, 21_600_000.0);
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the gradient angle is clamped within 0..=21600000"
            )]
            let angle = angle as u32;
            xml.push_str(&format!(
                "<a:lin ang=\"{angle}\" scaled=\"1\"/></a:gradFill>"
            ));
        }
        None => {
            xml.push_str(
                "<a:path path=\"circle\"><a:fillToRect l=\"50000\" t=\"50000\" r=\"50000\" b=\"50000\"/></a:path></a:gradFill>",
            );
        }
    }
    xml
}

fn stroke_xml(node: &Node) -> Result<String, IoError> {
    let stroke = node.strokes.iter().find(|stroke| {
        stroke.visible && stroke.paint.visible && stroke.paint.opacity > 0.0 && stroke.weight > 0.0
    });
    let Some(stroke) = stroke else {
        return Ok(String::from("<a:ln><a:noFill/></a:ln>"));
    };
    stroke_xml_inner(stroke, node.opacity)
}

fn stroke_xml_inner(stroke: &Stroke, layer_opacity: f32) -> Result<String, IoError> {
    let width = px_to_emu(stroke.weight.max(0.0));
    let cap = match stroke.cap {
        StrokeCap::Butt => "flat",
        StrokeCap::Round => "rnd",
        StrokeCap::Square => "sq",
    };
    let mut xml = format!("<a:ln w=\"{width}\" cap=\"{cap}\">");
    xml.push_str(&paint_fill_xml(&stroke.paint, layer_opacity)?);
    if stroke
        .dash_pattern
        .iter()
        .any(|dash| dash.is_finite() && *dash > 0.0)
    {
        xml.push_str("<a:prstDash val=\"dash\"/>");
    } else {
        xml.push_str("<a:prstDash val=\"solid\"/>");
    }
    match stroke.join {
        StrokeJoin::Round => xml.push_str("<a:round/>"),
        StrokeJoin::Bevel => xml.push_str("<a:bevel/>"),
        StrokeJoin::Miter => {}
    }
    xml.push_str("</a:ln>");
    Ok(xml)
}

fn background_xml(page: &Node) -> Result<Option<String>, IoError> {
    let Some(paint) = first_fill(page) else {
        return Ok(None);
    };
    if matches!(paint.kind, PaintKind::Image(_)) {
        return Ok(None);
    }
    let fill = paint_fill_xml(paint, page.opacity)?;
    if fill == "<a:noFill/>" {
        return Ok(None);
    }
    Ok(Some(fill))
}
