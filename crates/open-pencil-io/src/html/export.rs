//! HTML, CSS, Tailwind, and JSX export for document pages.

use std::collections::{BTreeMap, BTreeSet};

use open_pencil_graph::{
    ComponentPropertyType, ComponentPropertyValue, DataValue, Document, LayoutMode, Node, NodeId,
    NodeKind, Paint, PaintKind, TextPayload, VectorSegmentControls,
};
use serde_json::Value;

use super::style::{
    PositionMode, color_css, css_variables, inline_style, node_declarations, number_text,
    run_declarations,
};
use super::tailwind::declarations_to_utilities;
use crate::svg::{SVG_FILL_RULE_PLUGIN_KEY, SVG_PATH_KEY, export_image_href};
use crate::{IoError, IoLimits};

const EMPTY_PAGE_WIDTH: f32 = 640.0;
const EMPTY_PAGE_HEIGHT: f32 = 480.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputMode {
    HtmlInline,
    HtmlClass,
    Tailwind,
}

enum ElementKind {
    Div,
    Img {
        src: String,
        object_fit: Option<&'static str>,
    },
    Vector {
        path: String,
        fill: Option<String>,
        stroke: Option<String>,
        stroke_width: f32,
        fill_rule: Option<&'static str>,
    },
}

struct Renderer<'a> {
    document: &'a Document,
    limits: &'a IoLimits,
    mode: OutputMode,
    visited: usize,
    rules: Vec<String>,
}

pub(crate) fn export_html(document: &Document, limits: &IoLimits) -> Result<String, IoError> {
    render_page_markup(document, OutputMode::HtmlInline, limits).map(|(markup, _)| markup)
}

pub(crate) fn export_css(document: &Document, limits: &IoLimits) -> Result<String, IoError> {
    let (_, rules) = render_page_markup(document, OutputMode::HtmlClass, limits)?;
    let mut css = String::new();
    append_css_base(document, &mut css);
    css.push_str(&rules);
    let css = sanitize_css_block(&css);
    check_output(css.len(), limits)?;
    Ok(css)
}

pub(crate) fn export_html_document(
    document: &Document,
    limits: &IoLimits,
) -> Result<String, IoError> {
    let (markup, rules) = render_page_markup(document, OutputMode::HtmlClass, limits)?;
    let title = escape_text(document.name());
    let mut css = String::new();
    append_css_base(document, &mut css);
    css.push_str(&rules);
    let css = sanitize_css_block(&css);
    let output = format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{title}</title>\n<style>\n{css}</style>\n</head>\n<body>\n{markup}</body>\n</html>\n"
    );
    check_output(output.len(), limits)?;
    Ok(output)
}

pub(crate) fn export_tailwind(document: &Document, limits: &IoLimits) -> Result<String, IoError> {
    render_page_markup(document, OutputMode::Tailwind, limits).map(|(markup, _)| markup)
}

fn append_css_base(document: &Document, css: &mut String) {
    css.push_str("*, *::before, *::after { box-sizing: border-box; }\n");
    css.push_str("html, body { margin: 0; padding: 0; }\n");
    let variables = css_variables(document);
    if !variables.is_empty() {
        css.push_str(":root {\n");
        for (name, value) in variables {
            css.push_str("  ");
            css.push_str(&name);
            css.push_str(": ");
            css.push_str(&value);
            css.push_str(";\n");
        }
        css.push_str("}\n");
    }
}

fn render_page_markup(
    document: &Document,
    mode: OutputMode,
    limits: &IoLimits,
) -> Result<(String, String), IoError> {
    document.validate()?;
    let page = document
        .default_page()
        .ok_or(IoError::InvalidHtml("document has no pages"))?;
    let (width, height) = page_bounds(document, page);
    let mut renderer = Renderer {
        document,
        limits,
        mode,
        visited: 0,
        rules: Vec::new(),
    };
    let markup = renderer.render_root(page, width, height)?;
    let rules = renderer.rules.join("");
    check_output(markup.len().saturating_add(rules.len()), limits)?;
    Ok((markup, rules))
}

fn page_bounds(document: &Document, page: NodeId) -> (f32, f32) {
    let mut max_x = 0.0_f32;
    let mut max_y = 0.0_f32;
    let mut has_visible = false;
    for child in document.children(page).unwrap_or(&[]) {
        let Some(node) = document.get(*child) else {
            continue;
        };
        if !node.visible || node.opacity <= 0.0 || !node.transform.is_valid() {
            continue;
        }
        has_visible = true;
        let right = node.transform.x + node.transform.width;
        let bottom = node.transform.y + node.transform.height;
        if right.is_finite() {
            max_x = max_x.max(right);
        }
        if bottom.is_finite() {
            max_y = max_y.max(bottom);
        }
    }
    let page_node = document.get(page);
    let declared_w = page_node.map_or(0.0, |node| node.transform.width);
    let declared_h = page_node.map_or(0.0, |node| node.transform.height);
    let width = if declared_w > 0.0 {
        declared_w
    } else if has_visible && max_x > 0.0 {
        max_x.max(1.0)
    } else {
        EMPTY_PAGE_WIDTH
    };
    let height = if declared_h > 0.0 {
        declared_h
    } else if has_visible && max_y > 0.0 {
        max_y.max(1.0)
    } else {
        EMPTY_PAGE_HEIGHT
    };
    (width, height)
}

