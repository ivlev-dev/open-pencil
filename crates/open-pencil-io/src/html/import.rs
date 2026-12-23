use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::Arc;

use base64::Engine as _;
use open_pencil_graph::{
    AutoLayout, BlendMode, Blur, BoxShadow, Color, CornerRadii, CounterAxisAlign, Document,
    DocumentKind, Effect, GradientStop, ImageAdjustments, ImagePaint, ImageScaleMode, LayoutMode,
    NodeId, NodeKind, Padding, Paint, PaintKind, Point, PrimaryAxisAlign, SizingMode,
    SourceMetadata, Stroke, StrokeAlign, TextAlign, TextAutoResize, TextDecoration, TextPayload,
    TextRun, TextWrap, Transform,
};
use open_pencil_html_engine as engine;
use smol_str::SmolStr;

use super::capture::{BoxRect, Capture, CapturedNode};
use super::tailwind::expand_classes;
use crate::svg::validate_data_url;
use crate::svg::{parse_color, to_f32};
use crate::{IoError, IoLimits};

const INTER: &[u8] = include_bytes!("../../../../packages/core/assets/InterVariable.ttf");
const DEFAULT_WIDTH: u32 = 1440;
const DEFAULT_HEIGHT: u32 = 900;
const MAX_REQUESTS: usize = 512;
const MAX_GRADIENT_STOPS: usize = 64;
const PILL_RADIUS: f32 = 9999.0;
const BLUR_SIGMA_PER_RADIUS: f32 = 0.43;

thread_local! {
    static FONTS_READY: Cell<bool> = const { Cell::new(false) };
}

fn ensure_fonts() {
    FONTS_READY.with(|ready| {
        if ready.get() {
            return;
        }
        engine::fonts_reset();
        engine::font_add(INTER, Some("Inter"));
        engine::font_generic("sans-serif", &["Inter"]);
        engine::font_generic("serif", &["Inter"]);
        engine::font_generic("monospace", &["Inter"]);
        ready.set(true);
    });
}

#[derive(Debug, Clone, Default)]
pub(crate) struct HtmlImportOptions<'a> {
    pub(crate) css_text: Option<&'a str>,
    pub(crate) base_url: Option<&'a str>,
    pub(crate) viewport: Option<(u32, u32)>,
    pub(crate) page_name: Option<&'a str>,
    pub(crate) tailwind: Option<&'a [String]>,
}

pub(crate) fn read_html(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    let text = std::str::from_utf8(bytes).map_err(|_| IoError::InvalidHtml("HTML is not UTF-8"))?;
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    import_html_with_options(text, limits, &HtmlImportOptions::default())
}

pub(crate) fn import_html(html: &str, limits: &IoLimits) -> Result<Document, IoError> {
    import_html_with_options(html, limits, &HtmlImportOptions::default())
}

pub(crate) fn import_html_with_options(
    html: &str,
    limits: &IoLimits,
    options: &HtmlImportOptions<'_>,
) -> Result<Document, IoError> {
    if html.trim().is_empty() {
        return Err(IoError::InvalidHtml("HTML input is empty"));
    }
    check_input_bytes(html.len(), limits)?;
    check_string(html, limits)?;
    let mut css_text = String::new();
    if let Some(tailwind) = options.tailwind {
        if tailwind.is_empty() {
            return Err(IoError::InvalidHtml("Tailwind classes are empty"));
        }
        let generated = expand_classes(tailwind);
        if generated.trim().is_empty() {
            return Err(IoError::InvalidHtml(
                "no Tailwind utilities were recognized",
            ));
        }
        css_text.push_str("*, *::before, *::after { box-sizing: border-box; }\n");
        css_text.push_str("html, body { margin: 0; padding: 0; }\n");
        css_text.push_str(&generated);
    }
    if let Some(css) = options.css_text {
        check_string(css, limits)?;
        css_text.push_str(css);
    }
    let document_html = inject_css(html, &css_text);
    let capture = layout(&document_html, options.base_url, options.viewport)?;
    build_document(&capture, limits, options.page_name.unwrap_or("HTML"))
}

pub(crate) fn import_tailwind_html(
    html: &str,
    classes: &[String],
    limits: &IoLimits,
) -> Result<Document, IoError> {
    let options = HtmlImportOptions {
        tailwind: Some(classes),
        ..HtmlImportOptions::default()
    };
    import_html_with_options(html, limits, &options)
}

pub(crate) fn import_jsx(jsx: &str, limits: &IoLimits) -> Result<Document, IoError> {
    check_input_bytes(jsx.len(), limits)?;
    check_string(jsx, limits)?;
    let markup = super::jsx::jsx_to_html(jsx)?;
    import_html_with_options(&markup, limits, &HtmlImportOptions::default())
}

pub(crate) fn import_tailwind_jsx(
    jsx: &str,
    classes: &[String],
    limits: &IoLimits,
) -> Result<Document, IoError> {
    check_input_bytes(jsx.len(), limits)?;
    check_string(jsx, limits)?;
    let markup = super::jsx::jsx_to_html(jsx)?;
    let options = HtmlImportOptions {
        tailwind: Some(classes),
        ..HtmlImportOptions::default()
    };
    import_html_with_options(&markup, limits, &options)
}

fn layout(
    html: &str,
    base_url: Option<&str>,
    viewport: Option<(u32, u32)>,
) -> Result<Capture, IoError> {
    ensure_fonts();
    let (width, height) = viewport.unwrap_or((DEFAULT_WIDTH, DEFAULT_HEIGHT));
    if width == 0 || height == 0 {
        return Err(IoError::InvalidHtml("viewport must be positive"));
    }
    engine::open(html, base_url, width, height);
    for _ in 0..MAX_REQUESTS {
        let requests = engine::pump();
        if requests.is_empty() {
            let json = engine::capture(false);
            return Capture::parse(&json);
        }
        for (id, url) in requests {
            if let Some(bytes) = decode_data_url(&url) {
                engine::provide(id, &url, bytes);
            } else {
                engine::fail(id);
            }
        }
    }
    Err(IoError::InvalidHtml("HTML layout made too many requests"))
}

fn inject_css(html: &str, css: &str) -> String {
    if css.trim().is_empty() {
        return html.to_owned();
    }
    let style = format!("<style>\n{css}\n</style>");
    let lower = html.to_ascii_lowercase();
    if let Some(index) = lower.find("</head>") {
        let mut output = String::with_capacity(html.len() + style.len());
        output.push_str(&html[..index]);
        output.push_str(&style);
        output.push_str(&html[index..]);
        return output;
    }
    if let Some(index) = lower.find("<body")
        && let Some(close) = html[index..].find('>')
    {
        let point = index + close + 1;
        let mut output = String::with_capacity(html.len() + style.len());
        output.push_str(&html[..point]);
        output.push_str(&style);
        output.push_str(&html[point..]);
        return output;
    }
    format!("{style}\n{html}")
}

fn decode_data_url(url: &str) -> Option<Vec<u8>> {
    let rest = url.strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    if meta.ends_with(";base64") || meta.ends_with(";base64 ") {
        let cleaned: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
        base64::engine::general_purpose::STANDARD
            .decode(cleaned.as_bytes())
            .or_else(|_| {
                base64::engine::general_purpose::STANDARD_NO_PAD
                    .decode(cleaned.trim_end_matches('=').as_bytes())
            })
            .ok()
    } else {
        let bytes = payload.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index] == b'%' && index + 2 < bytes.len() {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok()?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                index += 3;
            } else {
                out.push(bytes[index]);
                index += 1;
            }
        }
        Some(out)
    }
}

fn check_input_bytes(actual: usize, limits: &IoLimits) -> Result<(), IoError> {
    let actual = u64::try_from(actual).unwrap_or(u64::MAX);
    if actual > limits.max_input_bytes {
        return Err(IoError::InputTooLarge {
            actual,
            limit: limits.max_input_bytes,
        });
    }
    Ok(())
}

fn check_string(value: &str, limits: &IoLimits) -> Result<(), IoError> {
    if value.len() > limits.max_string_bytes {
        return Err(IoError::LimitExceeded {
            kind: "string bytes",
            limit: u64::try_from(limits.max_string_bytes).unwrap_or(u64::MAX),
            actual: u64::try_from(value.len()).unwrap_or(u64::MAX),
        });
    }
    Ok(())
}

fn source_external_id(node: &CapturedNode) -> SmolStr {
    node.attr("data-node-id")
        .filter(|value| !value.trim().is_empty())
        .or_else(|| node.attr("id").filter(|value| !value.trim().is_empty()))
        .map_or_else(
            || SmolStr::new(node.id.to_string()),
            |value| SmolStr::new(value.chars().take(128).collect::<String>()),
        )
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    None,
    Block,
    FlexRow,
    FlexColumn,
    Grid,
    Inline,
}

