use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use open_pencil_graph::{
    Color, DataValue, Document, DocumentKind, NodeId, NodeKind, Paint, PaintKind, TextAlign,
    TextAutoResize, TextPayload, TextWrap, Transaction, Transform, VariableId, VariableType,
    VariableValue, VerticalAlign,
};
use serde_json::{Map, Value, json};
use smol_str::SmolStr;

use super::markdown::{
    MarkdownBlock, normalize_text, parse_blocks, render_blocks, split_front_matter,
};
use super::yaml::parse_yaml;
use crate::svg::{parse_color, to_dimension, to_f32};
use crate::{IoError, IoLimits};

const MARKDOWN_FORMAT: &str = "design-md";
const META_KEY: &str = "design_md.meta";
const UNITS_KEY: &str = "design_md.token_units";
const BLOCK_KEY: &str = "design_md.block";
const MAX_TOKEN_ENTRIES: usize = 100_000;
const PAGE_NAME: &str = "Spec";
const SYSTEM_PAGE_NAME: &str = "Design System";
const TYPOGRAPHY_PREFIX: &str = "typography/";

const SECTION_KEYS: [&str; 5] = ["colors", "typography", "rounded", "spacing", "motion"];
const TYPOGRAPHY_FIELDS: [&str; 7] = [
    "fontFamily",
    "fontSize",
    "fontWeight",
    "lineHeight",
    "letterSpacing",
    "fontFeature",
    "fontVariation",
];
const MOTION_FIELDS: [&str; 3] = ["duration", "delay", "timingFunction"];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DesignTokenSections {
    pub colors: BTreeMap<String, Value>,
    pub typography: BTreeMap<String, Value>,
    pub rounded: BTreeMap<String, Value>,
    pub spacing: BTreeMap<String, Value>,
    pub motion: BTreeMap<String, Value>,
    pub components: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DesignMarkdown {
    pub version: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub tokens: DesignTokenSections,
    pub blocks: Vec<MarkdownBlock>,
}

struct ParsedDesign {
    version: Option<String>,
    name: Option<String>,
    description: Option<String>,
    front: Map<String, Value>,
    blocks: Vec<MarkdownBlock>,
}

struct Builder<'a> {
    limits: &'a IoLimits,
    nodes: usize,
}

impl Builder<'_> {
    fn claim_node(&mut self) -> Result<(), IoError> {
        self.nodes = self.nodes.saturating_add(1);
        check_limit("nodes", self.nodes, self.limits.max_nodes)
    }

    fn check_string(&self, value: &str) -> Result<(), IoError> {
        check_limit("string bytes", value.len(), self.limits.max_string_bytes)
    }

    fn check_depth(&self, depth: usize) -> Result<(), IoError> {
        check_limit("depth", depth, self.limits.max_depth)
    }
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

pub(crate) fn read_design_markdown(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    let text =
        std::str::from_utf8(bytes).map_err(|_| IoError::InvalidMarkdown("input is not UTF-8"))?;
    design_markdown_to_document_with_limits(text, limits)
}

pub(crate) fn design_markdown_to_document_with_limits(
    markdown: &str,
    limits: &IoLimits,
) -> Result<Document, IoError> {
    let parsed = parse_full(markdown, limits)?;
    build_document(parsed, limits)
}

pub fn parse_design_markdown(markdown: &str) -> Result<DesignMarkdown, IoError> {
    parse_design_markdown_with_limits(markdown, &IoLimits::default())
}

pub fn parse_design_markdown_with_limits(
    markdown: &str,
    limits: &IoLimits,
) -> Result<DesignMarkdown, IoError> {
    let parsed = parse_full(markdown, limits)?;
    let tokens = sections_from_front(&parsed.front);
    Ok(DesignMarkdown {
        version: parsed.version,
        name: parsed.name,
        description: parsed.description,
        tokens,
        blocks: parsed.blocks,
    })
}

fn parse_full(markdown: &str, limits: &IoLimits) -> Result<ParsedDesign, IoError> {
    let normalized = normalize_text(markdown);
    let (front_text, body) = split_front_matter(&normalized);
    let mut front = Map::new();
    if let Some(front_text) = front_text {
        let trimmed = front_text.trim();
        if !trimmed.is_empty() {
            let value = parse_front_value(trimmed, limits)?;
            match value {
                Value::Object(map) => front = map,
                Value::Null => {}
                _ => return Err(IoError::InvalidMarkdown("front matter must be a mapping")),
            }
        }
    }
    let max_blocks = limits.max_nodes.max(1);
    let mut blocks = parse_blocks(body, max_blocks).map_err(|message| {
        if message == "too many markdown blocks" {
            IoError::LimitExceeded {
                kind: "markdown blocks",
                limit: u64::try_from(max_blocks).unwrap_or(u64::MAX),
                actual: u64::try_from(max_blocks)
                    .unwrap_or(u64::MAX)
                    .saturating_add(1),
            }
        } else {
            IoError::InvalidMarkdown(message)
        }
    })?;
    let mut kept = Vec::with_capacity(blocks.len());
    for block in blocks.drain(..) {
        let consumed = absorb_yaml_block(&block, &mut front, limits)?;
        if !consumed {
            kept.push(block);
        }
    }
    let version = meta_string(&front, "version");
    let name = meta_string(&front, "name");
    let description = meta_string(&front, "description");
    Ok(ParsedDesign {
        version,
        name,
        description,
        front,
        blocks: kept,
    })
}

fn parse_front_value(trimmed: &str, limits: &IoLimits) -> Result<Value, IoError> {
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        return serde_json::from_str::<Value>(trimmed)
            .map_err(|_| IoError::InvalidMarkdown("malformed JSON front matter"));
    }
    let max_entries = MAX_TOKEN_ENTRIES.min(limits.max_records.max(1));
    parse_yaml(trimmed, max_entries).map_err(IoError::InvalidMarkdown)
}

fn absorb_yaml_block(
    block: &MarkdownBlock,
    front: &mut Map<String, Value>,
    limits: &IoLimits,
) -> Result<bool, IoError> {
    let MarkdownBlock::CodeBlock { language, text } = block else {
        return Ok(false);
    };
    let Some(language) = language.as_deref() else {
        return Ok(false);
    };
    let lower = language.to_ascii_lowercase();
    if lower != "yaml" && lower != "yml" {
        return Ok(false);
    }
    let max_entries = MAX_TOKEN_ENTRIES.min(limits.max_records.max(1));
    let Ok(Value::Object(parsed)) = parse_yaml(text, max_entries) else {
        return Ok(false);
    };
    let holds = parsed
        .keys()
        .any(|key| key == "components" || SECTION_KEYS.contains(&key.as_str()));
    if !holds {
        return Ok(false);
    }
    for (key, value) in parsed {
        front.entry(key).or_insert(value);
    }
    Ok(true)
}

fn meta_string(front: &Map<String, Value>, key: &str) -> Option<String> {
    front
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn sections_from_front(front: &Map<String, Value>) -> DesignTokenSections {
    let map = |key: &str| -> BTreeMap<String, Value> {
        front
            .get(key)
            .and_then(Value::as_object)
            .map(|object| {
                object
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect()
            })
            .unwrap_or_default()
    };
    DesignTokenSections {
        colors: map("colors"),
        typography: map("typography"),
        rounded: map("rounded"),
        spacing: map("spacing"),
        motion: map("motion"),
        components: map("components"),
    }
}

enum Section {
    Colors,
    Rounded,
    Spacing,
    Motion,
}

impl Section {
    const fn name(&self) -> &'static str {
        match self {
            Self::Colors => "colors",
            Self::Rounded => "rounded",
            Self::Spacing => "spacing",
            Self::Motion => "motion",
        }
    }
}

struct ColorEntry {
    variable: String,
    value: Option<Color>,
    alias: Option<String>,
}

struct FloatEntry {
    variable: String,
    value: f32,
    unit: String,
    alias: Option<String>,
}

struct MotionEntry {
    variable: String,
    value: f32,
    alias: Option<String>,
}

struct StringEntry {
    variable: String,
    value: String,
}

struct TypographyEntry {
    path: Vec<String>,
    payload: TextPayload,
}

struct Extracted {
    colors: Vec<ColorEntry>,
    floats: Vec<FloatEntry>,
    motion: Vec<MotionEntry>,
    motion_strings: Vec<StringEntry>,
    typography: Vec<TypographyEntry>,
}

fn walk_leaves<'a>(
    value: &'a Value,
    path: &mut Vec<String>,
    out: &mut Vec<(Vec<String>, &'a Value)>,
    depth: usize,
) -> Result<(), IoError> {
    if depth > 64 {
        return Err(IoError::LimitExceeded {
            kind: "token depth",
            limit: 64,
            actual: u64::try_from(depth).unwrap_or(u64::MAX),
        });
    }
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                path.push(key.clone());
                walk_leaves(child, path, out, depth.saturating_add(1))?;
                path.pop();
            }
        }
        Value::Array(_) => {}
        leaf => out.push((path.clone(), leaf)),
    }
    Ok(())
}

