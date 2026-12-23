//! SVG export for `Document` pages.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use open_pencil_graph::{
    BlendMode, Color, CornerRadii, DataValue, Document, Effect, GradientStop, MaskType, Node,
    NodeId, NodeKind, Paint, PaintKind, Rect, StrokeCap, StrokeJoin, TextAlign, TextPayload,
    VerticalAlign,
};

use super::math::{format_number, to_f32};
use super::{SVG_FILL_RULE_KEY, SVG_PATH_KEY};
use crate::{IoError, IoLimits};

/// Default empty page size matching the renderer's empty page bounds.
const EMPTY_PAGE_WIDTH: f32 = 640.0;
const EMPTY_PAGE_HEIGHT: f32 = 480.0;
const MAX_POLYGON_SIDES: u32 = 1024;
const DEFAULT_POLYGON_SIDES: u32 = 3;
const DEFAULT_STAR_POINTS: u32 = 5;
const DEFAULT_STAR_INNER_RATIO: f32 = 0.382;
const MAX_STAR_POINTS: u32 = 256;

/// Selects the page exported as SVG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SvgPageSelector {
    /// Page node identifier.
    Id(NodeId),
    /// Zero-based page index.
    Index(usize),
    /// Exact page name.
    Name(String),
}

impl From<NodeId> for SvgPageSelector {
    fn from(id: NodeId) -> Self {
        Self::Id(id)
    }
}

/// Options controlling SVG export.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SvgExportOptions {
    /// Page to export; defaults to the first page.
    pub page: Option<SvgPageSelector>,
    /// Explicit viewport bounds in document coordinates; defaults to page content bounds.
    pub bounds: Option<Rect>,
    /// Padding added around the computed or explicit bounds.
    pub padding: f32,
    /// Optional opaque background rectangle.
    pub background: Option<Color>,
}

/// Exports one page of a document as a standalone SVG string with default limits.
pub fn export_svg(document: &Document, options: &SvgExportOptions) -> Result<String, IoError> {
    export_svg_with_limits(document, options, &IoLimits::default())
}

/// Exports one page of a document as a standalone SVG string with explicit limits.
pub fn export_svg_with_limits(
    document: &Document,
    options: &SvgExportOptions,
    limits: &IoLimits,
) -> Result<String, IoError> {
    document.validate()?;
    if !options.padding.is_finite() || options.padding < 0.0 {
        return Err(IoError::InvalidValue(
            "svg padding must be finite and non-negative",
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
        return Err(IoError::InvalidValue(
            "svg bounds must be finite with positive width and height",
        ));
    }
    if let Some(background) = options.background
        && !background.is_finite()
    {
        return Err(IoError::InvalidValue("svg background color must be finite"));
    }
    let page = resolve_page(document, options.page.as_ref())?;
    let bounds = resolve_bounds(document, page, options);

    let max_output = usize::try_from(limits.max_output_bytes).unwrap_or(usize::MAX);
    let mut renderer = Renderer {
        document,
        writer: Writer {
            limits,
            body: String::new(),
            defs: String::new(),
            next_id: 0,
            max_output,
            captures: Vec::new(),
        },
        visited: 0,
        bounds,
        assets: 0,
        asset_bytes: 0,
    };
    if let Some(background) = options.background {
        let color = sanitize_color(background);
        if color.a > 0.0 {
            let mut rect = format!(
                "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\"",
                format_number(f64::from(bounds.x)),
                format_number(f64::from(bounds.y)),
                format_number(f64::from(bounds.width)),
                format_number(f64::from(bounds.height)),
                hex_color(color),
            );
            if color.a < 1.0 {
                rect.push_str(&format!(
                    " fill-opacity=\"{}\"",
                    format_number(f64::from(color.a))
                ));
            }
            rect.push_str("/>\n");
            renderer.writer.push_body(&rect)?;
        }
    }
    for child in document.children(page).unwrap_or(&[]) {
        renderer.render_node(*child, 1)?;
    }

    let header = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"{} {} {} {}\">\n",
        format_number(f64::from(bounds.width)),
        format_number(f64::from(bounds.height)),
        format_number(f64::from(bounds.x)),
        format_number(f64::from(bounds.y)),
        format_number(f64::from(bounds.width)),
        format_number(f64::from(bounds.height)),
    );
    let mut output = String::with_capacity(
        header
            .len()
            .saturating_add(renderer.writer.defs.len())
            .saturating_add(renderer.writer.body.len())
            .saturating_add(16),
    );
    output.push_str(&header);
    if !renderer.writer.defs.is_empty() {
        output.push_str("<defs>\n");
        output.push_str(&renderer.writer.defs);
        output.push_str("</defs>\n");
    }
    output.push_str(&renderer.writer.body);
    output.push_str("</svg>\n");
    let actual = u64::try_from(output.len()).unwrap_or(u64::MAX);
    if actual > limits.max_output_bytes {
        return Err(IoError::OutputTooLarge {
            actual,
            limit: limits.max_output_bytes,
        });
    }
    Ok(output)
}

fn resolve_page(
    document: &Document,
    selector: Option<&SvgPageSelector>,
) -> Result<NodeId, IoError> {
    let page = match selector {
        None => document
            .default_page()
            .ok_or(IoError::InvalidValue("document has no pages"))?,
        Some(SvgPageSelector::Id(id)) => {
            if document.pages().contains(id)
                && document.get(*id).is_some_and(|node| node.kind.is_page())
            {
                *id
            } else {
                return Err(IoError::InvalidValue("page selector does not match a page"));
            }
        }
        Some(SvgPageSelector::Index(index)) => *document
            .pages()
            .get(*index)
            .ok_or(IoError::InvalidValue("page index is out of range"))?,
        Some(SvgPageSelector::Name(name)) => document
            .pages()
            .iter()
            .copied()
            .find(|id| {
                document
                    .get(*id)
                    .is_some_and(|node| node.name.as_str() == name)
            })
            .ok_or(IoError::InvalidValue("page name was not found"))?,
    };
    Ok(page)
}

fn resolve_bounds(document: &Document, page: NodeId, options: &SvgExportOptions) -> Rect {
    let mut bounds = match options.bounds {
        Some(bounds) => bounds,
        None => {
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
            union.unwrap_or(Rect::new(0.0, 0.0, EMPTY_PAGE_WIDTH, EMPTY_PAGE_HEIGHT))
        }
    };
    if bounds.width <= 0.0 || bounds.height <= 0.0 {
        bounds.width = bounds.width.max(1.0);
        bounds.height = bounds.height.max(1.0);
    }
    if options.padding > 0.0 {
        bounds = Rect::new(
            bounds.x - options.padding,
            bounds.y - options.padding,
            bounds.width + options.padding * 2.0,
            bounds.height + options.padding * 2.0,
        );
    }
    bounds
}

struct Writer<'a> {
    limits: &'a IoLimits,
    body: String,
    defs: String,
    next_id: u32,
    max_output: usize,
    captures: Vec<String>,
}

