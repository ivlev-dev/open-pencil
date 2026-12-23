//! SVG import into a one-page `Document`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use open_pencil_graph::{
    Blur, BoxShadow, Color, CornerRadii, DataValue, Document, DocumentKind, Effect, GradientStop,
    ImagePaint, ImageScaleMode, MaskType, NodeId, NodeKind, Paint, PaintKind, Point,
    SourceMetadata, Stroke, StrokeAlign, TextAlign, TextPayload, TextRun, Transform, VerticalAlign,
};
use roxmltree::{Document as XmlDocument, Node as XmlNode, ParsingOptions};
use smol_str::SmolStr;

use super::color::{parse_color, parse_opacity};
use super::css::{DeclarationSet, Stylesheet};
use super::image::validate_data_url;
use super::math::{
    Affine, parse_length, parse_number, parse_number_list, parse_transform, to_dimension, to_f32,
};
use super::path::{
    PathError, Segment, parse_path, segments_bounds, segments_to_path, transform_segments,
    translate_segments,
};
use super::shapes::shape_segments;
use super::style::{self, Baseline, PaintValue, Style, TextAnchor};
use super::{SVG_FILL_RULE_KEY, SVG_PATH_KEY};
use crate::{IoError, IoLimits};

const MAX_USE_DEPTH: usize = 32;
const MAX_GRADIENT_CHAIN: usize = 16;
const MAX_PATH_SEGMENTS: usize = 500_000;
const DEFAULT_WIDTH: f64 = 300.0;
const DEFAULT_HEIGHT: f64 = 150.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GradientKind {
    Linear,
    Radial,
}

#[derive(Debug, Clone, Default)]
struct GradientAttrs {
    x1: Option<String>,
    y1: Option<String>,
    x2: Option<String>,
    y2: Option<String>,
    cx: Option<String>,
    cy: Option<String>,
    r: Option<String>,
    units: Option<String>,
    transform: Option<String>,
}

#[derive(Debug, Clone)]
struct GradientDef {
    kind: GradientKind,
    href: Option<String>,
    attrs: GradientAttrs,
    stops: Vec<GradientStop>,
}

struct ResolvedGradient {
    kind: GradientKind,
    attrs: GradientAttrs,
    stops: Vec<GradientStop>,
}

struct RootLayout {
    width: f64,
    height: f64,
    transform: Affine,
}

struct PaintSpace {
    local_w: f64,
    local_h: f64,
    user_origin: (f64, f64),
    user_scale: f64,
}

struct ShapeMetrics {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    rotation: f64,
}

struct Paints {
    fills: Vec<Paint>,
    strokes: Vec<Stroke>,
}

pub(crate) fn read_svg(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    let text = std::str::from_utf8(bytes).map_err(|_| IoError::InvalidSvg("SVG is not UTF-8"))?;
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let nodes_limit = u32::try_from(
        limits
            .max_svg_elements
            .saturating_mul(4)
            .saturating_add(1024),
    )
    .unwrap_or(u32::MAX);
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit,
        entity_resolver: None,
    };
    let xml = XmlDocument::parse_with_options(text, options).map_err(|error| match error {
        roxmltree::Error::DtdDetected => {
            IoError::UnsafeSvg("DOCTYPE declarations and external entities are not allowed")
        }
        roxmltree::Error::UnknownEntityReference(..)
        | roxmltree::Error::EntityReferenceLoop(..) => {
            IoError::UnsafeSvg("custom XML entities are not allowed")
        }
        roxmltree::Error::NodesLimitReached => IoError::LimitExceeded {
            kind: "svg elements",
            limit: u64::try_from(limits.max_svg_elements).unwrap_or(u64::MAX),
            actual: u64::try_from(limits.max_svg_elements.saturating_add(1)).unwrap_or(u64::MAX),
        },
        _ => IoError::InvalidSvg("malformed XML"),
    })?;
    let root = xml.root_element();
    if root.tag_name().name() != "svg" {
        return Err(IoError::InvalidSvg("root element is not <svg>"));
    }

    let stylesheet = Stylesheet::parse(root)?;
    let mut ids = HashMap::new();
    let mut gradients = HashMap::new();
    validate_tree(root, limits, &mut ids, &mut gradients, &stylesheet)?;
    let layout = parse_root_layout(root)?;
    let root_name = root
        .attribute("id")
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("SVG")
        .to_owned();
    let root_decls = stylesheet.declarations_for(root);
    if style::display_none(root, &root_decls) {
        return Err(IoError::InvalidSvg("the root SVG is hidden"));
    }

    let mut document = Document::new_named(DocumentKind::Design, root_name.as_str());
    let page = document
        .default_page()
        .ok_or(IoError::InvalidValue("document has no pages"))?;
    let mut ctx = ImportContext {
        xml: &xml,
        ids: &ids,
        gradients: &gradients,
        stylesheet: &stylesheet,
        limits,
        viewport: (layout.width, layout.height),
        created: 1,
        uses: 0,
        asset_count: 0,
        total_asset_bytes: 0,
    };
    {
        let mut tx = document.transaction();
        let frame_id = ctx.create_node(&mut tx, page, NodeKind::Frame, root_name.as_str())?;
        tx.set_transform(
            frame_id,
            Transform::new(
                0.0,
                0.0,
                to_dimension(layout.width),
                to_dimension(layout.height),
            ),
        )?;
        tx.set_clip_content(frame_id, true)?;
        let root_opacity = style::element_opacity(root, &root_decls);
        if root_opacity < 1.0 {
            tx.set_opacity(frame_id, root_opacity.clamp(0.0, 1.0))?;
        }
        let root_style = style::resolve_style(root, &root_decls, &Style::default(), ctx.viewport)?;
        ctx.set_source(&mut tx, frame_id, "svg", root.attribute("id"))?;
        let mut use_stack = Vec::new();
        for child in root.children().filter(roxmltree::Node::is_element) {
            ctx.traverse(
                &mut tx,
                frame_id,
                child,
                layout.transform,
                &root_style,
                2,
                &mut use_stack,
            )?;
        }
        tx.commit()?;
    }
    document.validate()?;
    Ok(document)
}

fn validate_tree(
    root: XmlNode<'_, '_>,
    limits: &IoLimits,
    ids: &mut HashMap<String, roxmltree::NodeId>,
    gradients: &mut HashMap<String, GradientDef>,
    stylesheet: &Stylesheet,
) -> Result<(), IoError> {
    let mut stack = vec![(root, 1usize)];
    let mut elements = 0usize;
    let max_attributes = u64::try_from(limits.max_svg_attributes).unwrap_or(u64::MAX);
    let max_depth = u64::try_from(limits.max_svg_depth).unwrap_or(u64::MAX);
    let max_string = u64::try_from(limits.max_string_bytes).unwrap_or(u64::MAX);
    while let Some((node, depth)) = stack.pop() {
        if !node.is_element() {
            continue;
        }
        elements = elements.saturating_add(1);
        let element_count = u64::try_from(elements).unwrap_or(u64::MAX);
        if elements > limits.max_svg_elements {
            return Err(IoError::LimitExceeded {
                kind: "svg elements",
                limit: u64::try_from(limits.max_svg_elements).unwrap_or(u64::MAX),
                actual: element_count,
            });
        }
        let depth_value = u64::try_from(depth).unwrap_or(u64::MAX);
        if depth_value > max_depth {
            return Err(IoError::LimitExceeded {
                kind: "svg depth",
                limit: max_depth,
                actual: depth_value,
            });
        }
        let attribute_count = u64::try_from(node.attributes().len()).unwrap_or(u64::MAX);
        if attribute_count > max_attributes {
            return Err(IoError::LimitExceeded {
                kind: "svg attributes",
                limit: max_attributes,
                actual: attribute_count,
            });
        }
        let tag = node.tag_name().name().to_ascii_lowercase();
        for attribute in node.attributes() {
            let name = attribute.name();
            let value = attribute.value();
            let value_len = u64::try_from(value.len()).unwrap_or(u64::MAX);
            if value_len > max_string {
                return Err(IoError::LimitExceeded {
                    kind: "svg attribute bytes",
                    limit: max_string,
                    actual: value_len,
                });
            }
            if name.len() > 2
                && name
                    .get(..2)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("on"))
            {
                return Err(IoError::UnsafeSvg(
                    "event handler attributes are not allowed",
                ));
            }
            if name.eq_ignore_ascii_case("href") {
                let trimmed = value.trim();
                if trimmed.starts_with('#') {
                } else if tag == "image" && trimmed.starts_with("data:") {
                    let info = validate_data_url(trimmed, limits)?;
                    let pixel_bytes = u64::from(info.width)
                        .saturating_mul(u64::from(info.height))
                        .saturating_mul(4);
                    let _ = pixel_bytes;
                } else {
                    return Err(IoError::UnsafeSvg("external references are not allowed"));
                }
            }
            check_attribute_urls(value)?;
        }
        if matches!(
            tag.as_str(),
            "script" | "foreignobject" | "iframe" | "object" | "embed" | "applet" | "canvas"
        ) {
            return Err(IoError::UnsafeSvg("active SVG content is not allowed"));
        }
        if tag == "style"
            && let Some(text) = node.text()
        {
            let length = u64::try_from(text.len()).unwrap_or(u64::MAX);
            if length > max_string {
                return Err(IoError::LimitExceeded {
                    kind: "svg style bytes",
                    limit: max_string,
                    actual: length,
                });
            }
        }
        if let Some(id) = node.attribute("id").filter(|value| !value.is_empty()) {
            ids.entry(id.to_owned()).or_insert_with(|| node.id());
            if matches!(tag.as_str(), "lineargradient" | "radialgradient")
                && let Some(definition) = parse_gradient_def(node, &tag, stylesheet)
            {
                gradients.entry(id.to_owned()).or_insert(definition);
            }
        }
        let mut children: Vec<XmlNode<'_, '_>> = node
            .children()
            .filter(roxmltree::Node::is_element)
            .collect();
        for child in children.drain(..).rev() {
            stack.push((child, depth.saturating_add(1)));
        }
    }
    Ok(())
}

fn check_attribute_urls(value: &str) -> Result<(), IoError> {
    let lower = value.to_ascii_lowercase();
    if lower.contains("javascript:") || lower.contains("vbscript:") {
        return Err(IoError::UnsafeSvg("script URLs are not allowed"));
    }
    let mut search = 0usize;
    while let Some(relative) = lower.get(search..).and_then(|rest| rest.find("url(")) {
        let start = search.saturating_add(relative).saturating_add(4);
        let Some(end_relative) = value.get(start..).and_then(|rest| rest.find(')')) else {
            return Err(IoError::InvalidSvg("malformed url() reference"));
        };
        let end = start.saturating_add(end_relative);
        let inner = value.get(start..end).unwrap_or("").trim();
        let inner = inner
            .strip_prefix('\'')
            .and_then(|text| text.strip_suffix('\''))
            .or_else(|| {
                inner
                    .strip_prefix('"')
                    .and_then(|text| text.strip_suffix('"'))
            })
            .unwrap_or(inner)
            .trim();
        if !inner.starts_with('#') {
            return Err(IoError::UnsafeSvg("external references are not allowed"));
        }
        search = end.saturating_add(1);
        if search >= lower.len() {
            break;
        }
    }
    Ok(())
}