struct Context<'a> {
    capture: &'a Capture,
    limits: &'a IoLimits,
    children: Vec<Vec<usize>>,
    created: Cell<usize>,
}

struct PendingNode<'a> {
    index: usize,
    parent: Option<NodeId>,
    parent_box: Option<BoxRect>,
    parent_flow: Flow,
    parent_style: Option<&'a BTreeMap<String, String>>,
    is_text_child: bool,
    depth: usize,
}

fn build_document(
    capture: &Capture,
    limits: &IoLimits,
    page_name: &str,
) -> Result<Document, IoError> {
    check_limit("nodes", capture.nodes.len(), limits.max_nodes)?;
    let mut children = vec![Vec::new(); capture.nodes.len()];
    for (index, node) in capture.nodes.iter().enumerate() {
        if let Some(parent) = node.parent {
            if parent >= index {
                return Err(IoError::InvalidHtml(
                    "layout capture parent order is invalid",
                ));
            }
            children[parent].push(index);
        }
    }
    let mut document = Document::new_named(DocumentKind::Design, page_name);
    let page = document
        .default_page()
        .ok_or(IoError::InvalidValue("document has no pages"))?;
    document.set_name(page_name);
    let mut background: Option<Color> = None;
    {
        let mut tx = document.transaction();
        tx.rename(page, page_name)?;
        let ctx = Context {
            capture,
            limits,
            children,
            created: Cell::new(0),
        };
        let mut pending: Vec<PendingNode<'_>> = Vec::new();
        let roots: Vec<usize> = (0..capture.nodes.len())
            .filter(|index| capture.nodes[*index].parent.is_none())
            .collect();
        for root in roots {
            collect_pending(&ctx, root, page, None, Flow::None, None, &mut pending)?;
        }
        pending.reverse();
        let mut stack = pending;
        while let Some(item) = stack.pop() {
            let mut target_parent = item.parent.unwrap_or(page);
            let mut parent_box = item.parent_box;
            let mut parent_flow = item.parent_flow;
            let mut parent_style = item.parent_style;
            check_limit("depth", item.depth, limits.max_depth)?;
            let node = &capture.nodes[item.index];
            if let Some(tag) = node.tag_name() {
                let tag = tag.to_ascii_lowercase();
                if matches!(
                    tag.as_str(),
                    "head"
                        | "script"
                        | "style"
                        | "link"
                        | "meta"
                        | "title"
                        | "base"
                        | "noscript"
                        | "template"
                        | "br"
                ) {
                    continue;
                }
                if tag == "html" || tag == "body" {
                    if let Some(style) = node.style.as_ref()
                        && let Some(color) = background_color(style)
                        && color.a > 0.0
                    {
                        background = Some(color);
                    }
                    let children: Vec<usize> =
                        ctx.children[item.index].iter().rev().copied().collect();
                    for child in children {
                        stack.push(PendingNode {
                            index: child,
                            parent: Some(target_parent),
                            parent_box: item.parent_box,
                            parent_flow: item.parent_flow,
                            parent_style: node.style.as_ref(),
                            is_text_child: false,
                            depth: item.depth.saturating_add(1),
                        });
                    }
                    let _ = &mut target_parent;
                    let _ = &mut parent_box;
                    let _ = &mut parent_flow;
                    let _ = &mut parent_style;
                    continue;
                }
            }
            if node.raw_text().is_some() && node.tag_name().is_none() {
                if item.is_text_child
                    && let Some(style) = parent_style
                {
                    let raw = node.raw_text().unwrap_or_default();
                    let white_space = style
                        .get("white-space")
                        .map(String::as_str)
                        .unwrap_or("normal");
                    let content = if white_space.contains("pre") {
                        raw.to_owned()
                    } else {
                        collapse_whitespace(raw)
                    };
                    if !content.trim().is_empty() {
                        create_text_node(
                            &mut tx,
                            &ctx,
                            node,
                            target_parent,
                            parent_box,
                            parent_style,
                            parent_flow,
                        )?;
                    }
                }
                continue;
            }
            let Some(tag) = node.tag_name() else {
                continue;
            };
            let style = node.style.as_ref();
            if is_hidden(node, style) {
                continue;
            }
            if tag.starts_with("::") {
                if item.is_text_child && parent_style.is_some() {
                    let raw = node.raw_text().unwrap_or_default();
                    if !collapse_whitespace(raw).trim().is_empty() {
                        create_text_node(
                            &mut tx,
                            &ctx,
                            node,
                            target_parent,
                            parent_box,
                            parent_style,
                            parent_flow,
                        )?;
                    }
                }
                continue;
            }
            if is_text_layer(tag, style, &ctx, item.index) {
                create_text_layer(
                    &mut tx,
                    &ctx,
                    node,
                    item.index,
                    target_parent,
                    parent_box,
                    parent_flow,
                )?;
                continue;
            }
            let created = create_element_node(
                &mut tx,
                &ctx,
                item.index,
                target_parent,
                parent_box,
                parent_style,
                parent_flow,
            )?;
            let child_flow = flow_for(style, node, !ctx.children[item.index].is_empty());
            let style_map = node.style.as_ref();
            let child_box = Some(node.rect());
            let children: Vec<usize> = ctx.children[item.index].iter().rev().copied().collect();
            for child in children {
                let child_node = &capture.nodes[child];
                let is_text_child = child_node.raw_text().is_some()
                    || child_node
                        .tag_name()
                        .is_some_and(|tag| tag.starts_with("::"));
                stack.push(PendingNode {
                    index: child,
                    parent: Some(created),
                    parent_box: child_box,
                    parent_flow: child_flow,
                    parent_style: style_map,
                    is_text_child,
                    depth: item.depth.saturating_add(1),
                });
            }
        }
        let fill = background.unwrap_or(Color::WHITE);
        tx.set_fills(page, vec![Paint::solid(fill)])?;
        tx.commit()?;
    }
    document.validate()?;
    Ok(document)
}

fn collect_pending<'a>(
    ctx: &Context<'a>,
    index: usize,
    parent: NodeId,
    parent_box: Option<BoxRect>,
    parent_flow: Flow,
    parent_style: Option<&'a BTreeMap<String, String>>,
    out: &mut Vec<PendingNode<'a>>,
) -> Result<(), IoError> {
    let node = &ctx.capture.nodes[index];
    let _ = parent;
    let is_text_child =
        node.raw_text().is_some() || node.tag_name().is_some_and(|tag| tag.starts_with("::"));
    out.push(PendingNode {
        index,
        parent: Some(parent),
        parent_box,
        parent_flow,
        parent_style,
        is_text_child,
        depth: 0,
    });
    Ok(())
}

fn flow_for(
    style: Option<&BTreeMap<String, String>>,
    node: &CapturedNode,
    has_children: bool,
) -> Flow {
    let display = style
        .and_then(|value| value.get("display"))
        .map(|value| value.trim().to_ascii_lowercase());
    let display = display.as_deref().unwrap_or_else(|| default_display(node));
    match display {
        "flex" | "inline-flex" => {
            let direction = style
                .and_then(|value| value.get("flex-direction"))
                .map(String::as_str)
                .unwrap_or("row");
            if direction.starts_with("column") {
                Flow::FlexColumn
            } else {
                Flow::FlexRow
            }
        }
        "grid" | "inline-grid" => Flow::Grid,
        "inline" => Flow::Inline,
        "inline-block" | "inline-table" => Flow::Block,
        _ if has_children => Flow::Block,
        _ => Flow::None,
    }
}

fn default_display(node: &CapturedNode) -> &'static str {
    let tag = node.tag_name().unwrap_or_default().to_ascii_lowercase();
    match tag.as_str() {
        "span" | "a" | "strong" | "em" | "b" | "i" | "u" | "s" | "small" | "code" | "label"
        | "abbr" | "cite" | "mark" | "sub" | "sup" => "inline",
        "img" | "input" | "button" | "select" | "textarea" => "inline-block",
        _ => "block",
    }
}

fn is_hidden(node: &CapturedNode, style: Option<&BTreeMap<String, String>>) -> bool {
    if node.attr("hidden").is_some() {
        return true;
    }
    let Some(style) = style else {
        return false;
    };
    style
        .get("display")
        .is_some_and(|value| value.trim() == "none")
        || style
            .get("visibility")
            .is_some_and(|value| matches!(value.trim(), "hidden" | "collapse"))
}