impl Writer<'_> {
    fn check(&self, extra: usize) -> Result<(), IoError> {
        let actual = u64::try_from(
            self.body
                .len()
                .saturating_add(self.defs.len())
                .saturating_add(extra),
        )
        .unwrap_or(u64::MAX);
        if actual > self.limits.max_output_bytes {
            return Err(IoError::OutputTooLarge {
                actual,
                limit: self.limits.max_output_bytes,
            });
        }
        if self.body.len().saturating_add(self.defs.len()) > self.max_output {
            return Err(IoError::OutputTooLarge {
                actual,
                limit: self.limits.max_output_bytes,
            });
        }
        Ok(())
    }

    fn push_body(&mut self, text: &str) -> Result<(), IoError> {
        if let Some(capture) = self.captures.last_mut() {
            capture.push_str(text);
        } else {
            self.body.push_str(text);
        }
        self.check(0)
    }

    fn begin_capture(&mut self) {
        self.captures.push(String::new());
    }

    fn end_capture(&mut self) -> String {
        self.captures.pop().unwrap_or_default()
    }

    fn push_def(&mut self, text: &str) -> Result<(), IoError> {
        self.defs.push_str(text);
        self.check(0)
    }
}

struct Renderer<'a> {
    document: &'a Document,
    writer: Writer<'a>,
    visited: usize,
    bounds: Rect,
    assets: usize,
    asset_bytes: u64,
}

enum Geometry {
    RoundedRect {
        width: f64,
        height: f64,
        radii: CornerRadii,
    },
    Ellipse {
        width: f64,
        height: f64,
    },
    Line {
        width: f64,
        height: f64,
    },
    Polygon {
        points: String,
    },
    Path {
        d: String,
        evenodd: bool,
    },
}

struct PaintAttr {
    value: String,
    opacity: f32,
}