fn has_token_fields(map: &Map<String, Value>, fields: &[&str]) -> bool {
    map.iter()
        .any(|(key, value)| fields.contains(&key.as_str()) && !value.is_object())
}

fn walk_typed<'a>(
    value: &'a Value,
    path: &mut Vec<String>,
    fields: &[&str],
    out: &mut Vec<(Vec<String>, &'a Map<String, Value>)>,
    depth: usize,
) -> Result<(), IoError> {
    if depth > 64 {
        return Err(IoError::LimitExceeded {
            kind: "token depth",
            limit: 64,
            actual: u64::try_from(depth).unwrap_or(u64::MAX),
        });
    }
    let Value::Object(map) = value else {
        return Ok(());
    };
    if has_token_fields(map, fields) {
        out.push((path.clone(), map));
        return Ok(());
    }
    for (key, child) in map {
        path.push(key.clone());
        walk_typed(child, path, fields, out, depth.saturating_add(1))?;
        path.pop();
    }
    Ok(())
}

fn reference_target(value: &Value, section: &str) -> Option<String> {
    let text = value.as_str()?.trim();
    let inner = text.strip_prefix('{')?.strip_suffix('}')?.trim();
    if inner.is_empty() {
        return None;
    }
    let normalized = inner.replace('.', "/");
    if normalized.contains('/') {
        Some(normalized)
    } else {
        Some(format!("{section}/{normalized}"))
    }
}

struct Resolution {
    colors: BTreeMap<String, Color>,
    floats: BTreeMap<String, f32>,
}

fn extract_tokens(front: &Map<String, Value>) -> Result<Extracted, IoError> {
    let mut colors = Vec::new();
    let mut floats = Vec::new();
    let mut motion = Vec::new();
    let mut motion_strings = Vec::new();
    let mut typography = Vec::new();

    if let Some(Value::Object(map)) = front.get("colors") {
        let mut leaves = Vec::new();
        for (key, value) in map {
            let mut path = vec![key.clone()];
            walk_leaves(value, &mut path, &mut leaves, 0)?;
        }
        for (path, value) in leaves {
            let variable = format!("colors/{}", path.join("/"));
            let alias = reference_target(value, "colors");
            let parsed = value.as_str().and_then(parse_color);
            if parsed.is_some() || alias.is_some() {
                colors.push(ColorEntry {
                    variable,
                    value: parsed,
                    alias,
                });
            }
        }
    }

    for (section_key, is_spacing) in [("rounded", false), ("spacing", true)] {
        if let Some(Value::Object(map)) = front.get(section_key) {
            let mut entries = Vec::new();
            for (key, value) in map {
                let mut path = vec![key.clone()];
                let mut leaves = Vec::new();
                walk_leaves(value, &mut path, &mut leaves, 0)?;
                entries.extend(
                    leaves
                        .into_iter()
                        .map(|(path, value)| (path, value.clone())),
                );
            }
            for (path, value) in entries {
                let variable = format!("{section_key}/{}", path.join("/"));
                let alias = reference_target(&value, section_key);
                if let Some((number, unit)) = parse_dimension(&value, is_spacing)
                    && number.is_finite()
                    && number >= 0.0
                {
                    floats.push(FloatEntry {
                        variable,
                        value: to_f32(number),
                        unit,
                        alias: None,
                    });
                    continue;
                }
                if let Some(alias) = alias {
                    floats.push(FloatEntry {
                        variable,
                        value: 0.0,
                        unit: String::from("px"),
                        alias: Some(alias),
                    });
                }
            }
        }
    }

    if let Some(Value::Object(map)) = front.get("motion") {
        let mut tokens = Vec::new();
        for (key, value) in map {
            let mut path = vec![key.clone()];
            walk_typed(value, &mut path, &MOTION_FIELDS, &mut tokens, 0)?;
        }
        for (path, fields) in tokens {
            let prefix = path.join("/");
            for field in ["duration", "delay"] {
                if let Some(value) = fields.get(field) {
                    let variable = format!("motion/{prefix}/{field}");
                    let alias = reference_target(value, "motion");
                    if let Some(seconds) = parse_time_ms(value) {
                        if seconds.is_finite() {
                            motion.push(MotionEntry {
                                variable,
                                value: to_f32(seconds),
                                alias: None,
                            });
                        }
                    } else if let Some(alias) = alias {
                        motion.push(MotionEntry {
                            variable,
                            value: 0.0,
                            alias: Some(alias),
                        });
                    }
                }
            }
            if let Some(value) = fields.get("timingFunction") {
                let variable = format!("motion/{prefix}/timingFunction");
                if let Some(text) = timing_text(value) {
                    motion_strings.push(StringEntry {
                        variable,
                        value: text,
                    });
                }
            }
        }
    }

    if let Some(Value::Object(map)) = front.get("typography") {
        let mut tokens = Vec::new();
        for (key, value) in map {
            let mut path = vec![key.clone()];
            walk_typed(value, &mut path, &TYPOGRAPHY_FIELDS, &mut tokens, 0)?;
        }
        for (path, fields) in tokens {
            if let Some(payload) = typography_payload(fields) {
                typography.push(TypographyEntry { path, payload });
            }
        }
    }

    let resolved = resolve_aliases(&colors, &floats, &motion);
    let mut kept_colors = Vec::new();
    for mut entry in colors {
        if entry.value.is_none()
            && let Some(alias) = &entry.alias
        {
            entry.value = resolved.colors.get(alias).copied();
        }
        if entry.value.is_some() {
            if let Some(alias) = &entry.alias
                && !resolved.colors.contains_key(alias)
            {
                entry.alias = None;
            }
            kept_colors.push(entry);
        }
    }
    let mut kept_floats = Vec::new();
    for mut entry in floats {
        if let Some(alias) = &entry.alias {
            if let Some(value) = resolved.floats.get(alias) {
                entry.value = *value;
            } else {
                continue;
            }
        }
        kept_floats.push(entry);
    }
    let mut kept_motion = Vec::new();
    for mut entry in motion {
        if let Some(alias) = &entry.alias {
            if let Some(value) = resolved.floats.get(alias) {
                entry.value = *value;
            } else {
                continue;
            }
        }
        kept_motion.push(entry);
    }

    Ok(Extracted {
        colors: kept_colors,
        floats: kept_floats,
        motion: kept_motion,
        motion_strings,
        typography,
    })
}

fn resolve_aliases(
    colors: &[ColorEntry],
    floats: &[FloatEntry],
    motion: &[MotionEntry],
) -> Resolution {
    let mut color_sources: BTreeMap<String, Option<Color>> = BTreeMap::new();
    let mut color_aliases: BTreeMap<String, String> = BTreeMap::new();
    for entry in colors {
        if let Some(value) = entry.value {
            color_sources.insert(entry.variable.clone(), Some(value));
        } else if let Some(alias) = &entry.alias {
            color_aliases.insert(entry.variable.clone(), alias.clone());
            color_sources.entry(entry.variable.clone()).or_insert(None);
        }
    }
    let mut resolved_colors = BTreeMap::new();
    for name in color_sources.keys() {
        if let Some(color) = resolve_color_name(name, &color_sources, &color_aliases) {
            resolved_colors.insert(name.clone(), color);
        }
    }
    let mut float_sources: BTreeMap<String, Option<f32>> = BTreeMap::new();
    let mut float_aliases: BTreeMap<String, String> = BTreeMap::new();
    for entry in floats {
        if let Some(alias) = &entry.alias {
            float_aliases.insert(entry.variable.clone(), alias.clone());
            float_sources.entry(entry.variable.clone()).or_insert(None);
        } else {
            float_sources.insert(entry.variable.clone(), Some(entry.value));
        }
    }
    for entry in motion {
        if let Some(alias) = &entry.alias {
            float_aliases.insert(entry.variable.clone(), alias.clone());
            float_sources.entry(entry.variable.clone()).or_insert(None);
        } else {
            float_sources.insert(entry.variable.clone(), Some(entry.value));
        }
    }
    let mut resolved_floats = BTreeMap::new();
    for name in float_sources.keys() {
        if let Some(value) = resolve_float_name(name, &float_sources, &float_aliases) {
            resolved_floats.insert(name.clone(), value);
        }
    }
    Resolution {
        colors: resolved_colors,
        floats: resolved_floats,
    }
}