fn is_text_layer(
    tag: &str,
    style: Option<&BTreeMap<String, String>>,
    ctx: &Context<'_>,
    index: usize,
) -> bool {
    let tag = tag.to_ascii_lowercase();
    let text_tags = [
        "p", "h1", "h2", "h3", "h4", "h5", "h6", "span", "a", "label", "strong", "em", "b", "i",
        "u", "s", "small", "code", "abbr", "mark", "cite",
    ];
    if !text_tags.contains(&tag.as_str()) {
        return false;
    }
    let Some(style) = style else {
        return false;
    };
    if has_box_style(style) {
        return false;
    }
    let display = style
        .get("display")
        .map(|value| value.trim().to_ascii_lowercase())
        .unwrap_or_else(|| String::from("inline"));
    if matches!(
        display.as_str(),
        "inline-block" | "flex" | "inline-flex" | "grid" | "inline-grid" | "none"
    ) {
        return false;
    }
    let mut has_text = false;
    let mut stack = ctx.children[index].clone();
    while let Some(index) = stack.pop() {
        let node = &ctx.capture.nodes[index];
        if node.raw_text().is_some() {
            if node.raw_text().is_some_and(|text| !text.trim().is_empty()) {
                has_text = true;
            }
            continue;
        }
        let Some(child_tag) = node.tag_name() else {
            continue;
        };
        let child_tag = child_tag.to_ascii_lowercase();
        if child_tag == "br" {
            has_text = true;
            continue;
        }
        if let Some(child_style) = node.style.as_ref() {
            let child_display = child_style
                .get("display")
                .map(|value| value.trim().to_ascii_lowercase())
                .unwrap_or_else(|| String::from("inline"));
            if !child_display.starts_with("inline") && child_display != "contents" {
                return false;
            }
            if has_box_style(child_style) {
                return false;
            }
        }
        stack.extend(ctx.children[index].iter().copied());
    }
    has_text
}

fn has_box_style(style: &BTreeMap<String, String>) -> bool {
    if background_color(style).is_some_and(|color| color.a > 0.0) {
        return true;
    }
    if style
        .get("background-image")
        .is_some_and(|value| value.trim() != "none")
    {
        return true;
    }
    if style
        .get("box-shadow")
        .is_some_and(|value| value.trim() != "none")
    {
        return true;
    }
    if style
        .get("border-top-style")
        .is_some_and(|value| value.trim() != "none")
        && border_width(style, "top") > 0.0
    {
        return true;
    }
    for side in ["top", "right", "bottom", "left"] {
        if parse_px(style.get(&format!("padding-{side}")).map(String::as_str)).unwrap_or(0.0) > 0.0
        {
            return true;
        }
    }
    false
}

fn background_color(style: &BTreeMap<String, String>) -> Option<Color> {
    let value = style.get("background-color")?;
    parse_color(value)
}

fn border_width(style: &BTreeMap<String, String>, side: &str) -> f32 {
    parse_px(
        style
            .get(&format!("border-{side}-width"))
            .map(String::as_str),
    )
    .unwrap_or(0.0)
}

fn border_side_painted(style: &BTreeMap<String, String>, side: &str) -> bool {
    let style_value = style
        .get(&format!("border-{side}-style"))
        .map(|value| value.trim())
        .unwrap_or("none");
    if matches!(style_value, "none" | "hidden") {
        return false;
    }
    border_width(style, side) > 0.0
}

fn parse_px_raw(value: Option<&str>) -> Option<f32> {
    let value = value?.trim();
    if value.is_empty() || value == "auto" || value == "none" || value == "normal" {
        return None;
    }
    let value = value.strip_suffix("px").unwrap_or(value);
    value.parse::<f32>().ok().filter(|value| value.is_finite())
}

fn parse_px(value: Option<&str>) -> Option<f32> {
    parse_px_raw(value).map(|value| value.max(0.0))
}

fn parse_number_value(value: Option<&str>) -> Option<f32> {
    let value = value?.trim();
    let value = value.strip_suffix('%').unwrap_or(value);
    value.parse::<f32>().ok().filter(|value| value.is_finite())
}

fn parse_line_height(style: &BTreeMap<String, String>, font_size: f32) -> Option<f32> {
    let value = style.get("line-height")?.trim();
    if value.is_empty()
        || matches!(
            value.to_ascii_lowercase().as_str(),
            "normal" | "initial" | "inherit" | "unset"
        )
    {
        return None;
    }
    let line = if let Some(px) = value.strip_suffix("px") {
        px.parse::<f32>().ok()?
    } else if let Some(percent) = value.strip_suffix('%') {
        percent.parse::<f32>().ok()? / 100.0 * font_size
    } else if let Some(em) = value.strip_suffix("em") {
        em.parse::<f32>().ok()? * font_size
    } else {
        value.parse::<f32>().ok()? * font_size
    };
    (line.is_finite() && line > 0.0).then_some(line)
}

fn parse_angle_degrees(value: &str) -> Option<f32> {
    let value = value.trim();
    if let Some(deg) = value.strip_suffix("deg") {
        return deg.parse::<f32>().ok().filter(|value| value.is_finite());
    }
    if let Some(turn) = value.strip_suffix("turn") {
        return turn
            .parse::<f32>()
            .ok()
            .filter(|value| value.is_finite())
            .map(|value| value * 360.0);
    }
    if let Some(rad) = value.strip_suffix("rad") {
        return rad
            .parse::<f32>()
            .ok()
            .filter(|value| value.is_finite())
            .map(f32::to_degrees);
    }
    if let Some(grad) = value.strip_suffix("grad") {
        return grad
            .parse::<f32>()
            .ok()
            .filter(|value| value.is_finite())
            .map(|value| value * 0.9);
    }
    None
}

fn rotation_from_style(style: &BTreeMap<String, String>) -> f32 {
    if let Some(rotate) = style.get("rotate") {
        let rotate = rotate.trim();
        if !rotate.is_empty() && !rotate.eq_ignore_ascii_case("none") {
            if let Some(angle) = parse_angle_degrees(rotate) {
                return angle;
            }
            if let Some(single) = rotate.split_whitespace().last()
                && let Some(angle) = parse_angle_degrees(single)
            {
                return angle;
            }
        }
    }
    let Some(transform) = style.get("transform") else {
        return 0.0;
    };
    let transform = transform.trim();
    if transform == "none" || transform.is_empty() {
        return 0.0;
    }
    if let Some(start) = transform.find("rotate(") {
        let rest = &transform[start + 7..];
        if let Some(end) = rest.find(')')
            && let Some(angle) = parse_angle_degrees(&rest[..end])
        {
            return angle;
        }
    }
    if let Some(start) = transform.find("matrix(") {
        let rest = &transform[start + 7..];
        if let Some(end) = rest.find(')') {
            let values: Vec<f32> = rest[..end]
                .split(',')
                .filter_map(|value| value.trim().parse::<f32>().ok())
                .collect();
            if values.len() >= 4 {
                let angle = values[1].atan2(values[0]).to_degrees();
                if angle.is_finite() {
                    return angle;
                }
            }
        }
    }
    0.0
}

fn parse_family(value: Option<&str>) -> SmolStr {
    let value = value.unwrap_or("Inter");
    let first = value.split(',').next().unwrap_or("Inter").trim();
    let first = first.trim_matches('"').trim_matches('\'');
    let lower = first.to_ascii_lowercase();
    if first.is_empty()
        || matches!(
            lower.as_str(),
            "sans-serif" | "serif" | "monospace" | "system-ui" | "cursive" | "fantasy"
        )
    {
        SmolStr::new("Inter")
    } else {
        SmolStr::new(first)
    }
}

fn parse_align(value: Option<&str>) -> TextAlign {
    match value
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("center") => TextAlign::Center,
        Some("right" | "end") => TextAlign::Right,
        Some("justify") => TextAlign::Justified,
        _ => TextAlign::Left,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "font weight is clamped to 1..=1000 before conversion"
)]
fn weight_u16(value: f32) -> u16 {
    value.round().clamp(1.0, 1000.0) as u16
}

fn text_payload_from_style(style: &BTreeMap<String, String>, content: &str) -> TextPayload {
    let font_family = parse_family(style.get("font-family").map(String::as_str));
    let font_size = parse_px(style.get("font-size").map(String::as_str))
        .unwrap_or(16.0)
        .max(1.0);
    let font_weight = parse_number_value(style.get("font-weight").map(String::as_str))
        .map(weight_u16)
        .unwrap_or(400);
    let italic = style
        .get("font-style")
        .is_some_and(|value| value.trim() == "italic" || value.trim() == "oblique");
    let letter_spacing = parse_px(style.get("letter-spacing").map(String::as_str)).unwrap_or(0.0);
    let line_height = parse_line_height(style, font_size);
    let align = parse_align(style.get("text-align").map(String::as_str));
    let wrap = if style
        .get("white-space")
        .is_some_and(|value| value.contains("nowrap"))
    {
        TextWrap::NoWrap
    } else {
        TextWrap::Word
    };
    let mut payload = TextPayload {
        content: Arc::from(content),
        font_family,
        font_size,
        font_weight,
        italic,
        letter_spacing,
        line_height,
        align,
        wrap,
        ..TextPayload::default()
    };
    let decoration = decoration_of(style);
    if decoration != TextDecoration::None && !payload.content.is_empty() {
        payload.runs.push(TextRun {
            start: 0,
            end: payload.content.len(),
            decoration: Some(decoration),
            ..TextRun::default()
        });
    }
    payload
}