impl Renderer<'_> {
    fn class_name(&self, node: &Node) -> String {
        format!("layer-{}-{}", node.id.index(), node.id.generation())
    }

    fn render_root(&mut self, page: NodeId, width: f32, height: f32) -> Result<String, IoError> {
        let node = self
            .document
            .get(page)
            .ok_or(IoError::InvalidHtml("page node is missing"))?;
        check_string_len(node.name.as_str(), self.limits)?;
        let mut root = node.clone();
        root.transform.x = 0.0;
        root.transform.y = 0.0;
        root.transform.width = width;
        root.transform.height = height;
        let declarations =
            node_declarations(self.document, &root, PositionMode::Root, self.limits)?;
        let class = self.class_name(&root);
        self.collect_rule(&class, &declarations)?;
        let body = self.render_children(page, 1)?;
        let attrs = self.element_attrs(&root, &class, &declarations, &[])?;
        if body.is_empty() {
            Ok(format!("<div{attrs}></div>\n"))
        } else {
            Ok(format!("<div{attrs}>\n{body}</div>\n"))
        }
    }

    fn collect_rule(
        &mut self,
        class: &str,
        declarations: &[(String, String)],
    ) -> Result<(), IoError> {
        if self.mode == OutputMode::HtmlClass {
            let style = inline_style(declarations);
            self.rules.push(format!(".{class} {{ {style} }}\n"));
            check_output(
                self.rules.iter().map(String::len).sum::<usize>(),
                self.limits,
            )?;
        }
        Ok(())
    }

    fn element_attrs(
        &self,
        node: &Node,
        class: &str,
        declarations: &[(String, String)],
        extra: &[(&str, String)],
    ) -> Result<String, IoError> {
        let mut parts = Vec::new();
        let (classes, inline) = match self.mode {
            OutputMode::HtmlInline => {
                let style = inline_style(declarations);
                let inline = if style.is_empty() {
                    String::new()
                } else {
                    format!(" style=\"{}\"", escape_attr(&style))
                };
                (class.to_owned(), inline)
            }
            OutputMode::HtmlClass => (class.to_owned(), String::new()),
            OutputMode::Tailwind => {
                let (utilities, leftover) = declarations_to_utilities(declarations);
                let mut names = vec![class.to_owned()];
                names.extend(utilities);
                let inline = if leftover.is_empty() {
                    String::new()
                } else {
                    format!(" style=\"{}\"", escape_attr(&inline_style(&leftover)))
                };
                (names.join(" "), inline)
            }
        };
        parts.push(format!(" class=\"{}\"", escape_attr(&classes)));
        parts.push(format!(
            " data-node-id=\"{}-{}\"",
            node.id.index(),
            node.id.generation()
        ));
        parts.push(format!(" data-kind=\"{}\"", node_kind_name(node.kind)));
        if !node.name.is_empty() {
            parts.push(format!(
                " data-name=\"{}\"",
                escape_attr(node.name.as_str())
            ));
        }
        if node.is_mask {
            parts.push(format!(" data-mask=\"{}\"", mask_type_name(node.mask_type)));
        }
        if let Some(component) = node.component_id {
            parts.push(format!(
                " data-component-id=\"{}-{}\"",
                component.index(),
                component.generation()
            ));
        }
        for (name, value) in extra {
            parts.push(format!(" {name}=\"{}\"", escape_attr(value)));
        }
        parts.push(inline);
        Ok(parts.join(""))
    }

    fn render_children(&mut self, parent: NodeId, depth: usize) -> Result<String, IoError> {
        let auto = self
            .document
            .get(parent)
            .is_some_and(|node| node.layout.mode != LayoutMode::None);
        let children = self.document.children(parent).unwrap_or(&[]).to_vec();
        let mut output = String::new();
        let mut masked = false;
        for child in children {
            let is_mask = self
                .document
                .get(child)
                .is_some_and(|node| node.visible && node.is_mask);
            if is_mask {
                masked = true;
            }
            let position = if auto {
                PositionMode::AutoChild
            } else {
                PositionMode::Absolute
            };
            let markup = self.render_node(child, depth, position, masked && !is_mask)?;
            if is_mask && self.document.get(child).is_some_and(|node| node.visible) {
                masked = true;
            }
            output.push_str(&markup);
        }
        Ok(output)
    }

    fn render_node(
        &mut self,
        id: NodeId,
        depth: usize,
        position: PositionMode,
        masked: bool,
    ) -> Result<String, IoError> {
        let Some(node) = self.document.get(id) else {
            return Ok(String::new());
        };
        if !node.visible || !node.opacity.is_finite() || node.opacity <= 0.0 {
            return Ok(String::new());
        }
        let depth_limit = u64::try_from(self.limits.max_depth).unwrap_or(u64::MAX);
        let depth_u64 = u64::try_from(depth).unwrap_or(u64::MAX);
        if depth_u64 > depth_limit {
            return Err(IoError::LimitExceeded {
                kind: "depth",
                limit: depth_limit,
                actual: depth_u64,
            });
        }
        self.visited = self.visited.saturating_add(1);
        let nodes_limit = u64::try_from(self.limits.max_nodes).unwrap_or(u64::MAX);
        let visited = u64::try_from(self.visited).unwrap_or(u64::MAX);
        if visited > nodes_limit {
            return Err(IoError::LimitExceeded {
                kind: "nodes",
                limit: nodes_limit,
                actual: visited,
            });
        }
        check_string_len(node.name.as_str(), self.limits)?;
        if let Some(text) = node.text.as_deref() {
            check_string_len(text.content.as_ref(), self.limits)?;
        }
        let node_clone = node.clone();
        let kind = self.element_kind(&node_clone)?;
        let mut declarations =
            node_declarations(self.document, &node_clone, position, self.limits)?;
        if node_clone.kind == NodeKind::Ellipse
            && node_clone.corner_radius.top_left == 0.0
            && node_clone.corner_radius.top_right == 0.0
            && node_clone.corner_radius.bottom_right == 0.0
            && node_clone.corner_radius.bottom_left == 0.0
        {
            declarations.push((String::from("border-radius"), String::from("50%")));
        }
        match &kind {
            ElementKind::Img { object_fit, .. } => {
                declarations.retain(|(property, _)| !property.starts_with("background-"));
                if let Some(fit) = object_fit {
                    declarations.push((String::from("object-fit"), String::from(*fit)));
                }
            }
            ElementKind::Vector { .. } => {
                declarations.retain(|(property, _)| !property.starts_with("background-"));
            }
            ElementKind::Div => {}
        }
        let class = self.class_name(&node_clone);
        self.collect_rule(&class, &declarations)?;
        let mut extra = Vec::new();
        if masked {
            extra.push(("data-masked", String::from("true")));
        }
        match &kind {
            ElementKind::Img { src, .. } => {
                extra.push(("src", src.clone()));
                extra.push(("alt", String::new()));
                let attrs = self.element_attrs(&node_clone, &class, &declarations, &extra)?;
                Ok(format!("<img{attrs}>\n"))
            }
            ElementKind::Vector {
                path,
                fill,
                stroke,
                stroke_width,
                fill_rule,
            } => {
                let attrs = self.element_attrs(&node_clone, &class, &declarations, &extra)?;
                let view_box = format!(
                    "0 0 {} {}",
                    number_text(node_clone.transform.width.max(1.0)),
                    number_text(node_clone.transform.height.max(1.0))
                );
                let mut path_attrs = format!(" d=\"{}\"", escape_attr(path));
                if let Some(fill) = fill {
                    path_attrs.push_str(&format!(" fill=\"{}\"", escape_attr(fill)));
                } else {
                    path_attrs.push_str(" fill=\"none\"");
                }
                if let Some(rule) = fill_rule {
                    path_attrs.push_str(&format!(" fill-rule=\"{rule}\""));
                }
                if let Some(stroke) = stroke {
                    path_attrs.push_str(&format!(" stroke=\"{}\"", escape_attr(stroke)));
                    path_attrs.push_str(&format!(
                        " stroke-width=\"{}\"",
                        number_text(stroke_width.max(0.0))
                    ));
                }
                Ok(format!(
                    "<svg{attrs} viewBox=\"{view_box}\" xmlns=\"http://www.w3.org/2000/svg\"><path{path_attrs}/></svg>\n"
                ))
            }
            ElementKind::Div => {
                let tag = if node_clone.kind == NodeKind::Text {
                    "p"
                } else {
                    "div"
                };
                let attrs = self.element_attrs(&node_clone, &class, &declarations, &extra)?;
                let inner = if node_clone.kind == NodeKind::Text {
                    node_clone
                        .text
                        .as_deref()
                        .map_or_else(String::new, render_text_html)
                } else {
                    self.render_children(id, depth.saturating_add(1))?
                };
                if inner.is_empty() {
                    Ok(format!("<{tag}{attrs}></{tag}>\n"))
                } else if node_clone.kind == NodeKind::Text {
                    Ok(format!("<{tag}{attrs}>{inner}</{tag}>\n"))
                } else {
                    Ok(format!("<{tag}{attrs}>\n{inner}</{tag}>\n"))
                }
            }
        }
    }

    fn element_kind(&self, node: &Node) -> Result<ElementKind, IoError> {
        if node.kind == NodeKind::Vector {
            let path = vector_path_data(node).unwrap_or_default();
            if !path.trim().is_empty() {
                let fill = node.fills.iter().find_map(fill_color);
                let stroke = node.strokes.iter().find_map(|stroke| {
                    if stroke.visible && stroke.weight > 0.0 {
                        super::style::stroke_color_value(stroke).map(color_css)
                    } else {
                        None
                    }
                });
                let stroke_width = node
                    .strokes
                    .iter()
                    .find(|stroke| stroke.visible && stroke.weight > 0.0)
                    .map_or(0.0, |stroke| stroke.weight);
                let fill_rule = node
                    .plugin_data
                    .get(SVG_FILL_RULE_PLUGIN_KEY)
                    .and_then(|value| match value {
                        DataValue::String(text) if text == "evenodd" => Some("evenodd"),
                        _ => None,
                    });
                return Ok(ElementKind::Vector {
                    path,
                    fill,
                    stroke,
                    stroke_width,
                    fill_rule,
                });
            }
        }
        if let Some((image, _)) = image_only_fill(node)
            && let Some(src) = export_image_href(image.image_ref.as_str(), self.limits)?
        {
            let object_fit = Some(match image.scale_mode {
                open_pencil_graph::ImageScaleMode::Fill => "cover",
                open_pencil_graph::ImageScaleMode::Fit => "contain",
                open_pencil_graph::ImageScaleMode::Crop => "fill",
                open_pencil_graph::ImageScaleMode::Tile => "none",
            });
            return Ok(ElementKind::Img { src, object_fit });
        }
        Ok(ElementKind::Div)
    }
}

