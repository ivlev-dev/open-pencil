//! PDF page planning and content-stream rendering.

use open_pencil_graph::{
    Color, Document, GradientStop, ImagePaint, ImageScaleMode, MeshGradientPaint, Node, NodeId,
    NodeKind, Paint, PaintKind, Rect, Stroke, StrokeCap, StrokeJoin, TextAlign, TextPayload,
    TextWrap, VerticalAlign,
};

use super::font::{self, Base14Choice, TtfFont};
use super::geometry::{self, Matrix, PdfPath, color_components, format_number, sanitize_color};
use super::writer::PdfBuilder;
use super::{PdfExportOptions, PdfPageSelector};
use crate::{IoError, IoLimits};

const EMPTY_PAGE_WIDTH: f32 = 640.0;
const EMPTY_PAGE_HEIGHT: f32 = 480.0;

pub(crate) fn export(
    document: &Document,
    options: &PdfExportOptions,
    limits: &IoLimits,
) -> Result<Vec<u8>, IoError> {
    document.validate()?;
    validate_options(options)?;
    let selected = select_pages(document, options)?;
    if selected.is_empty() {
        return Err(IoError::InvalidPdf("PDF export selected no pages"));
    }
    let page_count = u64::try_from(selected.len()).unwrap_or(u64::MAX);
    let page_limit = u64::try_from(limits.max_pages).unwrap_or(u64::MAX);
    if page_count > page_limit {
        return Err(IoError::LimitExceeded {
            kind: "pages",
            limit: page_limit,
            actual: page_count,
        });
    }
    let title = options.title.clone().unwrap_or_else(|| {
        if document.name().is_empty() {
            String::from("OpenPencil")
        } else {
            document.name().to_owned()
        }
    });
    let title_bytes = u64::try_from(title.len()).unwrap_or(u64::MAX);
    let string_limit = u64::try_from(limits.max_string_bytes).unwrap_or(u64::MAX);
    if title_bytes > string_limit {
        return Err(IoError::LimitExceeded {
            kind: "string bytes",
            limit: string_limit,
            actual: title_bytes,
        });
    }
    let mut builder = PdfBuilder::new(limits)?;
    {
        let mut renderer = PageRenderer {
            document,
            builder: &mut builder,
            limits,
            options,
            embedded: font::embedded_font(),
            visited: 0,
        };
        for page in selected {
            let bounds = resolve_page_bounds(document, page, options, limits)?;
            renderer.render_page(page, bounds)?;
        }
    }
    builder.finish(&title)
}

fn validate_options(options: &PdfExportOptions) -> Result<(), IoError> {
    if !options.padding.is_finite() || options.padding < 0.0 {
        return Err(IoError::InvalidPdf(
            "PDF padding must be finite and non-negative",
        ));
    }
    if let Some(bounds) = options.bounds
        && (!bounds.x.is_finite()
            || !bounds.y.is_finite()
            || !bounds.width.is_finite()
            || !bounds.height.is_finite()
            || bounds.width <= 0.0
            || bounds.height <= 0.0)
    {
        return Err(IoError::InvalidPdf(
            "PDF bounds must be finite with positive width and height",
        ));
    }
    if let Some(background) = options.background
        && !background.is_finite()
    {
        return Err(IoError::InvalidPdf("PDF background color must be finite"));
    }
    Ok(())
}

fn select_pages(document: &Document, options: &PdfExportOptions) -> Result<Vec<NodeId>, IoError> {
    if let Some(page) = &options.page {
        return Ok(vec![resolve_page_selector(document, page)?]);
    }
    if let Some(pages) = &options.pages
        && !pages.is_empty()
    {
        let mut selected = Vec::with_capacity(pages.len());
        for selector in pages {
            selected.push(resolve_page_selector(document, selector)?);
        }
        return Ok(selected);
    }
    Ok(document.pages().to_vec())
}