fn decoration_of(style: &BTreeMap<String, String>) -> TextDecoration {
    let line = style
        .get("text-decoration-line")
        .map(|value| value.trim())
        .unwrap_or("none");
    if line.contains("underline") {
        TextDecoration::Underline
    } else if line.contains("line-through") {
        TextDecoration::Strikethrough
    } else {
        TextDecoration::None
    }
}

fn color_of_style(style: &BTreeMap<String, String>, key: &str) -> Option<Color> {
    parse_color(style.get(key)?)
}

fn fill_for_text(style: &BTreeMap<String, String>) -> Vec<Paint> {
    color_of_style(style, "color")
        .filter(|color| color.a > 0.0)
        .map(|color| vec![Paint::solid(color)])
        .unwrap_or_default()
}

fn collapse_whitespace(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut pending_space = false;
    for character in text.chars() {
        if matches!(character, ' ' | '\n' | '\r' | '\t' | '\x0c') {
            pending_space = true;
        } else {
            if pending_space && !output.is_empty() {
                output.push(' ');
            }
            pending_space = false;
            output.push(character);
        }
    }
    output
}

fn create_text_node(
    tx: &mut open_pencil_graph::Transaction<'_>,
    ctx: &Context<'_>,
    node: &CapturedNode,
    parent: NodeId,
    parent_box: Option<BoxRect>,
    parent_style: Option<&BTreeMap<String, String>>,
    parent_flow: Flow,
) -> Result<NodeId, IoError> {
    let next = ctx.created.get().saturating_add(1);
    ctx.created.set(next);
    check_limit("nodes", next, ctx.limits.max_nodes)?;
    let raw = node.raw_text().unwrap_or_default();
    let style = parent_style.ok_or(IoError::InvalidHtml("text has no parent style"))?;
    let white_space = style
        .get("white-space")
        .map(String::as_str)
        .unwrap_or("normal");
    let content = if white_space.contains("pre") {
        raw.to_owned()
    } else {
        collapse_whitespace(raw)
    };
    let content = content.trim();
    if content.is_empty() {
        return Ok(parent);
    }
    check_string(content, ctx.limits)?;
    let mut payload = text_payload_from_style(style, content);
    let name: String = content.chars().take(32).collect();
    let id = tx.create_node(Some(parent), NodeKind::Text, name.as_str())?;
    let bounds = node.text_bounds().or(parent_box);
    let rect = bounds.unwrap_or_default();
    let parent = parent_box.unwrap_or(BoxRect {
        x: 0.0,
        y: 0.0,
        width: to_f32(ctx.capture.viewport[0]),
        height: to_f32(ctx.capture.viewport[1]),
    });
    let x = rect.x - parent.x;
    let y = rect.y - parent.y;
    let width = rect.width.max(1.0);
    let height = rect.height.max(1.0);
    tx.set_transform(id, Transform::new(x, y, width, height))?;
    payload.auto_resize = match parent_flow {
        Flow::None => TextAutoResize::None,
        Flow::FlexRow | Flow::Inline => TextAutoResize::WidthAndHeight,
        _ => TextAutoResize::Height,
    };
    if matches!(parent_flow, Flow::FlexRow | Flow::Inline) {
        payload.auto_resize = TextAutoResize::WidthAndHeight;
    }
    tx.set_text(id, payload)?;
    let fills = fill_for_text(style);
    if !fills.is_empty() {
        tx.set_fills(id, fills)?;
    }
    let mut layout = AutoLayout::default();
    let sizing = sizing_for(node, style, parent_flow);
    layout.horizontal_sizing = sizing.0;
    layout.vertical_sizing = sizing.1;
    tx.set_layout(id, layout)?;
    tx.set_source(
        id,
        Some(SourceMetadata {
            format: SmolStr::new("html"),
            external_id: Some(source_external_id(node)),
            raw: None,
        }),
    )?;
    Ok(id)
}

fn create_text_layer(
    tx: &mut open_pencil_graph::Transaction<'_>,
    ctx: &Context<'_>,
    node: &CapturedNode,
    index: usize,
    parent: NodeId,
    parent_box: Option<BoxRect>,
    parent_flow: Flow,
) -> Result<NodeId, IoError> {
    let next = ctx.created.get().saturating_add(1);
    ctx.created.set(next);
    check_limit("nodes", next, ctx.limits.max_nodes)?;
    let style = node
        .style
        .as_ref()
        .ok_or(IoError::InvalidHtml("element has no style"))?;
    let mut builder = InlineText {
        base: style.clone(),
        ..InlineText::default()
    };
    let children: Vec<usize> = ctx.children[index].clone();
    for child in children {
        collect_inline(ctx, child, &mut builder, ctx.limits)?;
    }
    let mut content = builder.content.clone();
    let white_space = style
        .get("white-space")
        .map(String::as_str)
        .unwrap_or("normal");
    if !white_space.contains("pre") {
        content = collapse_whitespace(&content);
    }
    let content = content.trim().to_owned();
    if content.is_empty() {
        return Ok(parent);
    }
    check_string(&content, ctx.limits)?;
    let mut payload = text_payload_from_style(style, &content);
    let base_runs = payload.runs.clone();
    payload.runs = builder.finish(&content, base_runs, ctx.limits)?;
    let name: String = node
        .attr("data-name")
        .filter(|value| !value.trim().is_empty())
        .map(|value| value.chars().take(128).collect())
        .unwrap_or_else(|| content.chars().take(32).collect());
    check_string(&name, ctx.limits)?;
    let id = tx.create_node(Some(parent), NodeKind::Text, name.as_str())?;
    let rect = node.rect();
    let parent_rect = parent_box.unwrap_or(BoxRect {
        x: 0.0,
        y: 0.0,
        width: to_f32(ctx.capture.viewport[0]),
        height: to_f32(ctx.capture.viewport[1]),
    });
    let mut transform = Transform::new(
        rect.x - parent_rect.x,
        rect.y - parent_rect.y,
        rect.width.max(1.0),
        rect.height.max(1.0),
    );
    transform.rotation = rotation_from_style(style);
    tx.set_transform(id, transform)?;
    let width_spec = node.computed("width").unwrap_or("auto").trim();
    let height_spec = node.computed("height").unwrap_or("auto").trim();
    let display = style.get("display").map(String::as_str).unwrap_or("block");
    payload.auto_resize = if display == "inline" || parent_flow == Flow::Inline {
        TextAutoResize::WidthAndHeight
    } else if height_spec != "auto" {
        TextAutoResize::None
    } else if width_spec == "auto" {
        TextAutoResize::Height
    } else {
        TextAutoResize::None
    };
    tx.set_text(id, payload)?;
    let fills = fill_for_text(style);
    if !fills.is_empty() {
        tx.set_fills(id, fills)?;
    }
    let opacity = parse_number_value(style.get("opacity").map(String::as_str)).unwrap_or(1.0);
    if opacity < 1.0 {
        tx.set_opacity(id, opacity.clamp(0.0, 1.0))?;
    }
    apply_box_effects(tx, id, style, ctx.limits)?;
    let mut layout = AutoLayout::default();
    let (horizontal, vertical) = sizing_for(node, style, parent_flow);
    layout.horizontal_sizing = horizontal;
    layout.vertical_sizing = vertical;
    if let (Some(align), Flow::Block | Flow::None) = (text_align_axis(style), parent_flow)
        && parent_flow != Flow::FlexRow
        && parent_flow != Flow::FlexColumn
        && parent_flow != Flow::Grid
    {
        layout.counter_align = align;
    }
    tx.set_layout(id, layout)?;
    tx.set_source(
        id,
        Some(SourceMetadata {
            format: SmolStr::new("html"),
            external_id: Some(source_external_id(node)),
            raw: None,
        }),
    )?;
    Ok(id)
}

fn text_align_axis(style: &BTreeMap<String, String>) -> Option<CounterAxisAlign> {
    match style
        .get("text-align")
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("center") => Some(CounterAxisAlign::Center),
        Some("right" | "end") => Some(CounterAxisAlign::Max),
        _ => None,
    }
}

fn collect_inline(
    ctx: &Context<'_>,
    index: usize,
    builder: &mut InlineText,
    limits: &IoLimits,
) -> Result<(), IoError> {
    let node = &ctx.capture.nodes[index];
    if let Some(text) = node.raw_text() {
        check_string(text, limits)?;
        let style = builder.current_style().clone();
        builder.push_text(text, &style)?;
        return Ok(());
    }
    let Some(tag) = node.tag_name() else {
        return Ok(());
    };
    if tag.eq_ignore_ascii_case("br") {
        builder.push_break();
        return Ok(());
    }
    let child_style = node.style.as_ref();
    let previous = child_style.map(|style| builder.enter_style(style));
    for child in &ctx.children[index] {
        collect_inline(ctx, *child, builder, limits)?;
    }
    if let Some(previous) = previous {
        builder.leave_style(previous);
    }
    Ok(())
}

