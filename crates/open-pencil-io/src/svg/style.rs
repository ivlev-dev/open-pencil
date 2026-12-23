//! Presentation attribute, CSS, and inline `style` resolution for SVG import.

use open_pencil_graph::{Color, StrokeCap, StrokeJoin};

use super::color::{parse_color, parse_opacity};
use super::css::DeclarationSet;
use super::math::{parse_length, parse_number, parse_number_list, to_f32, to_font_weight};
use crate::IoError;

/// A parsed paint value: inherited color, local gradient/pattern reference, or no paint.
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

/// Vertical baseline keyword from `dominant-baseline` and `alignment-baseline`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Baseline {
    #[default]
    Auto,
    Alphabetic,
    Middle,
    Central,
    Hanging,
    TextBefore,
    TextAfter,
    Ideographic,
    Mathematical,
    Top,
    Bottom,
}

impl Baseline {
    fn parse(value: &str) -> Option<Self> {
        Some(match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Self::Auto,
            "alphabetic" => Self::Alphabetic,
            "middle" => Self::Middle,
            "central" => Self::Central,
            "hanging" => Self::Hanging,
            "text-before-edge" | "before-edge" => Self::TextBefore,
            "text-after-edge" | "after-edge" => Self::TextAfter,
            "ideographic" => Self::Ideographic,
            "mathematical" => Self::Mathematical,
            "top" => Self::Top,
            "bottom" => Self::Bottom,
            _ => return None,
        })
    }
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
    pub(crate) letter_spacing: f32,
    pub(crate) text_anchor: TextAnchor,
    pub(crate) dominant_baseline: Baseline,
    pub(crate) alignment_baseline: Baseline,
    pub(crate) marker_start: Option<String>,
    pub(crate) marker_mid: Option<String>,
    pub(crate) marker_end: Option<String>,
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
            letter_spacing: 0.0,
            text_anchor: TextAnchor::Start,
            dominant_baseline: Baseline::Auto,
            alignment_baseline: Baseline::Auto,
            marker_start: None,
            marker_mid: None,
            marker_end: None,
            visible: true,
        }
    }
}

/// Looks up a property in cascade declarations, then presentation attributes.
pub(crate) fn lookup(
    node: roxmltree::Node<'_, '_>,
    declarations: &DeclarationSet,
    name: &str,
) -> Option<String> {
    if let Some(value) = declarations.get(name) {
        return Some(value.to_owned());
    }
    node.attribute(name).map(str::to_owned)
}

fn lookup_inheritable(
    node: roxmltree::Node<'_, '_>,
    declarations: &DeclarationSet,
    name: &str,
) -> Option<String> {
    let value = lookup(node, declarations, name)?;
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("inherit")
        || trimmed.eq_ignore_ascii_case("unset")
        || trimmed.eq_ignore_ascii_case("initial")
    {
        None
    } else {
        Some(value)
    }
}

/// Returns whether an element has `display="none"`.
pub(crate) fn display_none(node: roxmltree::Node<'_, '_>, declarations: &DeclarationSet) -> bool {
    lookup(node, declarations, "display")
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("none"))
}

/// Parses an element's own `opacity` property (non-inherited).
pub(crate) fn element_opacity(node: roxmltree::Node<'_, '_>, declarations: &DeclarationSet) -> f32 {
    lookup(node, declarations, "opacity")
        .and_then(|value| parse_opacity(&value))
        .unwrap_or(1.0)
}