impl Renderer<'_> {
    fn claim_asset(&mut self, bytes: usize) -> Result<(), IoError> {
        let count = self.assets.saturating_add(1);
        if count > self.writer.limits.max_assets {
            return Err(IoError::LimitExceeded {
                kind: "assets",
                limit: u64::try_from(self.writer.limits.max_assets).unwrap_or(u64::MAX),
                actual: u64::try_from(count).unwrap_or(u64::MAX),
            });
        }
        let total = self
            .asset_bytes
            .saturating_add(u64::try_from(bytes).unwrap_or(u64::MAX));
        if total > self.writer.limits.max_total_assets_bytes {
            return Err(IoError::LimitExceeded {
                kind: "total asset bytes",
                limit: self.writer.limits.max_total_assets_bytes,
                actual: total,
            });
        }
        self.assets = count;
        self.asset_bytes = total;
        Ok(())
    }

    fn next_id(&mut self, prefix: &str) -> String {
        self.writer.next_id = self.writer.next_id.saturating_add(1);
        format!("{prefix}-{}", self.writer.next_id)
    }

    fn render_node(&mut self, id: NodeId, depth: usize) -> Result<(), IoError> {
        let document = self.document;
        let Some(node) = document.get(id) else {
            return Ok(());
        };
        self.visited = self.visited.saturating_add(1);
        let visited = u64::try_from(self.visited).unwrap_or(u64::MAX);
        let node_limit = u64::try_from(self.writer.limits.max_nodes).unwrap_or(u64::MAX);
        if visited > node_limit {
            return Err(IoError::LimitExceeded {
                kind: "nodes",
                limit: node_limit,
                actual: visited,
            });
        }
        let depth_limit = u64::try_from(self.writer.limits.max_depth).unwrap_or(u64::MAX);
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
        let opacity = node.opacity.clamp(0.0, 1.0);
        let transform = node.transform;
        if !transform.is_valid() {
            return Ok(());
        }
        let width = f64::from(transform.width);
        let height = f64::from(transform.height);
        let geometry = geometry_for_node(node);
        let has_shape = geometry.is_some() && has_visible_shape_paint(node);
        let text_payload = node
            .text
            .as_deref()
            .filter(|payload| !payload.content.is_empty());
        let has_text = text_payload.is_some()
            && matches!(
                node.kind,
                NodeKind::Text | NodeKind::Spec | NodeKind::Sticky | NodeKind::ShapeWithText
            );
        let has_children = !node.children.is_empty();
        if !has_shape && !has_text && !has_children {
            return Ok(());
        }

        let filter_id = self.effect_filter(node)?;
        let clip_id = if node.clip_content && transform.width > 0.0 && transform.height > 0.0 {
            let id = self.next_id("clip");
            let def = format!(
                "<clipPath id=\"{id}\"><rect x=\"0\" y=\"0\" width=\"{}\" height=\"{}\"/></clipPath>\n",
                format_number(width),
                format_number(height)
            );
            self.writer.push_def(&def)?;
            Some(id)
        } else {
            None
        };

        let mut attrs = String::new();
        let mut transforms = Vec::new();
        if transform.x != 0.0 || transform.y != 0.0 {
            transforms.push(format!(
                "translate({} {})",
                format_number(f64::from(transform.x)),
                format_number(f64::from(transform.y))
            ));
        }
        if transform.rotation != 0.0 {
            transforms.push(format!(
                "rotate({} {} {})",
                format_number(f64::from(transform.rotation)),
                format_number(width * 0.5),
                format_number(height * 0.5)
            ));
        }
        if !transforms.is_empty() {
            attrs.push_str(&format!(" transform=\"{}\"", transforms.join(" ")));
        }
        if opacity < 1.0 {
            attrs.push_str(&format!(
                " opacity=\"{}\"",
                format_number(f64::from(opacity))
            ));
        }
        if let Some(clip_id) = &clip_id {
            attrs.push_str(&format!(" clip-path=\"url(#{clip_id})\""));
        }
        if let Some(filter_id) = &filter_id {
            attrs.push_str(&format!(" filter=\"url(#{filter_id})\""));
        }
        if let Some(blend) = blend_mode_name(node.blend_mode) {
            attrs.push_str(&format!(" style=\"mix-blend-mode: {blend}\""));
        }
        if !node.name.is_empty() {
            attrs.push_str(&format!(
                " data-name=\"{}\"",
                escape_attr(node.name.as_str())
            ));
        }
        self.writer.push_body(&format!("<g{attrs}>\n"))?;

        if has_shape && let Some(geometry) = geometry {
            self.write_shape(node, &geometry)?;
        }
        if has_text && let Some(payload) = text_payload {
            self.write_text(node, payload)?;
        }
        let children = node.children.clone();
        self.render_children(&children, depth.saturating_add(1))?;
        self.writer.push_body("</g>\n")
    }

    fn render_children(&mut self, children: &[NodeId], depth: usize) -> Result<(), IoError> {
        let mut index = 0usize;
        while index < children.len() {
            let is_mask = self
                .document
                .get(children[index])
                .is_some_and(|node| node.visible && node.is_mask);
            if !is_mask {
                self.render_node(children[index], depth)?;
                index = index.saturating_add(1);
                continue;
            }
            let start = index;
            while index < children.len()
                && self
                    .document
                    .get(children[index])
                    .is_some_and(|node| node.visible && node.is_mask)
            {
                index = index.saturating_add(1);
            }
            let mask_start = index;
            while index < children.len()
                && !self
                    .document
                    .get(children[index])
                    .is_some_and(|node| node.visible && node.is_mask)
            {
                index = index.saturating_add(1);
            }
            if mask_start == index {
                continue;
            }
            let mask_ids = &children[start..mask_start];
            let masked_ids = &children[mask_start..index];
            let mut mask_content = String::new();
            let mut mask_type = MaskType::Vector;
            let mut has_mask_type = false;
            for mask_id in mask_ids {
                let Some(mask_node) = self.document.get(*mask_id) else {
                    continue;
                };
                if !has_mask_type || mask_node.mask_type == MaskType::Luminance {
                    mask_type = mask_node.mask_type;
                    has_mask_type = true;
                }
                self.writer.begin_capture();
                self.render_node(*mask_id, depth)?;
                mask_content.push_str(&self.writer.end_capture());
            }
            if mask_content.is_empty() {
                continue;
            }
            let mask_id = self.next_id("mask");
            let mask_kind = match mask_type {
                MaskType::Luminance => "luminance",
                MaskType::Alpha | MaskType::Vector => "alpha",
            };
            let bounds = self.bounds;
            let pad_x = bounds.width * 0.5;
            let pad_y = bounds.height * 0.5;
            let def = format!(
                "<mask id=\"{mask_id}\" maskUnits=\"userSpaceOnUse\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" mask-type=\"{mask_kind}\">{mask_content}</mask>\n",
                format_number(f64::from(bounds.x - pad_x)),
                format_number(f64::from(bounds.y - pad_y)),
                format_number(f64::from(bounds.width + pad_x * 2.0)),
                format_number(f64::from(bounds.height + pad_y * 2.0)),
            );
            self.writer.push_def(&def)?;
            self.writer.begin_capture();
            for child in masked_ids {
                self.render_node(*child, depth)?;
            }
            let masked = self.writer.end_capture();
            self.writer
                .push_body(&format!("<g mask=\"url(#{mask_id})\">\n{masked}</g>\n"))?;
        }
        Ok(())
    }

    fn write_shape(&mut self, node: &Node, geometry: &Geometry) -> Result<(), IoError> {
        let (tag, geometry_attrs) = geometry_markup(geometry);
        let mut emitted = false;
        let mut image_fill_emitted = false;
        if node.kind == NodeKind::Rectangle
            && let Geometry::RoundedRect { radii, .. } = geometry
            && radii.top_left <= 0.0
            && radii.top_right <= 0.0
            && radii.bottom_right <= 0.0
            && radii.bottom_left <= 0.0
            && let Some(fill) = node.fills.iter().find(|fill| {
                fill.visible
                    && matches!(
                        &fill.kind,
                        PaintKind::Image(image)
                            if image.scale_mode != open_pencil_graph::ImageScaleMode::Tile
                    )
            })
            && fill.opacity.is_finite()
            && fill.opacity > 0.0
            && let PaintKind::Image(image) = &fill.kind
            && let Some(href) =
                super::image::export_image_href(image.image_ref.as_str(), self.writer.limits)?
        {
            let preserve = match image.scale_mode {
                open_pencil_graph::ImageScaleMode::Fill => "xMidYMid slice",
                open_pencil_graph::ImageScaleMode::Fit => "xMidYMid meet",
                open_pencil_graph::ImageScaleMode::Crop => "none",
                open_pencil_graph::ImageScaleMode::Tile => "xMidYMid slice",
            };
            let href_len = href.len();
            let mut element = format!(
                "<image x=\"0\" y=\"0\" width=\"{}\" height=\"{}\" preserveAspectRatio=\"{preserve}\" href=\"{}\"",
                format_number(f64::from(node.transform.width)),
                format_number(f64::from(node.transform.height)),
                escape_attr(&href)
            );
            self.claim_asset(href_len)?;
            let combined = fill.opacity.clamp(0.0, 1.0);
            if combined < 1.0 {
                element.push_str(&format!(
                    " opacity=\"{}\"",
                    format_number(f64::from(combined))
                ));
            }
            element.push_str("/>\n");
            self.writer.push_body(&element)?;
            emitted = true;
            image_fill_emitted = true;
        }
        for fill in &node.fills {
            if !fill.visible {
                continue;
            }
            if image_fill_emitted && matches!(fill.kind, PaintKind::Image(_)) {
                continue;
            }
            if let Some(paint) = self.paint_attrs(fill)? {
                emitted = true;
                let mut element = format!("<{tag} {geometry_attrs} fill=\"{}\"", paint.value);
                if paint.opacity < 1.0 {
                    element.push_str(&format!(
                        " fill-opacity=\"{}\"",
                        format_number(f64::from(paint.opacity))
                    ));
                }
                if let Geometry::Path { evenodd: true, .. } = geometry {
                    element.push_str(" fill-rule=\"evenodd\"");
                }
                element.push_str("/>\n");
                self.writer.push_body(&element)?;
            }
        }
        for stroke in &node.strokes {
            if !stroke.visible || !stroke.paint.visible {
                continue;
            }
            if !stroke.weight.is_finite() || stroke.weight <= 0.0 {
                continue;
            }
            if let Some(paint) = self.paint_attrs(&stroke.paint)? {
                emitted = true;
                let mut element = format!(
                    "<{tag} {geometry_attrs} fill=\"none\" stroke=\"{}\" stroke-width=\"{}\"",
                    paint.value,
                    format_number(f64::from(stroke.weight))
                );
                if paint.opacity < 1.0 {
                    element.push_str(&format!(
                        " stroke-opacity=\"{}\"",
                        format_number(f64::from(paint.opacity))
                    ));
                }
                match stroke.cap {
                    StrokeCap::Butt => {}
                    StrokeCap::Round => element.push_str(" stroke-linecap=\"round\""),
                    StrokeCap::Square => element.push_str(" stroke-linecap=\"square\""),
                }
                match stroke.join {
                    StrokeJoin::Miter => {}
                    StrokeJoin::Round => element.push_str(" stroke-linejoin=\"round\""),
                    StrokeJoin::Bevel => element.push_str(" stroke-linejoin=\"bevel\""),
                }
                let dashes: Vec<String> = stroke
                    .dash_pattern
                    .iter()
                    .filter(|dash| dash.is_finite() && **dash >= 0.0)
                    .map(|dash| format_number(f64::from(*dash)))
                    .collect();
                if !dashes.is_empty() {
                    element.push_str(&format!(" stroke-dasharray=\"{}\"", dashes.join(" ")));
                }
                element.push_str("/>\n");
                self.writer.push_body(&element)?;
            }
        }
        if !emitted {
            self.writer.check(0)?;
        }
        Ok(())
    }

    fn write_text(&mut self, node: &Node, payload: &TextPayload) -> Result<(), IoError> {
        let paints: Vec<Paint> = if matches!(node.kind, NodeKind::Sticky | NodeKind::ShapeWithText)
        {
            vec![Paint::solid(Color::BLACK)]
        } else {
            node.fills.clone()
        };
        let mut paint_attr = None;
        for paint in &paints {
            if !paint.visible {
                continue;
            }
            if let Some(attr) = self.paint_attrs(paint)? {
                paint_attr = Some(attr);
                break;
            }
        }
        let Some(paint_attr) = paint_attr else {
            return Ok(());
        };
        let font_size = if payload.font_size.is_finite() && payload.font_size > 0.0 {
            f64::from(payload.font_size)
        } else {
            16.0
        };
        let line_height = payload
            .line_height
            .filter(|height| height.is_finite() && *height > 0.0)
            .map_or(font_size * 1.2, f64::from);
        let lines: Vec<&str> = payload.content.split('\n').collect();
        let width = f64::from(node.transform.width.max(0.0));
        let height = f64::from(node.transform.height.max(0.0));
        let (x, anchor) = match payload.align {
            TextAlign::Left | TextAlign::Justified => (0.0, None),
            TextAlign::Center => (width * 0.5, Some("middle")),
            TextAlign::Right => (width, Some("end")),
        };
        let total_height = line_height * lines.len() as f64;
        let top = match payload.vertical_align {
            VerticalAlign::Top => 0.0,
            VerticalAlign::Center => (height - total_height) * 0.5,
            VerticalAlign::Bottom => height - total_height,
        };
        let baseline = top + font_size;
        let mut text = format!(
            "<text x=\"{}\" y=\"{}\" font-family=\"{}\" font-size=\"{}\" font-weight=\"{}\"",
            format_number(x),
            format_number(baseline),
            escape_attr(if payload.font_family.trim().is_empty() {
                "Inter"
            } else {
                payload.font_family.as_str()
            }),
            format_number(font_size),
            payload.font_weight
        );
        if payload.italic {
            text.push_str(" font-style=\"italic\"");
        }
        if let Some(anchor) = anchor {
            text.push_str(&format!(" text-anchor=\"{anchor}\""));
        }
        if payload.letter_spacing.is_finite() && payload.letter_spacing != 0.0 {
            text.push_str(&format!(
                " letter-spacing=\"{}\"",
                format_number(f64::from(payload.letter_spacing))
            ));
        }
        text.push_str(&format!(" fill=\"{}\"", paint_attr.value));
        if paint_attr.opacity < 1.0 {
            text.push_str(&format!(
                " fill-opacity=\"{}\"",
                format_number(f64::from(paint_attr.opacity))
            ));
        }
        if !payload.runs.is_empty() {
            text.push_str(" xml:space=\"preserve\"");
        }
        text.push('>');
        if payload.runs.is_empty() {
            if lines.len() == 1 {
                text.push_str(&escape_text(lines.first().copied().unwrap_or("")));
            } else {
                for (index, line) in lines.iter().enumerate() {
                    let dy = if index == 0 { 0.0 } else { line_height };
                    text.push_str(&format!(
                        "<tspan x=\"{}\" dy=\"{}\">{}</tspan>",
                        format_number(x),
                        format_number(dy),
                        escape_text(line)
                    ));
                }
            }
        } else {
            push_text_runs(&mut text, payload, line_height, x);
        }
        text.push_str("</text>\n");
        self.writer.push_body(&text)?;
        Ok(())
    }

    fn paint_attrs(&mut self, paint: &Paint) -> Result<Option<PaintAttr>, IoError> {
        if !paint.visible || !paint.opacity.is_finite() || paint.opacity <= 0.0 {
            return Ok(None);
        }
        let opacity = paint.opacity.clamp(0.0, 1.0);
        match &paint.kind {
            PaintKind::Solid(color) => {
                let color = sanitize_color(*color);
                let combined = opacity * color.a;
                if combined <= 0.0 {
                    return Ok(None);
                }
                Ok(Some(PaintAttr {
                    value: hex_color(color),
                    opacity: combined,
                }))
            }
            PaintKind::LinearGradient { stops, from, to } => {
                if !from.is_finite() || !to.is_finite() {
                    return Ok(None);
                }
                let Some(stops) = sanitized_stops(stops) else {
                    return Ok(None);
                };
                let id = self.next_id("grad");
                let mut def = format!(
                    "<linearGradient id=\"{id}\" gradientUnits=\"userSpaceOnUse\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\">\n",
                    format_number(f64::from(from.x)),
                    format_number(f64::from(from.y)),
                    format_number(f64::from(to.x)),
                    format_number(f64::from(to.y))
                );
                push_stops(&mut def, &stops);
                def.push_str("</linearGradient>\n");
                self.writer.push_def(&def)?;
                Ok(Some(PaintAttr {
                    value: format!("url(#{id})"),
                    opacity,
                }))
            }
            PaintKind::RadialGradient {
                stops,
                center,
                radius,
            } => {
                if !center.is_finite() || !radius.is_finite() || *radius <= 0.0 {
                    return Ok(None);
                }
                let Some(stops) = sanitized_stops(stops) else {
                    return Ok(None);
                };
                let id = self.next_id("grad");
                let mut def = format!(
                    "<radialGradient id=\"{id}\" gradientUnits=\"userSpaceOnUse\" cx=\"{}\" cy=\"{}\" r=\"{}\">\n",
                    format_number(f64::from(center.x)),
                    format_number(f64::from(center.y)),
                    format_number(f64::from(*radius))
                );
                push_stops(&mut def, &stops);
                def.push_str("</radialGradient>\n");
                self.writer.push_def(&def)?;
                Ok(Some(PaintAttr {
                    value: format!("url(#{id})"),
                    opacity,
                }))
            }
            PaintKind::Image(image) => {
                let Some(href) =
                    super::image::export_image_href(image.image_ref.as_str(), self.writer.limits)?
                else {
                    return Ok(None);
                };
                let preserve = match image.scale_mode {
                    open_pencil_graph::ImageScaleMode::Fill => "xMidYMid slice",
                    open_pencil_graph::ImageScaleMode::Fit => "xMidYMid meet",
                    open_pencil_graph::ImageScaleMode::Crop => "none",
                    open_pencil_graph::ImageScaleMode::Tile => "xMidYMid slice",
                };
                let tile = if image.scale_mode == open_pencil_graph::ImageScaleMode::Tile {
                    "0.25"
                } else {
                    "1"
                };
                self.claim_asset(href.len())?;
                let id = self.next_id("pattern");
                let def = format!(
                    "<pattern id=\"{id}\" patternUnits=\"objectBoundingBox\" width=\"{tile}\" height=\"{tile}\"><image href=\"{}\" width=\"{tile}\" height=\"{tile}\" preserveAspectRatio=\"{preserve}\"/></pattern>\n",
                    escape_attr(&href)
                );
                self.writer.push_def(&def)?;
                Ok(Some(PaintAttr {
                    value: format!("url(#{id})"),
                    opacity,
                }))
            }
            PaintKind::MeshGradient(mesh) => {
                let fallback = mesh
                    .points
                    .iter()
                    .find(|point| point.color.is_finite())
                    .map_or(Color::from_rgb8(0xd1, 0xd1, 0xd1), |point| {
                        sanitize_color(point.color)
                    });
                let color = sanitize_color(fallback);
                let combined = opacity * color.a;
                if combined <= 0.0 {
                    return Ok(None);
                }
                Ok(Some(PaintAttr {
                    value: hex_color(color),
                    opacity: combined,
                }))
            }
            PaintKind::Shader(shader) => {
                let color = sanitize_color(shader.fallback);
                let combined = opacity * color.a;
                if combined <= 0.0 {
                    return Ok(None);
                }
                Ok(Some(PaintAttr {
                    value: hex_color(color),
                    opacity: combined,
                }))
            }
        }
    }

    fn effect_filter(&mut self, node: &Node) -> Result<Option<String>, IoError> {
        let mut shadow = None;
        let mut blur = None;
        for effect in &node.effects {
            match effect {
                Effect::DropShadow(value) if value.visible && shadow.is_none() => {
                    shadow = Some(*value);
                }
                Effect::LayerBlur(value) if value.visible && blur.is_none() => {
                    blur = Some(value.radius);
                }
                _ => {}
            }
        }
        if let Some(shadow) = shadow {
            if !shadow.color.is_finite() || !shadow.offset.is_finite() || !shadow.blur.is_finite() {
                return Ok(None);
            }
            let id = self.next_id("filter");
            let color = sanitize_color(shadow.color);
            let blur_std = f64::from(shadow.blur.max(0.0) * 0.5);
            let spread = f64::from(shadow.spread);
            let (morphology, blur_input) = if spread.abs() > 1.0e-6 {
                let operator = if spread > 0.0 { "dilate" } else { "erode" };
                (
                    format!(
                        "<feMorphology in=\"SourceAlpha\" operator=\"{operator}\" radius=\"{}\"/>",
                        format_number(spread.abs())
                    ),
                    String::from("spread"),
                )
            } else {
                (String::new(), String::from("SourceAlpha"))
            };
            let def = format!(
                "<filter id=\"{id}\" x=\"-50%\" y=\"-50%\" width=\"200%\" height=\"200%\">{morphology}<feGaussianBlur in=\"{blur_input}\" stdDeviation=\"{}\"/><feOffset dx=\"{}\" dy=\"{}\" result=\"offsetblur\"/><feFlood flood-color=\"{}\" flood-opacity=\"{}\"/><feComposite in2=\"offsetblur\" operator=\"in\"/><feMerge><feMergeNode/><feMergeNode in=\"SourceGraphic\"/></feMerge></filter>\n",
                format_number(blur_std),
                format_number(f64::from(shadow.offset.x)),
                format_number(f64::from(shadow.offset.y)),
                hex_color(color),
                format_number(f64::from(color.a)),
            );
            self.writer.push_def(&def)?;
            return Ok(Some(id));
        }
        if let Some(radius) = blur
            && radius.is_finite()
            && radius > 0.0
        {
            let id = self.next_id("filter");
            let def = format!(
                "<filter id=\"{id}\" x=\"-50%\" y=\"-50%\" width=\"200%\" height=\"200%\"><feGaussianBlur stdDeviation=\"{}\"/></filter>\n",
                format_number(f64::from(radius.max(0.0) * 0.5))
            );
            self.writer.push_def(&def)?;
            return Ok(Some(id));
        }
        Ok(None)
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
        })
}