fn fill_color(paint: &Paint) -> Option<String> {
    if !paint.visible || !paint.opacity.is_finite() || paint.opacity <= 0.0 {
        return None;
    }
    match &paint.kind {
        PaintKind::Solid(color) if color.is_finite() => {
            let mut color = *color;
            color.a = (color.a * paint.opacity).clamp(0.0, 1.0);
            Some(color_css(color))
        }
        _ => None,
    }
}

fn image_only_fill(node: &Node) -> Option<(&open_pencil_graph::ImagePaint, f32)> {
    if node.kind != NodeKind::Rectangle
        || !node.children.is_empty()
        || node
            .effects
            .iter()
            .any(|effect| !matches!(effect, open_pencil_graph::Effect::Noise(_)))
        || node
            .strokes
            .iter()
            .any(|stroke| stroke.visible && stroke.weight > 0.0)
    {
        return None;
    }
    let mut visible_fills = node
        .fills
        .iter()
        .filter(|paint| paint.visible && paint.opacity > 0.0);
    let first = visible_fills.next()?;
    if visible_fills.next().is_some() {
        return None;
    }
    match &first.kind {
        PaintKind::Image(image) => Some((image, first.opacity.clamp(0.0, 1.0))),
        _ => None,
    }
}

fn render_text_html(payload: &TextPayload) -> String {
    if payload.runs.is_empty() {
        return escape_text(&payload.content);
    }
    let mut runs: Vec<_> = payload.runs.iter().collect();
    runs.sort_by_key(|run| run.start);
    let content = payload.content.as_ref();
    let mut output = String::new();
    let mut cursor = 0usize;
    for run in runs {
        if run.start > cursor
            && let Some(chunk) = content.get(cursor..run.start)
        {
            output.push_str(&escape_text(chunk));
        }
        let Some(chunk) = content.get(run.start..run.end) else {
            continue;
        };
        let declarations = run_declarations(payload, run);
        if declarations.is_empty() {
            output.push_str(&escape_text(chunk));
        } else {
            output.push_str("<span style=\"");
            output.push_str(&escape_attr(&inline_style(&declarations)));
            output.push_str("\">");
            output.push_str(&escape_text(chunk));
            output.push_str("</span>");
        }
        cursor = run.end;
    }
    if cursor < content.len()
        && let Some(chunk) = content.get(cursor..)
    {
        output.push_str(&escape_text(chunk));
    }
    output
}