fn resolve_color_name(
    name: &str,
    sources: &BTreeMap<String, Option<Color>>,
    aliases: &BTreeMap<String, String>,
) -> Option<Color> {
    let mut current = name.to_owned();
    let mut seen = BTreeSet::new();
    for _ in 0..64 {
        if !seen.insert(current.clone()) {
            return None;
        }
        if let Some(Some(color)) = sources.get(&current) {
            return Some(*color);
        }
        let next = aliases.get(&current)?;
        current = next.clone();
    }
    None
}

fn resolve_float_name(
    name: &str,
    sources: &BTreeMap<String, Option<f32>>,
    aliases: &BTreeMap<String, String>,
) -> Option<f32> {
    let mut current = name.to_owned();
    let mut seen = BTreeSet::new();
    for _ in 0..64 {
        if !seen.insert(current.clone()) {
            return None;
        }
        if let Some(Some(value)) = sources.get(&current) {
            return Some(*value);
        }
        let next = aliases.get(&current)?;
        current = next.clone();
    }
    None
}

fn parse_dimension(value: &Value, spacing_number: bool) -> Option<(f64, String)> {
    match value {
        Value::Number(number) => {
            let value = number.as_f64()?;
            if !value.is_finite() {
                return None;
            }
            let unit = if spacing_number {
                String::from("none")
            } else {
                String::from("px")
            };
            Some((value, unit))
        }
        Value::String(text) => {
            let trimmed = text.trim();
            if let Some(number) = trimmed.strip_suffix("rem") {
                let value = parse_plain_number(number)?;
                return Some((value * 16.0, String::from("rem")));
            }
            if let Some(number) = trimmed.strip_suffix("em") {
                let value = parse_plain_number(number)?;
                return Some((value * 16.0, String::from("rem")));
            }
            if let Some(number) = trimmed.strip_suffix("px") {
                let value = parse_plain_number(number)?;
                return Some((value, String::from("px")));
            }
            let value = parse_plain_number(trimmed)?;
            Some((value, String::from("px")))
        }
        _ => None,
    }
}

fn parse_plain_number(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let value = trimmed.parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "font weights are clamped to the 1..=1000 range before conversion"
)]
fn to_font_weight(value: f64) -> u16 {
    if !value.is_finite() {
        return 400;
    }
    value.clamp(1.0, 1000.0).round() as u16
}

fn parse_time_ms(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64().filter(|value| value.is_finite()),
        Value::String(text) => {
            let trimmed = text.trim();
            if let Some(number) = trimmed.strip_suffix("ms") {
                parse_plain_number(number)
            } else if let Some(number) = trimmed.strip_suffix('s') {
                parse_plain_number(number).map(|value| value * 1000.0)
            } else {
                parse_plain_number(trimmed)
            }
        }
        _ => None,
    }
}

fn timing_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.trim().to_owned()),
        Value::Array(items) if items.len() == 4 => {
            let numbers: Option<Vec<String>> = items
                .iter()
                .map(|item| item.as_f64().map(format_trimmed))
                .collect();
            numbers.map(|values| format!("cubic-bezier({})", values.join(", ")))
        }
        _ => None,
    }
}

fn typography_payload(fields: &Map<String, Value>) -> Option<TextPayload> {
    let family = fields
        .get("fontFamily")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("Inter")
        .to_owned();
    let font_size = fields
        .get("fontSize")
        .and_then(|value| parse_dimension(value, false))
        .map(|(number, _)| to_dimension(number))
        .filter(|size| *size > 0.0)
        .unwrap_or(16.0);
    let font_weight = fields
        .get("fontWeight")
        .and_then(Value::as_f64)
        .map(to_font_weight)
        .unwrap_or(400);
    let line_height = fields.get("lineHeight").and_then(|value| match value {
        Value::Number(number) => number.as_f64().map(|ratio| {
            let multiplier = if ratio <= 10.0 {
                ratio
            } else {
                ratio / f64::from(font_size)
            };
            to_dimension(multiplier * f64::from(font_size))
        }),
        Value::String(text) => parse_line_height_text(text.trim(), font_size),
        _ => None,
    });
    let letter_spacing = fields
        .get("letterSpacing")
        .and_then(|value| parse_letter_spacing(value, font_size))
        .unwrap_or(0.0);
    let content = format!("{family} {font_size}px");
    if font_size > 0.0
        && letter_spacing.is_finite()
        && line_height.is_none_or(|value| value > 0.0 && value.is_finite())
    {
        Some(TextPayload {
            content: Arc::from(content),
            font_family: SmolStr::new(family),
            font_size,
            font_weight,
            italic: false,
            letter_spacing,
            line_height,
            align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            wrap: TextWrap::Word,
            auto_resize: TextAutoResize::Height,
            ..TextPayload::default()
        })
    } else {
        None
    }
}

fn parse_line_height_text(text: &str, font_size: f32) -> Option<f32> {
    if let Some(number) = text.strip_suffix("em") {
        let ratio = parse_plain_number(number)?;
        return Some(to_dimension(ratio * f64::from(font_size)));
    }
    if let Some(number) = text.strip_suffix("px") {
        let value = parse_plain_number(number)?;
        return Some(to_dimension(value));
    }
    parse_plain_number(text).map(|value| to_dimension(value * f64::from(font_size)))
}

fn parse_letter_spacing(value: &Value, font_size: f32) -> Option<f32> {
    match value {
        Value::Number(number) => number.as_f64().map(to_f32),
        Value::String(text) => {
            let trimmed = text.trim();
            if let Some(number) = trimmed.strip_suffix("em") {
                let ratio = parse_plain_number(number)?;
                return Some(to_f32(ratio * f64::from(font_size)));
            }
            if let Some(number) = trimmed.strip_suffix("px") {
                let value = parse_plain_number(number)?;
                return Some(to_f32(value));
            }
            parse_plain_number(trimmed).map(to_f32)
        }
        _ => None,
    }
}

fn build_document(parsed: ParsedDesign, limits: &IoLimits) -> Result<Document, IoError> {
    check_limit("pages", 1, limits.max_pages)?;
    check_limit("nodes", 1, limits.max_nodes)?;
    let name = parsed
        .name
        .clone()
        .unwrap_or_else(|| String::from("Design"));
    let components = parsed
        .front
        .get("components")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let extracted = extract_tokens(&parsed.front)?;
    let mut builder = Builder { limits, nodes: 1 };
    builder.check_string(&name)?;
    let mut document = Document::new_named(DocumentKind::Design, name.as_str());
    let default_page = document
        .default_page()
        .ok_or(IoError::InvalidValue("document has no pages"))?;
    let mut units = BTreeMap::new();
    let mut color_swatches: Vec<(String, Color)> = Vec::new();
    let mut typography_samples: Vec<(String, TextPayload)> = Vec::new();
    {
        let mut transaction = document.transaction();
        transaction.rename(default_page, PAGE_NAME)?;
        transaction.set_source(
            default_page,
            Some(open_pencil_graph::SourceMetadata {
                format: SmolStr::new(MARKDOWN_FORMAT),
                external_id: None,
                raw: None,
            }),
        )?;
        let has_variables = !extracted.colors.is_empty()
            || !extracted.floats.is_empty()
            || !extracted.motion.is_empty()
            || !extracted.motion_strings.is_empty();
        if has_variables {
            create_variables(
                &mut transaction,
                &name,
                &extracted,
                &mut units,
                &mut color_swatches,
            )?;
        }
        for entry in &extracted.typography {
            let token_path = format!("{TYPOGRAPHY_PREFIX}{}", entry.path.join("/"));
            typography_samples.push((token_path, entry.payload.clone()));
        }
        let custom_blocks = strip_generated_sections(parsed.blocks);
        let spec_frame =
            build_spec_nodes(&mut transaction, &mut builder, default_page, &custom_blocks)?;
        let _ = spec_frame;
        if !color_swatches.is_empty() || !typography_samples.is_empty() {
            check_limit("pages", 2, limits.max_pages)?;
            builder.claim_node()?;
            build_system_page(
                &mut transaction,
                &mut builder,
                &color_swatches,
                &typography_samples,
            )?;
        }
        let meta = json!({
            "version": parsed.version.unwrap_or_else(|| String::from("alpha")),
            "name": name,
            "description": parsed.description,
            "components": components,
        });
        set_json_plugin(&mut transaction, default_page, META_KEY, &meta)?;
        let units_value = Value::Object(
            units
                .into_iter()
                .map(|(key, value)| (key, Value::String(value)))
                .collect(),
        );
        set_json_plugin(&mut transaction, default_page, UNITS_KEY, &units_value)?;
        transaction.commit()?;
    }
    document.validate()?;
    Ok(document)
}

fn set_json_plugin(
    transaction: &mut Transaction<'_>,
    node: NodeId,
    key: &str,
    value: &Value,
) -> Result<(), IoError> {
    let text = serde_json::to_string(value).unwrap_or_default();
    transaction.set_plugin_value(node, key, DataValue::String(text))?;
    Ok(())
}