fn geometry_for_node(node: &Node) -> Option<Geometry> {
    let width = f64::from(node.transform.width);
    let height = f64::from(node.transform.height);
    match node.kind {
        NodeKind::Vector => {
            if let Some(d) = svg_path_data(node)
                && !d.trim().is_empty()
            {
                let evenodd = node.plugin_data.get(SVG_FILL_RULE_KEY).is_some_and(
                    |value| matches!(value, DataValue::String(text) if text == "evenodd"),
                );
                return Some(Geometry::Path { d, evenodd });
            }
            if width > 0.0 && height > 0.0 {
                Some(Geometry::RoundedRect {
                    width,
                    height,
                    radii: clamped_radii(node.corner_radius, width, height),
                })
            } else {
                None
            }
        }
        NodeKind::Rectangle
        | NodeKind::Frame
        | NodeKind::Component
        | NodeKind::ComponentSet
        | NodeKind::Instance
        | NodeKind::Section
        | NodeKind::Slide
        | NodeKind::SlideRow
        | NodeKind::SlideGrid
        | NodeKind::Sticky
        | NodeKind::ShapeWithText => {
            if width > 0.0 && height > 0.0 {
                Some(Geometry::RoundedRect {
                    width,
                    height,
                    radii: clamped_radii(node.corner_radius, width, height),
                })
            } else {
                None
            }
        }
        NodeKind::Ellipse => {
            if width > 0.0 && height > 0.0 {
                Some(Geometry::Ellipse { width, height })
            } else {
                None
            }
        }
        NodeKind::Line => {
            if width != 0.0 || height != 0.0 {
                Some(Geometry::Line { width, height })
            } else {
                None
            }
        }
        NodeKind::Polygon => {
            if width > 0.0 && height > 0.0 {
                Some(Geometry::Polygon {
                    points: polygon_points(width, height, DEFAULT_POLYGON_SIDES),
                })
            } else {
                None
            }
        }
        NodeKind::Star => {
            if width > 0.0 && height > 0.0 {
                Some(Geometry::Polygon {
                    points: star_points(
                        width,
                        height,
                        DEFAULT_STAR_POINTS,
                        f64::from(DEFAULT_STAR_INNER_RATIO),
                    ),
                })
            } else {
                None
            }
        }
        NodeKind::Group
        | NodeKind::Text
        | NodeKind::Spec
        | NodeKind::Canvas
        | NodeKind::BooleanOperation
        | NodeKind::Connector => None,
    }
}