fn parse_gradient_def(
    node: XmlNode<'_, '_>,
    tag: &str,
    stylesheet: &Stylesheet,
) -> Option<GradientDef> {
    let declarations = stylesheet.declarations_for(node);
    let value = |name: &str| -> Option<String> { style::lookup(node, &declarations, name) };
    let attrs = GradientAttrs {
        x1: value("x1"),
        y1: value("y1"),
        x2: value("x2"),
        y2: value("y2"),
        cx: value("cx"),
        cy: value("cy"),
        r: value("r"),
        units: value("gradientUnits"),
        transform: value("gradientTransform"),
    };
    let href = get_href(node)
        .and_then(parse_fragment_id)
        .map(str::to_owned);
    let mut stops = Vec::new();
    for child in node.children().filter(roxmltree::Node::is_element) {
        if !child.tag_name().name().eq_ignore_ascii_case("stop") {
            continue;
        }
        let declarations = stylesheet.declarations_for(child);
        let offset = style::lookup(child, &declarations, "offset")
            .as_deref()
            .and_then(parse_offset)
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        let mut color = style::lookup(child, &declarations, "stop-color")
            .as_deref()
            .and_then(parse_color)
            .unwrap_or(Color::BLACK);
        let stop_opacity = style::lookup(child, &declarations, "stop-opacity")
            .as_deref()
            .and_then(parse_opacity)
            .unwrap_or(1.0);
        color.a = to_f32((f64::from(color.a) * f64::from(stop_opacity)).clamp(0.0, 1.0));
        stops.push(GradientStop {
            position: to_f32(offset),
            color,
        });
    }
    Some(GradientDef {
        kind: if tag == "radialgradient" {
            GradientKind::Radial
        } else {
            GradientKind::Linear
        },
        href,
        attrs,
        stops,
    })
}

fn parse_offset(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if let Some(percent) = trimmed.strip_suffix('%') {
        parse_number(percent).map(|value| value / 100.0)
    } else {
        parse_number(trimmed)
    }
}

fn get_href<'a>(node: XmlNode<'a, '_>) -> Option<&'a str> {
    node.attributes()
        .find(|attribute| attribute.name().eq_ignore_ascii_case("href"))
        .map(|attribute| attribute.value())
}

fn parse_fragment_id(value: &str) -> Option<&str> {
    let id = value.trim().strip_prefix('#')?;
    if id.is_empty() { None } else { Some(id) }
}

fn parse_root_layout(root: XmlNode<'_, '_>) -> Result<RootLayout, IoError> {
    let view_box = match root.attribute("viewBox") {
        Some(value) => {
            let Some(numbers) = parse_number_list(value) else {
                return Err(IoError::InvalidSvg("invalid viewBox"));
            };
            let [x, y, width, height] = numbers.as_slice() else {
                return Err(IoError::InvalidSvg("invalid viewBox"));
            };
            if !x.is_finite()
                || !y.is_finite()
                || !width.is_finite()
                || !height.is_finite()
                || *width <= 0.0
                || *height <= 0.0
            {
                return Err(IoError::InvalidSvg("invalid viewBox"));
            }
            Some((*x, *y, *width, *height))
        }
        None => None,
    };
    let width_attr = root.attribute("width");
    let height_attr = root.attribute("height");
    let parsed_width = width_attr.and_then(|value| {
        parse_length(value, view_box.map(|(_, _, width, _)| width)).filter(|value| *value > 0.0)
    });
    let parsed_height = height_attr.and_then(|value| {
        parse_length(value, view_box.map(|(_, _, _, height)| height)).filter(|value| *value > 0.0)
    });
    let (width, height) = match view_box {
        Some((_, _, view_width, view_height)) => match (parsed_width, parsed_height) {
            (Some(width), Some(height)) => (width, height),
            (Some(width), None) => (width, width * view_height / view_width),
            (None, Some(height)) => (height * view_width / view_height, height),
            (None, None) => (view_width, view_height),
        },
        None => (
            parsed_width.unwrap_or(DEFAULT_WIDTH),
            parsed_height.unwrap_or(DEFAULT_HEIGHT),
        ),
    };
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Err(IoError::InvalidSvg("invalid SVG dimensions"));
    }
    let transform = match view_box {
        Some((min_x, min_y, view_width, view_height)) => {
            let preserve = root
                .attribute("preserveAspectRatio")
                .unwrap_or("xMidYMid meet");
            let tokens: Vec<&str> = preserve.split_whitespace().collect();
            if tokens
                .first()
                .is_some_and(|token| token.eq_ignore_ascii_case("none"))
            {
                Affine::scale(width / view_width, height / view_height)
                    .concat(Affine::translate(-min_x, -min_y))
            } else {
                let align = tokens.first().copied().unwrap_or("xMidYMid");
                let slice = tokens
                    .get(1)
                    .is_some_and(|token| token.eq_ignore_ascii_case("slice"));
                let scale_x = width / view_width;
                let scale_y = height / view_height;
                let scale = if slice {
                    scale_x.max(scale_y)
                } else {
                    scale_x.min(scale_y)
                };
                let align_x = match align {
                    "xMinYMin" | "xMinYMid" | "xMinYMax" => 0.0,
                    "xMaxYMin" | "xMaxYMid" | "xMaxYMax" => width - view_width * scale,
                    _ => (width - view_width * scale) * 0.5,
                };
                let align_y = match align {
                    "xMinYMin" | "xMidYMin" | "xMaxYMin" => 0.0,
                    "xMinYMax" | "xMidYMax" | "xMaxYMax" => height - view_height * scale,
                    _ => (height - view_height * scale) * 0.5,
                };
                Affine::translate(align_x, align_y)
                    .concat(Affine::scale(scale, scale))
                    .concat(Affine::translate(-min_x, -min_y))
            }
        }
        None => Affine::IDENTITY,
    };
    Ok(RootLayout {
        width,
        height,
        transform,
    })
}

struct ImportContext<'a, 'input> {
    xml: &'a XmlDocument<'input>,
    ids: &'a HashMap<String, roxmltree::NodeId>,
    gradients: &'a HashMap<String, GradientDef>,
    stylesheet: &'a Stylesheet,
    limits: &'a IoLimits,
    viewport: (f64, f64),
    created: usize,
    uses: usize,
    asset_count: usize,
    total_asset_bytes: u64,
}

impl ImportContext<'_, '_> {
    fn claim_node(&mut self) -> Result<(), IoError> {
        let next = self.created.saturating_add(1);
        let limit = u64::try_from(self.limits.max_nodes).unwrap_or(u64::MAX);
        if next > self.limits.max_nodes {
            return Err(IoError::LimitExceeded {
                kind: "nodes",
                limit,
                actual: u64::try_from(next).unwrap_or(u64::MAX),
            });
        }
        self.created = next;
        Ok(())
    }

    fn create_node(
        &mut self,
        tx: &mut open_pencil_graph::Transaction<'_>,
        parent: NodeId,
        kind: NodeKind,
        name: &str,
    ) -> Result<NodeId, IoError> {
        self.claim_node()?;
        Ok(tx.create_node(Some(parent), kind, name)?)
    }

    fn set_source(
        &self,
        tx: &mut open_pencil_graph::Transaction<'_>,
        id: NodeId,
        tag: &str,
        external_id: Option<&str>,
    ) -> Result<(), IoError> {
        let mut raw = open_pencil_graph::PluginData::new();
        raw.insert(SmolStr::new("tag"), DataValue::String(tag.to_owned()));
        tx.set_source(
            id,
            Some(SourceMetadata {
                format: SmolStr::new("svg"),
                external_id: external_id.map(SmolStr::new),
                raw: Some(Box::new(DataValue::Object(raw))),
            }),
        )?;
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "traversal carries the transaction, parent, element, world matrix, style and depth"
    )]
    fn traverse(
        &mut self,
        tx: &mut open_pencil_graph::Transaction<'_>,
        parent: NodeId,
        node: XmlNode<'_, '_>,
        parent_world: Affine,
        inherited: &Style,
        depth: usize,
        use_stack: &mut Vec<String>,
    ) -> Result<(), IoError> {
        if !node.is_element() {
            return Ok(());
        }
        let tag = node.tag_name().name().to_ascii_lowercase();
        if matches!(
            tag.as_str(),
            "defs"
                | "symbol"
                | "clippath"
                | "mask"
                | "pattern"
                | "marker"
                | "lineargradient"
                | "radialgradient"
                | "filter"
                | "style"
                | "title"
                | "desc"
                | "metadata"
                | "stop"
                | "animate"
                | "animatetransform"
                | "animatemotion"
                | "set"
                | "tspan"
        ) {
            return Ok(());
        }
        let declarations = self.stylesheet.declarations_for(node);
        if style::display_none(node, &declarations) {
            return Ok(());
        }
        let local = element_transform(node, &declarations)?;
        let world = parent_world.concat(local);
        if !world.is_finite() {
            return Ok(());
        }
        let resolved = style::resolve_style(node, &declarations, inherited, self.viewport)?;
        let opacity = style::element_opacity(node, &declarations);
        if !opacity.is_finite() || opacity <= 0.0 {
            return Ok(());
        }
        let opacity = opacity.clamp(0.0, 1.0);
        let name = node
            .attribute("id")
            .or_else(|| node.attribute("data-name"))
            .filter(|value| !value.trim().is_empty())
            .map_or_else(|| tag.clone(), str::to_owned);

        let mut content_parent = parent;
        let clip_id = lookup_url_id(node, &declarations, "clip-path");
        let mask_id = lookup_url_id(node, &declarations, "mask");
        if clip_id.is_some() || mask_id.is_some() {
            let wrapper_name = if clip_id.is_some() {
                format!("Clip {name}")
            } else {
                format!("Mask {name}")
            };
            let wrapper = self.create_world_group(tx, parent, &wrapper_name)?;
            if let Some(clip_id) = clip_id.as_deref() {
                self.create_clip_mask(
                    tx,
                    wrapper,
                    clip_id,
                    world,
                    node,
                    &declarations,
                    depth,
                    use_stack,
                )?;
            }
            if let Some(mask_id) = mask_id.as_deref() {
                self.create_mask_node(tx, wrapper, mask_id, world, depth, use_stack)?;
            }
            content_parent = wrapper;
        }
        let filter_id = lookup_url_id(node, &declarations, "filter");
        let parent = content_parent;

        let node_id = (|| -> Result<Option<NodeId>, IoError> {
            match tag.as_str() {
                "g" | "a" | "switch" | "svg" => {
                    let mut adjusted = world;
                    if tag == "svg" {
                        let x = lookup_length(node, &declarations, "x", Some(self.viewport.0));
                        let y = lookup_length(node, &declarations, "y", Some(self.viewport.1));
                        adjusted = adjusted.concat(Affine::translate(x, y));
                    }
                    let has_children = node.children().any(|child| child.is_element());
                    if !has_children {
                        return Ok(None);
                    }
                    let group = self.create_node(tx, parent, NodeKind::Group, &name)?;
                    tx.set_transform(
                        group,
                        Transform::new(
                            0.0,
                            0.0,
                            to_dimension(self.viewport.0),
                            to_dimension(self.viewport.1),
                        ),
                    )?;
                    if opacity < 1.0 {
                        tx.set_opacity(group, opacity)?;
                    }
                    self.set_source(tx, group, &tag, node.attribute("id"))?;
                    for child in node.children().filter(roxmltree::Node::is_element) {
                        self.traverse(
                            tx,
                            group,
                            child,
                            adjusted,
                            &resolved,
                            depth.saturating_add(1),
                            use_stack,
                        )?;
                    }
                    Ok(Some(group))
                }
                "use" => {
                    let Some(href) = get_href(node).and_then(parse_fragment_id) else {
                        return Ok(None);
                    };
                    if use_stack.len() >= MAX_USE_DEPTH
                        || use_stack.iter().any(|entry| entry == href)
                    {
                        return Ok(None);
                    }
                    let Some(target_id) = self.ids.get(href) else {
                        return Ok(None);
                    };
                    let Some(target) = self.xml.get_node(*target_id) else {
                        return Ok(None);
                    };
                    self.uses = self.uses.saturating_add(1);
                    if self.uses > self.limits.max_svg_elements {
                        return Err(IoError::LimitExceeded {
                            kind: "svg use expansions",
                            limit: u64::try_from(self.limits.max_svg_elements).unwrap_or(u64::MAX),
                            actual: u64::try_from(self.uses).unwrap_or(u64::MAX),
                        });
                    }
                    let x = lookup_length(node, &declarations, "x", Some(self.viewport.0));
                    let y = lookup_length(node, &declarations, "y", Some(self.viewport.1));
                    let adjusted = world.concat(Affine::translate(x, y));
                    let has_target = !target.tag_name().name().eq_ignore_ascii_case("symbol")
                        || target.children().any(|child| child.is_element());
                    if !has_target {
                        return Ok(None);
                    }
                    let group = self.create_node(tx, parent, NodeKind::Group, &name)?;
                    tx.set_transform(
                        group,
                        Transform::new(
                            0.0,
                            0.0,
                            to_dimension(self.viewport.0),
                            to_dimension(self.viewport.1),
                        ),
                    )?;
                    if opacity < 1.0 {
                        tx.set_opacity(group, opacity)?;
                    }
                    self.set_source(tx, group, "use", node.attribute("id"))?;
                    use_stack.push(href.to_owned());
                    let result = if target.tag_name().name().eq_ignore_ascii_case("symbol") {
                        for child in target.children().filter(roxmltree::Node::is_element) {
                            self.traverse(
                                tx,
                                group,
                                child,
                                adjusted,
                                &resolved,
                                depth.saturating_add(1),
                                use_stack,
                            )?;
                        }
                        Ok(Some(group))
                    } else {
                        self.traverse(
                            tx,
                            group,
                            target,
                            adjusted,
                            &resolved,
                            depth.saturating_add(1),
                            use_stack,
                        )?;
                        Ok(Some(group))
                    };
                    use_stack.pop();
                    result
                }
                "rect" => self.import_rect(
                    tx,
                    parent,
                    node,
                    &declarations,
                    world,
                    &resolved,
                    &name,
                    opacity,
                ),
                "circle" => self.import_ellipse(
                    tx,
                    parent,
                    node,
                    &declarations,
                    world,
                    &resolved,
                    &name,
                    opacity,
                    true,
                ),
                "ellipse" => self.import_ellipse(
                    tx,
                    parent,
                    node,
                    &declarations,
                    world,
                    &resolved,
                    &name,
                    opacity,
                    false,
                ),
                "line" => self.import_line(
                    tx,
                    parent,
                    node,
                    &declarations,
                    world,
                    &resolved,
                    &name,
                    opacity,
                ),
                "polyline" => {
                    self.import_points(tx, parent, node, world, &resolved, &name, opacity, false)
                }
                "polygon" => {
                    self.import_points(tx, parent, node, world, &resolved, &name, opacity, true)
                }
                "path" => self.import_path(tx, parent, node, world, &resolved, &name, opacity),
                "image" => {
                    self.import_image(tx, parent, node, &declarations, world, &name, opacity)
                }
                "text" => self.import_text(
                    tx,
                    parent,
                    node,
                    &declarations,
                    world,
                    &resolved,
                    &name,
                    opacity,
                ),
                _ => Ok(None),
            }
        })();
        let node_id = node_id?;
        if let Some(filter_id) = filter_id
            && let Some(node_id) = node_id
            && let effects = self.parse_filter_effects(&filter_id, world.average_scale())?
            && !effects.is_empty()
        {
            tx.set_effects(node_id, effects)?;
        }
        Ok(())
    }
}