fn create_variables(
    transaction: &mut Transaction<'_>,
    collection_name: &str,
    extracted: &Extracted,
    units: &mut BTreeMap<String, String>,
    swatches: &mut Vec<(String, Color)>,
) -> Result<(), IoError> {
    let collection = transaction.create_variable_collection(collection_name)?;
    let mode = transaction
        .document()
        .get_variable_collection(&collection)
        .map(|collection| collection.default_mode.clone())
        .ok_or(IoError::InvalidValue("collection is missing"))?;
    transaction.rename_variable_mode(&collection, &mode, "Mode 1")?;
    let mut color_ids: BTreeMap<String, VariableId> = BTreeMap::new();
    let mut float_ids: BTreeMap<String, VariableId> = BTreeMap::new();
    let mut sorted_colors: Vec<&ColorEntry> = extracted.colors.iter().collect();
    sorted_colors.sort_by(|left, right| left.variable.cmp(&right.variable));
    for entry in sorted_colors {
        let Some(color) = entry.value else {
            continue;
        };
        let variable = transaction.create_variable(
            &collection,
            entry.variable.as_str(),
            VariableType::Color,
        )?;
        transaction.set_variable_value(&variable, &mode, VariableValue::Color(color))?;
        color_ids.insert(entry.variable.clone(), variable);
        swatches.push((entry.variable.clone(), color));
    }
    for entry in &extracted.colors {
        if let Some(alias) = &entry.alias
            && let (Some(variable), Some(target)) =
                (color_ids.get(&entry.variable), color_ids.get(alias))
            && variable != target
        {
            transaction.set_variable_alias(variable, &mode, target)?;
        }
    }
    let mut sorted_floats: Vec<&FloatEntry> = extracted.floats.iter().collect();
    sorted_floats.sort_by(|left, right| left.variable.cmp(&right.variable));
    for entry in sorted_floats {
        let variable = transaction.create_variable(
            &collection,
            entry.variable.as_str(),
            VariableType::Float,
        )?;
        transaction.set_variable_value(&variable, &mode, VariableValue::Float(entry.value))?;
        float_ids.insert(entry.variable.clone(), variable);
        units.insert(entry.variable.clone(), entry.unit.clone());
    }
    for entry in &extracted.floats {
        if let Some(alias) = &entry.alias
            && let (Some(variable), Some(target)) =
                (float_ids.get(&entry.variable), float_ids.get(alias))
            && variable != target
        {
            transaction.set_variable_alias(variable, &mode, target)?;
        }
    }
    let mut sorted_motion: Vec<&MotionEntry> = extracted.motion.iter().collect();
    sorted_motion.sort_by(|left, right| left.variable.cmp(&right.variable));
    for entry in sorted_motion {
        let variable = transaction.create_variable(
            &collection,
            entry.variable.as_str(),
            VariableType::Float,
        )?;
        transaction.set_variable_value(&variable, &mode, VariableValue::Float(entry.value))?;
        float_ids.insert(entry.variable.clone(), variable);
    }
    for entry in &extracted.motion {
        if let Some(alias) = &entry.alias
            && let (Some(variable), Some(target)) =
                (float_ids.get(&entry.variable), float_ids.get(alias))
            && variable != target
        {
            transaction.set_variable_alias(variable, &mode, target)?;
        }
    }
    let mut sorted_strings: Vec<&StringEntry> = extracted.motion_strings.iter().collect();
    sorted_strings.sort_by(|left, right| left.variable.cmp(&right.variable));
    for entry in sorted_strings {
        let variable = transaction.create_variable(
            &collection,
            entry.variable.as_str(),
            VariableType::String,
        )?;
        transaction.set_variable_value(
            &variable,
            &mode,
            VariableValue::String(SmolStr::new(entry.value.as_str())),
        )?;
    }
    Ok(())
}

fn strip_generated_sections(blocks: Vec<MarkdownBlock>) -> Vec<MarkdownBlock> {
    let mut out = Vec::new();
    let mut skipping: Option<u8> = None;
    for block in blocks {
        if let MarkdownBlock::Heading { level, text } = &block {
            if is_generated_heading(text) {
                skipping = Some(*level);
                continue;
            }
            if let Some(skip_level) = skipping {
                if *level <= skip_level {
                    skipping = None;
                } else {
                    continue;
                }
            }
        } else if skipping.is_some() {
            continue;
        }
        out.push(block);
    }
    if matches!(out.first(), Some(MarkdownBlock::Heading { level: 1, .. })) {
        out.remove(0);
    }
    out
}

fn is_generated_heading(text: &str) -> bool {
    matches!(
        text.trim().to_ascii_lowercase().as_str(),
        "colors" | "typography" | "spacing" | "radii" | "rounded" | "motion" | "components"
    )
}

fn block_json(kind: &str) -> DataValue {
    DataValue::String(json!({"kind": kind}).to_string())
}

fn build_spec_nodes(
    transaction: &mut Transaction<'_>,
    builder: &mut Builder<'_>,
    page: NodeId,
    blocks: &[MarkdownBlock],
) -> Result<NodeId, IoError> {
    builder.claim_node()?;
    builder.check_string("Spec")?;
    builder.check_depth(1)?;
    let frame = transaction.create_node(Some(page), NodeKind::Frame, "Spec")?;
    transaction.set_transform(frame, Transform::new(0.0, 0.0, 960.0, 100.0))?;
    let mut cursor = 32.0_f32;
    for block in blocks {
        let height = match block {
            MarkdownBlock::Heading { level, text } => {
                let font_size = match level {
                    1 => 32.0,
                    2 => 24.0,
                    3 => 20.0,
                    4 => 18.0,
                    5 => 16.0,
                    _ => 14.0,
                };
                let plugin =
                    DataValue::String(json!({"kind": "heading", "level": level}).to_string());
                create_text_node(
                    transaction,
                    builder,
                    frame,
                    format!("Heading {level}"),
                    text,
                    font_size,
                    700.0,
                    "Inter",
                    32.0,
                    cursor,
                    896.0,
                    plugin,
                )?;
                estimate_text_height(text, font_size, 896.0)
            }
            MarkdownBlock::Paragraph { text } => {
                create_text_node(
                    transaction,
                    builder,
                    frame,
                    String::from("Paragraph"),
                    text,
                    16.0,
                    400.0,
                    "Inter",
                    32.0,
                    cursor,
                    896.0,
                    block_json("paragraph"),
                )?;
                estimate_text_height(text, 16.0, 896.0)
            }
            MarkdownBlock::Quote { text } => {
                create_text_node(
                    transaction,
                    builder,
                    frame,
                    String::from("Quote"),
                    text,
                    16.0,
                    400.0,
                    "Inter",
                    32.0,
                    cursor,
                    896.0,
                    block_json("quote"),
                )?;
                estimate_text_height(text, 16.0, 896.0)
            }
            MarkdownBlock::List { ordered, items } => {
                let plugin =
                    DataValue::String(json!({"kind": "list", "ordered": ordered}).to_string());
                create_list_nodes(
                    transaction,
                    builder,
                    frame,
                    items,
                    *ordered,
                    32.0,
                    cursor,
                    plugin,
                )?
            }
            MarkdownBlock::Table { headers, rows } => {
                let plugin = DataValue::String(
                    json!({"kind": "table", "headers": headers, "rows": rows}).to_string(),
                );
                create_table_nodes(
                    transaction,
                    builder,
                    frame,
                    headers,
                    rows,
                    32.0,
                    cursor,
                    plugin,
                )?
            }
            MarkdownBlock::CodeBlock { language, text } => {
                let plugin =
                    DataValue::String(json!({"kind": "code", "language": language}).to_string());
                create_code_nodes(
                    transaction,
                    builder,
                    frame,
                    language.as_deref(),
                    text,
                    32.0,
                    cursor,
                    plugin,
                )?
            }
            MarkdownBlock::Rule => {
                builder.claim_node()?;
                builder.check_depth(2)?;
                let rule = transaction.create_node(Some(frame), NodeKind::Frame, "Rule")?;
                transaction.set_transform(rule, Transform::new(32.0, cursor, 896.0, 1.0))?;
                transaction.set_plugin_value(rule, BLOCK_KEY, block_json("rule"))?;
                1.0
            }
        };
        cursor += height + 16.0;
    }
    let height = cursor + 16.0;
    transaction.resize(frame, 960.0, height)?;
    Ok(frame)
}