#[derive(Default)]
struct InlineText {
    base: BTreeMap<String, String>,
    content: String,
    segments: Vec<(usize, usize, BTreeMap<String, String>)>,
    stack: Vec<BTreeMap<String, String>>,
}

impl InlineText {
    fn current_style(&self) -> &BTreeMap<String, String> {
        self.stack.last().unwrap_or(&self.base)
    }

    fn enter_style(&mut self, style: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        let previous = self.current_style().clone();
        let mut merged = previous.clone();
        for key in [
            "color",
            "font-family",
            "font-size",
            "font-style",
            "font-weight",
            "letter-spacing",
            "line-height",
            "text-decoration-line",
            "text-transform",
            "white-space",
        ] {
            if let Some(value) = style.get(key) {
                merged.insert(key.to_owned(), value.clone());
            }
        }
        self.stack.push(merged);
        previous
    }

    fn leave_style(&mut self, previous: BTreeMap<String, String>) {
        self.stack.pop();
        if !self.stack.is_empty() {
            let last = self.stack.len() - 1;
            self.stack[last] = previous;
        }
    }

    fn push_text(&mut self, text: &str, style: &BTreeMap<String, String>) -> Result<(), IoError> {
        let start = self.content.len();
        self.content.push_str(text);
        let end = self.content.len();
        if end > start {
            self.segments.push((start, end, style.clone()));
        }
        Ok(())
    }

    fn push_break(&mut self) {
        self.content.push('\n');
    }

    fn finish(
        &self,
        content: &str,
        base_runs: Vec<TextRun>,
        limits: &IoLimits,
    ) -> Result<Vec<TextRun>, IoError> {
        if self.segments.is_empty() {
            return Ok(base_runs);
        }
        let base_payload = text_payload_from_style(&self.base, content);
        let base_color = color_of_style(&self.base, "color");
        let content_offset = self.content.find(content).unwrap_or(0);
        let mut runs = base_runs;
        for (start, end, style) in &self.segments {
            if *end <= content_offset {
                continue;
            }
            let start = start.saturating_sub(content_offset);
            let end = end.saturating_sub(content_offset);
            let start = start.min(content.len());
            let end = end.min(content.len());
            if start >= end || !content.is_char_boundary(start) || !content.is_char_boundary(end) {
                continue;
            }
            let mut run = TextRun {
                start,
                end,
                ..TextRun::default()
            };
            let mut differs = false;
            let family = parse_family(style.get("font-family").map(String::as_str));
            if family != base_payload.font_family {
                run.font_family = Some(family);
                differs = true;
            }
            let size = parse_px(style.get("font-size").map(String::as_str))
                .unwrap_or(base_payload.font_size);
            if (size - base_payload.font_size).abs() > 0.01 {
                run.font_size = Some(size);
                differs = true;
            }
            let weight = parse_number_value(style.get("font-weight").map(String::as_str))
                .map(weight_u16)
                .unwrap_or(base_payload.font_weight);
            if weight != base_payload.font_weight {
                run.font_weight = Some(weight);
                differs = true;
            }
            let italic = style
                .get("font-style")
                .is_some_and(|value| value.trim() == "italic" || value.trim() == "oblique");
            if italic != base_payload.italic {
                run.italic = Some(italic);
                differs = true;
            }
            let spacing = parse_px(style.get("letter-spacing").map(String::as_str)).unwrap_or(0.0);
            if (spacing - base_payload.letter_spacing).abs() > 0.01 {
                run.letter_spacing = Some(spacing);
                differs = true;
            }
            let line_height = parse_line_height(style, size);
            if line_height != base_payload.line_height {
                run.line_height = line_height;
                differs = true;
            }
            let color = color_of_style(style, "color");
            if color != base_color {
                run.color = color;
                differs = true;
            }
            let decoration = decoration_of(style);
            if decoration != TextDecoration::None && decoration_of(&self.base) != decoration {
                run.decoration = Some(decoration);
                differs = true;
            }
            let case = match style.get("text-transform").map(|value| value.trim()) {
                Some("uppercase") => open_pencil_graph::LetterCase::Uppercase,
                Some("lowercase") => open_pencil_graph::LetterCase::Lowercase,
                Some("capitalize") => open_pencil_graph::LetterCase::Title,
                _ => open_pencil_graph::LetterCase::None,
            };
            if case != open_pencil_graph::LetterCase::None {
                run.letter_case = case;
                differs = true;
            }
            if differs {
                if runs.len() >= open_pencil_graph::MAX_TEXT_RUNS {
                    check_limit(
                        "text runs",
                        runs.len().saturating_add(1),
                        open_pencil_graph::MAX_TEXT_RUNS,
                    )?;
                }
                runs.push(run);
            }
        }
        runs.sort_by_key(|run| run.start);
        let _ = limits;
        Ok(runs)
    }
}

fn create_element_node(
    tx: &mut open_pencil_graph::Transaction<'_>,
    ctx: &Context<'_>,
    index: usize,
    parent: NodeId,
    parent_box: Option<BoxRect>,
    _parent_style: Option<&BTreeMap<String, String>>,
    parent_flow: Flow,
) -> Result<NodeId, IoError> {
    let next = ctx.created.get().saturating_add(1);
    ctx.created.set(next);
    check_limit("nodes", next, ctx.limits.max_nodes)?;
    let node = &ctx.capture.nodes[index];
    let tag = node.tag_name().unwrap_or("div").to_ascii_lowercase();
    let style = node
        .style
        .as_ref()
        .ok_or(IoError::InvalidHtml("element has no style"))?;
    let name = node
        .attr("data-name")
        .filter(|value| !value.trim().is_empty())
        .or_else(|| node.attr("id").filter(|value| !value.trim().is_empty()))
        .or_else(|| node.attr("class").filter(|value| !value.trim().is_empty()))
        .unwrap_or(tag.as_str());
    let name: String = name.chars().take(128).collect();
    check_string(&name, ctx.limits)?;
    if tag == "img" {
        let kind = NodeKind::Rectangle;
        let id = tx.create_node(Some(parent), kind, name.as_str())?;
        let rect = node.rect();
        let parent_rect = parent_box.unwrap_or(BoxRect {
            x: 0.0,
            y: 0.0,
            width: to_f32(ctx.capture.viewport[0]),
            height: to_f32(ctx.capture.viewport[1]),
        });
        let mut transform = Transform::new(
            rect.x - parent_rect.x,
            rect.y - parent_rect.y,
            rect.width.max(1.0),
            rect.height.max(1.0),
        );
        transform.rotation = rotation_from_style(style);
        tx.set_transform(id, transform)?;
        apply_element_style(tx, id, node, style, ctx, &tag)?;
        tx.set_source(
            id,
            Some(SourceMetadata {
                format: SmolStr::new("html"),
                external_id: Some(source_external_id(node)),
                raw: None,
            }),
        )?;
        return Ok(id);
    }
    let id = tx.create_node(Some(parent), NodeKind::Frame, name.as_str())?;
    let rect = node.rect();
    let parent_rect = parent_box.unwrap_or(BoxRect {
        x: 0.0,
        y: 0.0,
        width: to_f32(ctx.capture.viewport[0]),
        height: to_f32(ctx.capture.viewport[1]),
    });
    let mut transform = Transform::new(
        rect.x - parent_rect.x,
        rect.y - parent_rect.y,
        rect.width.max(1.0),
        rect.height.max(1.0),
    );
    transform.rotation = rotation_from_style(style);
    tx.set_transform(id, transform)?;
    apply_element_style(tx, id, node, style, ctx, &tag)?;
    let has_children = !ctx.children[index].is_empty();
    let mut layout = container_layout(index, node, style, has_children, parent_flow, ctx)?;
    let (horizontal, vertical) = sizing_for(node, style, parent_flow);
    layout.horizontal_sizing = horizontal;
    layout.vertical_sizing = vertical;
    if let Some(layout_self) = style.get("align-self").map(String::as_str) {
        let _ = layout_self;
    }
    tx.set_layout(id, layout)?;
    tx.set_source(
        id,
        Some(SourceMetadata {
            format: SmolStr::new("html"),
            external_id: Some(source_external_id(node)),
            raw: None,
        }),
    )?;
    Ok(id)
}

