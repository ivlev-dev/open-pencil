//! Presentation attribute and inline `style` resolution for SVG import.

use open_pencil_graph::{Color, StrokeCap, StrokeJoin};

use super::color::{parse_color, parse_opacity};
use super::math::{parse_length, parse_number, parse_number_list, to_f32, to_font_weight};
use crate::IoError;

/// A parsed paint value: inherited color, local gradient reference, or no paint.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PaintValue {
    None,
    Solid(Color),
    Reference(String),
}

/// Horizontal text anchor from the SVG `text-anchor` property.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum TextAnchor {
    #[default]
    Start,
    Middle,
    End,
}

/// Inherited presentation properties.
#[derive(Debug, Clone)]
pub(crate) struct Style {
    pub(crate) fill: PaintValue,
    pub(crate) fill_opacity: f32,
    pub(crate) stroke: PaintValue,
    pub(crate) stroke_opacity: f32,
    pub(crate) stroke_width: f32,
    pub(crate) stroke_cap: StrokeCap,
    pub(crate) stroke_join: StrokeJoin,
    pub(crate) stroke_dash: Vec<f32>,
    pub(crate) fill_rule_evenodd: bool,
    pub(crate) color: Color,
    pub(crate) font_family: String,
    pub(crate) font_size: f32,
    pub(crate) font_weight: u16,
    pub(crate) font_italic: bool,
    pub(crate) text_anchor: TextAnchor,
    pub(crate) visible: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            fill: PaintValue::Solid(Color::BLACK),
            fill_opacity: 1.0,
            stroke: PaintValue::None,
            stroke_opacity: 1.0,
            stroke_width: 1.0,
            stroke_cap: StrokeCap::Butt,
            stroke_join: StrokeJoin::Miter,
            stroke_dash: Vec::new(),
            fill_rule_evenodd: false,
            color: Color::BLACK,
            font_family: String::from("Inter"),
            font_size: 16.0,
            font_weight: 400,
            font_italic: false,
            text_anchor: TextAnchor::Start,
            visible: true,
        }
    }
}

/// Splits an inline `style` attribute into declarations.
pub(crate) fn parse_declarations(text: &str) -> Vec<(&str, &str)> {
    let mut declarations = Vec::new();
    for declaration in text.split(';') {
        let declaration = declaration.trim();
        if declaration.is_empty() {
            continue;
        }
        let Some((name, value)) = declaration.split_once(':') else {
            continue;
        };
        let name = name.trim();
        let mut value = value.trim();
        if let Some(stripped) = value.strip_suffix("!important") {
            value = stripped.trim();
        }
        if !name.is_empty() && !value.is_empty() {
            declarations.push((name, value));
        }
    }
    declarations
}

/// Looks up a property in inline style declarations first, then presentation attributes.
pub(crate) fn lookup<'a>(
    node: roxmltree::Node<'a, '_>,
    declarations: &[(&'a str, &'a str)],
    name: &str,
) -> Option<&'a str> {
    for (key, value) in declarations {
        if key.eq_ignore_ascii_case(name) {
            return Some(*value);
        }
    }
    node.attribute(name)
}

/// Returns whether an element has `display="none"`.
pub(crate) fn display_none(node: roxmltree::Node<'_, '_>, declarations: &[(&str, &str)]) -> bool {
    lookup(node, declarations, "display")
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("none"))
}

/// Parses an element's own `opacity` property (non-inherited).
pub(crate) fn element_opacity(node: roxmltree::Node<'_, '_>, declarations: &[(&str, &str)]) -> f32 {
    lookup(node, declarations, "opacity")
        .and_then(parse_opacity)
        .unwrap_or(1.0)
}