#[expect(
    clippy::too_many_arguments,
    reason = "node builders take geometry and metadata beside the transaction"
)]
fn create_text_node(
    transaction: &mut Transaction<'_>,
    builder: &mut Builder<'_>,
    parent: NodeId,
    name: impl Into<SmolStr>,
    content: &str,
    font_size: f32,
    font_weight: f32,
    family: &str,
    x: f32,
    y: f32,
    width: f32,
    plugin: DataValue,
) -> Result<NodeId, IoError> {
    let name = name.into();
    builder.claim_node()?;
    builder.check_string(content)?;
    builder.check_string(name.as_str())?;
    builder.check_depth(2)?;
    let node = transaction.create_node(Some(parent), NodeKind::Text, name)?;
    let height = estimate_text_height(content, font_size, width);
    transaction.set_transform(node, Transform::new(x, y, width, height))?;
    transaction.set_fills(
        node,
        vec![Paint {
            kind: PaintKind::Solid(Color::BLACK),
            opacity: 1.0,
            visible: true,
        }],
    )?;
    let weight = to_font_weight(f64::from(font_weight));
    transaction.set_text(
        node,
        TextPayload {
            content: Arc::from(content),
            font_family: SmolStr::new(family),
            font_size,
            font_weight: weight,
            italic: false,
            letter_spacing: 0.0,
            line_height: Some(font_size * 1.4),
            align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            wrap: TextWrap::Word,
            auto_resize: TextAutoResize::Height,
            ..TextPayload::default()
        },
    )?;
    transaction.set_plugin_value(node, BLOCK_KEY, plugin)?;
    Ok(node)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the estimate clamps positive dimensions to a small character count"
)]
fn estimate_text_height(content: &str, font_size: f32, width: f32) -> f32 {
    let chars_per_line = (width / (font_size * 0.55)).max(1.0) as usize;
    let mut lines = 0usize;
    for line in content.split('\n') {
        let count = line.chars().count();
        lines += if count == 0 {
            0
        } else {
            count.div_ceil(chars_per_line.max(1)).max(1)
        };
    }
    let lines = lines.max(1);
    let lines = f32::from(u16::try_from(lines.min(usize::from(u16::MAX))).unwrap_or(u16::MAX));
    lines * font_size * 1.4 + 4.0
}

#[expect(
    clippy::too_many_arguments,
    reason = "node builders take geometry and metadata beside the transaction"
)]
fn create_list_nodes(
    transaction: &mut Transaction<'_>,
    builder: &mut Builder<'_>,
    parent: NodeId,
    items: &[String],
    _ordered: bool,
    x: f32,
    y: f32,
    plugin: DataValue,
) -> Result<f32, IoError> {
    builder.claim_node()?;
    builder.check_depth(2)?;
    let frame = transaction.create_node(Some(parent), NodeKind::Frame, "List")?;
    let mut cursor = 0.0_f32;
    for (index, item) in items.iter().enumerate() {
        builder.check_string(item)?;
        builder.claim_node()?;
        builder.check_depth(3)?;
        let node =
            transaction.create_node(Some(frame), NodeKind::Text, format!("Item {}", index + 1))?;
        let height = estimate_text_height(item, 16.0, 872.0);
        transaction.set_transform(node, Transform::new(12.0, cursor, 872.0, height))?;
        transaction.set_fills(
            node,
            vec![Paint {
                kind: PaintKind::Solid(Color::BLACK),
                opacity: 1.0,
                visible: true,
            }],
        )?;
        transaction.set_text(
            node,
            TextPayload {
                content: Arc::from(item.as_str()),
                line_height: Some(22.4),
                ..TextPayload::default()
            },
        )?;
        cursor += height + 4.0;
    }
    let height = cursor.max(24.0) + 12.0;
    transaction.set_transform(frame, Transform::new(x, y, 896.0, height))?;
    transaction.set_plugin_value(frame, BLOCK_KEY, plugin)?;
    Ok(height)
}

#[expect(
    clippy::too_many_arguments,
    reason = "node builders take geometry and metadata beside the transaction"
)]
fn create_table_nodes(
    transaction: &mut Transaction<'_>,
    builder: &mut Builder<'_>,
    parent: NodeId,
    headers: &[String],
    rows: &[Vec<String>],
    x: f32,
    y: f32,
    plugin: DataValue,
) -> Result<f32, IoError> {
    builder.claim_node()?;
    builder.check_depth(2)?;
    let frame = transaction.create_node(Some(parent), NodeKind::Frame, "Table")?;
    let mut lines = Vec::with_capacity(rows.len().saturating_add(1));
    lines.push(headers.join(" | "));
    for row in rows {
        for cell in row {
            builder.check_string(cell)?;
        }
        lines.push(row.join(" | "));
    }
    let text = lines.join("\n");
    builder.check_string(&text)?;
    builder.claim_node()?;
    builder.check_depth(3)?;
    let child = transaction.create_node(Some(frame), NodeKind::Text, "Table content")?;
    let height = estimate_text_height(&text, 14.0, 872.0);
    transaction.set_transform(child, Transform::new(12.0, 12.0, 872.0, height))?;
    transaction.set_fills(
        child,
        vec![Paint {
            kind: PaintKind::Solid(Color::BLACK),
            opacity: 1.0,
            visible: true,
        }],
    )?;
    transaction.set_text(
        child,
        TextPayload {
            content: Arc::from(text.as_str()),
            font_family: SmolStr::new("monospace"),
            font_size: 14.0,
            line_height: Some(19.6),
            ..TextPayload::default()
        },
    )?;
    let frame_height = height + 24.0;
    transaction.set_transform(frame, Transform::new(x, y, 896.0, frame_height))?;
    transaction.set_plugin_value(frame, BLOCK_KEY, plugin)?;
    Ok(frame_height)
}

#[expect(
    clippy::too_many_arguments,
    reason = "node builders take geometry and metadata beside the transaction"
)]
fn create_code_nodes(
    transaction: &mut Transaction<'_>,
    builder: &mut Builder<'_>,
    parent: NodeId,
    language: Option<&str>,
    text: &str,
    x: f32,
    y: f32,
    plugin: DataValue,
) -> Result<f32, IoError> {
    builder.claim_node()?;
    builder.check_depth(2)?;
    let frame = transaction.create_node(Some(parent), NodeKind::Frame, "Code block")?;
    builder.check_string(text)?;
    builder.claim_node()?;
    builder.check_depth(3)?;
    let child = transaction.create_node(Some(frame), NodeKind::Text, "Code")?;
    let height = estimate_text_height(text, 13.0, 872.0);
    transaction.set_transform(child, Transform::new(12.0, 12.0, 872.0, height))?;
    transaction.set_fills(
        child,
        vec![Paint {
            kind: PaintKind::Solid(Color::BLACK),
            opacity: 1.0,
            visible: true,
        }],
    )?;
    transaction.set_text(
        child,
        TextPayload {
            content: Arc::from(text),
            font_family: SmolStr::new("monospace"),
            font_size: 13.0,
            line_height: Some(18.2),
            ..TextPayload::default()
        },
    )?;
    let _ = language;
    let frame_height = height + 24.0;
    transaction.set_transform(frame, Transform::new(x, y, 896.0, frame_height))?;
    transaction.set_plugin_value(frame, BLOCK_KEY, plugin)?;
    Ok(frame_height)
}

