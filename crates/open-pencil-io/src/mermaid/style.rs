use std::collections::BTreeMap;

use open_pencil_graph::Color;

use crate::svg::parse_color;

#[derive(Debug, Clone, Default)]
pub(crate) struct FlowStyle {
    pub(crate) fill: Option<Option<Color>>,
    pub(crate) stroke: Option<Option<Color>>,
    pub(crate) stroke_width: Option<f32>,
    pub(crate) dash_pattern: Option<Vec<f32>>,
    pub(crate) color: Option<Color>,
    pub(crate) opacity: Option<f32>,
}

pub(crate) fn declarations_for<'a>(
    class_defs: &'a BTreeMap<String, Vec<String>>,
    classes: &'a [String],
    styles: &'a [String],
) -> Vec<&'a str> {
    let mut declarations = Vec::new();
    if let Some(default) = class_defs.get("default") {
        declarations.extend(default.iter().map(String::as_str));
    }
    for class in classes {
        if let Some(definitions) = class_defs.get(class) {
            declarations.extend(definitions.iter().map(String::as_str));
        }
    }
    declarations.extend(styles.iter().map(String::as_str));
    declarations
}

pub(crate) fn parse_style(declarations: &[&str]) -> FlowStyle {
    let mut style = FlowStyle::default();
    for declaration in declarations {
        let Some((property, value)) = declaration.split_once(':') else {
            continue;
        };
        let property = property.trim().to_ascii_lowercase();
        let value = strip_important(value);
        match property.as_str() {
            "fill" | "background" | "background-color" => {
                if let Some(color) = parse_paint_color(value) {
                    style.fill = Some(color);
                }
            }
            "stroke" => {
                if let Some(color) = parse_paint_color(value) {
                    style.stroke = Some(color);
                }
            }
            "color" => {
                if !matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "none" | "transparent"
                ) && let Some(color) = parse_color(value)
                {
                    style.color = Some(color);
                }
            }
            "stroke-width" => {
                if let Some(width) = parse_css_number(value) {
                    style.stroke_width = Some(width);
                }
            }
            "stroke-dasharray" => {
                let dashes: Vec<f32> = value
                    .split(|ch: char| ch.is_whitespace() || ch == ',')
                    .filter_map(parse_css_number)
                    .collect();
                if !dashes.is_empty() {
                    if dashes.iter().any(|dash| *dash > 0.0) {
                        style.dash_pattern = Some(dashes);
                    } else {
                        style.dash_pattern = Some(Vec::new());
                    }
                }
            }
            "opacity" => {
                if let Some(opacity) = parse_opacity(value) {
                    style.opacity = Some(opacity);
                }
            }
            _ => {}
        }
    }
    style
}

fn strip_important(value: &str) -> &str {
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    let Some(position) = lower.find("!important") else {
        return trimmed;
    };
    trimmed.get(..position).unwrap_or(trimmed).trim()
}

fn parse_paint_color(value: &str) -> Option<Option<Color>> {
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower == "none" || lower == "transparent" {
        return Some(None);
    }
    parse_color(trimmed).map(Some)
}

fn parse_css_number(value: &str) -> Option<f32> {
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    let number = lower.strip_suffix("px").unwrap_or(trimmed).trim();
    let parsed = number.parse::<f32>().ok()?;
    if parsed.is_finite() && parsed >= 0.0 {
        Some(parsed)
    } else {
        None
    }
}

fn parse_opacity(value: &str) -> Option<f32> {
    let trimmed = value.trim();
    let parsed = if let Some(percent) = trimmed.strip_suffix('%') {
        percent.trim().parse::<f32>().ok()? / 100.0
    } else {
        trimmed.parse::<f32>().ok()?
    };
    if parsed.is_finite() {
        Some(parsed.clamp(0.0, 1.0))
    } else {
        None
    }
}

pub(crate) fn split_declarations(text: &str) -> Vec<String> {
    let mut declarations = Vec::new();
    let mut current = String::new();
    let mut chars = text.chars().peekable();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(next) = chars.next() {
                if next == ',' {
                    current.push(',');
                } else {
                    current.push('\\');
                    current.push(next);
                }
            } else {
                current.push('\\');
            }
            continue;
        }
        if let Some(active) = quote {
            current.push(ch);
            if ch == active {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                current.push(ch);
            }
            '(' => {
                depth = depth.saturating_add(1);
                current.push(ch);
            }
            ')' => {
                depth = depth.saturating_sub(1);
                current.push(ch);
            }
            ',' | ';' if depth == 0 => {
                let trimmed = current.trim();
                if !trimmed.is_empty() {
                    declarations.push(trimmed.to_owned());
                }
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    let trimmed = current.trim();
    if !trimmed.is_empty() {
        declarations.push(trimmed.to_owned());
    }
    declarations
}