fn svg_path_data(node: &Node) -> Option<String> {
    match node.plugin_data.get(SVG_PATH_KEY)? {
        DataValue::String(text) => Some(text.to_string()),
        _ => None,
    }
}

fn clamped_radii(radii: CornerRadii, width: f64, height: f64) -> CornerRadii {
    let limit = width.min(height) * 0.5;
    let clamp = |value: f32| -> f32 {
        if value.is_finite() {
            to_f32(f64::from(value).clamp(0.0, limit.max(0.0)))
        } else {
            0.0
        }
    };
    CornerRadii {
        top_left: clamp(radii.top_left),
        top_right: clamp(radii.top_right),
        bottom_right: clamp(radii.bottom_right),
        bottom_left: clamp(radii.bottom_left),
    }
}

fn geometry_markup(geometry: &Geometry) -> (String, String) {
    match geometry {
        Geometry::RoundedRect {
            width,
            height,
            radii,
        } => {
            let all_equal = (radii.top_left - radii.top_right).abs() < 1.0e-6
                && (radii.top_right - radii.bottom_right).abs() < 1.0e-6
                && (radii.bottom_right - radii.bottom_left).abs() < 1.0e-6;
            if all_equal {
                let mut attrs = format!(
                    "width=\"{}\" height=\"{}\"",
                    format_number(*width),
                    format_number(*height)
                );
                if radii.top_left > 0.0 {
                    attrs.push_str(&format!(
                        " rx=\"{}\" ry=\"{}\"",
                        format_number(f64::from(radii.top_left)),
                        format_number(f64::from(radii.top_left))
                    ));
                }
                (String::from("rect"), attrs)
            } else {
                let d = rounded_rect_path(*width, *height, *radii);
                (String::from("path"), format!("d=\"{}\"", escape_attr(&d)))
            }
        }
        Geometry::Ellipse { width, height } => (
            String::from("ellipse"),
            format!(
                "cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\"",
                format_number(width * 0.5),
                format_number(height * 0.5),
                format_number(width * 0.5),
                format_number(height * 0.5)
            ),
        ),
        Geometry::Line { width, height } => (
            String::from("line"),
            format!(
                "x1=\"0\" y1=\"0\" x2=\"{}\" y2=\"{}\"",
                format_number(*width),
                format_number(*height)
            ),
        ),
        Geometry::Polygon { points } => (String::from("polygon"), format!("points=\"{points}\"")),
        Geometry::Path { d, .. } => (String::from("path"), format!("d=\"{}\"", escape_attr(d))),
    }
}