fn build_system_page(
    transaction: &mut Transaction<'_>,
    builder: &mut Builder<'_>,
    swatches: &[(String, Color)],
    typography: &[(String, TextPayload)],
) -> Result<(), IoError> {
    let page = transaction.create_page(SYSTEM_PAGE_NAME)?;
    builder.check_string(SYSTEM_PAGE_NAME)?;
    transaction.set_source(
        page,
        Some(open_pencil_graph::SourceMetadata {
            format: SmolStr::new(MARKDOWN_FORMAT),
            external_id: None,
            raw: None,
        }),
    )?;
    builder.claim_node()?;
    builder.check_depth(1)?;
    let root = transaction.create_node(Some(page), NodeKind::Frame, SYSTEM_PAGE_NAME)?;
    transaction.set_transform(root, Transform::new(0.0, 0.0, 960.0, 100.0))?;
    let mut cursor = 32.0_f32;
    if !swatches.is_empty() {
        builder.claim_node()?;
        builder.check_depth(2)?;
        let frame = transaction.create_node(Some(root), NodeKind::Frame, "Colors")?;
        let mut swatch_cursor = 16.0_f32;
        for (position, (name, color)) in swatches.iter().enumerate() {
            builder.check_string(name)?;
            builder.claim_node()?;
            builder.check_depth(3)?;
            let node = transaction.create_node(Some(frame), NodeKind::Rectangle, name.as_str())?;
            let column = f32::from(u16::try_from(position % 8).unwrap_or(0));
            let row = f32::from(u16::try_from(position / 8).unwrap_or(0));
            transaction.set_transform(
                node,
                Transform::new(16.0 + column * 64.0, 16.0 + row * 64.0, 48.0, 48.0),
            )?;
            transaction.set_corner_radius(node, open_pencil_graph::CornerRadii::uniform(6.0))?;
            transaction.set_fills(
                node,
                vec![Paint {
                    kind: PaintKind::Solid(*color),
                    opacity: 1.0,
                    visible: true,
                }],
            )?;
            transaction.set_source(
                node,
                Some(open_pencil_graph::SourceMetadata {
                    format: SmolStr::new(MARKDOWN_FORMAT),
                    external_id: Some(SmolStr::new(name.as_str())),
                    raw: None,
                }),
            )?;
        }
        let rows = f32::from(u16::try_from(swatches.len().div_ceil(8)).unwrap_or(u16::MAX));
        swatch_cursor += rows * 64.0 + 16.0;
        transaction.set_transform(frame, Transform::new(32.0, cursor, 896.0, swatch_cursor))?;
        cursor += swatch_cursor + 16.0;
    }
    if !typography.is_empty() {
        builder.claim_node()?;
        builder.check_depth(2)?;
        let frame = transaction.create_node(Some(root), NodeKind::Frame, "Typography")?;
        let mut type_cursor = 16.0_f32;
        for (name, payload) in typography {
            builder.check_string(name)?;
            builder.claim_node()?;
            builder.check_depth(3)?;
            let node = transaction.create_node(Some(frame), NodeKind::Text, name.as_str())?;
            let height = estimate_text_height(payload.content.as_ref(), payload.font_size, 872.0)
                .max(payload.font_size * 1.4 + 4.0);
            transaction.set_transform(node, Transform::new(12.0, type_cursor, 872.0, height))?;
            transaction.set_fills(
                node,
                vec![Paint {
                    kind: PaintKind::Solid(Color::BLACK),
                    opacity: 1.0,
                    visible: true,
                }],
            )?;
            transaction.set_text(node, payload.clone())?;
            transaction.set_source(
                node,
                Some(open_pencil_graph::SourceMetadata {
                    format: SmolStr::new(MARKDOWN_FORMAT),
                    external_id: Some(SmolStr::new(name.as_str())),
                    raw: None,
                }),
            )?;
            type_cursor += height + 12.0;
        }
        transaction.set_transform(frame, Transform::new(32.0, cursor, 896.0, type_cursor))?;
        cursor += type_cursor + 16.0;
    }
    transaction.resize(root, 960.0, cursor + 16.0)?;
    Ok(())
}

pub(crate) fn export_design_markdown_with_limits(
    document: &Document,
    limits: &IoLimits,
) -> Result<String, IoError> {
    let text = render_design_markdown(document);
    let actual = u64::try_from(text.len()).unwrap_or(u64::MAX);
    if actual > limits.max_output_bytes {
        return Err(IoError::OutputTooLarge {
            actual,
            limit: limits.max_output_bytes,
        });
    }
    Ok(text)
}

pub fn export_design_markdown(document: &Document) -> String {
    render_design_markdown(document)
}

fn find_plugin_json(document: &Document, key: &str) -> Option<Value> {
    for page in document.pages() {
        let Some(node) = document.get(*page) else {
            continue;
        };
        if let Some(DataValue::String(text)) = node.plugin_data.get(key)
            && let Ok(value) = serde_json::from_str::<Value>(text)
        {
            return Some(value);
        }
    }
    None
}

fn collect_units(document: &Document) -> BTreeMap<String, String> {
    let mut units = BTreeMap::new();
    if let Some(Value::Object(map)) = find_plugin_json(document, UNITS_KEY) {
        for (key, value) in map {
            if let Some(text) = value.as_str() {
                units.insert(key, text.to_owned());
            }
        }
    }
    units
}

fn variable_segments(name: &str) -> Vec<String> {
    name.split(['/', '.'])
        .filter(|segment| !segment.is_empty())
        .map(str::to_owned)
        .collect()
}

fn split_prefix<'a>(segments: &'a [String], prefix: &str) -> &'a [String] {
    if segments
        .first()
        .is_some_and(|first| first.eq_ignore_ascii_case(prefix))
        && segments.len() > 1
    {
        segments.get(1..).unwrap_or(segments)
    } else {
        segments
    }
}

struct VariablePlace {
    section: Section,
    path: Vec<String>,
}