fn resolve_page_selector(
    document: &Document,
    selector: &PdfPageSelector,
) -> Result<NodeId, IoError> {
    match selector {
        PdfPageSelector::Id(id) => {
            if document.pages().contains(id)
                && document.get(*id).is_some_and(|node| node.kind.is_page())
            {
                Ok(*id)
            } else {
                Err(IoError::InvalidPdf("page selector does not match a page"))
            }
        }
        PdfPageSelector::Index(index) => document
            .pages()
            .get(*index)
            .copied()
            .ok_or(IoError::InvalidPdf("page index is out of range")),
        PdfPageSelector::Name(name) => document
            .pages()
            .iter()
            .copied()
            .find(|id| {
                document
                    .get(*id)
                    .is_some_and(|node| node.name.as_str() == name)
            })
            .ok_or(IoError::InvalidPdf("page name was not found")),
    }
}

fn resolve_page_bounds(
    document: &Document,
    page: NodeId,
    options: &PdfExportOptions,
    limits: &IoLimits,
) -> Result<Rect, IoError> {
    let mut bounds = if let Some(bounds) = options.bounds {
        bounds
    } else {
        let mut extents: Option<(f64, f64, f64, f64)> = None;
        let children: Vec<NodeId> = document.children(page).unwrap_or(&[]).to_vec();
        for child in children {
            collect_bounds(document, child, Matrix::IDENTITY, &mut extents, limits, 1)?;
        }
        match extents {
            Some((min_x, min_y, max_x, max_y)) => {
                let width = max_x - min_x;
                let height = max_y - min_y;
                if !width.is_finite() || !height.is_finite() {
                    return Err(IoError::InvalidPdf("page bounds are not finite"));
                }
                Rect::new(
                    to_f32(min_x),
                    to_f32(min_y),
                    to_f32(width.max(1.0)),
                    to_f32(height.max(1.0)),
                )
            }
            None => Rect::new(0.0, 0.0, EMPTY_PAGE_WIDTH, EMPTY_PAGE_HEIGHT),
        }
    };
    if bounds.width <= 0.0 {
        bounds.width = 1.0;
    }
    if bounds.height <= 0.0 {
        bounds.height = 1.0;
    }
    if options.padding > 0.0 {
        bounds = Rect::new(
            bounds.x - options.padding,
            bounds.y - options.padding,
            bounds.width + options.padding * 2.0,
            bounds.height + options.padding * 2.0,
        );
    }
    if !bounds.x.is_finite()
        || !bounds.y.is_finite()
        || !bounds.width.is_finite()
        || !bounds.height.is_finite()
        || bounds.width <= 0.0
        || bounds.height <= 0.0
    {
        return Err(IoError::InvalidPdf("page bounds are not finite"));
    }
    let pixels = page_pixels(bounds);
    if pixels > limits.max_pixels {
        return Err(IoError::LimitExceeded {
            kind: "pixels",
            limit: limits.max_pixels,
            actual: pixels,
        });
    }
    Ok(bounds)
}

fn collect_bounds(
    document: &Document,
    id: NodeId,
    parent: Matrix,
    extents: &mut Option<(f64, f64, f64, f64)>,
    limits: &IoLimits,
    depth: usize,
) -> Result<(), IoError> {
    let depth_limit = u64::try_from(limits.max_depth).unwrap_or(u64::MAX);
    if u64::try_from(depth).unwrap_or(u64::MAX) > depth_limit {
        return Err(IoError::LimitExceeded {
            kind: "depth",
            limit: depth_limit,
            actual: u64::try_from(depth).unwrap_or(u64::MAX),
        });
    }
    let Some(node) = document.get(id) else {
        return Ok(());
    };
    if !node.visible {
        return Ok(());
    }
    let Some(local) = geometry::node_matrix(node.transform) else {
        return Ok(());
    };
    let matrix = parent.multiply(local);
    let width = f64::from(node.transform.width.max(0.0));
    let height = f64::from(node.transform.height.max(0.0));
    for (x, y) in [(0.0, 0.0), (width, 0.0), (0.0, height), (width, height)] {
        let (px, py) = matrix.point(x, y);
        if !px.is_finite() || !py.is_finite() {
            continue;
        }
        *extents = Some(match *extents {
            Some((min_x, min_y, max_x, max_y)) => {
                (min_x.min(px), min_y.min(py), max_x.max(px), max_y.max(py))
            }
            None => (px, py, px, py),
        });
    }
    for child in &node.children {
        collect_bounds(
            document,
            *child,
            matrix,
            extents,
            limits,
            depth.saturating_add(1),
        )?;
    }
    Ok(())
}

struct Content {
    text: String,
    max_bytes: u64,
}