fn apply_element_style(
    tx: &mut open_pencil_graph::Transaction<'_>,
    id: NodeId,
    node: &CapturedNode,
    style: &BTreeMap<String, String>,
    ctx: &Context<'_>,
    tag: &str,
) -> Result<(), IoError> {
    let fills = fills_from_style(node, style, ctx)?;
    if !fills.is_empty() {
        check_limit("style entries", fills.len(), ctx.limits.max_style_entries)?;
        tx.set_fills(id, fills)?;
    }
    let strokes = strokes_from_style(style);
    if !strokes.is_empty() {
        check_limit("style entries", strokes.len(), ctx.limits.max_style_entries)?;
        tx.set_strokes(id, strokes)?;
    }
    let radii = corner_radii_from_style(style, node.rect());
    if radii.top_left > 0.0
        || radii.top_right > 0.0
        || radii.bottom_right > 0.0
        || radii.bottom_left > 0.0
    {
        tx.set_corner_radius(id, radii)?;
    }
    let opacity = parse_number_value(style.get("opacity").map(String::as_str)).unwrap_or(1.0);
    if opacity < 1.0 {
        tx.set_opacity(id, opacity.clamp(0.0, 1.0))?;
    }
    if let Some(blend) = style
        .get("mix-blend-mode")
        .and_then(|value| blend_from_css(value.trim()))
    {
        tx.set_blend_mode(id, blend)?;
    }
    if style
        .get("overflow-x")
        .or_else(|| style.get("overflow-y"))
        .is_some_and(|value| !matches!(value.trim(), "visible" | "clip"))
    {
        tx.set_clip_content(id, true)?;
    }
    apply_box_effects(tx, id, style, ctx.limits)?;
    let _ = tag;
    Ok(())
}

fn apply_box_effects(
    tx: &mut open_pencil_graph::Transaction<'_>,
    id: NodeId,
    style: &BTreeMap<String, String>,
    limits: &IoLimits,
) -> Result<(), IoError> {
    let mut effects = Vec::new();
    if let Some(shadow_text) = style.get("box-shadow") {
        for shadow in parse_shadows(shadow_text) {
            if let Some(effect) = shadow_to_effect(shadow) {
                effects.push(effect);
            }
        }
    }
    if let Some(text_shadow) = style.get("text-shadow") {
        for shadow in parse_shadows(text_shadow) {
            if let Some(effect) = shadow_to_effect(shadow) {
                effects.push(effect);
            }
        }
    }
    if let Some(filter) = style.get("filter") {
        for blur in parse_blur_filters(filter) {
            effects.push(Effect::LayerBlur(Blur {
                radius: blur,
                visible: true,
            }));
        }
    }
    if let Some(filter) = style.get("backdrop-filter") {
        for blur in parse_blur_filters(filter) {
            effects.push(Effect::BackgroundBlur(Blur {
                radius: blur,
                visible: true,
            }));
        }
    }
    if !effects.is_empty() {
        check_limit("style entries", effects.len(), limits.max_style_entries)?;
        tx.set_effects(id, effects)?;
    }
    Ok(())
}

fn blend_from_css(value: &str) -> Option<BlendMode> {
    Some(match value {
        "normal" => return None,
        "multiply" => BlendMode::Multiply,
        "screen" => BlendMode::Screen,
        "overlay" => BlendMode::Overlay,
        "darken" => BlendMode::Darken,
        "lighten" => BlendMode::Lighten,
        "color-dodge" => BlendMode::ColorDodge,
        "color-burn" => BlendMode::ColorBurn,
        "hard-light" => BlendMode::HardLight,
        "soft-light" => BlendMode::SoftLight,
        "difference" => BlendMode::Difference,
        "exclusion" => BlendMode::Exclusion,
        "hue" => BlendMode::Hue,
        "saturation" => BlendMode::Saturation,
        "color" => BlendMode::Color,
        "luminosity" => BlendMode::Luminosity,
        _ => return None,
    })
}

fn corner_radii_from_style(style: &BTreeMap<String, String>, rect: BoxRect) -> CornerRadii {
    let min_side = rect.width.min(rect.height).max(0.0);
    let radius = |key: &str| -> f32 {
        let Some(value) = style.get(key) else {
            return 0.0;
        };
        let value = value.trim();
        let parsed = if let Some(percent) = value.strip_suffix('%') {
            percent
                .parse::<f32>()
                .ok()
                .map(|percent| (percent / 100.0) * min_side)
        } else {
            parse_px(Some(value))
        };
        parsed.unwrap_or(0.0).clamp(0.0, PILL_RADIUS)
    };
    CornerRadii {
        top_left: radius("border-top-left-radius"),
        top_right: radius("border-top-right-radius"),
        bottom_right: radius("border-bottom-right-radius"),
        bottom_left: radius("border-bottom-left-radius"),
    }
}

fn strokes_from_style(style: &BTreeMap<String, String>) -> Vec<Stroke> {
    let mut weight: Option<f32> = None;
    let mut color: Option<Color> = None;
    let mut border_style = "solid";
    for side in ["top", "right", "bottom", "left"] {
        if !border_side_painted(style, side) {
            continue;
        }
        let side_width = border_width(style, side);
        weight = Some(weight.map_or(side_width, |value| value.max(side_width)));
        if color.is_none() {
            let key = format!("border-{side}-color");
            color = parse_color(
                style
                    .get(&key)
                    .map(String::as_str)
                    .unwrap_or("rgb(0, 0, 0)"),
            );
        }
        if let Some(side_style) = style.get(&format!("border-{side}-style")) {
            border_style = side_style.trim();
        }
    }
    let Some(weight) = weight else {
        return Vec::new();
    };
    let color = color.unwrap_or(Color::BLACK);
    if color.a <= 0.0 || weight <= 0.0 {
        return Vec::new();
    }
    let mut stroke = Stroke::solid(color, weight);
    stroke.align = StrokeAlign::Inside;
    match border_style {
        "dashed" => stroke.dash_pattern = vec![weight * 3.0, weight * 2.0],
        "dotted" => stroke.dash_pattern = vec![weight, weight],
        _ => {}
    }
    vec![stroke]
}

fn validate_html_image(url: &str, limits: &IoLimits) -> Result<(), IoError> {
    validate_data_url(url, limits)
        .map(|_| ())
        .map_err(|error| match error {
            IoError::LimitExceeded { .. } => error,
            _ => IoError::InvalidHtml("invalid image data URL"),
        })
}

fn fills_from_style(
    node: &CapturedNode,
    style: &BTreeMap<String, String>,
    ctx: &Context<'_>,
) -> Result<Vec<Paint>, IoError> {
    let mut fills = Vec::new();
    if let Some(color) = background_color(style)
        && color.a > 0.0
    {
        fills.push(Paint::solid(color));
    }
    if let Some(image_text) = style.get("background-image")
        && image_text.trim() != "none"
    {
        fills.extend(parse_background_images(
            image_text,
            node.rect(),
            ctx.limits,
        )?);
    }
    if node
        .tag_name()
        .is_some_and(|tag| tag.eq_ignore_ascii_case("img"))
        && let Some(src) = node.attr("src")
    {
        let src = src.trim();
        if !src.is_empty() {
            if src.starts_with("data:") {
                validate_html_image(src, ctx.limits)?;
            }
            let scale_mode = match style.get("object-fit").map(|value| value.trim()) {
                Some("cover") => ImageScaleMode::Fill,
                Some("contain") => ImageScaleMode::Fit,
                Some("none") => ImageScaleMode::Tile,
                Some("scale-down") => ImageScaleMode::Fit,
                _ => ImageScaleMode::Crop,
            };
            fills.push(Paint {
                kind: PaintKind::Image(ImagePaint {
                    image_ref: SmolStr::new(src),
                    scale_mode,
                    adjustments: ImageAdjustments::default(),
                }),
                opacity: 1.0,
                visible: true,
            });
        }
    }
    Ok(fills)
}

fn parse_background_images(
    value: &str,
    rect: BoxRect,
    limits: &IoLimits,
) -> Result<Vec<Paint>, IoError> {
    let mut paints = Vec::new();
    for layer in split_top_level(value, ',') {
        let layer = layer.trim();
        if layer.is_empty() || layer == "none" {
            continue;
        }
        if let Some(rest) = layer
            .strip_prefix("linear-gradient(")
            .and_then(|value| value.strip_suffix(')'))
        {
            if let Some(paint) = parse_linear_gradient(rest, rect, limits)? {
                paints.push(paint);
            }
            continue;
        }
        if let Some(rest) = layer
            .strip_prefix("radial-gradient(")
            .and_then(|value| value.strip_suffix(')'))
        {
            if let Some(paint) = parse_radial_gradient(rest, rect, limits)? {
                paints.push(paint);
            }
            continue;
        }
        if let Some(url) = extract_url(layer) {
            let url = url.trim();
            if !url.is_empty() {
                if url.starts_with("data:") {
                    validate_html_image(url, limits)?;
                }
                paints.push(Paint {
                    kind: PaintKind::Image(ImagePaint {
                        image_ref: SmolStr::new(url),
                        scale_mode: ImageScaleMode::Fill,
                        adjustments: ImageAdjustments::default(),
                    }),
                    opacity: 1.0,
                    visible: true,
                });
            }
        }
    }
    Ok(paints)
}

fn extract_url(value: &str) -> Option<&str> {
    let start = value.find("url(")? + 4;
    let end = value[start..].find(')')? + start;
    let inner = value[start..end].trim();
    Some(inner.trim_matches('"').trim_matches('\''))
}