fn lookup_url_id(
    node: XmlNode<'_, '_>,
    declarations: &DeclarationSet,
    name: &str,
) -> Option<String> {
    let value = style::lookup(node, declarations, name)?;
    let lower = value.to_ascii_lowercase();
    let start = lower.find("url(")?;
    let inner = value
        .get(start.saturating_add(4)..)?
        .split(')')
        .next()?
        .trim()
        .trim_matches(['\'', '"']);
    let id = inner.strip_prefix('#')?.trim();
    if id.is_empty() {
        None
    } else {
        Some(id.to_owned())
    }
}

impl<'a, 'input> ImportContext<'a, 'input> {
    fn create_world_group(
        &mut self,
        tx: &mut open_pencil_graph::Transaction<'_>,
        parent: NodeId,
        name: &str,
    ) -> Result<NodeId, IoError> {
        let group = self.create_node(tx, parent, NodeKind::Group, name)?;
        tx.set_transform(
            group,
            Transform::new(
                0.0,
                0.0,
                to_dimension(self.viewport.0),
                to_dimension(self.viewport.1),
            ),
        )?;
        Ok(group)
    }

    fn def_node(&self, id: &str, tag: &str) -> Option<XmlNode<'a, 'input>> {
        let target_id = *self.ids.get(id)?;
        let xml: &'a XmlDocument<'input> = self.xml;
        let node = xml.get_node(target_id)?;
        if node.tag_name().name().eq_ignore_ascii_case(tag) {
            Some(node)
        } else {
            None
        }
    }