impl Content {
    fn new(limits: &IoLimits) -> Self {
        Self {
            text: String::new(),
            max_bytes: limits.max_output_bytes,
        }
    }

    fn push(&mut self, value: &str) -> Result<(), IoError> {
        self.text.push_str(value);
        let actual = u64::try_from(self.text.len()).unwrap_or(u64::MAX);
        if actual > self.max_bytes {
            return Err(IoError::OutputTooLarge {
                actual,
                limit: self.max_bytes,
            });
        }
        Ok(())
    }
}

struct PageRenderer<'a> {
    document: &'a Document,
    builder: &'a mut PdfBuilder,
    limits: &'a IoLimits,
    options: &'a PdfExportOptions,
    embedded: Option<&'static TtfFont>,
    visited: usize,
}

impl PageRenderer<'_> {
    fn render_page(&mut self, page: NodeId, bounds: Rect) -> Result<(), IoError> {
        let width = f64::from(bounds.width);
        let height = f64::from(bounds.height);
        let mut content = Content::new(self.limits);
        if let Some(background) = self.options.background {
            let color = sanitize_color(background);
            let (red, green, blue, alpha) = color_components(color);
            if alpha > 0.0 {
                content.push("q\n")?;
                content.push(&format!(
                    "{} {} {} rg\n",
                    format_number(red),
                    format_number(green),
                    format_number(blue)
                ))?;
                if let Some(state) = self.builder.extgstate(alpha)? {
                    content.push(&format!("/{state} gs\n"))?;
                }
                content.push(&format!(
                    "0 0 {} {} re f\nQ\n",
                    format_number(width),
                    format_number(height)
                ))?;
            }
        }
        content.push("q\n")?;
        let base = Matrix {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: -1.0,
            e: -f64::from(bounds.x),
            f: f64::from(bounds.y) + height,
        };
        content.push(&base.to_pdf_operators())?;
        content.push("\n")?;
        let children: Vec<NodeId> = self.document.children(page).unwrap_or(&[]).to_vec();
        for child in children {
            self.render_node(child, 1, 1.0, &mut content)?;
        }
        content.push("Q\n")?;
        self.builder
            .add_page(&content.text, width, height, self.options.compress)
    }

    fn render_node(
        &mut self,
        id: NodeId,
        depth: usize,
        inherited_opacity: f64,
        content: &mut Content,
    ) -> Result<(), IoError> {
        let document = self.document;
        let Some(node) = document.get(id) else {
            return Ok(());
        };
        self.visited = self.visited.saturating_add(1);
        let visited = u64::try_from(self.visited).unwrap_or(u64::MAX);
        let node_limit = u64::try_from(self.limits.max_nodes).unwrap_or(u64::MAX);
        if visited > node_limit {
            return Err(IoError::LimitExceeded {
                kind: "nodes",
                limit: node_limit,
                actual: visited,
            });
        }
        let depth_limit = u64::try_from(self.limits.max_depth).unwrap_or(u64::MAX);
        if u64::try_from(depth).unwrap_or(u64::MAX) > depth_limit {
            return Err(IoError::LimitExceeded {
                kind: "depth",
                limit: depth_limit,
                actual: u64::try_from(depth).unwrap_or(u64::MAX),
            });
        }
        if !node.visible {
            return Ok(());
        }
        if !node.opacity.is_finite() || node.opacity <= 0.0 {
            return Ok(());
        }
        let Some(matrix) = geometry::node_matrix(node.transform) else {
            return Ok(());
        };
        let opacity = (inherited_opacity * f64::from(node.opacity.clamp(0.0, 1.0))).clamp(0.0, 1.0);
        let path = geometry::node_path(node);
        let has_shape = path.is_some() && has_visible_shape_paint(node);
        let text_payload = node
            .text
            .as_deref()
            .filter(|payload| !payload.content.is_empty());
        let has_text = text_payload.is_some()
            && matches!(
                node.kind,
                NodeKind::Text | NodeKind::Spec | NodeKind::Sticky | NodeKind::ShapeWithText
            );
        if !has_shape && !has_text && node.children.is_empty() {
            return Ok(());
        }
        content.push("q\n")?;
        if !matrix.is_identity() {
            content.push(&matrix.to_pdf_operators())?;
            content.push("\n")?;
        }
        if node.clip_content && node.transform.width > 0.0 && node.transform.height > 0.0 {
            content.push(&geometry::rect_path(
                f64::from(node.transform.width),
                f64::from(node.transform.height),
            ))?;
            content.push("W n\n")?;
        }
        if has_shape && let Some(path) = &path {
            self.draw_shape(node, path, opacity, content)?;
        }
        if has_text && let Some(payload) = text_payload {
            self.render_text(node, payload, opacity, content)?;
        }
        let children: Vec<NodeId> = node.children.clone();
        for child in children {
            self.render_node(child, depth.saturating_add(1), opacity, content)?;
        }
        content.push("Q\n")?;
        Ok(())
    }

    fn draw_shape(
        &mut self,
        node: &Node,
        path: &PdfPath,
        opacity: f64,
        content: &mut Content,
    ) -> Result<(), IoError> {
        for fill in &node.fills {
            if !fill.visible {
                continue;
            }
            self.draw_fill(fill, node, path, opacity, content)?;
        }
        for stroke in &node.strokes {
            if !stroke.visible || !stroke.paint.visible {
                continue;
            }
            if !stroke.weight.is_finite() || stroke.weight <= 0.0 {
                continue;
            }
            self.draw_stroke(stroke, path, opacity, content)?;
        }
        Ok(())
    }

    fn draw_fill(
        &mut self,
        paint: &Paint,
        node: &Node,
        path: &PdfPath,
        opacity: f64,
        content: &mut Content,
    ) -> Result<(), IoError> {
        if !paint.visible || !paint.opacity.is_finite() || paint.opacity <= 0.0 {
            return Ok(());
        }
        let opacity = opacity * f64::from(paint.opacity.clamp(0.0, 1.0));
        match &paint.kind {
            PaintKind::Solid(color) => {
                self.fill_color(*color, opacity, path, content)?;
            }
            PaintKind::LinearGradient { stops, from, to } => {
                if !from.is_finite() || !to.is_finite() {
                    if let Some(color) = average_stops_color(stops) {
                        self.fill_color(color, opacity, path, content)?;
                    }
                    return Ok(());
                }
                let average_alpha = average_stops_alpha(stops);
                let alpha = (opacity * average_alpha).clamp(0.0, 1.0);
                if alpha <= 0.0 {
                    return Ok(());
                }
                let Some(shading) = self.builder.shading_axial(stops, *from, *to)? else {
                    if let Some(color) = average_stops_color(stops) {
                        self.fill_color(color, opacity, path, content)?;
                    }
                    return Ok(());
                };
                self.fill_shading(&shading, alpha, path, content)?;
            }
            PaintKind::RadialGradient {
                stops,
                center,
                radius,
            } => {
                if !center.is_finite() || !radius.is_finite() || *radius <= 0.0 {
                    if let Some(color) = average_stops_color(stops) {
                        self.fill_color(color, opacity, path, content)?;
                    }
                    return Ok(());
                }
                let average_alpha = average_stops_alpha(stops);
                let alpha = (opacity * average_alpha).clamp(0.0, 1.0);
                if alpha <= 0.0 {
                    return Ok(());
                }
                let Some(shading) = self.builder.shading_radial(stops, *center, *radius)? else {
                    if let Some(color) = average_stops_color(stops) {
                        self.fill_color(color, opacity, path, content)?;
                    }
                    return Ok(());
                };
                self.fill_shading(&shading, alpha, path, content)?;
            }
            PaintKind::Image(image) => {
                self.draw_image(image, node, opacity, content)?;
            }
            PaintKind::MeshGradient(mesh) => {
                self.fill_color(mesh_average(mesh), opacity, path, content)?;
            }
            PaintKind::Shader(shader) => {
                self.fill_color(sanitize_color(shader.fallback), opacity, path, content)?;
            }
        }
        Ok(())
    }

    fn fill_shading(
        &mut self,
        shading: &str,
        alpha: f64,
        path: &PdfPath,
        content: &mut Content,
    ) -> Result<(), IoError> {
        content.push("q\n")?;
        content.push(&path.data)?;
        content.push(if path.evenodd { "W* n\n" } else { "W n\n" })?;
        if let Some(state) = self.builder.extgstate(alpha)? {
            content.push(&format!("/{state} gs\n"))?;
        }
        content.push(&format!("/{shading} sh\nQ\n"))?;
        Ok(())
    }

    fn fill_color(
        &mut self,
        color: Color,
        opacity: f64,
        path: &PdfPath,
        content: &mut Content,
    ) -> Result<(), IoError> {
        let color = sanitize_color(color);
        let (red, green, blue, alpha) = color_components(color);
        let alpha = (opacity * alpha).clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return Ok(());
        }
        content.push("q\n")?;
        content.push(&format!(
            "{} {} {} rg\n",
            format_number(red),
            format_number(green),
            format_number(blue)
        ))?;
        if let Some(state) = self.builder.extgstate(alpha)? {
            content.push(&format!("/{state} gs\n"))?;
        }
        content.push(&path.data)?;
        content.push(if path.evenodd { "f*\nQ\n" } else { "f\nQ\n" })?;
        Ok(())
    }

    fn draw_image(
        &mut self,
        image: &ImagePaint,
        node: &Node,
        opacity: f64,
        content: &mut Content,
    ) -> Result<(), IoError> {
        let width = f64::from(node.transform.width);
        let height = f64::from(node.transform.height);
        if width <= 0.0 || height <= 0.0 {
            return Ok(());
        }
        let Some((name, image_width, image_height)) =
            self.builder.image(image.image_ref.as_str(), self.limits)?
        else {
            return Ok(());
        };
        if image_width == 0 || image_height == 0 {
            return Ok(());
        }
        let image_aspect = f64::from(image_width) / f64::from(image_height);
        let box_aspect = width / height;
        let (dest_x, dest_y, dest_width, dest_height, clip) = match image.scale_mode {
            ImageScaleMode::Fill => {
                let (dest_width, dest_height) = if image_aspect > box_aspect {
                    (height * image_aspect, height)
                } else {
                    (width, width / image_aspect)
                };
                (
                    (width - dest_width) * 0.5,
                    (height - dest_height) * 0.5,
                    dest_width,
                    dest_height,
                    true,
                )
            }
            ImageScaleMode::Fit => {
                let (dest_width, dest_height) = if image_aspect > box_aspect {
                    (width, width / image_aspect)
                } else {
                    (height * image_aspect, height)
                };
                (
                    (width - dest_width) * 0.5,
                    (height - dest_height) * 0.5,
                    dest_width,
                    dest_height,
                    false,
                )
            }
            ImageScaleMode::Crop | ImageScaleMode::Tile => (0.0, 0.0, width, height, false),
        };
        content.push("q\n")?;
        if let Some(state) = self.builder.extgstate(opacity)? {
            content.push(&format!("/{state} gs\n"))?;
        }
        if clip {
            content.push(&geometry::rect_path(width, height))?;
            content.push("W n\n")?;
        }
        content.push(&format!(
            "{} 0 0 {} {} {} cm\n/{name} Do\nQ\n",
            format_number(dest_width),
            format_number(-dest_height),
            format_number(dest_x),
            format_number(dest_y + dest_height),
        ))?;
        Ok(())
    }

    fn draw_stroke(
        &mut self,
        stroke: &Stroke,
        path: &PdfPath,
        opacity: f64,
        content: &mut Content,
    ) -> Result<(), IoError> {
        if !stroke.paint.visible || !stroke.paint.opacity.is_finite() || stroke.paint.opacity <= 0.0
        {
            return Ok(());
        }
        let Some(color) = paint_color(&stroke.paint) else {
            return Ok(());
        };
        let color = sanitize_color(color);
        let (red, green, blue, alpha) = color_components(color);
        let alpha =
            (opacity * f64::from(stroke.paint.opacity.clamp(0.0, 1.0)) * alpha).clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return Ok(());
        }
        content.push("q\n")?;
        if let Some(state) = self.builder.extgstate(alpha)? {
            content.push(&format!("/{state} gs\n"))?;
        }
        content.push(&format!(
            "{} {} {} RG\n{} w\n{} J\n{} j\n",
            format_number(red),
            format_number(green),
            format_number(blue),
            format_number(f64::from(stroke.weight)),
            match stroke.cap {
                StrokeCap::Butt => 0,
                StrokeCap::Round => 1,
                StrokeCap::Square => 2,
            },
            match stroke.join {
                StrokeJoin::Miter => 0,
                StrokeJoin::Round => 1,
                StrokeJoin::Bevel => 2,
            },
        ))?;
        let dashes: Vec<String> = stroke
            .dash_pattern
            .iter()
            .filter(|dash| dash.is_finite() && **dash >= 0.0)
            .map(|dash| format_number(f64::from(*dash)))
            .collect();
        if !dashes.is_empty() && stroke.dash_pattern.iter().any(|dash| *dash > 0.0) {
            content.push(&format!("[{}] 0 d\n", dashes.join(" ")))?;
        }
        content.push(&path.data)?;
        content.push("S\nQ\n")?;
        Ok(())
    }

    fn render_text(
        &mut self,
        node: &Node,
        payload: &TextPayload,
        opacity: f64,
        content: &mut Content,
    ) -> Result<(), IoError> {
        let Some((color, paint_opacity)) = text_paint(node) else {
            return Ok(());
        };
        let color = sanitize_color(color);
        let (red, green, blue, color_alpha) = color_components(color);
        let alpha = (opacity * paint_opacity * color_alpha).clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return Ok(());
        }
        let font_size = if payload.font_size.is_finite() && payload.font_size > 0.0 {
            f64::from(payload.font_size)
        } else {
            16.0
        };
        let line_height = payload
            .line_height
            .filter(|height| height.is_finite() && *height > 0.0)
            .map_or(font_size * 1.2, f64::from);
        let letter_spacing = if payload.letter_spacing.is_finite() {
            f64::from(payload.letter_spacing)
        } else {
            0.0
        };
        let mut text = normalize_text(&payload.content);
        let base_choice = font::choose_base14(payload);
        let all_winansi = text
            .chars()
            .all(|character| character == '\n' || font::winansi_byte(character).is_some());
        let encoding = if all_winansi {
            TextEncoding::Base14(base_choice)
        } else if let Some(embedded) = self.embedded {
            TextEncoding::Embedded(embedded)
        } else {
            text = text
                .chars()
                .map(|character| {
                    if character == '\n' || font::winansi_byte(character).is_some() {
                        character
                    } else {
                        '?'
                    }
                })
                .collect();
            TextEncoding::Base14(base_choice)
        };
        let box_width = f64::from(node.transform.width.max(0.0));
        let box_height = f64::from(node.transform.height.max(0.0));
        let lines = layout_lines(
            &text,
            payload.wrap,
            box_width,
            font_size,
            letter_spacing,
            &encoding,
        );
        let total_height = line_height * lines.len() as f64;
        let top = match payload.vertical_align {
            VerticalAlign::Top => 0.0,
            VerticalAlign::Center => (box_height - total_height) * 0.5,
            VerticalAlign::Bottom => box_height - total_height,
        };
        let ascent = match encoding {
            TextEncoding::Base14(_) => font::base14_ascent_ratio() * font_size,
            TextEncoding::Embedded(ttf) => ttf.ascent_ratio().clamp(0.0, 1.0) * font_size,
        };
        let font_name = match encoding {
            TextEncoding::Base14(choice) => choice.resource,
            TextEncoding::Embedded(_) => font::EMBEDDED_FONT_NAME,
        };
        content.push("q\nBT\n")?;
        if letter_spacing.abs() > 1.0e-9 {
            content.push(&format!("{} Tc\n", format_number(letter_spacing)))?;
        }
        content.push(&format!(
            "/{font_name} {} Tf\n{} {} {} rg\n",
            format_number(font_size),
            format_number(red),
            format_number(green),
            format_number(blue),
        ))?;
        if let Some(state) = self.builder.extgstate(alpha)? {
            content.push(&format!("/{state} gs\n"))?;
        }
        for (index, line) in lines.iter().enumerate() {
            let line_width = measure_line(line, &encoding, font_size, letter_spacing);
            let x = match payload.align {
                TextAlign::Left | TextAlign::Justified => 0.0,
                TextAlign::Center => (box_width - line_width) * 0.5,
                TextAlign::Right => box_width - line_width,
            };
            let y = top + ascent + line_height * index as f64;
            let encoded = encode_line(line, &encoding, self.builder)?;
            if encoded.is_empty() {
                continue;
            }
            content.push(&format!(
                "1 0 0 -1 {} {} Tm\n<{encoded}> Tj\n",
                format_number(x),
                format_number(y),
            ))?;
        }
        content.push("ET\nQ\n")?;
        Ok(())
    }
}