fn vector_path_data(node: &Node) -> Option<String> {
    if let Some(DataValue::String(path)) = node.plugin_data.get(SVG_PATH_KEY) {
        return Some(path.clone());
    }
    let network = node.vector_network.as_ref()?;
    if network.segments.is_empty() {
        return None;
    }
    let mut output = String::new();
    let mut current: Option<usize> = None;
    let mut first_start: Option<usize> = None;
    for segment in &network.segments {
        let start = network.vertices.get(segment.start)?;
        let end = network.vertices.get(segment.end)?;
        if current != Some(segment.start) {
            if !output.is_empty() {
                output.push(' ');
            }
            output.push_str(&format!(
                "M {} {}",
                number_text(start.x),
                number_text(start.y)
            ));
            if first_start.is_none() {
                first_start = Some(segment.start);
            }
        }
        if !output.is_empty() {
            output.push(' ');
        }
        match segment.controls {
            VectorSegmentControls::Line => {
                output.push_str(&format!("L {} {}", number_text(end.x), number_text(end.y)));
            }
            VectorSegmentControls::Quadratic { control } => {
                output.push_str(&format!(
                    "Q {} {} {} {}",
                    number_text(control.x),
                    number_text(control.y),
                    number_text(end.x),
                    number_text(end.y)
                ));
            }
            VectorSegmentControls::Cubic { control1, control2 } => {
                output.push_str(&format!(
                    "C {} {} {} {} {} {}",
                    number_text(control1.x),
                    number_text(control1.y),
                    number_text(control2.x),
                    number_text(control2.y),
                    number_text(end.x),
                    number_text(end.y)
                ));
            }
        }
        current = Some(segment.end);
    }
    if let Some(first) = first_start
        && current == Some(first)
    {
        output.push_str(" Z");
    }
    Some(output)
}