/// Resolves inherited styles for one element against its parent style.
pub(crate) fn resolve_style(
    node: roxmltree::Node<'_, '_>,
    declarations: &[(&str, &str)],
    parent: &Style,
    viewport: (f64, f64),
) -> Result<Style, IoError> {
    let mut style = parent.clone();
    let viewport_diagonal = viewport.0.hypot(viewport.1);

    if let Some(value) = lookup(node, declarations, "color")
        && let Some(color) = parse_color(value)
    {
        style.color = color;
    }
    if let Some(value) = lookup(node, declarations, "fill")
        && let Some(paint) = parse_paint_value(value, style.color)?
    {
        style.fill = paint;
    }
    if let Some(value) = lookup(node, declarations, "fill-opacity")
        && let Some(opacity) = parse_opacity(value)
    {
        style.fill_opacity = opacity;
    }
    if let Some(value) = lookup(node, declarations, "stroke")
        && let Some(paint) = parse_paint_value(value, style.color)?
    {
        style.stroke = paint;
    }
    if let Some(value) = lookup(node, declarations, "stroke-opacity")
        && let Some(opacity) = parse_opacity(value)
    {
        style.stroke_opacity = opacity;
    }
    if let Some(value) = lookup(node, declarations, "stroke-width")
        && let Some(width) = parse_length(value, Some(viewport_diagonal))
    {
        style.stroke_width = to_f32(width.max(0.0));
    }
    if let Some(value) = lookup(node, declarations, "stroke-linecap") {
        style.stroke_cap = match value.trim().to_ascii_lowercase().as_str() {
            "round" => StrokeCap::Round,
            "square" => StrokeCap::Square,
            "butt" => StrokeCap::Butt,
            _ => style.stroke_cap,
        };
    }
    if let Some(value) = lookup(node, declarations, "stroke-linejoin") {
        style.stroke_join = match value.trim().to_ascii_lowercase().as_str() {
            "round" => StrokeJoin::Round,
            "bevel" => StrokeJoin::Bevel,
            "miter" => StrokeJoin::Miter,
            _ => style.stroke_join,
        };
    }
    if let Some(value) = lookup(node, declarations, "stroke-dasharray") {
        let trimmed = value.trim();
        if trimmed.eq_ignore_ascii_case("none") {
            style.stroke_dash.clear();
        } else if let Some(numbers) = parse_number_list(trimmed) {
            style.stroke_dash = numbers
                .into_iter()
                .filter(|number| number.is_finite() && *number >= 0.0)
                .map(to_f32)
                .collect();
        }
    }
    if let Some(value) = lookup(node, declarations, "fill-rule") {
        let trimmed = value.trim();
        if trimmed.eq_ignore_ascii_case("evenodd") {
            style.fill_rule_evenodd = true;
        } else if trimmed.eq_ignore_ascii_case("nonzero") {
            style.fill_rule_evenodd = false;
        }
    }
    if let Some(value) = lookup(node, declarations, "font-family")
        && let Some(family) = parse_font_family(value)
    {
        style.font_family = family;
    }
    if let Some(value) = lookup(node, declarations, "font-size")
        && let Some(size) = parse_length(value, Some(f64::from(style.font_size)))
        && size.is_finite()
        && size > 0.0
    {
        style.font_size = to_f32(size);
    }
    if let Some(value) = lookup(node, declarations, "font-weight") {
        let trimmed = value.trim();
        let weight = if trimmed.eq_ignore_ascii_case("normal") {
            Some(400.0)
        } else if trimmed.eq_ignore_ascii_case("bold") || trimmed.eq_ignore_ascii_case("bolder") {
            Some(700.0)
        } else if trimmed.eq_ignore_ascii_case("lighter") {
            Some(300.0)
        } else {
            parse_number(trimmed)
        };
        if let Some(weight) = weight {
            style.font_weight = to_font_weight(weight);
        }
    }
    if let Some(value) = lookup(node, declarations, "font-style") {
        let trimmed = value.trim();
        if trimmed.eq_ignore_ascii_case("italic") || trimmed.eq_ignore_ascii_case("oblique") {
            style.font_italic = true;
        } else if trimmed.eq_ignore_ascii_case("normal") {
            style.font_italic = false;
        }
    }
    if let Some(value) = lookup(node, declarations, "text-anchor") {
        style.text_anchor = match value.trim().to_ascii_lowercase().as_str() {
            "middle" => TextAnchor::Middle,
            "end" => TextAnchor::End,
            "start" => TextAnchor::Start,
            _ => style.text_anchor,
        };
    }
    if let Some(value) = lookup(node, declarations, "visibility") {
        let trimmed = value.trim();
        if trimmed.eq_ignore_ascii_case("hidden") || trimmed.eq_ignore_ascii_case("collapse") {
            style.visible = false;
        } else if trimmed.eq_ignore_ascii_case("visible") {
            style.visible = true;
        }
    }
    Ok(style)
}

fn parse_paint_value(value: &str, current_color: Color) -> Result<Option<PaintValue>, IoError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.eq_ignore_ascii_case("none") {
        return Ok(Some(PaintValue::None));
    }
    if trimmed.eq_ignore_ascii_case("currentcolor") {
        return Ok(Some(PaintValue::Solid(current_color)));
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(url_start) = lower.find("url(") {
        let start = url_start.saturating_add(4);
        let Some(relative_end) = trimmed.get(start..).and_then(|rest| rest.find(')')) else {
            return Err(IoError::InvalidSvg("malformed url() paint reference"));
        };
        let inner = trimmed
            .get(start..start.saturating_add(relative_end))
            .unwrap_or("")
            .trim();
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
        if let Some(id) = inner.strip_prefix('#')
            && !id.is_empty()
        {
            return Ok(Some(PaintValue::Reference(id.to_owned())));
        }
        return Err(IoError::UnsafeSvg(
            "only local #id paint references are allowed",
        ));
    }
    match parse_color(trimmed) {
        Some(color) => Ok(Some(PaintValue::Solid(color))),
        None => Ok(None),
    }
}

fn parse_font_family(value: &str) -> Option<String> {
    let first = value.split(',').next()?.trim();
    let unquoted = first
        .strip_prefix('\'')
        .and_then(|text| text.strip_suffix('\''))
        .or_else(|| {
            first
                .strip_prefix('"')
                .and_then(|text| text.strip_suffix('"'))
        })
        .unwrap_or(first)
        .trim();
    if unquoted.is_empty() {
        None
    } else {
        Some(unquoted.to_owned())
    }
}