fn has_visible_shape_paint(node: &Node) -> bool {
    node.fills
        .iter()
        .any(|paint| paint.visible && paint.opacity.is_finite() && paint.opacity > 0.0)
        || node.strokes.iter().any(|stroke| {
            stroke.visible
                && stroke.paint.visible
                && stroke.weight.is_finite()
                && stroke.weight > 0.0
                && stroke.paint.opacity.is_finite()
                && stroke.paint.opacity > 0.0
        })
}

fn paint_color(paint: &Paint) -> Option<Color> {
    match &paint.kind {
        PaintKind::Solid(color) => Some(*color),
        PaintKind::LinearGradient { stops, .. } | PaintKind::RadialGradient { stops, .. } => {
            average_stops_color(stops)
        }
        PaintKind::Image(_) => Some(Color::from_rgb8(0xd1, 0xd1, 0xd1)),
        PaintKind::MeshGradient(mesh) => Some(mesh_average(mesh)),
        PaintKind::Shader(shader) => Some(shader.fallback),
    }
}

fn text_paint(node: &Node) -> Option<(Color, f64)> {
    let paints: Vec<Paint> = if matches!(node.kind, NodeKind::Sticky | NodeKind::ShapeWithText) {
        vec![Paint::solid(Color::BLACK)]
    } else {
        node.fills.clone()
    };
    for paint in &paints {
        if !paint.visible || !paint.opacity.is_finite() || paint.opacity <= 0.0 {
            continue;
        }
        let Some(color) = paint_color(paint) else {
            continue;
        };
        let color = sanitize_color(color);
        if color.a <= 0.0 {
            continue;
        }
        return Some((color, f64::from(paint.opacity.clamp(0.0, 1.0))));
    }
    None
}