fn mask_type_name(mask: open_pencil_graph::MaskType) -> &'static str {
    match mask {
        open_pencil_graph::MaskType::Alpha => "alpha",
        open_pencil_graph::MaskType::Vector => "vector",
        open_pencil_graph::MaskType::Luminance => "luminance",
    }
}

fn node_kind_name(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Canvas => "canvas",
        NodeKind::Frame => "frame",
        NodeKind::Group => "group",
        NodeKind::Section => "section",
        NodeKind::Rectangle => "rectangle",
        NodeKind::Ellipse => "ellipse",
        NodeKind::Line => "line",
        NodeKind::Polygon => "polygon",
        NodeKind::Star => "star",
        NodeKind::Vector => "vector",
        NodeKind::Text => "text",
        NodeKind::Component => "component",
        NodeKind::ComponentSet => "component-set",
        NodeKind::Instance => "instance",
        NodeKind::BooleanOperation => "boolean-operation",
        NodeKind::Connector => "connector",
        NodeKind::Sticky => "sticky",
        NodeKind::Slide => "slide",
        NodeKind::SlideRow => "slide-row",
        NodeKind::SlideGrid => "slide-grid",
        NodeKind::Spec => "spec",
        NodeKind::ShapeWithText => "shape-with-text",
    }
}

pub(crate) fn escape_text(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            _ => output.push(character),
        }
    }
    output
}

pub(crate) fn escape_attr(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '"' => output.push_str("&quot;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            _ => output.push(character),
        }
    }
    output
}

fn sanitize_css_block(css: &str) -> String {
    css.replace("</", "<\\/")
}

fn check_string_len(value: &str, limits: &IoLimits) -> Result<(), IoError> {
    let actual = u64::try_from(value.len()).unwrap_or(u64::MAX);
    let limit = u64::try_from(limits.max_string_bytes).unwrap_or(u64::MAX);
    if actual > limit {
        return Err(IoError::LimitExceeded {
            kind: "string bytes",
            limit,
            actual,
        });
    }
    Ok(())
}

fn check_output(actual: usize, limits: &IoLimits) -> Result<(), IoError> {
    let actual = u64::try_from(actual).unwrap_or(u64::MAX);
    if actual > limits.max_output_bytes {
        return Err(IoError::OutputTooLarge {
            actual,
            limit: limits.max_output_bytes,
        });
    }
    Ok(())
}

fn jsx_string(text: &str) -> String {
    Value::String(text.to_owned()).to_string()
}

fn jsx_property(property: &str) -> String {
    let mut output = String::new();
    let mut uppercase = false;
    for character in property.chars() {
        if character == '-' {
            uppercase = true;
        } else if uppercase {
            for upper in character.to_uppercase() {
                output.push(upper);
            }
            uppercase = false;
        } else {
            output.push(character);
        }
    }
    if property.starts_with("-ms-") {
        output = format!("ms{}", &output[2..]);
    }
    output
}

fn jsx_style(declarations: &[(String, String)]) -> String {
    let entries: Vec<String> = declarations
        .iter()
        .map(|(property, value)| format!("{}: {}", jsx_property(property), jsx_string(value)))
        .collect();
    format!("style={{{{ {} }}}}", entries.join(", "))
}

fn component_tag(name: &str) -> String {
    let mut output = String::new();
    let mut capitalize = true;
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            if capitalize {
                for upper in character.to_uppercase() {
                    output.push(upper);
                }
                capitalize = false;
            } else {
                output.push(character);
            }
        } else {
            capitalize = true;
        }
    }
    if output.is_empty() {
        return String::from("Component");
    }
    let first = output.chars().next().unwrap_or('C');
    if first.is_ascii_digit() {
        output = format!("Component{output}");
    }
    output
}

fn component_prop_name(name: &str) -> String {
    let mut output = String::new();
    let mut capitalize = false;
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            if capitalize {
                for upper in character.to_uppercase() {
                    output.push(upper);
                }
                capitalize = false;
            } else {
                output.push(character);
            }
        } else {
            capitalize = true;
        }
    }
    if output.is_empty() {
        return String::from("prop");
    }
    let mut chars = output.chars();
    let first = chars.next().unwrap_or('p');
    let rest: String = chars.collect();
    format!("{}{}", first.to_ascii_lowercase(), rest)
}

struct JsxRenderer<'a> {
    document: &'a Document,
    limits: &'a IoLimits,
    visited: usize,
    names: BTreeMap<NodeId, String>,
    used_names: BTreeSet<String>,
    tailwind: bool,
}