fn split_top_level(value: &str, delimiter: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    for character in value.chars() {
        match character {
            '(' => {
                depth += 1;
                current.push(character);
            }
            ')' => {
                depth = depth.saturating_sub(1);
                current.push(character);
            }
            value if value == delimiter && depth == 0 => {
                parts.push(current.clone());
                current.clear();
            }
            _ => current.push(character),
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

fn split_gradient_stop(part: &str) -> (String, Option<f32>) {
    let mut depth = 0usize;
    let mut last_space = None;
    for (index, character) in part.char_indices() {
        match character {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            value if value.is_whitespace() && depth == 0 => last_space = Some(index),
            _ => {}
        }
    }
    if let Some(index) = last_space
        && index > 0
        && let candidate = part[index..].trim()
        && let Some(percent) = candidate.strip_suffix('%')
        && let Ok(value) = percent.parse::<f32>()
    {
        let color = part[..index].trim();
        if !color.is_empty() {
            return (color.to_owned(), Some((value / 100.0).clamp(0.0, 1.0)));
        }
    }
    (part.to_owned(), None)
}

fn parse_gradient_stops(
    parts: &[String],
    opacity: f32,
    limits: &IoLimits,
) -> Result<Option<Vec<GradientStop>>, IoError> {
    check_limit(
        "gradient stops",
        parts.len(),
        MAX_GRADIENT_STOPS.min(limits.max_style_entries),
    )?;
    let mut stops = Vec::new();
    let mut last_position = 0.0_f32;
    for part in parts {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (color_text, position) = split_gradient_stop(part);
        let Some(mut color) = parse_color(&color_text) else {
            continue;
        };
        color.a *= opacity;
        let position = position.unwrap_or(if stops.is_empty() { 0.0 } else { last_position });
        last_position = position;
        stops.push(GradientStop { position, color });
    }
    if stops.is_empty() {
        return Ok(None);
    }
    if stops.len() == 1 {
        stops.push(GradientStop {
            position: 1.0,
            color: stops[0].color,
        });
    }
    let count = stops.len();
    for (index, stop) in stops.iter_mut().enumerate() {
        if index == 0 {
            stop.position = 0.0;
        } else if index == count - 1 {
            stop.position = 1.0;
        } else {
            stop.position = stop.position.clamp(0.0, 1.0);
        }
    }
    Ok(Some(stops))
}

fn parse_angle(value: &str) -> Option<f32> {
    let value = value.trim();
    if let Some(deg) = value.strip_suffix("deg") {
        return deg.parse::<f32>().ok();
    }
    if let Some(turn) = value.strip_suffix("turn") {
        return turn.parse::<f32>().ok().map(|value| value * 360.0);
    }
    if let Some(rad) = value.strip_suffix("rad") {
        return rad.parse::<f32>().ok().map(f32::to_degrees);
    }
    None
}

fn parse_linear_gradient(
    value: &str,
    rect: BoxRect,
    limits: &IoLimits,
) -> Result<Option<Paint>, IoError> {
    let parts = split_top_level(value, ',');
    if parts.len() < 2 {
        return Ok(None);
    }
    let mut angle = 180.0_f32;
    let mut stop_start = 0usize;
    let first = parts[0].trim();
    if let Some(angle_value) = parse_angle(first) {
        angle = angle_value;
        stop_start = 1;
    } else if let Some(direction) = first.strip_prefix("to ") {
        angle = match direction.trim() {
            "right" => 90.0,
            "left" => 270.0,
            "top" => 0.0,
            "bottom" => 180.0,
            "top right" | "right top" => 45.0,
            "bottom right" | "right bottom" => 135.0,
            "bottom left" | "left bottom" => 225.0,
            "top left" | "left top" => 315.0,
            _ => 180.0,
        };
        stop_start = 1;
    }
    let Some(stops) = parse_gradient_stops(&parts[stop_start..], 1.0, limits)? else {
        return Ok(None);
    };
    let radians = angle.to_radians();
    let dx = radians.sin();
    let dy = -radians.cos();
    let half_w = rect.width / 2.0;
    let half_h = rect.height / 2.0;
    let length = (dx.abs() * rect.width + dy.abs() * rect.height) / 2.0;
    let center = Point::new(half_w, half_h);
    let from = Point::new(center.x - dx * length, center.y - dy * length);
    let to = Point::new(center.x + dx * length, center.y + dy * length);
    Ok(Some(Paint {
        kind: PaintKind::LinearGradient { stops, from, to },
        opacity: 1.0,
        visible: true,
    }))
}

fn parse_radial_gradient(
    value: &str,
    rect: BoxRect,
    limits: &IoLimits,
) -> Result<Option<Paint>, IoError> {
    let parts = split_top_level(value, ',');
    if parts.len() < 2 {
        return Ok(None);
    }
    let mut center_x = rect.width / 2.0;
    let mut center_y = rect.height / 2.0;
    let mut radius = rect.width.min(rect.height) / 2.0;
    let mut stop_start = 0usize;
    let first = parts[0].trim();
    if first.contains("at ")
        || first.starts_with("circle")
        || first.starts_with("ellipse")
        || first.contains("closest")
        || first.contains("farthest")
    {
        stop_start = 1;
        if let Some(at) = first.find("at ") {
            let position = first[at + 3..].trim();
            let tokens: Vec<&str> = position.split_whitespace().collect();
            if let Some(x) = tokens
                .first()
                .and_then(|value| parse_percent_or_length(value, rect.width))
            {
                center_x = x;
            }
            if let Some(y) = tokens
                .get(1)
                .and_then(|value| parse_percent_or_length(value, rect.height))
            {
                center_y = y;
            }
        }
        if first.contains("farthest-corner") {
            let dx = center_x.max(rect.width - center_x);
            let dy = center_y.max(rect.height - center_y);
            radius = (dx * dx + dy * dy).sqrt();
        }
    }
    let Some(stops) = parse_gradient_stops(&parts[stop_start..], 1.0, limits)? else {
        return Ok(None);
    };
    Ok(Some(Paint {
        kind: PaintKind::RadialGradient {
            stops,
            center: Point::new(center_x, center_y),
            radius: radius.max(0.0),
        },
        opacity: 1.0,
        visible: true,
    }))
}

fn parse_percent_or_length(value: &str, extent: f32) -> Option<f32> {
    let value = value.trim();
    if let Some(percent) = value.strip_suffix('%') {
        return percent
            .parse::<f32>()
            .ok()
            .map(|value| value / 100.0 * extent);
    }
    parse_px(Some(value))
}

#[derive(Debug, Clone, Copy)]
struct ParsedShadow {
    inset: bool,
    x: f32,
    y: f32,
    blur: f32,
    spread: f32,
    color: Color,
}

fn parse_shadows(value: &str) -> Vec<ParsedShadow> {
    if value.trim() == "none" {
        return Vec::new();
    }
    split_top_level(value, ',')
        .into_iter()
        .filter_map(|part| parse_shadow(&part))
        .collect()
}

fn parse_shadow(value: &str) -> Option<ParsedShadow> {
    let mut inset = false;
    let mut lengths = Vec::new();
    let mut color = None;
    let tokens = split_shadow_tokens(value);
    for token in tokens {
        let lower = token.to_ascii_lowercase();
        if lower == "inset" {
            inset = true;
            continue;
        }
        if let Some(px) = parse_px_raw(Some(token.as_str())) {
            lengths.push(px);
            continue;
        }
        if let Some(parsed) = parse_color(&token) {
            color = Some(parsed);
        }
    }
    if lengths.len() < 2 {
        return None;
    }
    let color = color.unwrap_or(Color::new(0.0, 0.0, 0.0, 0.25));
    Some(ParsedShadow {
        inset,
        x: lengths.first().copied().unwrap_or(0.0),
        y: lengths.get(1).copied().unwrap_or(0.0),
        blur: lengths.get(2).copied().unwrap_or(0.0),
        spread: lengths.get(3).copied().unwrap_or(0.0),
        color,
    })
}

fn split_shadow_tokens(value: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    for character in value.chars() {
        match character {
            '(' => {
                depth += 1;
                current.push(character);
            }
            ')' => {
                depth = depth.saturating_sub(1);
                current.push(character);
            }
            value if value.is_whitespace() && depth == 0 => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(character),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn shadow_to_effect(shadow: ParsedShadow) -> Option<Effect> {
    let blur = shadow.blur / (2.0 * BLUR_SIGMA_PER_RADIUS);
    let box_shadow = BoxShadow {
        color: shadow.color,
        offset: Point::new(shadow.x, shadow.y),
        blur: blur.max(0.0),
        spread: shadow.spread,
        visible: true,
    };
    Some(if shadow.inset {
        Effect::InnerShadow(box_shadow)
    } else {
        Effect::DropShadow(box_shadow)
    })
}

fn parse_blur_filters(value: &str) -> Vec<f32> {
    let mut radii = Vec::new();
    let mut rest = value;
    while let Some(index) = rest.find("blur(") {
        rest = &rest[index + 5..];
        if let Some(end) = rest.find(')') {
            if let Some(px) = parse_px(Some(rest[..end].trim())) {
                radii.push(px / BLUR_SIGMA_PER_RADIUS);
            }
            rest = &rest[end + 1..];
        } else {
            break;
        }
    }
    radii
}

fn container_layout(
    index: usize,
    node: &CapturedNode,
    style: &BTreeMap<String, String>,
    has_children: bool,
    parent_flow: Flow,
    ctx: &Context<'_>,
) -> Result<AutoLayout, IoError> {
    let display = style
        .get("display")
        .map(|value| value.trim().to_ascii_lowercase())
        .unwrap_or_else(|| default_display(node).to_owned());
    let tag = node.tag_name().unwrap_or_default().to_ascii_lowercase();
    let mut layout = AutoLayout::default();
    match display.as_str() {
        "flex" | "inline-flex" => {
            let direction = style
                .get("flex-direction")
                .map(String::as_str)
                .unwrap_or("row");
            layout.mode = if direction.starts_with("column") {
                LayoutMode::Vertical
            } else {
                LayoutMode::Horizontal
            };
            let row_gap = parse_px(style.get("row-gap").map(String::as_str)).unwrap_or(0.0);
            let column_gap = parse_px(style.get("column-gap").map(String::as_str)).unwrap_or(0.0);
            layout.row_gap = row_gap;
            layout.column_gap = column_gap;
            layout.gap = if layout.mode == LayoutMode::Vertical {
                row_gap
            } else {
                column_gap
            };
            layout.wrap = style
                .get("flex-wrap")
                .is_some_and(|value| value.trim().starts_with("wrap"));
            layout.primary_align = match style.get("justify-content").map(|value| value.trim()) {
                Some("center") => PrimaryAxisAlign::Center,
                Some("flex-end" | "end" | "right") => PrimaryAxisAlign::Max,
                Some("space-between") => PrimaryAxisAlign::SpaceBetween,
                _ => PrimaryAxisAlign::Min,
            };
            layout.counter_align = match style.get("align-items").map(|value| value.trim()) {
                Some("center") => CounterAxisAlign::Center,
                Some("flex-end" | "end") => CounterAxisAlign::Max,
                Some("stretch" | "normal") => CounterAxisAlign::Stretch,
                Some("baseline") => CounterAxisAlign::Min,
                _ => CounterAxisAlign::Stretch,
            };
            if style.get("align-items").is_none() {
                layout.counter_align = CounterAxisAlign::Stretch;
            }
        }
        "grid" | "inline-grid" => {
            layout.mode = LayoutMode::Grid;
            let columns = count_tracks(style.get("grid-template-columns").map(String::as_str));
            let rows = count_tracks(style.get("grid-template-rows").map(String::as_str));
            layout.grid_columns = columns.clamp(1, 1000);
            layout.grid_rows = rows.clamp(1, 1000);
            let row_gap = parse_px(style.get("row-gap").map(String::as_str)).unwrap_or(0.0);
            let column_gap = parse_px(style.get("column-gap").map(String::as_str)).unwrap_or(0.0);
            layout.row_gap = row_gap;
            layout.column_gap = column_gap;
            layout.gap = column_gap;
        }
        "inline" => {}
        _ => {
            let structural = matches!(
                tag.as_str(),
                "table" | "thead" | "tbody" | "tfoot" | "ul" | "ol" | "tr"
            );
            if tag == "tr" || display == "table-row" {
                layout.mode = LayoutMode::Horizontal;
                layout.counter_align = CounterAxisAlign::Min;
            } else if has_children || structural {
                layout.mode = LayoutMode::Vertical;
                layout.counter_align = CounterAxisAlign::Min;
                let text_align = style
                    .get("text-align")
                    .map(|value| value.trim().to_ascii_lowercase());
                let has_block_child = ctx.children[index].iter().any(|child| {
                    let child = &ctx.capture.nodes[*child];
                    let child_style = child.style.as_ref();
                    let child_display = child_style
                        .and_then(|value| value.get("display"))
                        .map(|value| value.trim().to_ascii_lowercase())
                        .unwrap_or_else(|| default_display(child).to_owned());
                    !child_display.starts_with("inline")
                });
                if !has_block_child {
                    layout.counter_align = match text_align.as_deref() {
                        Some("center") => CounterAxisAlign::Center,
                        Some("right" | "end") => CounterAxisAlign::Max,
                        _ => CounterAxisAlign::Min,
                    };
                }
            }
        }
    }
    let padding = Padding {
        top: parse_px(style.get("padding-top").map(String::as_str)).unwrap_or(0.0),
        right: parse_px(style.get("padding-right").map(String::as_str)).unwrap_or(0.0),
        bottom: parse_px(style.get("padding-bottom").map(String::as_str)).unwrap_or(0.0),
        left: parse_px(style.get("padding-left").map(String::as_str)).unwrap_or(0.0),
    };
    layout.padding = padding;
    let _ = parent_flow;
    Ok(layout)
}

fn count_tracks(value: Option<&str>) -> u16 {
    let Some(value) = value else {
        return 1;
    };
    let value = value.trim();
    if value == "none" {
        return 1;
    }
    if let Some(rest) = value.strip_prefix("repeat(")
        && let Some((count, _)) = rest.split_once(',')
        && let Ok(count) = count.trim().parse::<u16>()
    {
        return count.max(1);
    }
    let count = split_top_level(value, ' ')
        .into_iter()
        .filter(|part| !part.trim().is_empty())
        .count();
    u16::try_from(count.max(1)).unwrap_or(1)
}

fn sizing_for(
    node: &CapturedNode,
    style: &BTreeMap<String, String>,
    parent_flow: Flow,
) -> (SizingMode, SizingMode) {
    let width_spec = node
        .computed("width")
        .or_else(|| style.get("width").map(String::as_str));
    let height_spec = node
        .computed("height")
        .or_else(|| style.get("height").map(String::as_str));
    let width_min = node
        .computed("min-width")
        .or_else(|| style.get("min-width").map(String::as_str));
    let width_max = node
        .computed("max-width")
        .or_else(|| style.get("max-width").map(String::as_str));
    let height_min = node
        .computed("min-height")
        .or_else(|| style.get("min-height").map(String::as_str));
    let height_max = node
        .computed("max-height")
        .or_else(|| style.get("max-height").map(String::as_str));
    let width = sizing_axis(width_spec, width_min, width_max, parent_flow, true, style);
    let height = sizing_axis(
        height_spec,
        height_min,
        height_max,
        parent_flow,
        false,
        style,
    );
    (width, height)
}

fn sizing_axis(
    size: Option<&str>,
    _min: Option<&str>,
    _max: Option<&str>,
    parent_flow: Flow,
    horizontal: bool,
    style: &BTreeMap<String, String>,
) -> SizingMode {
    let size = size.unwrap_or("auto").trim();
    if let Some(percent) = size.strip_suffix('%')
        && let Ok(value) = percent.parse::<f32>()
    {
        if (value - 100.0).abs() < 0.01 {
            return SizingMode::Fill;
        }
        return SizingMode::Fixed;
    }
    if size != "auto" && parse_px(Some(size)).is_some() {
        return SizingMode::Fixed;
    }
    if size != "auto" {
        return SizingMode::Fixed;
    }
    let grow = parse_number_value(style.get("flex-grow").map(String::as_str)).unwrap_or(0.0);
    let align_self = style
        .get("align-self")
        .map(|value| value.trim())
        .unwrap_or("auto");
    let not_stretch = matches!(
        align_self,
        "flex-start" | "start" | "center" | "flex-end" | "end"
    );
    match parent_flow {
        Flow::None => SizingMode::Fixed,
        Flow::Inline => SizingMode::Hug,
        Flow::FlexRow => {
            if horizontal {
                if grow > 0.0 {
                    SizingMode::Fill
                } else {
                    SizingMode::Hug
                }
            } else if not_stretch {
                SizingMode::Hug
            } else {
                SizingMode::Fill
            }
        }
        Flow::FlexColumn => {
            if horizontal {
                if not_stretch {
                    SizingMode::Hug
                } else {
                    SizingMode::Fill
                }
            } else if grow > 0.0 {
                SizingMode::Fill
            } else {
                SizingMode::Hug
            }
        }
        Flow::Grid => SizingMode::Fill,
        Flow::Block => {
            if horizontal {
                let display = style.get("display").map(String::as_str).unwrap_or("block");
                if display.starts_with("inline") || display == "inline-block" {
                    SizingMode::Hug
                } else {
                    SizingMode::Fill
                }
            } else {
                SizingMode::Hug
            }
        }
    }
}