fn average_stops_color(stops: &[GradientStop]) -> Option<Color> {
    let mut count = 0u32;
    let mut red = 0.0f64;
    let mut green = 0.0f64;
    let mut blue = 0.0f64;
    let mut alpha = 0.0f64;
    for stop in stops {
        if !stop.color.is_finite() {
            continue;
        }
        let color = sanitize_color(stop.color);
        red += f64::from(color.r);
        green += f64::from(color.g);
        blue += f64::from(color.b);
        alpha += f64::from(color.a);
        count = count.saturating_add(1);
    }
    if count == 0 {
        return None;
    }
    Some(color_from_f64(
        red / f64::from(count),
        green / f64::from(count),
        blue / f64::from(count),
        alpha / f64::from(count),
    ))
}

fn average_stops_alpha(stops: &[GradientStop]) -> f64 {
    let mut count = 0u32;
    let mut alpha = 0.0f64;
    for stop in stops {
        if !stop.color.is_finite() {
            continue;
        }
        alpha += f64::from(sanitize_color(stop.color).a);
        count = count.saturating_add(1);
    }
    if count == 0 {
        0.0
    } else {
        alpha / f64::from(count)
    }
}

fn mesh_average(mesh: &MeshGradientPaint) -> Color {
    let mut count = 0u32;
    let mut red = 0.0f64;
    let mut green = 0.0f64;
    let mut blue = 0.0f64;
    let mut alpha = 0.0f64;
    for point in &mesh.points {
        if !point.color.is_finite() {
            continue;
        }
        let color = sanitize_color(point.color);
        red += f64::from(color.r);
        green += f64::from(color.g);
        blue += f64::from(color.b);
        alpha += f64::from(color.a);
        count = count.saturating_add(1);
    }
    if count == 0 {
        return Color::from_rgb8(0xd1, 0xd1, 0xd1);
    }
    color_from_f64(
        red / f64::from(count),
        green / f64::from(count),
        blue / f64::from(count),
        alpha / f64::from(count),
    )
}