pub(crate) fn export_jsx(document: &Document, limits: &IoLimits) -> Result<String, IoError> {
    render_jsx(document, limits, false)
}

pub(crate) fn export_tailwind_jsx(
    document: &Document,
    limits: &IoLimits,
) -> Result<String, IoError> {
    render_jsx(document, limits, true)
}

fn render_jsx(document: &Document, limits: &IoLimits, tailwind: bool) -> Result<String, IoError> {
    document.validate()?;
    let mut renderer = JsxRenderer {
        document,
        limits,
        visited: 0,
        names: BTreeMap::new(),
        used_names: BTreeSet::new(),
        tailwind,
    };
    let components: Vec<NodeId> = document
        .nodes()
        .filter(|node| node.kind == NodeKind::Component)
        .map(|node| node.id)
        .collect();
    for component in &components {
        let Some(node) = document.get(*component) else {
            continue;
        };
        let base = component_tag(node.name.as_str());
        let mut name = base.clone();
        let mut suffix = 2u32;
        while renderer.used_names.contains(&name) {
            name = format!("{base}{suffix}");
            suffix = suffix.saturating_add(1);
        }
        renderer.used_names.insert(name.clone());
        renderer.names.insert(*component, name);
    }
    check_output_limit_nodes(document, limits)?;
    let mut output = String::new();
    for component in &components {
        let definition = renderer.render_component(*component)?;
        output.push_str(&definition);
        output.push('\n');
    }
    output.push_str(&renderer.render_design()?);
    check_output(output.len(), limits)?;
    Ok(output)
}

fn check_output_limit_nodes(document: &Document, limits: &IoLimits) -> Result<(), IoError> {
    let actual = u64::try_from(document.node_count()).unwrap_or(u64::MAX);
    let limit = u64::try_from(limits.max_nodes).unwrap_or(u64::MAX);
    if actual > limit {
        return Err(IoError::LimitExceeded {
            kind: "nodes",
            limit,
            actual,
        });
    }
    Ok(())
}