fn rounded_rect_path(width: f64, height: f64, radii: CornerRadii) -> String {
    let tl = f64::from(radii.top_left);
    let tr = f64::from(radii.top_right);
    let br = f64::from(radii.bottom_right);
    let bl = f64::from(radii.bottom_left);
    let number = format_number;
    let mut path = format!("M {} 0 L {} 0 ", number(tl), number(width - tr));
    if tr > 0.0 {
        path.push_str(&format!(
            "A {} {} 0 0 1 {} {} ",
            number(tr),
            number(tr),
            number(width),
            number(tr)
        ));
    }
    path.push_str(&format!("L {} {} ", number(width), number(height - br)));
    if br > 0.0 {
        path.push_str(&format!(
            "A {} {} 0 0 1 {} {} ",
            number(br),
            number(br),
            number(width - br),
            number(height)
        ));
    }
    path.push_str(&format!("L {} {} ", number(bl), number(height)));
    if bl > 0.0 {
        path.push_str(&format!(
            "A {} {} 0 0 1 0 {} ",
            number(bl),
            number(bl),
            number(height - bl)
        ));
    }
    path.push_str(&format!("L 0 {} ", number(tl)));
    if tl > 0.0 {
        path.push_str(&format!(
            "A {} {} 0 0 1 {} 0 ",
            number(tl),
            number(tl),
            number(tl)
        ));
    }
    path.push('Z');
    path
}