    fn target_local_bounds(
        &self,
        node: XmlNode<'_, '_>,
        declarations: &DeclarationSet,
    ) -> Option<(f64, f64, f64, f64)> {
        let tag = node.tag_name().name().to_ascii_lowercase();
        if tag == "image" {
            let x = lookup_length(node, declarations, "x", Some(self.viewport.0));
            let y = lookup_length(node, declarations, "y", Some(self.viewport.1));
            let width = lookup_length(node, declarations, "width", Some(self.viewport.0));
            let height = lookup_length(node, declarations, "height", Some(self.viewport.1));
            if width > 0.0 && height > 0.0 {
                return Some((x, y, width, height));
            }
            return None;
        }
        let max_segments = self
            .limits
            .max_string_bytes
            .saturating_div(2)
            .clamp(64, MAX_PATH_SEGMENTS);
        let segments = shape_segments(node, declarations, self.viewport, max_segments).ok()??;
        let (min_x, min_y, max_x, max_y) = segments_bounds(&segments)?;
        Some((min_x, min_y, max_x - min_x, max_y - min_y))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "clip mask creation takes the wrapper parent, target world matrix and target element"
    )]
    fn create_clip_mask(
        &mut self,
        tx: &mut open_pencil_graph::Transaction<'_>,
        parent: NodeId,
        clip_id: &str,
        world: Affine,
        target: XmlNode<'_, '_>,
        target_decls: &DeclarationSet,
        depth: usize,
        use_stack: &mut Vec<String>,
    ) -> Result<(), IoError> {
        let _ = (depth, use_stack);
        let Some(clip_node) = self.def_node(clip_id, "clippath") else {
            return Ok(());
        };
        let clip_decls = self.stylesheet.declarations_for(clip_node);
        let units = style::lookup(clip_node, &clip_decls, "clipPathUnits")
            .unwrap_or_else(|| String::from("userSpaceOnUse"));
        let mut base = world;
        if units.trim().eq_ignore_ascii_case("objectBoundingBox") {
            let bounds = self.target_local_bounds(target, target_decls).unwrap_or((
                0.0,
                0.0,
                self.viewport.0,
                self.viewport.1,
            ));
            base = world.concat(
                Affine::translate(bounds.0, bounds.1).concat(Affine::scale(bounds.2, bounds.3)),
            );
        }
        if let Some(transform) = style::lookup(clip_node, &clip_decls, "transform")
            && let Ok(parsed) = parse_transform(&transform)
        {
            base = base.concat(parsed);
        }
        let group = self.create_world_group(tx, parent, &format!("clip-{clip_id}"))?;
        tx.set_is_mask(group, true)?;
        tx.set_mask_type(group, MaskType::Vector)?;
        let max_segments = self
            .limits
            .max_string_bytes
            .saturating_div(2)
            .clamp(64, MAX_PATH_SEGMENTS);
        for child in clip_node.children().filter(roxmltree::Node::is_element) {
            let child_decls = self.stylesheet.declarations_for(child);
            if style::display_none(child, &child_decls) {
                continue;
            }
            let Some(segments) = shape_segments(child, &child_decls, self.viewport, max_segments)?
            else {
                continue;
            };
            if segments.is_empty() {
                continue;
            }
            let mut matrix = base;
            if let Some(transform) = style::lookup(child, &child_decls, "transform")
                && let Ok(parsed) = parse_transform(&transform)
            {
                matrix = matrix.concat(parsed);
            }
            let transformed = transform_segments(&segments, matrix);
            let evenodd = style::lookup(child, &child_decls, "clip-rule")
                .is_some_and(|value| value.trim().eq_ignore_ascii_case("evenodd"));
            self.create_mask_vector(tx, group, &transformed, evenodd)?;
        }
        Ok(())
    }

    fn create_mask_vector(
        &mut self,
        tx: &mut open_pencil_graph::Transaction<'_>,
        parent: NodeId,
        segments: &[Segment],
        evenodd: bool,
    ) -> Result<(), IoError> {
        let Some((min_x, min_y, max_x, max_y)) = segments_bounds(segments) else {
            return Ok(());
        };
        if !min_x.is_finite() || !min_y.is_finite() || !max_x.is_finite() || !max_y.is_finite() {
            return Ok(());
        }
        let width = (max_x - min_x).max(0.0);
        let height = (max_y - min_y).max(0.0);
        let local = translate_segments(segments, min_x, min_y);
        let id = self.create_node(tx, parent, NodeKind::Vector, "mask-shape")?;
        tx.set_transform(
            id,
            Transform::new(
                to_f32(min_x),
                to_f32(min_y),
                to_dimension(width),
                to_dimension(height),
            ),
        )?;
        tx.set_fills(id, vec![Paint::solid(Color::WHITE)])?;
        tx.set_plugin_value(
            id,
            SVG_PATH_KEY,
            DataValue::String(segments_to_path(&local)),
        )?;
        if evenodd {
            tx.set_plugin_value(
                id,
                SVG_FILL_RULE_KEY,
                DataValue::String(String::from("evenodd")),
            )?;
        }
        Ok(())
    }

    fn create_mask_node(
        &mut self,
        tx: &mut open_pencil_graph::Transaction<'_>,
        parent: NodeId,
        mask_id: &str,
        world: Affine,
        depth: usize,
        use_stack: &mut Vec<String>,
    ) -> Result<(), IoError> {
        let Some(mask_node) = self.def_node(mask_id, "mask") else {
            return Ok(());
        };
        let mask_decls = self.stylesheet.declarations_for(mask_node);
        if style::display_none(mask_node, &mask_decls) {
            return Ok(());
        }
        let mask_type_value = style::lookup(mask_node, &mask_decls, "mask-type")
            .or_else(|| mask_node.attribute("mask-type").map(str::to_owned));
        let mask_type = if mask_type_value
            .as_deref()
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("alpha"))
        {
            MaskType::Alpha
        } else {
            MaskType::Luminance
        };
        let group = self.create_world_group(tx, parent, &format!("mask-{mask_id}"))?;
        tx.set_is_mask(group, true)?;
        tx.set_mask_type(group, mask_type)?;
        let mask_style =
            style::resolve_style(mask_node, &mask_decls, &Style::default(), self.viewport)?;
        for child in mask_node.children().filter(roxmltree::Node::is_element) {
            self.traverse(
                tx,
                group,
                child,
                world,
                &mask_style,
                depth.saturating_add(1),
                use_stack,
            )?;
        }
        Ok(())
    }

    fn parse_filter_effects(&self, filter_id: &str, scale: f64) -> Result<Vec<Effect>, IoError> {
        let Some(filter_node) = self.def_node(filter_id, "filter") else {
            return Ok(Vec::new());
        };
        let mut drop_shadow = false;
        let mut shadow_color = Color::from_rgb8(0, 0, 0);
        let mut shadow_opacity = 1.0f64;
        let mut shadow_dx = 0.0f64;
        let mut shadow_dy = 0.0f64;
        let mut shadow_blur = 0.0f64;
        let mut spread = 0.0f64;
        let mut blur = 0.0f64;
        let mut has_flood = false;
        let mut has_offset = false;
        let mut has_blur = false;
        for child in filter_node.children().filter(roxmltree::Node::is_element) {
            let tag = child.tag_name().name().to_ascii_lowercase();
            let decls = self.stylesheet.declarations_for(child);
            let value = |name: &str| style::lookup(child, &decls, name);
            match tag.as_str() {
                "fedropshadow" => {
                    drop_shadow = true;
                    shadow_dx = value("dx")
                        .and_then(|text| parse_number(&text))
                        .unwrap_or(0.0);
                    shadow_dy = value("dy")
                        .and_then(|text| parse_number(&text))
                        .unwrap_or(0.0);
                    shadow_blur = parse_std_deviation(&value("stdDeviation")).unwrap_or(0.0);
                    if let Some(color) = value("flood-color").and_then(|text| parse_color(&text)) {
                        shadow_color = color;
                    }
                    if let Some(opacity) =
                        value("flood-opacity").and_then(|text| super::color::parse_opacity(&text))
                    {
                        shadow_opacity = f64::from(opacity);
                    }
                }
                "fegaussianblur" => {
                    let std = parse_std_deviation(&value("stdDeviation")).unwrap_or(0.0);
                    if std.is_finite() && std > 0.0 {
                        blur = blur.max(std);
                        has_blur = true;
                    }
                }
                "feoffset" => {
                    shadow_dx = value("dx")
                        .and_then(|text| parse_number(&text))
                        .unwrap_or(0.0);
                    shadow_dy = value("dy")
                        .and_then(|text| parse_number(&text))
                        .unwrap_or(0.0);
                    has_offset = true;
                }
                "feflood" => {
                    if let Some(color) = value("flood-color").and_then(|text| parse_color(&text)) {
                        shadow_color = color;
                        has_flood = true;
                    }
                    if let Some(opacity) =
                        value("flood-opacity").and_then(|text| super::color::parse_opacity(&text))
                    {
                        shadow_opacity = f64::from(opacity);
                    }
                }
                "femorphology" => {
                    if let Some(radius) = value("radius").and_then(|text| parse_number(&text)) {
                        spread = radius.abs();
                    }
                }
                _ => {}
            }
        }
        if !shadow_color.is_finite()
            || !shadow_dx.is_finite()
            || !shadow_dy.is_finite()
            || !shadow_blur.is_finite()
            || !spread.is_finite()
            || !blur.is_finite()
        {
            return Ok(Vec::new());
        }
        let safe_scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let mut effects = Vec::new();
        if drop_shadow || (has_flood && (has_blur || has_offset)) {
            let mut color = shadow_color;
            color.a = to_f32((f64::from(color.a) * shadow_opacity).clamp(0.0, 1.0));
            effects.push(Effect::DropShadow(BoxShadow {
                color,
                offset: Point::new(
                    to_f32(shadow_dx * safe_scale),
                    to_f32(shadow_dy * safe_scale),
                ),
                blur: to_f32(shadow_blur * 2.0 * safe_scale),
                spread: to_f32(spread * safe_scale),
                visible: true,
            }));
        } else if has_blur && blur > 0.0 {
            effects.push(Effect::LayerBlur(Blur {
                radius: to_f32(blur * 2.0 * safe_scale),
                visible: true,
            }));
        }
        Ok(effects)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "image import takes declarations, world matrix, name and opacity"
    )]
    fn import_image(
        &mut self,
        tx: &mut open_pencil_graph::Transaction<'_>,
        parent: NodeId,
        node: XmlNode<'_, '_>,
        declarations: &DeclarationSet,
        world: Affine,
        name: &str,
        opacity: f32,
    ) -> Result<Option<NodeId>, IoError> {
        let Some(href) = get_href(node) else {
            return Ok(None);
        };
        let href = href.trim();
        if href.starts_with('#') || href.is_empty() {
            return Ok(None);
        }
        let info = validate_data_url(href, self.limits)?;
        self.claim_asset(href.len())?;
        let x = lookup_length(node, declarations, "x", Some(self.viewport.0));
        let y = lookup_length(node, declarations, "y", Some(self.viewport.1));
        let attr_width = lookup_length(node, declarations, "width", Some(self.viewport.0));
        let attr_height = lookup_length(node, declarations, "height", Some(self.viewport.1));
        let width = if attr_width > 0.0 {
            attr_width
        } else {
            f64::from(info.width)
        };
        let height = if attr_height > 0.0 {
            attr_height
        } else {
            f64::from(info.height)
        };
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return Ok(None);
        }
        let preserve = node
            .attribute("preserveAspectRatio")
            .unwrap_or("xMidYMid meet")
            .trim();
        let scale_mode = if preserve.eq_ignore_ascii_case("none") {
            ImageScaleMode::Crop
        } else if preserve
            .split_whitespace()
            .any(|token| token.eq_ignore_ascii_case("slice"))
        {
            ImageScaleMode::Fill
        } else {
            ImageScaleMode::Fit
        };
        let metrics = match world.similarity() {
            Some(similarity) => {
                let (cx, cy) = world.apply(x + width * 0.5, y + height * 0.5);
                let scaled_width = width * similarity.scale;
                let scaled_height = height * similarity.scale;
                ShapeMetrics {
                    x: cx - scaled_width * 0.5,
                    y: cy - scaled_height * 0.5,
                    width: scaled_width,
                    height: scaled_height,
                    rotation: normalize_degrees(similarity.rotation),
                }
            }
            None => {
                let bounds = transformed_rect_bounds(world, x, y, width, height);
                ShapeMetrics {
                    x: bounds.0,
                    y: bounds.1,
                    width: bounds.2,
                    height: bounds.3,
                    rotation: 0.0,
                }
            }
        };
        let id = self.create_node(tx, parent, NodeKind::Rectangle, name)?;
        tx.set_transform(
            id,
            Transform::new(
                to_f32(metrics.x),
                to_f32(metrics.y),
                to_dimension(metrics.width),
                to_dimension(metrics.height),
            )
            .with_rotation(to_f32(metrics.rotation)),
        )?;
        if opacity < 1.0 {
            tx.set_opacity(id, opacity)?;
        }
        tx.set_fills(
            id,
            vec![Paint {
                kind: PaintKind::Image(ImagePaint {
                    image_ref: SmolStr::new(href),
                    scale_mode,
                    adjustments: open_pencil_graph::ImageAdjustments::default(),
                }),
                opacity: 1.0,
                visible: true,
            }],
        )?;
        self.set_source(tx, id, "image", node.attribute("id"))?;
        Ok(Some(id))
    }

    fn claim_asset(&mut self, bytes: usize) -> Result<(), IoError> {
        let count = self.asset_count.saturating_add(1);
        if count > self.limits.max_assets {
            return Err(IoError::LimitExceeded {
                kind: "assets",
                limit: u64::try_from(self.limits.max_assets).unwrap_or(u64::MAX),
                actual: u64::try_from(count).unwrap_or(u64::MAX),
            });
        }
        let total = self
            .total_asset_bytes
            .saturating_add(u64::try_from(bytes).unwrap_or(u64::MAX));
        if total > self.limits.max_total_assets_bytes {
            return Err(IoError::LimitExceeded {
                kind: "total asset bytes",
                limit: self.limits.max_total_assets_bytes,
                actual: total,
            });
        }
        self.asset_count = count;
        self.total_asset_bytes = total;
        Ok(())
    }

    fn pattern_paint(&mut self, id: &str, opacity: f32) -> Result<Option<Paint>, IoError> {
        let Some(pattern_node) = self.def_node(id, "pattern") else {
            return Ok(None);
        };
        for child in pattern_node.children().filter(roxmltree::Node::is_element) {
            let tag = child.tag_name().name().to_ascii_lowercase();
            if tag == "image" {
                let Some(href) = get_href(child) else {
                    continue;
                };
                let href = href.trim();
                if !href.starts_with("data:") {
                    continue;
                }
                validate_data_url(href, self.limits)?;
                self.claim_asset(href.len())?;
                return Ok(Some(Paint {
                    kind: PaintKind::Image(ImagePaint {
                        image_ref: SmolStr::new(href),
                        scale_mode: ImageScaleMode::Tile,
                        adjustments: open_pencil_graph::ImageAdjustments::default(),
                    }),
                    opacity: opacity.clamp(0.0, 1.0),
                    visible: true,
                }));
            }
        }
        for child in pattern_node.children().filter(roxmltree::Node::is_element) {
            let decls = self.stylesheet.declarations_for(child);
            let resolved = style::resolve_style(child, &decls, &Style::default(), self.viewport)?;
            match resolved.fill {
                PaintValue::Solid(color) => {
                    return Ok(Some(Paint {
                        kind: PaintKind::Solid(color),
                        opacity: opacity.clamp(0.0, 1.0),
                        visible: true,
                    }));
                }
                PaintValue::Reference(_) | PaintValue::None => {}
            }
            if let PaintValue::Solid(color) = resolved.stroke {
                return Ok(Some(Paint {
                    kind: PaintKind::Solid(color),
                    opacity: opacity.clamp(0.0, 1.0),
                    visible: true,
                }));
            }
        }
        Ok(None)
    }
}

fn parse_std_deviation(value: &Option<String>) -> Option<f64> {
    let text = value.as_deref()?;
    let numbers = parse_number_list(text)?;
    let first = *numbers.first()?;
    if numbers.len() >= 2 {
        Some((first + numbers[1]) * 0.5)
    } else {
        Some(first)
    }
}

fn element_transform(
    node: XmlNode<'_, '_>,
    declarations: &DeclarationSet,
) -> Result<Affine, IoError> {
    match style::lookup(node, declarations, "transform") {
        Some(value) if value.trim().eq_ignore_ascii_case("none") => Ok(Affine::IDENTITY),
        Some(value) => {
            parse_transform(&value).map_err(|()| IoError::InvalidSvg("invalid transform"))
        }
        None => Ok(Affine::IDENTITY),
    }
}

fn lookup_length(
    node: XmlNode<'_, '_>,
    declarations: &DeclarationSet,
    name: &str,
    reference: Option<f64>,
) -> f64 {
    style::lookup(node, declarations, name)
        .and_then(|value| parse_length(&value, reference))
        .filter(|value| value.is_finite())
        .unwrap_or(0.0)
}

fn normalize_degrees(degrees: f64) -> f64 {
    if !degrees.is_finite() {
        return 0.0;
    }
    let mut value = degrees % 360.0;
    if value > 180.0 {
        value -= 360.0;
    } else if value <= -180.0 {
        value += 360.0;
    }
    value
}