impl JsxRenderer<'_> {
    fn claim(&mut self, depth: usize) -> Result<(), IoError> {
        self.visited = self.visited.saturating_add(1);
        let limit = u64::try_from(self.limits.max_nodes).unwrap_or(u64::MAX);
        let actual = u64::try_from(self.visited).unwrap_or(u64::MAX);
        if actual > limit {
            return Err(IoError::LimitExceeded {
                kind: "nodes",
                limit,
                actual,
            });
        }
        let depth_limit = u64::try_from(self.limits.max_depth).unwrap_or(u64::MAX);
        let depth_value = u64::try_from(depth).unwrap_or(u64::MAX);
        if depth_value > depth_limit {
            return Err(IoError::LimitExceeded {
                kind: "depth",
                limit: depth_limit,
                actual: depth_value,
            });
        }
        Ok(())
    }

    fn render_component(&mut self, id: NodeId) -> Result<String, IoError> {
        let Some(node) = self.document.get(id) else {
            return Ok(String::new());
        };
        let name = self
            .names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| String::from("Component"));
        let props: Vec<(String, ComponentPropertyType)> = node
            .component_properties
            .iter()
            .map(|definition| {
                (
                    component_prop_name(definition.name.as_str()),
                    definition.kind,
                )
            })
            .collect();
        let mut output = String::new();
        if !props.is_empty() {
            output.push_str(&format!("export interface {name}Props {{\n"));
            for (prop, kind) in &props {
                let kind_name = match kind {
                    ComponentPropertyType::Text | ComponentPropertyType::Variant => "string",
                    ComponentPropertyType::Boolean => "boolean",
                    ComponentPropertyType::InstanceSwap => "string",
                };
                output.push_str(&format!("  {prop}?: {kind_name}\n"));
            }
            output.push_str("}\n\n");
        }
        if props.is_empty() {
            output.push_str(&format!("export function {name}() {{\n"));
        } else {
            output.push_str(&format!(
                "export function {name}(props: {name}Props) {{\n  void props\n"
            ));
        }
        let root = self.render_element(node, PositionMode::AutoChild, 1, false, true)?;
        output.push_str("  return (\n");
        for line in root.lines() {
            output.push_str("    ");
            output.push_str(line);
            output.push('\n');
        }
        output.push_str("  )\n}\n");
        Ok(output)
    }

    fn render_design(&mut self) -> Result<String, IoError> {
        let page = self
            .document
            .default_page()
            .ok_or(IoError::InvalidHtml("document has no pages"))?;
        let children: Vec<NodeId> = self.document.children(page).unwrap_or(&[]).to_vec();
        let mut body = String::new();
        let auto = self
            .document
            .get(page)
            .is_some_and(|node| node.layout.mode != LayoutMode::None);
        for child in children {
            let position = if auto {
                PositionMode::AutoChild
            } else {
                PositionMode::Absolute
            };
            let markup = self.render_node(child, 1, position)?;
            if !markup.is_empty() {
                body.push_str(&markup);
            }
        }
        let mut output = String::new();
        output.push_str("export default function Design() {\n");
        if body.trim().is_empty() {
            output.push_str("  return null\n}\n");
            return Ok(output);
        }
        output.push_str("  return (\n    <>\n");
        for line in body.lines() {
            output.push_str("      ");
            output.push_str(line);
            output.push('\n');
        }
        output.push_str("    </>\n  )\n}\n");
        Ok(output)
    }

    fn render_node(
        &mut self,
        id: NodeId,
        depth: usize,
        position: PositionMode,
    ) -> Result<String, IoError> {
        let Some(node) = self.document.get(id) else {
            return Ok(String::new());
        };
        if !node.visible || !node.opacity.is_finite() || node.opacity <= 0.0 {
            return Ok(String::new());
        }
        self.claim(depth)?;
        self.render_element(node, position, depth, false, false)
    }

    fn render_element(
        &mut self,
        node: &Node,
        position: PositionMode,
        depth: usize,
        masked: bool,
        component_root: bool,
    ) -> Result<String, IoError> {
        check_string_len(node.name.as_str(), self.limits)?;
        if let Some(text) = node.text.as_deref() {
            check_string_len(text.content.as_ref(), self.limits)?;
        }
        if node.kind == NodeKind::Component && !component_root {
            let name = self
                .names
                .get(&node.id)
                .cloned()
                .unwrap_or_else(|| String::from("Component"));
            let declarations = node_declarations(self.document, node, position, self.limits)?;
            let attrs = self.jsx_attrs(node, &declarations, masked, true)?;
            let props = self.jsx_component_props(node);
            return Ok(format!("<{name}{attrs}{props} />"));
        }
        if node.kind == NodeKind::Instance
            && let Some(component) = node.component_id
            && let Some(name) = self.names.get(&component).cloned()
        {
            let declarations = node_declarations(self.document, node, position, self.limits)?;
            let attrs = self.jsx_attrs(node, &declarations, masked, true)?;
            let props = self.jsx_component_props(node);
            return Ok(format!("<{name}{attrs}{props} />"));
        }
        let mut declarations = node_declarations(self.document, node, position, self.limits)?;
        if node.kind == NodeKind::Ellipse
            && node.corner_radius.top_left == 0.0
            && node.corner_radius.top_right == 0.0
            && node.corner_radius.bottom_right == 0.0
            && node.corner_radius.bottom_left == 0.0
        {
            declarations.push((String::from("border-radius"), String::from("50%")));
        }
        if node.kind == NodeKind::Text {
            let tag = "p";
            let attrs = self.jsx_attrs(node, &declarations, masked, true)?;
            let inner = render_jsx_text(node);
            return Ok(format!("<{tag}{attrs}>{inner}</{tag}>"));
        }
        if node.kind == NodeKind::Vector
            && let Some(path) = vector_path_data(node)
            && !path.trim().is_empty()
        {
            declarations.retain(|(property, _)| !property.starts_with("background-"));
            let fill = node.fills.iter().find_map(fill_color);
            let stroke = node.strokes.iter().find_map(|stroke| {
                if stroke.visible && stroke.weight > 0.0 {
                    super::style::stroke_color_value(stroke).map(color_css)
                } else {
                    None
                }
            });
            let mut path_attrs = format!(" d={}", jsx_string(&path));
            if let Some(fill) = fill {
                path_attrs.push_str(&format!(" fill={}", jsx_string(&fill)));
            } else {
                path_attrs.push_str(&format!(" fill={}", jsx_string("none")));
            }
            if let Some(stroke) = stroke {
                path_attrs.push_str(&format!(" stroke={}", jsx_string(&stroke)));
            }
            let width = node.transform.width.max(1.0);
            let height = node.transform.height.max(1.0);
            let view_box = format!("0 0 {} {}", number_text(width), number_text(height));
            let svg_attrs = self.jsx_attrs(node, &declarations, masked, false)?;
            return Ok(format!(
                "<svg{svg_attrs} viewBox={} xmlns=\"http://www.w3.org/2000/svg\"><path{path_attrs} /></svg>",
                jsx_string(&view_box)
            ));
        }
        if let Some((image, _)) = image_only_fill(node)
            && let Some(src) = export_image_href(image.image_ref.as_str(), self.limits)?
        {
            declarations.retain(|(property, _)| !property.starts_with("background-"));
            let object_fit = match image.scale_mode {
                open_pencil_graph::ImageScaleMode::Fill => "cover",
                open_pencil_graph::ImageScaleMode::Fit => "contain",
                open_pencil_graph::ImageScaleMode::Crop => "fill",
                open_pencil_graph::ImageScaleMode::Tile => "none",
            };
            declarations.push((String::from("object-fit"), String::from(object_fit)));
            let attrs = self.jsx_attrs(node, &declarations, masked, false)?;
            return Ok(format!("<img{attrs} src={} alt=\"\" />", jsx_string(&src)));
        }
        let attrs = self.jsx_attrs(node, &declarations, masked, false)?;
        let auto = node.layout.mode != LayoutMode::None;
        let children: Vec<NodeId> = node.children.clone();
        let mut inner = String::new();
        for (index, child) in children.iter().enumerate() {
            let Some(child_node) = self.document.get(*child) else {
                continue;
            };
            if !child_node.visible || child_node.opacity <= 0.0 {
                continue;
            }
            self.claim(depth.saturating_add(1))?;
            let position = if auto {
                PositionMode::AutoChild
            } else {
                PositionMode::Absolute
            };
            let child_markup = self.render_element(
                child_node,
                position,
                depth.saturating_add(1),
                child_node.is_mask,
                false,
            )?;
            if index > 0 {
                inner.push('\n');
            }
            inner.push_str(&child_markup);
        }
        if inner.is_empty() {
            Ok(format!("<div{attrs} />"))
        } else {
            Ok(format!("<div{attrs}>\n{inner}\n</div>"))
        }
    }

    fn jsx_attrs(
        &self,
        node: &Node,
        declarations: &[(String, String)],
        masked: bool,
        _is_component: bool,
    ) -> Result<String, IoError> {
        let mut attrs = Vec::new();
        let mut class_name = format!("layer-{}-{}", node.id.index(), node.id.generation());
        let style_declarations: Vec<(String, String)> = if self.tailwind {
            let (utilities, leftover) = declarations_to_utilities(declarations);
            if !utilities.is_empty() {
                class_name.push(' ');
                class_name.push_str(&utilities.join(" "));
            }
            leftover
        } else {
            declarations.to_vec()
        };
        attrs.push(format!("className={}", jsx_string(&class_name)));
        attrs.push(format!(
            "data-node-id=\"{}-{}\"",
            node.id.index(),
            node.id.generation()
        ));
        attrs.push(format!("data-kind=\"{}\"", node_kind_name(node.kind)));
        if !node.name.is_empty() {
            attrs.push(format!("data-name=\"{}\"", escape_attr(node.name.as_str())));
        }
        if node.is_mask {
            attrs.push(format!("data-mask=\"{}\"", mask_type_name(node.mask_type)));
        }
        if masked {
            attrs.push(String::from("data-masked=\"true\""));
        }
        if !style_declarations.is_empty() {
            attrs.push(jsx_style(&style_declarations));
        }
        Ok(format!(" {}", attrs.join(" ")))
    }

    fn jsx_component_props(&self, node: &Node) -> String {
        let component = node
            .component_id
            .or_else(|| (node.kind == NodeKind::Component).then_some(node.id));
        let Some(component_id) = component else {
            return String::new();
        };
        let Some(component_node) = self.document.get(component_id) else {
            return String::new();
        };
        let mut output = String::new();
        for (id, value) in &node.component_property_values {
            let Some(definition) = component_node
                .component_properties
                .iter()
                .find(|definition| definition.id == *id)
            else {
                continue;
            };
            let name = component_prop_name(definition.name.as_str());
            match value {
                ComponentPropertyValue::Text(text) | ComponentPropertyValue::Variant(text) => {
                    output.push_str(&format!(" {name}={}", jsx_string(text.as_str())));
                }
                ComponentPropertyValue::Boolean(flag) => {
                    if *flag {
                        output.push_str(&format!(" {name}"));
                    } else {
                        output.push_str(&format!(" {name}={{false}}"));
                    }
                }
                ComponentPropertyValue::InstanceSwap(target) => {
                    if let Some(target) = target
                        && let Some(node) = self.document.get(*target)
                    {
                        output.push_str(&format!(" {name}={}", jsx_string(node.name.as_str())));
                    }
                }
            }
        }
        output
    }
}

fn render_jsx_text(node: &Node) -> String {
    let Some(payload) = node.text.as_deref() else {
        return String::new();
    };
    if payload.runs.is_empty() {
        return format!("{{{}}}", jsx_string(&payload.content));
    }
    let mut runs: Vec<_> = payload.runs.iter().collect();
    runs.sort_by_key(|run| run.start);
    let content = payload.content.as_ref();
    let mut output = String::new();
    let mut cursor = 0usize;
    for run in runs {
        if run.start > cursor
            && let Some(chunk) = content.get(cursor..run.start)
        {
            output.push_str(&format!("{{{}}}", jsx_string(chunk)));
        }
        let Some(chunk) = content.get(run.start..run.end) else {
            continue;
        };
        let declarations = run_declarations(payload, run);
        if declarations.is_empty() {
            output.push_str(&format!("{{{}}}", jsx_string(chunk)));
        } else {
            output.push_str(&format!(
                "<span {}>{{{}}}</span>",
                jsx_style(&declarations),
                jsx_string(chunk)
            ));
        }
        cursor = run.end;
    }
    if cursor < content.len()
        && let Some(chunk) = content.get(cursor..)
    {
        output.push_str(&format!("{{{}}}", jsx_string(chunk)));
    }
    output
}