#[derive(Clone, Copy)]
enum TextEncoding {
    Base14(Base14Choice),
    Embedded(&'static TtfFont),
}

fn measure_line(line: &str, encoding: &TextEncoding, font_size: f64, letter_spacing: f64) -> f64 {
    let mut width = 0.0f64;
    let mut count = 0u32;
    match encoding {
        TextEncoding::Base14(choice) => {
            for character in line.chars() {
                let byte = font::winansi_byte(character).unwrap_or(b'?');
                width += font::base14_width(choice.family, byte);
                count = count.saturating_add(1);
            }
            width * font_size / 1000.0 + letter_spacing * f64::from(count)
        }
        TextEncoding::Embedded(ttf) => {
            for character in line.chars() {
                let glyph = ttf.glyph_id(character);
                width += f64::from(ttf.advance_1000(glyph));
                count = count.saturating_add(1);
            }
            width * font_size / 1000.0 + letter_spacing * f64::from(count)
        }
    }
}

fn encode_line(
    line: &str,
    encoding: &TextEncoding,
    builder: &mut PdfBuilder,
) -> Result<String, IoError> {
    let mut output = String::new();
    match encoding {
        TextEncoding::Base14(_) => {
            for character in line.chars() {
                let byte = font::winansi_byte(character).unwrap_or(b'?');
                output.push_str(&format!("{byte:02X}"));
            }
        }
        TextEncoding::Embedded(ttf) => {
            for character in line.chars() {
                let mut glyph = ttf.glyph_id(character);
                let mut mapped = character;
                if glyph == 0 {
                    let fallback = ttf.glyph_id('?');
                    if fallback != 0 {
                        glyph = fallback;
                        mapped = '?';
                    }
                }
                let width = ttf.advance_1000(glyph);
                builder.register_embedded_glyph(glyph, mapped, width);
                output.push_str(&format!("{glyph:04X}"));
            }
        }
    }
    Ok(output)
}

fn layout_lines(
    text: &str,
    wrap: TextWrap,
    max_width: f64,
    font_size: f64,
    letter_spacing: f64,
    encoding: &TextEncoding,
) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        if wrap == TextWrap::NoWrap || max_width <= 0.0 || paragraph.is_empty() {
            lines.push(paragraph.to_owned());
            continue;
        }
        match wrap {
            TextWrap::NoWrap => lines.push(paragraph.to_owned()),
            TextWrap::Character => {
                let mut current = String::new();
                for character in paragraph.chars() {
                    let mut candidate = current.clone();
                    candidate.push(character);
                    if !current.is_empty()
                        && measure_line(&candidate, encoding, font_size, letter_spacing) > max_width
                    {
                        lines.push(current);
                        current = String::new();
                    }
                    current.push(character);
                }
                lines.push(current);
            }
            TextWrap::Word => {
                let mut current = String::new();
                for word in paragraph.split(' ') {
                    let candidate = if current.is_empty() {
                        word.to_owned()
                    } else {
                        format!("{current} {word}")
                    };
                    if !current.is_empty()
                        && measure_line(&candidate, encoding, font_size, letter_spacing) > max_width
                    {
                        lines.push(current);
                        current = word.to_owned();
                    } else {
                        current = candidate;
                    }
                }
                lines.push(current);
            }
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn normalize_text(content: &str) -> String {
    let mut output = String::with_capacity(content.len());
    let mut characters = content.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\r' => {
                if characters.peek() == Some(&'\n') {
                    characters.next();
                }
                output.push('\n');
            }
            '\t' => output.push_str("    "),
            character if character.is_control() && character != '\n' => {}
            character => output.push(character),
        }
    }
    output
}

fn color_from_f64(red: f64, green: f64, blue: f64, alpha: f64) -> Color {
    let channel = |value: f64| {
        if value.is_finite() {
            to_f32(value).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    Color::new(channel(red), channel(green), channel(blue), channel(alpha))
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "finite graph coordinates are clamped to the f32 range before conversion"
)]
fn to_f32(value: f64) -> f32 {
    if !value.is_finite() {
        return 0.0;
    }
    value.clamp(-1.0e8, 1.0e8) as f32
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "page dimensions are finite and positive before the ceiling conversion"
)]
fn page_pixels(bounds: Rect) -> u64 {
    let width = f64::from(bounds.width).ceil().max(1.0);
    let height = f64::from(bounds.height).ceil().max(1.0);
    let pixels = width * height;
    if !pixels.is_finite() || pixels >= u64::MAX as f64 {
        u64::MAX
    } else {
        pixels as u64
    }
}