fn variable_place(name: &str, variable_type: VariableType) -> Option<VariablePlace> {
    let segments = variable_segments(name);
    let first = segments.first().map(String::as_str).unwrap_or("");
    if segments.is_empty() {
        return None;
    }
    match variable_type {
        VariableType::Color => {
            let path = if first.eq_ignore_ascii_case("colors") {
                split_prefix(&segments, "colors").to_vec()
            } else {
                segments
            };
            (!path.is_empty()).then_some(VariablePlace {
                section: Section::Colors,
                path,
            })
        }
        VariableType::Float => {
            if first.eq_ignore_ascii_case("typography") || first.eq_ignore_ascii_case("colors") {
                return None;
            }
            if first.eq_ignore_ascii_case("motion") {
                let path = split_prefix(&segments, "motion").to_vec();
                return (!path.is_empty()).then_some(VariablePlace {
                    section: Section::Motion,
                    path,
                });
            }
            if first.eq_ignore_ascii_case("rounded") || first.eq_ignore_ascii_case("radii") {
                let path = segments.get(1..).unwrap_or(&[]).to_vec();
                return (!path.is_empty()).then_some(VariablePlace {
                    section: Section::Rounded,
                    path,
                });
            }
            let path = if first.eq_ignore_ascii_case("spacing") {
                segments.get(1..).unwrap_or(&[]).to_vec()
            } else {
                segments
            };
            (!path.is_empty()).then_some(VariablePlace {
                section: Section::Spacing,
                path,
            })
        }
        VariableType::String => {
            if first.eq_ignore_ascii_case("motion") {
                let path = split_prefix(&segments, "motion").to_vec();
                return (!path.is_empty()).then_some(VariablePlace {
                    section: Section::Motion,
                    path,
                });
            }
            None
        }
        VariableType::Boolean => None,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "channels are clamped to 0.0..=1.0 and rounded to 0..=255"
)]
pub(crate) fn format_color(color: Color) -> String {
    let channel = |value: f32| -> u8 {
        let clamped = f64::from(value.clamp(0.0, 1.0));
        ((clamped * 255.0).round() as u16).min(255) as u8
    };
    let r = channel(color.r);
    let g = channel(color.g);
    let b = channel(color.b);
    let a = channel(color.a);
    if a == 255 {
        format!("#{r:02X}{g:02X}{b:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    }
}

pub(crate) fn format_trimmed(value: f64) -> String {
    if !value.is_finite() {
        return String::from("0");
    }
    let rounded = (value * 10_000.0).round() / 10_000.0;
    if rounded == 0.0 {
        return String::from("0");
    }
    let mut text = format!("{rounded:.4}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    text
}

fn format_float(value: f32, section: &Section, unit: Option<&str>) -> String {
    let number = f64::from(value);
    match section {
        Section::Motion => format!("{}ms", format_trimmed(number)),
        Section::Rounded | Section::Spacing => match unit {
            Some("rem") => format!("{}rem", format_trimmed(number / 16.0)),
            Some("none") if matches!(section, Section::Spacing) => format_trimmed(number),
            _ => format!("{}px", format_trimmed(number)),
        },
        Section::Colors => format_trimmed(number),
    }
}

struct ExportEntry {
    section: &'static str,
    path: Vec<String>,
    value: Value,
}

fn insert_path(map: &mut BTreeMap<String, Value>, path: &[String], value: Value) {
    let Some((first, rest)) = path.split_first() else {
        return;
    };
    if rest.is_empty() {
        map.entry(first.clone()).or_insert(value);
        return;
    }
    let entry = map
        .entry(first.clone())
        .or_insert_with(|| Value::Object(Map::new()));
    if let Value::Object(child) = entry {
        let mut nested: BTreeMap<String, Value> = child
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        insert_path(&mut nested, rest, value);
        *child = nested.into_iter().collect();
    }
}

fn has_prefix_conflict(entries: &[ExportEntry]) -> BTreeSet<usize> {
    let mut conflicts = BTreeSet::new();
    let keys: Vec<String> = entries
        .iter()
        .map(|entry| format!("{}\0{}", entry.section, entry.path.join("/")))
        .collect();
    for (index, entry) in entries.iter().enumerate() {
        let prefix = format!("{}\0{}/", entry.section, entry.path.join("/"));
        if keys
            .iter()
            .enumerate()
            .any(|(other, key)| other != index && key.starts_with(&prefix))
        {
            conflicts.insert(index);
        }
    }
    conflicts
}

fn build_token_sections(
    document: &Document,
    units: &BTreeMap<String, String>,
) -> BTreeMap<&'static str, BTreeMap<String, Value>> {
    let mut places: BTreeMap<VariableId, VariablePlace> = BTreeMap::new();
    for (id, variable) in document.variables() {
        if let Some(place) = variable_place(variable.name.as_str(), variable.variable_type) {
            places.insert(id.clone(), place);
        }
    }
    let mut raw_entries: Vec<(VariableId, String)> = document
        .variables()
        .iter()
        .filter(|(id, _)| places.contains_key(*id))
        .map(|(id, variable)| (id.clone(), variable.name.to_string()))
        .collect();
    raw_entries.sort_by(|left, right| left.1.cmp(&right.1));
    let mut entries: Vec<ExportEntry> = Vec::new();
    for (id, _) in raw_entries {
        let Some(variable) = document.variables().get(&id) else {
            continue;
        };
        let Some(place) = places.get(&id) else {
            continue;
        };
        let collection = document.get_variable_collection(&variable.collection_id);
        let default_mode = collection
            .map(|collection| collection.default_mode.clone())
            .or_else(|| variable.values_by_mode.keys().next().cloned());
        let raw_value = default_mode
            .as_ref()
            .and_then(|mode| variable.values_by_mode.get(mode))
            .or_else(|| variable.values_by_mode.values().next());
        let value = match raw_value {
            Some(VariableValue::Alias(alias)) => {
                if let Some(target_place) = places.get(&alias.variable_id)
                    && let Some(target) = document.variables().get(&alias.variable_id)
                    && target.variable_type == variable.variable_type
                {
                    Value::String(format!(
                        "{{{}.{}}}",
                        target_place.section.name(),
                        target_place.path.join(".")
                    ))
                } else {
                    match document.resolve_variable_active(id.clone()) {
                        Ok(resolved) => {
                            format_variable_value(&resolved, &variable.name, &place.section, units)
                        }
                        Err(_) => continue,
                    }
                }
            }
            Some(value) => format_variable_value(value, &variable.name, &place.section, units),
            None => continue,
        };
        entries.push(ExportEntry {
            section: place.section.name(),
            path: place.path.clone(),
            value,
        });
    }
    let conflicts = has_prefix_conflict(&entries);
    let mut grouped: BTreeMap<&'static str, BTreeMap<String, Value>> = BTreeMap::new();
    for (index, entry) in entries.into_iter().enumerate() {
        if conflicts.contains(&index) {
            continue;
        }
        let target = grouped.entry(entry.section).or_default();
        insert_path(target, &entry.path, entry.value);
    }
    grouped
}

fn format_variable_value(
    value: &VariableValue,
    name: &str,
    section: &Section,
    units: &BTreeMap<String, String>,
) -> Value {
    match value {
        VariableValue::Color(color) => Value::String(format_color(*color)),
        VariableValue::Float(number) => {
            let unit = units.get(name).map(String::as_str);
            if matches!(section, Section::Spacing) && unit == Some("none") {
                let numeric = f64::from(*number);
                if numeric.fract() == 0.0
                    && let Ok(integer) = format!("{numeric:.0}").parse::<i64>()
                {
                    return Value::Number(integer.into());
                }
                if let Some(number) = serde_json::Number::from_f64(numeric) {
                    return Value::Number(number);
                }
            }
            Value::String(format_float(*number, section, unit))
        }
        VariableValue::String(text) => Value::String(text.to_string()),
        VariableValue::Boolean(flag) => Value::Bool(*flag),
        VariableValue::Alias(_) => Value::Null,
    }
}

fn build_typography_section(document: &Document) -> BTreeMap<String, Value> {
    struct TypographyExport {
        path: Vec<String>,
        map: Value,
    }
    let mut entries = Vec::new();
    for node in document.nodes() {
        if node.kind != NodeKind::Text {
            continue;
        }
        let name = node.name.as_str();
        let Some(rest) = name.strip_prefix(TYPOGRAPHY_PREFIX) else {
            continue;
        };
        let Some(payload) = node.text.as_deref() else {
            continue;
        };
        let path: Vec<String> = variable_segments(rest);
        if path.is_empty() {
            continue;
        }
        let mut fields = Map::new();
        fields.insert(
            String::from("fontFamily"),
            Value::String(payload.font_family.to_string()),
        );
        fields.insert(
            String::from("fontSize"),
            Value::String(format!(
                "{}px",
                format_trimmed(f64::from(payload.font_size))
            )),
        );
        fields.insert(
            String::from("fontWeight"),
            Value::Number(serde_json::Number::from(payload.font_weight)),
        );
        if let Some(line_height) = payload.line_height {
            fields.insert(
                String::from("lineHeight"),
                Value::String(format!("{}px", format_trimmed(f64::from(line_height)))),
            );
        }
        fields.insert(
            String::from("letterSpacing"),
            Value::String(format!(
                "{}px",
                format_trimmed(f64::from(payload.letter_spacing))
            )),
        );
        entries.push(TypographyExport {
            path,
            map: Value::Object(fields),
        });
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    let mut result = BTreeMap::new();
    for entry in entries {
        insert_path(&mut result, &entry.path, entry.map);
    }
    result
}

fn yaml_quote_key(key: &str) -> String {
    let plain = !key.is_empty()
        && key
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/'));
    if plain {
        key.to_owned()
    } else {
        serde_json::to_string(key).unwrap_or_else(|_| format!("\"{key}\""))
    }
}

fn yaml_scalar(value: &Value) -> String {
    match value {
        Value::Null => String::from("null"),
        Value::Bool(true) => String::from("true"),
        Value::Bool(false) => String::from("false"),
        Value::Number(number) => number.to_string(),
        Value::String(text) => yaml_string(text),
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(yaml_scalar).collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Object(map) => {
            if map.is_empty() {
                return String::from("{}");
            }
            let parts: Vec<String> = map
                .iter()
                .map(|(key, value)| format!("{}: {}", yaml_quote_key(key), yaml_scalar(value)))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    }
}

fn yaml_string(text: &str) -> String {
    let trimmed = text.trim();
    let plain = text == trimmed
        && !text.is_empty()
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | ' '))
        && !matches!(
            text.to_ascii_lowercase().as_str(),
            "true" | "false" | "null" | "yes" | "no" | "on" | "off" | "~"
        )
        && parse_plain_number(text).is_none();
    if plain {
        text.to_owned()
    } else {
        serde_json::to_string(text).unwrap_or_else(|_| format!("\"{text}\""))
    }
}

fn write_yaml_section(out: &mut String, key: &str, map: &BTreeMap<String, Value>) {
    if map.is_empty() {
        return;
    }
    out.push_str(&yaml_quote_key(key));
    out.push_str(":\n");
    write_yaml_map(out, &map.clone().into_iter().collect(), 2);
}

fn write_yaml_map(out: &mut String, map: &Map<String, Value>, indent: usize) {
    let padding = " ".repeat(indent);
    for (key, value) in map {
        match value {
            Value::Object(child) if !child.is_empty() => {
                out.push_str(&padding);
                out.push_str(&yaml_quote_key(key));
                out.push_str(":\n");
                write_yaml_map(out, child, indent.saturating_add(2));
            }
            Value::Object(_) => {
                out.push_str(&padding);
                out.push_str(&yaml_quote_key(key));
                out.push_str(": {}\n");
            }
            _ => {
                out.push_str(&padding);
                out.push_str(&yaml_quote_key(key));
                out.push_str(": ");
                out.push_str(&yaml_scalar(value));
                out.push('\n');
            }
        }
    }
}

fn write_top_level(out: &mut String, key: &str, value: &Value) {
    out.push_str(key);
    out.push_str(": ");
    out.push_str(&yaml_scalar(value));
    out.push('\n');
}

fn flatten_leaves(
    map: &BTreeMap<String, Value>,
    prefix: &mut Vec<String>,
    out: &mut Vec<(Vec<String>, Value)>,
) {
    for (key, value) in map {
        prefix.push(key.clone());
        match value {
            Value::Object(child) if !child.is_empty() => {
                let nested: BTreeMap<String, Value> = child
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect();
                flatten_leaves(&nested, prefix, out);
            }
            Value::Object(_) => out.push((prefix.clone(), Value::Object(Map::new()))),
            other => out.push((prefix.clone(), other.clone())),
        }
        prefix.pop();
    }
}

fn flatten_typography(
    map: &BTreeMap<String, Value>,
    prefix: &mut Vec<String>,
    out: &mut Vec<(Vec<String>, Map<String, Value>)>,
) {
    for (key, value) in map {
        prefix.push(key.clone());
        if let Value::Object(object) = value {
            if has_token_fields(object, &TYPOGRAPHY_FIELDS) {
                out.push((prefix.clone(), object.clone()));
            } else {
                let nested: BTreeMap<String, Value> = object
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect();
                flatten_typography(&nested, prefix, out);
            }
        }
        prefix.pop();
    }
}

fn display_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(true) => String::from("true"),
        Value::Bool(false) => String::from("false"),
        Value::Null => String::new(),
        other => yaml_scalar(other),
    }
}