/// Resolves inherited styles for one element against its parent style.
pub(crate) fn resolve_style(
    node: roxmltree::Node<'_, '_>,
    declarations: &DeclarationSet,
    parent: &Style,
    viewport: (f64, f64),
) -> Result<Style, IoError> {
    let mut style = parent.clone();
    let viewport_diagonal = viewport.0.hypot(viewport.1);

    if let Some(value) = lookup_inheritable(node, declarations, "color")
        && let Some(color) = parse_color(&value)
    {
        style.color = color;
    }
    if let Some(value) = lookup_inheritable(node, declarations, "fill")
        && let Some(paint) = parse_paint_value(&value, style.color)?
    {
        style.fill = paint;
    }
    if let Some(value) = lookup_inheritable(node, declarations, "fill-opacity")
        && let Some(opacity) = parse_opacity(&value)
    {
        style.fill_opacity = opacity;
    }
    if let Some(value) = lookup_inheritable(node, declarations, "stroke")
        && let Some(paint) = parse_paint_value(&value, style.color)?
    {
        style.stroke = paint;
    }
    if let Some(value) = lookup_inheritable(node, declarations, "stroke-opacity")
        && let Some(opacity) = parse_opacity(&value)
    {
        style.stroke_opacity = opacity;
    }
    if let Some(value) = lookup_inheritable(node, declarations, "stroke-width")
        && let Some(width) = parse_length(&value, Some(viewport_diagonal))
    {
        style.stroke_width = to_f32(width.max(0.0));
    }
    if let Some(value) = lookup_inheritable(node, declarations, "stroke-linecap") {
        style.stroke_cap = match value.trim().to_ascii_lowercase().as_str() {
            "round" => StrokeCap::Round,
            "square" => StrokeCap::Square,
            "butt" => StrokeCap::Butt,
            _ => style.stroke_cap,
        };
    }
    if let Some(value) = lookup_inheritable(node, declarations, "stroke-linejoin") {
        style.stroke_join = match value.trim().to_ascii_lowercase().as_str() {
            "round" => StrokeJoin::Round,
            "bevel" => StrokeJoin::Bevel,
            "miter" => StrokeJoin::Miter,
            _ => style.stroke_join,
        };
    }
    if let Some(value) = lookup_inheritable(node, declarations, "stroke-dasharray") {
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
    if let Some(value) = lookup_inheritable(node, declarations, "fill-rule") {
        let trimmed = value.trim();
        if trimmed.eq_ignore_ascii_case("evenodd") {
            style.fill_rule_evenodd = true;
        } else if trimmed.eq_ignore_ascii_case("nonzero") {
            style.fill_rule_evenodd = false;
        }
    }
    if let Some(value) = lookup_inheritable(node, declarations, "font-family")
        && let Some(family) = parse_font_family(&value)
    {
        style.font_family = family;
    }
    if let Some(value) = lookup_inheritable(node, declarations, "font-size")
        && let Some(size) = parse_font_size(&value, f64::from(style.font_size))
    {
        style.font_size = to_f32(size);
    }
    if let Some(value) = lookup_inheritable(node, declarations, "font-weight") {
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
    if let Some(value) = lookup_inheritable(node, declarations, "font-style") {
        let trimmed = value.trim();
        if trimmed.eq_ignore_ascii_case("italic") || trimmed.starts_with("oblique") {
            style.font_italic = true;
        } else if trimmed.eq_ignore_ascii_case("normal") {
            style.font_italic = false;
        }
    }
    if let Some(value) = lookup_inheritable(node, declarations, "letter-spacing") {
        let trimmed = value.trim();
        if trimmed.eq_ignore_ascii_case("normal") {
            style.letter_spacing = 0.0;
        } else if let Some(spacing) = parse_length(trimmed, Some(f64::from(style.font_size))) {
            style.letter_spacing = to_f32(spacing);
        }
    }
    if let Some(value) = lookup_inheritable(node, declarations, "text-anchor") {
        style.text_anchor = match value.trim().to_ascii_lowercase().as_str() {
            "middle" => TextAnchor::Middle,
            "end" => TextAnchor::End,
            "start" => TextAnchor::Start,
            _ => style.text_anchor,
        };
    }
    if let Some(value) = lookup_inheritable(node, declarations, "dominant-baseline")
        && let Some(baseline) = Baseline::parse(&value)
    {
        style.dominant_baseline = baseline;
    }
    if let Some(value) = lookup_inheritable(node, declarations, "alignment-baseline")
        && let Some(baseline) = Baseline::parse(&value)
    {
        style.alignment_baseline = baseline;
    }
    if let Some(value) = lookup_inheritable(node, declarations, "marker-start") {
        style.marker_start = parse_marker_reference(&value);
    }
    if let Some(value) = lookup_inheritable(node, declarations, "marker-mid") {
        style.marker_mid = parse_marker_reference(&value);
    }
    if let Some(value) = lookup_inheritable(node, declarations, "marker-end") {
        style.marker_end = parse_marker_reference(&value);
    }
    if let Some(value) = lookup_inheritable(node, declarations, "visibility") {
        let trimmed = value.trim();
        if trimmed.eq_ignore_ascii_case("hidden") || trimmed.eq_ignore_ascii_case("collapse") {
            style.visible = false;
        } else if trimmed.eq_ignore_ascii_case("visible") {
            style.visible = true;
        }
    }
    Ok(style)
}

fn parse_marker_reference(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("none") || trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let start = lower.find("url(")?;
    let inner = trimmed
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

fn parse_font_size(value: &str, parent_size: f64) -> Option<f64> {
    let trimmed = value.trim();
    let size = if let Some(percent) = trimmed.strip_suffix('%') {
        parse_number(percent)? / 100.0 * parent_size
    } else if let Some(number) = trimmed.strip_suffix("em") {
        parse_number(number)? * parent_size
    } else if let Some(number) = trimmed.strip_suffix("ex") {
        parse_number(number)? * parent_size * 0.5
    } else {
        parse_length(trimmed, Some(parent_size))?
    };
    (size.is_finite() && size > 0.0).then_some(size)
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
        if inner.starts_with("data:") {
            return Ok(None);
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
    } else if unquoted.eq_ignore_ascii_case("sans-serif")
        || unquoted.eq_ignore_ascii_case("serif")
        || unquoted.eq_ignore_ascii_case("monospace")
        || unquoted.eq_ignore_ascii_case("system-ui")
    {
        Some(String::from("Inter"))
    } else {
        Some(unquoted.to_owned())
    }
}