impl ImportContext<'_, '_> {
    #[expect(
        clippy::too_many_arguments,
        reason = "shape import receives the resolved style, world matrix, name and opacity"
    )]
    fn import_rect(
        &mut self,
        tx: &mut open_pencil_graph::Transaction<'_>,
        parent: NodeId,
        node: XmlNode<'_, '_>,
        declarations: &DeclarationSet,
        world: Affine,
        style: &Style,
        name: &str,
        opacity: f32,
    ) -> Result<Option<NodeId>, IoError> {
        if !style.visible {
            return Ok(None);
        }
        let x = lookup_length(node, declarations, "x", Some(self.viewport.0));
        let y = lookup_length(node, declarations, "y", Some(self.viewport.1));
        let width = lookup_length(node, declarations, "width", Some(self.viewport.0));
        let height = lookup_length(node, declarations, "height", Some(self.viewport.1));
        if !x.is_finite()
            || !y.is_finite()
            || !width.is_finite()
            || !height.is_finite()
            || width <= 0.0
            || height <= 0.0
        {
            return Ok(None);
        }
        let rx = style::lookup(node, declarations, "rx")
            .and_then(|value| parse_length(&value, Some(self.viewport.0)));
        let ry = style::lookup(node, declarations, "ry")
            .and_then(|value| parse_length(&value, Some(self.viewport.1)));
        let radius_x = rx.unwrap_or_else(|| ry.unwrap_or(0.0)).max(0.0);
        let radius = radius_x.min(width * 0.5).min(height * 0.5);
        let (metrics, space, radius_scaled) = match world.similarity() {
            Some(similarity) => {
                let (cx, cy) = world.apply(x + width * 0.5, y + height * 0.5);
                let scaled_width = width * similarity.scale;
                let scaled_height = height * similarity.scale;
                (
                    ShapeMetrics {
                        x: cx - scaled_width * 0.5,
                        y: cy - scaled_height * 0.5,
                        width: scaled_width,
                        height: scaled_height,
                        rotation: normalize_degrees(similarity.rotation),
                    },
                    PaintSpace {
                        local_w: scaled_width,
                        local_h: scaled_height,
                        user_origin: (x, y),
                        user_scale: similarity.scale,
                    },
                    radius * similarity.scale,
                )
            }
            None => {
                let bounds = transformed_rect_bounds(world, x, y, width, height);
                let scale = world.average_scale();
                (
                    ShapeMetrics {
                        x: bounds.0,
                        y: bounds.1,
                        width: bounds.2,
                        height: bounds.3,
                        rotation: 0.0,
                    },
                    PaintSpace {
                        local_w: bounds.2,
                        local_h: bounds.3,
                        user_origin: (0.0, 0.0),
                        user_scale: 1.0,
                    },
                    radius * scale,
                )
            }
        };
        let paints = self.resolve_paints(style, &space, true, true)?;
        if paints.fills.is_empty() && paints.strokes.is_empty() {
            return Ok(None);
        }
        let id = self.create_node(tx, parent, NodeKind::Rectangle, name)?;
        tx.set_transform(
            id,
            Transform::new(
                to_f32(metrics.x),
                to_f32(metrics.y),
                to_dimension(metrics.width),
                to_dimension(metrics.height),
            )
            .with_rotation(to_f32(metrics.rotation)),
        )?;
        if opacity < 1.0 {
            tx.set_opacity(id, opacity)?;
        }
        if radius_scaled > 0.0 {
            let limit = (metrics.width.min(metrics.height) * 0.5).max(0.0);
            tx.set_corner_radius(
                id,
                CornerRadii::uniform(to_f32(radius_scaled.clamp(0.0, limit))),
            )?;
        }
        if !paints.fills.is_empty() {
            tx.set_fills(id, paints.fills)?;
        }
        if !paints.strokes.is_empty() {
            tx.set_strokes(id, paints.strokes)?;
        }
        self.set_source(tx, id, "rect", node.attribute("id"))?;
        Ok(Some(id))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "ellipse import receives the resolved style, world matrix, name and opacity"
    )]
    fn import_ellipse(
        &mut self,
        tx: &mut open_pencil_graph::Transaction<'_>,
        parent: NodeId,
        node: XmlNode<'_, '_>,
        declarations: &DeclarationSet,
        world: Affine,
        style: &Style,
        name: &str,
        opacity: f32,
        circle: bool,
    ) -> Result<Option<NodeId>, IoError> {
        if !style.visible {
            return Ok(None);
        }
        let cx = lookup_length(node, declarations, "cx", Some(self.viewport.0));
        let cy = lookup_length(node, declarations, "cy", Some(self.viewport.1));
        let (rx, ry) = if circle {
            let radius = lookup_length(
                node,
                declarations,
                "r",
                Some(self.viewport.0.hypot(self.viewport.1) / std::f64::consts::SQRT_2),
            );
            (radius, radius)
        } else {
            (
                lookup_length(node, declarations, "rx", Some(self.viewport.0)),
                lookup_length(node, declarations, "ry", Some(self.viewport.1)),
            )
        };
        if !cx.is_finite() || !cy.is_finite() || rx <= 0.0 || ry <= 0.0 {
            return Ok(None);
        }
        let x = cx - rx;
        let y = cy - ry;
        let width = rx * 2.0;
        let height = ry * 2.0;
        let (metrics, space) = match world.similarity() {
            Some(similarity) => {
                let (world_cx, world_cy) = world.apply(cx, cy);
                let scaled_width = width * similarity.scale;
                let scaled_height = height * similarity.scale;
                (
                    ShapeMetrics {
                        x: world_cx - scaled_width * 0.5,
                        y: world_cy - scaled_height * 0.5,
                        width: scaled_width,
                        height: scaled_height,
                        rotation: normalize_degrees(similarity.rotation),
                    },
                    PaintSpace {
                        local_w: scaled_width,
                        local_h: scaled_height,
                        user_origin: (x, y),
                        user_scale: similarity.scale,
                    },
                )
            }
            None => {
                let bounds = transformed_rect_bounds(world, x, y, width, height);
                (
                    ShapeMetrics {
                        x: bounds.0,
                        y: bounds.1,
                        width: bounds.2,
                        height: bounds.3,
                        rotation: 0.0,
                    },
                    PaintSpace {
                        local_w: bounds.2,
                        local_h: bounds.3,
                        user_origin: (0.0, 0.0),
                        user_scale: 1.0,
                    },
                )
            }
        };
        let paints = self.resolve_paints(style, &space, true, true)?;
        if paints.fills.is_empty() && paints.strokes.is_empty() {
            return Ok(None);
        }
        let id = self.create_node(tx, parent, NodeKind::Ellipse, name)?;
        tx.set_transform(
            id,
            Transform::new(
                to_f32(metrics.x),
                to_f32(metrics.y),
                to_dimension(metrics.width),
                to_dimension(metrics.height),
            )
            .with_rotation(to_f32(metrics.rotation)),
        )?;
        if opacity < 1.0 {
            tx.set_opacity(id, opacity)?;
        }
        if !paints.fills.is_empty() {
            tx.set_fills(id, paints.fills)?;
        }
        if !paints.strokes.is_empty() {
            tx.set_strokes(id, paints.strokes)?;
        }
        self.set_source(
            tx,
            id,
            if circle { "circle" } else { "ellipse" },
            node.attribute("id"),
        )?;
        Ok(Some(id))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "line import receives the resolved style, world matrix, name and opacity"
    )]
    fn import_line(
        &mut self,
        tx: &mut open_pencil_graph::Transaction<'_>,
        parent: NodeId,
        node: XmlNode<'_, '_>,
        declarations: &DeclarationSet,
        world: Affine,
        style: &Style,
        name: &str,
        opacity: f32,
    ) -> Result<Option<NodeId>, IoError> {
        if !style.visible {
            return Ok(None);
        }
        let x1 = lookup_length(node, declarations, "x1", Some(self.viewport.0));
        let y1 = lookup_length(node, declarations, "y1", Some(self.viewport.1));
        let x2 = lookup_length(node, declarations, "x2", Some(self.viewport.0));
        let y2 = lookup_length(node, declarations, "y2", Some(self.viewport.1));
        let (world_x1, world_y1) = world.apply(x1, y1);
        let (world_x2, world_y2) = world.apply(x2, y2);
        let dx = world_x2 - world_x1;
        let dy = world_y2 - world_y1;
        let length = dx.hypot(dy);
        if !length.is_finite() || length <= 0.0 {
            return Ok(None);
        }
        let rotation = normalize_degrees(dy.atan2(dx).to_degrees());
        let mid_x = (world_x1 + world_x2) * 0.5;
        let mid_y = (world_y1 + world_y2) * 0.5;
        let scale = world.average_scale();
        let space = PaintSpace {
            local_w: length,
            local_h: 0.0,
            user_origin: (0.0, 0.0),
            user_scale: scale,
        };
        let paints = self.resolve_paints(style, &space, false, true)?;
        if paints.strokes.is_empty() {
            return Ok(None);
        }
        let id = self.create_node(tx, parent, NodeKind::Line, name)?;
        tx.set_transform(
            id,
            Transform::new(
                to_f32(mid_x - length * 0.5),
                to_f32(mid_y),
                to_dimension(length),
                0.0,
            )
            .with_rotation(to_f32(rotation)),
        )?;
        if opacity < 1.0 {
            tx.set_opacity(id, opacity)?;
        }
        tx.set_strokes(id, paints.strokes)?;
        self.set_source(tx, id, "line", node.attribute("id"))?;
        let markers = [
            Segment::Move(world_x1, world_y1),
            Segment::Line(world_x2, world_y2),
        ];
        self.emit_markers(tx, parent, &markers, style, world)?;
        Ok(Some(id))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "point-list import receives the world matrix, resolved style, name and opacity"
    )]
    fn import_points(
        &mut self,
        tx: &mut open_pencil_graph::Transaction<'_>,
        parent: NodeId,
        node: XmlNode<'_, '_>,
        world: Affine,
        style: &Style,
        name: &str,
        opacity: f32,
        closed: bool,
    ) -> Result<Option<NodeId>, IoError> {
        if !style.visible {
            return Ok(None);
        }
        let Some(points_text) = node.attribute("points") else {
            return Ok(None);
        };
        let Some(numbers) = parse_number_list(points_text) else {
            return Ok(None);
        };
        if numbers.len() < 4 || !numbers.len().is_multiple_of(2) {
            return Ok(None);
        }
        let mut transformed = Vec::with_capacity(numbers.len() / 2);
        for pair in numbers.as_chunks::<2>().0 {
            let (x, y) = world.apply(pair[0], pair[1]);
            if x.is_finite() && y.is_finite() {
                transformed.push((x, y));
            }
        }
        if transformed.len() < 2 {
            return Ok(None);
        }
        let mut segments = Vec::with_capacity(transformed.len().saturating_add(1));
        for (index, (x, y)) in transformed.iter().enumerate() {
            if index == 0 {
                segments.push(Segment::Move(*x, *y));
            } else {
                segments.push(Segment::Line(*x, *y));
            }
        }
        if closed {
            segments.push(Segment::Close);
        }
        let created = self.create_vector(
            tx,
            parent,
            node,
            &segments,
            style,
            name,
            opacity,
            if closed { "polygon" } else { "polyline" },
        )?;
        self.emit_markers(tx, parent, &segments, style, world)?;
        Ok(created)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "path import receives the world matrix, resolved style, name and opacity"
    )]
    fn import_path(
        &mut self,
        tx: &mut open_pencil_graph::Transaction<'_>,
        parent: NodeId,
        node: XmlNode<'_, '_>,
        world: Affine,
        style: &Style,
        name: &str,
        opacity: f32,
    ) -> Result<Option<NodeId>, IoError> {
        if !style.visible {
            return Ok(None);
        }
        let Some(data) = node.attribute("d") else {
            return Ok(None);
        };
        if data.trim().is_empty() {
            return Ok(None);
        }
        let max_segments = self
            .limits
            .max_string_bytes
            .saturating_div(2)
            .clamp(64, MAX_PATH_SEGMENTS);
        let segments = match parse_path(data, max_segments) {
            Ok(segments) => segments,
            Err(PathError::TooMany) => {
                return Err(IoError::LimitExceeded {
                    kind: "svg path segments",
                    limit: u64::try_from(max_segments).unwrap_or(u64::MAX),
                    actual: u64::try_from(max_segments.saturating_add(1)).unwrap_or(u64::MAX),
                });
            }
            Err(PathError::Invalid) => return Ok(None),
        };
        if segments.is_empty() {
            return Ok(None);
        }
        let transformed = transform_segments(&segments, world);
        let created =
            self.create_vector(tx, parent, node, &transformed, style, name, opacity, "path")?;
        self.emit_markers(tx, parent, &transformed, style, world)?;
        Ok(created)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "vector creation receives segments, style, name, opacity and source tag"
    )]
    fn create_vector(
        &mut self,
        tx: &mut open_pencil_graph::Transaction<'_>,
        parent: NodeId,
        node: XmlNode<'_, '_>,
        segments: &[Segment],
        style: &Style,
        name: &str,
        opacity: f32,
        tag: &str,
    ) -> Result<Option<NodeId>, IoError> {
        let Some((min_x, min_y, max_x, max_y)) = segments_bounds(segments) else {
            return Ok(None);
        };
        if !min_x.is_finite() || !min_y.is_finite() || !max_x.is_finite() || !max_y.is_finite() {
            return Ok(None);
        }
        let width = (max_x - min_x).max(0.0);
        let height = (max_y - min_y).max(0.0);
        let space = PaintSpace {
            local_w: width,
            local_h: height,
            user_origin: (0.0, 0.0),
            user_scale: 1.0,
        };
        let paints = self.resolve_paints(style, &space, true, true)?;
        if paints.fills.is_empty() && paints.strokes.is_empty() {
            return Ok(None);
        }
        let local_segments = translate_segments(segments, min_x, min_y);
        let local_path = segments_to_path(&local_segments);
        let id = self.create_node(tx, parent, NodeKind::Vector, name)?;
        tx.set_transform(
            id,
            Transform::new(
                to_f32(min_x),
                to_f32(min_y),
                to_dimension(width),
                to_dimension(height),
            ),
        )?;
        if opacity < 1.0 {
            tx.set_opacity(id, opacity)?;
        }
        if !paints.fills.is_empty() {
            tx.set_fills(id, paints.fills)?;
        }
        if !paints.strokes.is_empty() {
            tx.set_strokes(id, paints.strokes)?;
        }
        tx.set_plugin_value(id, SVG_PATH_KEY, DataValue::String(local_path))?;
        if style.fill_rule_evenodd {
            tx.set_plugin_value(
                id,
                SVG_FILL_RULE_KEY,
                DataValue::String(String::from("evenodd")),
            )?;
        }
        self.set_source(tx, id, tag, node.attribute("id"))?;
        Ok(Some(id))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "text import receives declarations, world matrix, style, name and opacity"
    )]
    fn import_text(
        &mut self,
        tx: &mut open_pencil_graph::Transaction<'_>,
        parent: NodeId,
        node: XmlNode<'_, '_>,
        declarations: &DeclarationSet,
        world: Affine,
        style: &Style,
        name: &str,
        opacity: f32,
    ) -> Result<Option<NodeId>, IoError> {
        if !style.visible {
            return Ok(None);
        }
        let mut pieces = Vec::new();
        self.collect_text_pieces(node, style, &mut pieces)?;
        let (content, run_ranges) = assemble_text(&pieces);
        if content.is_empty() {
            return Ok(None);
        }
        let content_length = u64::try_from(content.len()).unwrap_or(u64::MAX);
        let string_limit = u64::try_from(self.limits.max_string_bytes).unwrap_or(u64::MAX);
        if content_length > string_limit {
            return Err(IoError::LimitExceeded {
                kind: "svg text bytes",
                limit: string_limit,
                actual: content_length,
            });
        }
        let scale = world
            .similarity()
            .map_or_else(|| world.average_scale(), |value| value.scale);
        let rotation = world.similarity().map_or_else(
            || normalize_degrees(world.b.atan2(world.a).to_degrees()),
            |value| normalize_degrees(value.rotation),
        );
        let font_size = (f64::from(style.font_size) * scale).max(0.01);
        let letter_spacing = f64::from(style.letter_spacing) * scale;
        let x = lookup_length(node, declarations, "x", Some(self.viewport.0))
            + lookup_length(node, declarations, "dx", Some(self.viewport.0));
        let y = lookup_length(node, declarations, "y", Some(self.viewport.1))
            + lookup_length(node, declarations, "dy", Some(self.viewport.1));
        let (anchor_x, anchor_y) = world.apply(x, y);
        let line_height = font_size * 1.2;
        let lines_count = content.split('\n').count().max(1);
        let width = measure_text(&content, font_size, letter_spacing);
        let height = line_height * lines_count as f64;
        let local_anchor_x = match style.text_anchor {
            TextAnchor::Start => 0.0,
            TextAnchor::Middle => width * 0.5,
            TextAnchor::End => width,
        };
        let baseline = resolve_baseline(style);
        let local_anchor_y = baseline_offset(baseline, font_size);
        let radians = rotation.to_radians();
        let (sin, cos) = radians.sin_cos();
        let offset_x = local_anchor_x - width * 0.5;
        let offset_y = local_anchor_y - height * 0.5;
        let center_x = anchor_x - (cos * offset_x - sin * offset_y);
        let center_y = anchor_y - (sin * offset_x + cos * offset_y);
        let space = PaintSpace {
            local_w: width,
            local_h: height,
            user_origin: (0.0, 0.0),
            user_scale: scale,
        };
        let paints = self.resolve_paints(style, &space, true, false)?;
        let id = self.create_node(tx, parent, NodeKind::Text, name)?;
        tx.set_transform(
            id,
            Transform::new(
                to_f32(center_x - width * 0.5),
                to_f32(center_y - height * 0.5),
                to_dimension(width),
                to_dimension(height),
            )
            .with_rotation(to_f32(rotation)),
        )?;
        if opacity < 1.0 {
            tx.set_opacity(id, opacity)?;
        }
        if !paints.fills.is_empty() {
            tx.set_fills(id, paints.fills)?;
        }
        let align = match style.text_anchor {
            TextAnchor::Start => TextAlign::Left,
            TextAnchor::Middle => TextAlign::Center,
            TextAnchor::End => TextAlign::Right,
        };
        let mut runs = Vec::new();
        for (start, end, piece_style) in run_ranges {
            if runs.len() >= open_pencil_graph::MAX_TEXT_RUNS {
                break;
            }
            if let Some(run) = text_run_override(start, end, &piece_style, style, scale) {
                runs.push(run);
            }
        }
        let payload = TextPayload {
            content: Arc::from(content.as_str()),
            font_family: SmolStr::new(if style.font_family.trim().is_empty() {
                "Inter"
            } else {
                style.font_family.as_str()
            }),
            font_size: to_f32(font_size),
            font_weight: style.font_weight.clamp(1, 1000),
            italic: style.font_italic,
            letter_spacing: to_f32(letter_spacing),
            line_height: Some(to_f32(line_height)),
            align,
            vertical_align: VerticalAlign::Top,
            wrap: open_pencil_graph::TextWrap::NoWrap,
            auto_resize: open_pencil_graph::TextAutoResize::WidthAndHeight,
            runs,
            ..TextPayload::default()
        };
        tx.set_text(id, payload)?;
        self.set_source(tx, id, "text", node.attribute("id"))?;
        Ok(Some(id))
    }

    fn collect_text_pieces(
        &self,
        node: XmlNode<'_, '_>,
        inherited: &Style,
        pieces: &mut Vec<TextPiece>,
    ) -> Result<(), IoError> {
        for child in node.children() {
            if child.is_text() {
                if let Some(text) = child.text() {
                    pieces.push(TextPiece {
                        text: text.to_owned(),
                        style: inherited.clone(),
                        line_break: false,
                    });
                }
                continue;
            }
            if !child.is_element() {
                continue;
            }
            let tag = child.tag_name().name().to_ascii_lowercase();
            if !matches!(tag.as_str(), "tspan" | "a" | "textpath") {
                continue;
            }
            let decls = self.stylesheet.declarations_for(child);
            if style::display_none(child, &decls) {
                continue;
            }
            let child_style = style::resolve_style(child, &decls, inherited, self.viewport)?;
            if !child_style.visible {
                continue;
            }
            let new_line = tag == "tspan"
                && (child.attribute("x").is_some()
                    || child.attribute("y").is_some()
                    || child.attribute("dy").is_some());
            if new_line {
                pieces.push(TextPiece {
                    text: String::new(),
                    style: child_style.clone(),
                    line_break: true,
                });
            }
            self.collect_text_pieces(child, &child_style, pieces)?;
        }
        Ok(())
    }

    fn emit_markers(
        &mut self,
        tx: &mut open_pencil_graph::Transaction<'_>,
        parent: NodeId,
        segments: &[Segment],
        style: &Style,
        world: Affine,
    ) -> Result<(), IoError> {
        if style.marker_start.is_none() && style.marker_mid.is_none() && style.marker_end.is_none()
        {
            return Ok(());
        }
        for (slot, point, tangent) in marker_placements(segments) {
            let marker_id = match slot {
                MarkerSlot::Start => style.marker_start.as_deref(),
                MarkerSlot::Mid => style.marker_mid.as_deref(),
                MarkerSlot::End => style.marker_end.as_deref(),
            };
            let Some(marker_id) = marker_id else {
                continue;
            };
            self.place_marker(tx, parent, marker_id, slot, point, tangent, style, world)?;
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "marker placement takes the marker reference, slot, anchor, tangent, stroke style and world matrix"
    )]
    fn place_marker(
        &mut self,
        tx: &mut open_pencil_graph::Transaction<'_>,
        parent: NodeId,
        marker_id: &str,
        slot: MarkerSlot,
        point: (f64, f64),
        tangent: (f64, f64),
        style: &Style,
        world: Affine,
    ) -> Result<(), IoError> {
        let Some(marker_node) = self.def_node(marker_id, "marker") else {
            return Ok(());
        };
        let decls = self.stylesheet.declarations_for(marker_node);
        let marker_style =
            style::resolve_style(marker_node, &decls, &Style::default(), self.viewport)?;
        let marker_width = style::lookup(marker_node, &decls, "markerWidth")
            .and_then(|value| parse_length(&value, Some(self.viewport.0)))
            .filter(|value| value.is_finite() && *value > 0.0)
            .unwrap_or(3.0);
        let marker_height = style::lookup(marker_node, &decls, "markerHeight")
            .and_then(|value| parse_length(&value, Some(self.viewport.1)))
            .filter(|value| value.is_finite() && *value > 0.0)
            .unwrap_or(3.0);
        let ref_x = style::lookup(marker_node, &decls, "refX")
            .and_then(|value| parse_length(&value, Some(self.viewport.0)))
            .filter(|value| value.is_finite())
            .unwrap_or(0.0);
        let ref_y = style::lookup(marker_node, &decls, "refY")
            .and_then(|value| parse_length(&value, Some(self.viewport.1)))
            .filter(|value| value.is_finite())
            .unwrap_or(0.0);
        let units = style::lookup(marker_node, &decls, "markerUnits")
            .unwrap_or_else(|| String::from("strokeWidth"));
        let scale = world.average_scale();
        let unit_scale = if units.trim().eq_ignore_ascii_case("userSpaceOnUse") {
            scale
        } else {
            (f64::from(style.stroke_width) * scale).max(1.0e-6)
        };
        let tangent_angle = if tangent.0.abs() < 1.0e-12 && tangent.1.abs() < 1.0e-12 {
            0.0
        } else {
            tangent.1.atan2(tangent.0).to_degrees()
        };
        let world_rotation = if world.a.abs() < 1.0e-12 && world.b.abs() < 1.0e-12 {
            0.0
        } else {
            world.b.atan2(world.a).to_degrees()
        };
        let orient =
            style::lookup(marker_node, &decls, "orient").unwrap_or_else(|| String::from("0"));
        let orient_trimmed = orient.trim();
        let angle = if orient_trimmed.eq_ignore_ascii_case("auto") {
            tangent_angle
        } else if orient_trimmed.eq_ignore_ascii_case("auto-start-reverse") {
            if slot == MarkerSlot::Start {
                tangent_angle + 180.0
            } else {
                tangent_angle
            }
        } else {
            parse_number(orient_trimmed).unwrap_or(0.0) + world_rotation
        };
        let viewbox = marker_node
            .attribute("viewBox")
            .and_then(parse_number_list)
            .and_then(|numbers| match numbers.as_slice() {
                [x, y, width, height] if *width > 0.0 && *height > 0.0 => {
                    Some((*x, *y, *width, *height))
                }
                _ => None,
            });
        let viewbox_map = if let Some((vx, vy, vw, vh)) = viewbox {
            let factor = (marker_width / vw).min(marker_height / vh);
            let offset_x = (marker_width - vw * factor) * 0.5 - vx * factor;
            let offset_y = (marker_height - vh * factor) * 0.5 - vy * factor;
            Affine::translate(offset_x, offset_y).concat(Affine::scale(factor, factor))
        } else {
            Affine::IDENTITY
        };
        let matrix = Affine::translate(point.0, point.1)
            .concat(Affine::rotate(angle))
            .concat(Affine::scale(unit_scale, unit_scale))
            .concat(Affine::translate(-ref_x, -ref_y))
            .concat(viewbox_map);
        if !matrix.is_finite() {
            return Ok(());
        }
        self.import_marker_children(tx, parent, marker_node, &marker_style, matrix)?;
        Ok(())
    }

    fn import_marker_children(
        &mut self,
        tx: &mut open_pencil_graph::Transaction<'_>,
        parent: NodeId,
        node: XmlNode<'_, '_>,
        inherited: &Style,
        matrix: Affine,
    ) -> Result<(), IoError> {
        let max_segments = self
            .limits
            .max_string_bytes
            .saturating_div(2)
            .clamp(64, MAX_PATH_SEGMENTS);
        for child in node.children().filter(roxmltree::Node::is_element) {
            let tag = child.tag_name().name().to_ascii_lowercase();
            let decls = self.stylesheet.declarations_for(child);
            if style::display_none(child, &decls) {
                continue;
            }
            let child_style = style::resolve_style(child, &decls, inherited, self.viewport)?;
            if !child_style.visible {
                continue;
            }
            let opacity = style::element_opacity(child, &decls);
            if !opacity.is_finite() || opacity <= 0.0 {
                continue;
            }
            let opacity = opacity.clamp(0.0, 1.0);
            let local = element_transform(child, &decls)?;
            let combined = matrix.concat(local);
            if !combined.is_finite() {
                continue;
            }
            if matches!(tag.as_str(), "g" | "a" | "switch") {
                self.import_marker_children(tx, parent, child, &child_style, combined)?;
                continue;
            }
            let Some(segments) = shape_segments(child, &decls, self.viewport, max_segments)? else {
                continue;
            };
            if segments.is_empty() {
                continue;
            }
            let transformed = transform_segments(&segments, combined);
            let name = child
                .attribute("id")
                .filter(|value| !value.trim().is_empty())
                .map_or_else(|| format!("marker-{tag}"), str::to_owned);
            let _ = self.create_vector(
                tx,
                parent,
                child,
                &transformed,
                &child_style,
                &name,
                opacity,
                &tag,
            )?;
        }
        Ok(())
    }

    fn resolve_paints(
        &mut self,
        style: &Style,
        space: &PaintSpace,
        include_fill: bool,
        include_stroke: bool,
    ) -> Result<Paints, IoError> {
        let mut fills = Vec::new();
        if include_fill {
            match &style.fill {
                PaintValue::None => {}
                PaintValue::Solid(color) => {
                    let opacity = style.fill_opacity.clamp(0.0, 1.0);
                    if opacity > 0.0 || color.a > 0.0 {
                        fills.push(Paint {
                            kind: PaintKind::Solid(*color),
                            opacity,
                            visible: true,
                        });
                    }
                }
                PaintValue::Reference(id) => {
                    let opacity = style.fill_opacity.clamp(0.0, 1.0);
                    let paint = if let Some(paint) = self.gradient_paint(id, space, opacity) {
                        Some(paint)
                    } else {
                        self.pattern_paint(id, opacity)?
                    };
                    if let Some(paint) = paint {
                        fills.push(paint);
                    }
                }
            }
        }
        let mut strokes = Vec::new();
        if include_stroke && style.stroke_width.is_finite() && style.stroke_width > 0.0 {
            let scale = if space.user_scale.is_finite() {
                space.user_scale
            } else {
                1.0
            };
            let weight = f64::from(style.stroke_width) * scale;
            if weight.is_finite() && weight > 0.0 {
                let paint = match &style.stroke {
                    PaintValue::None => None,
                    PaintValue::Solid(color) => {
                        let opacity = style.stroke_opacity.clamp(0.0, 1.0);
                        if opacity > 0.0 || color.a > 0.0 {
                            Some((
                                Paint {
                                    kind: PaintKind::Solid(*color),
                                    opacity,
                                    visible: true,
                                },
                                opacity,
                            ))
                        } else {
                            None
                        }
                    }
                    PaintValue::Reference(id) => {
                        let opacity = style.stroke_opacity.clamp(0.0, 1.0);
                        if let Some(paint) = self.gradient_paint(id, space, opacity) {
                            Some((paint, opacity))
                        } else {
                            self.pattern_paint(id, opacity)?
                                .map(|paint| (paint, opacity))
                        }
                    }
                };
                if let Some((paint, _)) = paint {
                    let dash_pattern = style
                        .stroke_dash
                        .iter()
                        .filter(|dash| dash.is_finite() && **dash >= 0.0)
                        .map(|dash| to_f32(f64::from(*dash) * scale))
                        .collect();
                    strokes.push(Stroke {
                        paint,
                        weight: to_f32(weight),
                        align: StrokeAlign::Center,
                        cap: style.stroke_cap,
                        join: style.stroke_join,
                        dash_pattern,
                        visible: true,
                    });
                }
            }
        }
        Ok(Paints { fills, strokes })
    }

    fn gradient_paint(&self, id: &str, space: &PaintSpace, opacity: f32) -> Option<Paint> {
        let resolved = self.resolve_gradient(id)?;
        let transform = resolved
            .attrs
            .transform
            .as_deref()
            .and_then(|value| parse_transform(value).ok())
            .unwrap_or(Affine::IDENTITY);
        let user_space = resolved
            .attrs
            .units
            .as_deref()
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("userSpaceOnUse"));
        let viewport = self.viewport;
        let viewport_diagonal = viewport.0.hypot(viewport.1);
        let mut stops = resolved.stops;
        if stops.is_empty() {
            return None;
        }
        if stops.len() == 1
            && let Some(first) = stops.first().copied()
        {
            stops.push(GradientStop {
                position: if first.position < 1.0 { 1.0 } else { 0.0 },
                color: first.color,
            });
        }
        stops.retain(|stop| stop.position.is_finite() && stop.color.is_finite());
        if stops.is_empty() {
            return None;
        }
        for stop in &mut stops {
            stop.position = stop.position.clamp(0.0, 1.0);
        }
        stops.sort_by(|left, right| left.position.total_cmp(&right.position));
        let kind = match resolved.kind {
            GradientKind::Linear => {
                let parse_coord = |value: Option<&str>, axis: usize, default: &str| -> f64 {
                    let text = value.unwrap_or(default);
                    if user_space {
                        let reference = if axis == 0 { viewport.0 } else { viewport.1 };
                        parse_length(text, Some(reference)).unwrap_or(0.0)
                    } else {
                        parse_fraction(text).unwrap_or(0.0)
                    }
                };
                let x1 = parse_coord(resolved.attrs.x1.as_deref(), 0, "0%");
                let y1 = parse_coord(resolved.attrs.y1.as_deref(), 1, "0%");
                let x2 = parse_coord(resolved.attrs.x2.as_deref(), 0, "100%");
                let y2 = parse_coord(resolved.attrs.y2.as_deref(), 1, "0%");
                let (from, to) = if user_space {
                    let p1 = transform.apply(x1, y1);
                    let p2 = transform.apply(x2, y2);
                    (
                        Point::new(
                            to_f32((p1.0 - space.user_origin.0) * space.user_scale),
                            to_f32((p1.1 - space.user_origin.1) * space.user_scale),
                        ),
                        Point::new(
                            to_f32((p2.0 - space.user_origin.0) * space.user_scale),
                            to_f32((p2.1 - space.user_origin.1) * space.user_scale),
                        ),
                    )
                } else {
                    let p1 = transform.apply(x1, y1);
                    let p2 = transform.apply(x2, y2);
                    (
                        Point::new(to_f32(p1.0 * space.local_w), to_f32(p1.1 * space.local_h)),
                        Point::new(to_f32(p2.0 * space.local_w), to_f32(p2.1 * space.local_h)),
                    )
                };
                PaintKind::LinearGradient { stops, from, to }
            }
            GradientKind::Radial => {
                let parse_axis = |value: Option<&str>, axis: usize, default: &str| -> f64 {
                    let text = value.unwrap_or(default);
                    if user_space {
                        let reference = if axis == 0 { viewport.0 } else { viewport.1 };
                        parse_length(text, Some(reference)).unwrap_or(0.0)
                    } else {
                        parse_fraction(text).unwrap_or(0.5)
                    }
                };
                let cx = parse_axis(resolved.attrs.cx.as_deref(), 0, "50%");
                let cy = parse_axis(resolved.attrs.cy.as_deref(), 1, "50%");
                let radius_value = resolved.attrs.r.as_deref().unwrap_or("50%");
                let (center, radius) = if user_space {
                    let radius = parse_length(
                        radius_value,
                        Some(viewport_diagonal / std::f64::consts::SQRT_2),
                    )
                    .unwrap_or(0.0)
                        * transform.average_scale();
                    let point = transform.apply(cx, cy);
                    (
                        Point::new(
                            to_f32((point.0 - space.user_origin.0) * space.user_scale),
                            to_f32((point.1 - space.user_origin.1) * space.user_scale),
                        ),
                        to_f32(radius * space.user_scale),
                    )
                } else {
                    let radius = parse_fraction(radius_value).unwrap_or(0.5)
                        * transform.average_scale()
                        * space.local_w.max(space.local_h);
                    let point = transform.apply(cx, cy);
                    (
                        Point::new(
                            to_f32(point.0 * space.local_w),
                            to_f32(point.1 * space.local_h),
                        ),
                        to_f32(radius),
                    )
                };
                if !radius.is_finite() || radius <= 0.0 {
                    return None;
                }
                PaintKind::RadialGradient {
                    stops,
                    center,
                    radius,
                }
            }
        };
        Some(Paint {
            kind,
            opacity: opacity.clamp(0.0, 1.0),
            visible: true,
        })
    }

    fn resolve_gradient(&self, id: &str) -> Option<ResolvedGradient> {
        let mut chain = Vec::new();
        let mut seen = HashSet::new();
        let mut current = id;
        for _ in 0..MAX_GRADIENT_CHAIN {
            if !seen.insert(current.to_owned()) {
                break;
            }
            let definition = self.gradients.get(current)?;
            chain.push(definition);
            match &definition.href {
                Some(href) => current = href.as_str(),
                None => break,
            }
        }
        let first = chain.first()?;
        let kind = first.kind;
        let mut attrs = GradientAttrs::default();
        let mut stops = Vec::new();
        for definition in chain.iter().rev() {
            let next = &definition.attrs;
            if next.x1.is_some() {
                attrs.x1.clone_from(&next.x1);
            }
            if next.y1.is_some() {
                attrs.y1.clone_from(&next.y1);
            }
            if next.x2.is_some() {
                attrs.x2.clone_from(&next.x2);
            }
            if next.y2.is_some() {
                attrs.y2.clone_from(&next.y2);
            }
            if next.cx.is_some() {
                attrs.cx.clone_from(&next.cx);
            }
            if next.cy.is_some() {
                attrs.cy.clone_from(&next.cy);
            }
            if next.r.is_some() {
                attrs.r.clone_from(&next.r);
            }
            if next.units.is_some() {
                attrs.units.clone_from(&next.units);
            }
            if next.transform.is_some() {
                attrs.transform.clone_from(&next.transform);
            }
            if !definition.stops.is_empty() {
                stops.clone_from(&definition.stops);
            }
        }
        Some(ResolvedGradient { kind, attrs, stops })
    }
}