fn node_text(document: &Document, id: NodeId) -> &str {
    document
        .get(id)
        .and_then(|node| node.text.as_deref())
        .map(|text| text.content.as_ref())
        .unwrap_or("")
}

fn collect_body_blocks(document: &Document) -> Vec<MarkdownBlock> {
    let mut blocks = Vec::new();
    for page in document.pages() {
        let mut stack: Vec<NodeId> = document
            .children(*page)
            .map(|children| children.iter().rev().copied().collect())
            .unwrap_or_default();
        while let Some(id) = stack.pop() {
            let Some(node) = document.get(id) else {
                continue;
            };
            if let Some(DataValue::String(text)) = node.plugin_data.get(BLOCK_KEY) {
                if let Ok(Value::Object(meta)) = serde_json::from_str::<Value>(text)
                    && let Some(kind) = meta.get("kind").and_then(Value::as_str)
                {
                    match kind {
                        "heading" => {
                            let level = meta
                                .get("level")
                                .and_then(Value::as_u64)
                                .and_then(|level| u8::try_from(level).ok())
                                .unwrap_or(1)
                                .clamp(1, 6);
                            blocks.push(MarkdownBlock::Heading {
                                level,
                                text: node_text(document, id).to_owned(),
                            });
                        }
                        "paragraph" => blocks.push(MarkdownBlock::Paragraph {
                            text: node_text(document, id).to_owned(),
                        }),
                        "quote" => blocks.push(MarkdownBlock::Quote {
                            text: node_text(document, id).to_owned(),
                        }),
                        "rule" => blocks.push(MarkdownBlock::Rule),
                        "list" => {
                            let ordered = meta
                                .get("ordered")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            let items = node
                                .children
                                .iter()
                                .map(|child| node_text(document, *child).to_owned())
                                .collect();
                            blocks.push(MarkdownBlock::List { ordered, items });
                        }
                        "table" => {
                            let headers = string_array(meta.get("headers"));
                            let rows = meta
                                .get("rows")
                                .and_then(Value::as_array)
                                .map(|rows| {
                                    rows.iter().map(|row| string_array(Some(row))).collect()
                                })
                                .unwrap_or_default();
                            blocks.push(MarkdownBlock::Table { headers, rows });
                        }
                        "code" => {
                            let language = meta
                                .get("language")
                                .and_then(Value::as_str)
                                .filter(|value| !value.is_empty())
                                .map(str::to_owned);
                            let text = node
                                .children
                                .first()
                                .map(|child| node_text(document, *child).to_owned())
                                .unwrap_or_default();
                            blocks.push(MarkdownBlock::CodeBlock { language, text });
                        }
                        _ => {}
                    }
                }
                continue;
            }
            for child in node.children.iter().rev() {
                stack.push(*child);
            }
        }
    }
    blocks
}

fn string_array(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| item.as_str().unwrap_or("").to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn component_names(document: &Document) -> Vec<String> {
    let mut names: BTreeSet<String> = BTreeSet::new();
    for node in document.nodes() {
        if matches!(node.kind, NodeKind::Component | NodeKind::ComponentSet) {
            names.insert(node.name.to_string());
        }
    }
    names.into_iter().collect()
}

fn render_design_markdown(document: &Document) -> String {
    let meta = find_plugin_json(document, META_KEY).unwrap_or(Value::Null);
    let version = meta
        .get("version")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or("alpha")
        .to_owned();
    let name = document.name().trim().to_owned();
    let name = if name.is_empty() {
        String::from("Design")
    } else {
        name
    };
    let description = meta
        .get("description")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let mut components: BTreeMap<String, Value> = meta
        .get("components")
        .and_then(Value::as_object)
        .map(|object| {
            object
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        })
        .unwrap_or_default();
    for component in component_names(document) {
        components
            .entry(component)
            .or_insert_with(|| Value::Object(Map::new()));
    }
    let units = collect_units(document);
    let mut sections = build_token_sections(document, &units);
    let typography_section = build_typography_section(document);
    let colors = sections.remove("colors").unwrap_or_default();
    let rounded = sections.remove("rounded").unwrap_or_default();
    let spacing = sections.remove("spacing").unwrap_or_default();
    let motion = sections.remove("motion").unwrap_or_default();

    let mut front = String::from("---\n");
    write_top_level(&mut front, "version", &Value::String(version));
    write_top_level(&mut front, "name", &Value::String(name.clone()));
    if let Some(description) = &description {
        write_top_level(
            &mut front,
            "description",
            &Value::String(description.clone()),
        );
    }
    write_yaml_section(&mut front, "colors", &colors);
    write_yaml_section(&mut front, "typography", &typography_section);
    write_yaml_section(&mut front, "rounded", &rounded);
    write_yaml_section(&mut front, "spacing", &spacing);
    write_yaml_section(&mut front, "motion", &motion);
    write_yaml_section(&mut front, "components", &components);
    front.push_str("---\n");

    let mut blocks: Vec<MarkdownBlock> = Vec::new();
    blocks.push(MarkdownBlock::Heading {
        level: 1,
        text: name,
    });
    blocks.extend(collect_body_blocks(document));

    let mut colors_list = Vec::new();
    let mut color_leaves = Vec::new();
    flatten_leaves(&colors, &mut Vec::new(), &mut color_leaves);
    for (path, value) in color_leaves {
        colors_list.push(format!("**{}**: {}", path.join("/"), display_value(&value)));
    }
    blocks.push(MarkdownBlock::Heading {
        level: 2,
        text: String::from("Colors"),
    });
    if !colors_list.is_empty() {
        blocks.push(MarkdownBlock::List {
            ordered: false,
            items: colors_list,
        });
    }

    let mut type_list = Vec::new();
    let mut type_entries = Vec::new();
    flatten_typography(&typography_section, &mut Vec::new(), &mut type_entries);
    type_entries.sort_by(|left, right| left.0.cmp(&right.0));
    for (path, fields) in type_entries {
        let family = fields
            .get("fontFamily")
            .and_then(Value::as_str)
            .unwrap_or("Inter");
        let size = fields
            .get("fontSize")
            .map(display_value)
            .unwrap_or_default();
        let weight = fields
            .get("fontWeight")
            .map(display_value)
            .unwrap_or_default();
        type_list.push(format!(
            "**{}**: {} {} {}",
            path.join("/"),
            family,
            size,
            weight
        ));
    }
    blocks.push(MarkdownBlock::Heading {
        level: 2,
        text: String::from("Typography"),
    });
    if !type_list.is_empty() {
        blocks.push(MarkdownBlock::List {
            ordered: false,
            items: type_list,
        });
    }

    let mut spacing_list = Vec::new();
    let mut spacing_leaves = Vec::new();
    flatten_leaves(&spacing, &mut Vec::new(), &mut spacing_leaves);
    for (path, value) in spacing_leaves {
        spacing_list.push(format!("**{}**: {}", path.join("/"), display_value(&value)));
    }
    blocks.push(MarkdownBlock::Heading {
        level: 2,
        text: String::from("Spacing"),
    });
    if !spacing_list.is_empty() {
        blocks.push(MarkdownBlock::List {
            ordered: false,
            items: spacing_list,
        });
    }

    let mut radii_list = Vec::new();
    let mut radii_leaves = Vec::new();
    flatten_leaves(&rounded, &mut Vec::new(), &mut radii_leaves);
    for (path, value) in radii_leaves {
        radii_list.push(format!("**{}**: {}", path.join("/"), display_value(&value)));
    }
    blocks.push(MarkdownBlock::Heading {
        level: 2,
        text: String::from("Radii"),
    });
    if !radii_list.is_empty() {
        blocks.push(MarkdownBlock::List {
            ordered: false,
            items: radii_list,
        });
    }

    let mut motion_list = Vec::new();
    let mut motion_leaves = Vec::new();
    flatten_leaves(&motion, &mut Vec::new(), &mut motion_leaves);
    for (path, value) in motion_leaves {
        motion_list.push(format!("**{}**: {}", path.join("/"), display_value(&value)));
    }
    blocks.push(MarkdownBlock::Heading {
        level: 2,
        text: String::from("Motion"),
    });
    if !motion_list.is_empty() {
        blocks.push(MarkdownBlock::List {
            ordered: false,
            items: motion_list,
        });
    }

    let mut component_list: Vec<String> =
        components.keys().map(|key| format!("**{key}**")).collect();
    for component in component_names(document) {
        let item = format!("**{component}**");
        if !component_list.contains(&item) {
            component_list.push(item);
        }
    }
    blocks.push(MarkdownBlock::Heading {
        level: 2,
        text: String::from("Components"),
    });
    if !component_list.is_empty() {
        blocks.push(MarkdownBlock::List {
            ordered: false,
            items: component_list,
        });
    }

    let body = render_blocks(&blocks);
    format!("{front}\n{body}\n")
}