fn polygon_points(width: f64, height: f64, sides: u32) -> String {
    let sides = sides.clamp(3, MAX_POLYGON_SIDES);
    let cx = width * 0.5;
    let cy = height * 0.5;
    let mut points = String::new();
    for index in 0..sides {
        let angle = -FRAC_PI_2 + TAU * f64::from(index) / f64::from(sides);
        if index > 0 {
            points.push(' ');
        }
        points.push_str(&format_number(cx + cx * angle.cos()));
        points.push(',');
        points.push_str(&format_number(cy + cy * angle.sin()));
    }
    points
}

fn star_points(width: f64, height: f64, points: u32, inner_ratio: f64) -> String {
    let points = points.clamp(1, MAX_STAR_POINTS);
    let ratio = if inner_ratio.is_finite() {
        inner_ratio.clamp(0.0, 1.0)
    } else {
        0.382
    };
    let cx = width * 0.5;
    let cy = height * 0.5;
    let total = points.saturating_mul(2);
    let mut output = String::new();
    for index in 0..total {
        let angle = -FRAC_PI_2 + PI * f64::from(index) / f64::from(points);
        let scale = if index % 2 == 0 { 1.0 } else { ratio };
        if index > 0 {
            output.push(' ');
        }
        output.push_str(&format_number(cx + cx * scale * angle.cos()));
        output.push(',');
        output.push_str(&format_number(cy + cy * scale * angle.sin()));
    }
    output
}

fn sanitized_stops(stops: &[GradientStop]) -> Option<Vec<GradientStop>> {
    let mut output: Vec<GradientStop> = stops
        .iter()
        .filter_map(|stop| {
            if stop.position.is_finite() && stop.color.is_finite() {
                Some(GradientStop {
                    position: stop.position.clamp(0.0, 1.0),
                    color: sanitize_color(stop.color),
                })
            } else {
                None
            }
        })
        .collect();
    if output.is_empty() {
        return None;
    }
    if !output.iter().any(|stop| stop.color.a > 0.0) {
        return None;
    }
    output.sort_by(|left, right| left.position.total_cmp(&right.position));
    Some(output)
}

fn push_stops(def: &mut String, stops: &[GradientStop]) {
    for stop in stops {
        def.push_str(&format!(
            "<stop offset=\"{}\" stop-color=\"{}\"",
            format_number(f64::from(stop.position)),
            hex_color(stop.color)
        ));
        if stop.color.a < 1.0 {
            def.push_str(&format!(
                " stop-opacity=\"{}\"",
                format_number(f64::from(stop.color.a))
            ));
        }
        def.push_str("/>\n");
    }
}