fn parse_fraction(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if let Some(percent) = trimmed.strip_suffix('%') {
        parse_number(percent).map(|value| value / 100.0)
    } else {
        parse_number(trimmed)
    }
}

fn transformed_rect_bounds(
    world: Affine,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> (f64, f64, f64, f64) {
    let corners = [
        world.apply(x, y),
        world.apply(x + width, y),
        world.apply(x + width, y + height),
        world.apply(x, y + height),
    ];
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for (corner_x, corner_y) in corners {
        min_x = min_x.min(corner_x);
        min_y = min_y.min(corner_y);
        max_x = max_x.max(corner_x);
        max_y = max_y.max(corner_y);
    }
    (min_x, min_y, max_x - min_x, max_y - min_y)
}

struct TextPiece {
    text: String,
    style: Style,
    line_break: bool,
}

fn assemble_text(pieces: &[TextPiece]) -> (String, Vec<(usize, usize, Style)>) {
    let mut content = String::new();
    let mut ranges: Vec<(usize, usize, Style)> = Vec::new();
    for piece in pieces {
        if piece.line_break {
            let trimmed = content.trim_end_matches(' ').len();
            content.truncate(trimmed);
            if let Some(last) = ranges.last_mut()
                && last.1 > content.len()
            {
                last.1 = content.len();
            }
            ranges.retain(|range| range.0 < range.1);
            if !content.is_empty() && !content.ends_with('\n') {
                content.push('\n');
            }
            continue;
        }
        let mut at_line_start = content.is_empty() || content.ends_with('\n');
        let start = content.len();
        let mut previous_space = content.ends_with(' ');
        for character in piece.text.chars() {
            if character.is_whitespace() {
                if !at_line_start && !previous_space {
                    content.push(' ');
                    previous_space = true;
                }
            } else {
                content.push(character);
                at_line_start = false;
                previous_space = false;
            }
        }
        let end = content.len();
        if end > start {
            ranges.push((start, end, piece.style.clone()));
        }
    }
    let trimmed = content.trim_end_matches(' ').len();
    content.truncate(trimmed);
    if let Some(last) = ranges.last_mut()
        && last.1 > content.len()
    {
        last.1 = content.len();
    }
    ranges.retain(|range| range.0 < range.1);
    (content, ranges)
}

fn resolve_baseline(style: &Style) -> Baseline {
    if style.dominant_baseline != Baseline::Auto {
        style.dominant_baseline
    } else {
        style.alignment_baseline
    }
}

fn baseline_offset(baseline: Baseline, font_size: f64) -> f64 {
    match baseline {
        Baseline::Auto
        | Baseline::Alphabetic
        | Baseline::TextAfter
        | Baseline::Ideographic
        | Baseline::Bottom => font_size,
        Baseline::Middle | Baseline::Central | Baseline::Mathematical => font_size * 0.5,
        Baseline::Hanging | Baseline::TextBefore | Baseline::Top => font_size * 0.2,
    }
}

fn measure_text(content: &str, font_size: f64, letter_spacing: f64) -> f64 {
    let mut max_width = 0.0f64;
    for line in content.split('\n') {
        let mut width = 0.0f64;
        let mut count = 0usize;
        for character in line.chars() {
            width += character_advance(character) * font_size;
            count = count.saturating_add(1);
        }
        if count > 1 {
            width += letter_spacing * (count - 1) as f64;
        }
        max_width = max_width.max(width);
    }
    max_width.max(font_size * 0.5)
}

fn character_advance(character: char) -> f64 {
    if character.is_whitespace() {
        return 0.28;
    }
    match character {
        'i' | 'l' | 'I' | 'j' | 't' | 'f' | 'r' | '.' | ',' | ':' | ';' | '!' | '\'' | '|'
        | '(' | ')' | '[' | ']' => 0.3,
        'm' | 'M' | 'w' | 'W' | '@' | '%' => 0.85,
        'A'..='Z' => 0.65,
        '0'..='9' => 0.58,
        _ if character.is_ascii_alphabetic() => 0.55,
        _ if character.is_ascii() => 0.42,
        _ => 0.85,
    }
}

fn text_run_override(
    start: usize,
    end: usize,
    piece: &Style,
    base: &Style,
    scale: f64,
) -> Option<TextRun> {
    if start >= end {
        return None;
    }
    let mut run = TextRun {
        start,
        end,
        ..TextRun::default()
    };
    let mut changed = false;
    if piece.font_family != base.font_family {
        run.font_family = Some(SmolStr::new(piece.font_family.as_str()));
        changed = true;
    }
    if (piece.font_size - base.font_size).abs() > 1.0e-4 {
        run.font_size = Some(to_f32(f64::from(piece.font_size) * scale));
        changed = true;
    }
    if piece.font_weight != base.font_weight {
        run.font_weight = Some(piece.font_weight.clamp(1, 1000));
        changed = true;
    }
    if piece.font_italic != base.font_italic {
        run.italic = Some(piece.font_italic);
        changed = true;
    }
    if (piece.letter_spacing - base.letter_spacing).abs() > 1.0e-4 {
        run.letter_spacing = Some(to_f32(f64::from(piece.letter_spacing) * scale));
        changed = true;
    }
    if let (PaintValue::Solid(color), PaintValue::Solid(base_color)) = (&piece.fill, &base.fill) {
        let differs = (color.r - base_color.r).abs() > 1.0e-4
            || (color.g - base_color.g).abs() > 1.0e-4
            || (color.b - base_color.b).abs() > 1.0e-4
            || (color.a - base_color.a).abs() > 1.0e-4;
        let opacity_differs = (piece.fill_opacity - base.fill_opacity).abs() > 1.0e-4;
        if differs || opacity_differs {
            let mut color = *color;
            color.a = to_f32((f64::from(color.a) * f64::from(piece.fill_opacity)).clamp(0.0, 1.0));
            run.color = Some(color);
            changed = true;
        }
    }
    changed.then_some(run)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MarkerSlot {
    Start,
    Mid,
    End,
}

type Point2 = (f64, f64);
type MarkerPlacement = (MarkerSlot, Point2, Point2);

struct MarkerPath {
    start: (f64, f64),
    current: (f64, f64),
    start_tangent: Option<(f64, f64)>,
    end_tangent: Option<(f64, f64)>,
    mids: Vec<((f64, f64), (f64, f64))>,
    has_segment: bool,
    previous_tangent: Option<(f64, f64)>,
}

fn marker_placements(segments: &[Segment]) -> Vec<MarkerPlacement> {
    let mut placements = Vec::new();
    let mut path: Option<MarkerPath> = None;
    let flush = |path: &mut Option<MarkerPath>, placements: &mut Vec<MarkerPlacement>| {
        if let Some(current) = path.take() {
            if !current.has_segment {
                return;
            }
            let start_tangent = current.start_tangent.unwrap_or((1.0, 0.0));
            placements.push((MarkerSlot::Start, current.start, start_tangent));
            let end_tangent = current.end_tangent.unwrap_or((1.0, 0.0));
            placements.push((MarkerSlot::End, current.current, end_tangent));
            for (point, tangent) in current.mids {
                placements.push((MarkerSlot::Mid, point, tangent));
            }
        }
    };
    for segment in segments {
        match *segment {
            Segment::Move(x, y) => {
                flush(&mut path, &mut placements);
                path = Some(MarkerPath {
                    start: (x, y),
                    current: (x, y),
                    start_tangent: None,
                    end_tangent: None,
                    mids: Vec::new(),
                    has_segment: false,
                    previous_tangent: None,
                });
            }
            Segment::Line(x, y) => {
                if let Some(current) = path.as_mut() {
                    let tangent = (x - current.current.0, y - current.current.1);
                    if current.start_tangent.is_none() {
                        current.start_tangent = Some(tangent);
                    }
                    if current.has_segment
                        && let Some(previous) = current.previous_tangent
                    {
                        current.mids.push((current.current, previous));
                    }
                    current.current = (x, y);
                    current.end_tangent = Some(tangent);
                    current.previous_tangent = Some(tangent);
                    current.has_segment = true;
                }
            }
            Segment::Cubic(x1, y1, x2, y2, x, y) => {
                if let Some(current) = path.as_mut() {
                    let start_point = current.current;
                    let mut start_tangent = (x1 - start_point.0, y1 - start_point.1);
                    if start_tangent.0.abs() < 1.0e-12 && start_tangent.1.abs() < 1.0e-12 {
                        start_tangent = (x2 - start_point.0, y2 - start_point.1);
                    }
                    if start_tangent.0.abs() < 1.0e-12 && start_tangent.1.abs() < 1.0e-12 {
                        start_tangent = (x - start_point.0, y - start_point.1);
                    }
                    if current.start_tangent.is_none() {
                        current.start_tangent = Some(start_tangent);
                    }
                    if current.has_segment
                        && let Some(previous) = current.previous_tangent
                    {
                        current.mids.push((current.current, previous));
                    }
                    let mut end_tangent = (x - x2, y - y2);
                    if end_tangent.0.abs() < 1.0e-12 && end_tangent.1.abs() < 1.0e-12 {
                        end_tangent = (x - x1, y - y1);
                    }
                    if end_tangent.0.abs() < 1.0e-12 && end_tangent.1.abs() < 1.0e-12 {
                        end_tangent = (x - start_point.0, y - start_point.1);
                    }
                    current.current = (x, y);
                    current.end_tangent = Some(end_tangent);
                    current.previous_tangent = Some(end_tangent);
                    current.has_segment = true;
                }
            }
            Segment::Close => {
                if let Some(current) = path.as_mut()
                    && current.has_segment
                {
                    let tangent = (
                        current.start.0 - current.current.0,
                        current.start.1 - current.current.1,
                    );
                    if current.start_tangent.is_none() {
                        current.start_tangent = Some(tangent);
                    }
                    let differs = (current.current.0 - current.start.0).abs() > 1.0e-9
                        || (current.current.1 - current.start.1).abs() > 1.0e-9;
                    if differs && let Some(previous) = current.previous_tangent {
                        current.mids.push((current.current, previous));
                    }
                    current.current = current.start;
                    current.end_tangent = Some(tangent);
                    current.has_segment = true;
                }
            }
        }
    }
    flush(&mut path, &mut placements);
    placements
}