fn sanitize_color(color: Color) -> Color {
    let channel = |value: f32| {
        if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    Color::new(
        channel(color.r),
        channel(color.g),
        channel(color.b),
        channel(color.a),
    )
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the channel is clamped to 0..=1 before scaling and rounding into u8"
)]
fn channel_to_u8(value: f32) -> u8 {
    (f64::from(value.clamp(0.0, 1.0)) * 255.0).round() as u8
}

fn hex_color(color: Color) -> String {
    let color = sanitize_color(color);
    format!(
        "#{:02x}{:02x}{:02x}",
        channel_to_u8(color.r),
        channel_to_u8(color.g),
        channel_to_u8(color.b)
    )
}

fn blend_mode_name(mode: BlendMode) -> Option<&'static str> {
    Some(match mode {
        BlendMode::Normal | BlendMode::PassThrough => return None,
        BlendMode::Multiply => "multiply",
        BlendMode::Screen => "screen",
        BlendMode::Overlay => "overlay",
        BlendMode::Darken => "darken",
        BlendMode::Lighten => "lighten",
        BlendMode::ColorDodge => "color-dodge",
        BlendMode::ColorBurn => "color-burn",
        BlendMode::HardLight => "hard-light",
        BlendMode::SoftLight => "soft-light",
        BlendMode::Difference => "difference",
        BlendMode::Exclusion => "exclusion",
        BlendMode::Hue => "hue",
        BlendMode::Saturation => "saturation",
        BlendMode::Color => "color",
        BlendMode::Luminosity => "luminosity",
    })
}

fn escape_text(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for character in text.chars() {
        if !is_xml_char(character) {
            output.push('\u{FFFD}');
            continue;
        }
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            _ => output.push(character),
        }
    }
    output
}

fn escape_attr(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for character in text.chars() {
        if !is_xml_char(character) {
            output.push('\u{FFFD}');
            continue;
        }
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&apos;"),
            _ => output.push(character),
        }
    }
    output
}

fn push_text_runs(out: &mut String, payload: &TextPayload, line_height: f64, x: f64) {
    let content = payload.content.as_ref();
    let line_ranges = text_line_ranges(content);
    let mut runs: Vec<&open_pencil_graph::TextRun> = payload.runs.iter().collect();
    runs.sort_by_key(|run| run.start);
    let multiline = line_ranges.len() > 1;
    for (line_index, (line_start, line_end)) in line_ranges.iter().copied().enumerate() {
        let mut line = String::new();
        if multiline {
            let dy = if line_index == 0 { 0.0 } else { line_height };
            line.push_str(&format!(
                "<tspan x=\"{}\" dy=\"{}\">",
                format_number(x),
                format_number(dy)
            ));
        }
        let mut cursor = line_start;
        for run in &runs {
            if run.end <= line_start || run.start >= line_end {
                continue;
            }
            let run_start = run.start.max(line_start);
            let run_end = run.end.min(line_end);
            if run_start > cursor {
                line.push_str(&escape_text(content.get(cursor..run_start).unwrap_or("")));
            }
            let mut attrs = String::new();
            if let Some(family) = &run.font_family {
                attrs.push_str(&format!(
                    " font-family=\"{}\"",
                    escape_attr(family.as_str())
                ));
            }
            if let Some(size) = run.font_size {
                attrs.push_str(&format!(
                    " font-size=\"{}\"",
                    format_number(f64::from(size))
                ));
            }
            if let Some(weight) = run.font_weight {
                attrs.push_str(&format!(" font-weight=\"{weight}\""));
            }
            if run.italic == Some(true) {
                attrs.push_str(" font-style=\"italic\"");
            }
            if let Some(spacing) = run.letter_spacing {
                attrs.push_str(&format!(
                    " letter-spacing=\"{}\"",
                    format_number(f64::from(spacing))
                ));
            }
            if let Some(color) = run.color {
                let color = sanitize_color(color);
                attrs.push_str(&format!(" fill=\"{}\"", hex_color(color)));
                if color.a < 1.0 {
                    attrs.push_str(&format!(
                        " fill-opacity=\"{}\"",
                        format_number(f64::from(color.a))
                    ));
                }
            }
            if let Some(decoration) = run.decoration {
                match decoration {
                    open_pencil_graph::TextDecoration::Underline => {
                        attrs.push_str(" text-decoration=\"underline\"");
                    }
                    open_pencil_graph::TextDecoration::Strikethrough => {
                        attrs.push_str(" text-decoration=\"line-through\"");
                    }
                    open_pencil_graph::TextDecoration::None => {}
                }
            }
            if let Some(shift) = match run.baseline_shift {
                open_pencil_graph::BaselineShift::Superscript => Some("super"),
                open_pencil_graph::BaselineShift::Subscript => Some("sub"),
                open_pencil_graph::BaselineShift::None => None,
            } {
                attrs.push_str(&format!(" baseline-shift=\"{shift}\""));
            }
            line.push_str(&format!(
                "<tspan{attrs}>{}</tspan>",
                escape_text(content.get(run_start..run_end).unwrap_or(""))
            ));
            cursor = cursor.max(run_end);
        }
        if cursor < line_end {
            line.push_str(&escape_text(content.get(cursor..line_end).unwrap_or("")));
        }
        if multiline {
            line.push_str("</tspan>");
        }
        out.push_str(&line);
    }
}

fn text_line_ranges(content: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut start = 0usize;
    for (index, character) in content.char_indices() {
        if character == '\n' {
            ranges.push((start, index));
            start = index.saturating_add(1);
        }
    }
    ranges.push((start, content.len()));
    ranges
}

fn is_xml_char(character: char) -> bool {
    matches!(character, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}
