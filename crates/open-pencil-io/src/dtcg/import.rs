use std::collections::{BTreeMap, BTreeSet};

use open_pencil_graph::{
    Color, Document, DocumentKind, ModeId, VariableCollectionId, VariableId, VariableType,
    VariableValue,
};
use serde_json::{Map, Value};
use smol_str::SmolStr;

use crate::svg::parse_color;
use crate::{IoError, IoLimits};

const EXTENSIONS_KEY: &str = "$extensions";
const OPENPENCIL_EXTENSION: &str = "openpencil";
const DEFAULT_COLLECTION: &str = "Tokens";

#[derive(Debug, Clone)]
struct CollectionPlan {
    name: String,
    default_mode: Option<String>,
    modes: Vec<String>,
}

#[derive(Debug, Clone)]
enum ParsedValue {
    Concrete(VariableValue),
    Alias(Vec<String>),
}

#[derive(Debug, Clone)]
struct ParsedToken {
    collection_key: String,
    variable_path: Vec<String>,
    full_path: String,
    kind: Option<VariableType>,
    value: ParsedValue,
    description: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenType {
    Color,
    Number,
    Dimension,
    FontWeight,
    FontFamily,
    String,
    Boolean,
    Typography,
    Motion,
}

struct ParseContext<'a> {
    limits: &'a IoLimits,
    tokens: Vec<ParsedToken>,
}

pub(super) fn import(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    if bytes.is_empty() {
        return Err(IoError::EmptyInput);
    }
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > limits.max_input_bytes {
        return Err(IoError::InputTooLarge {
            actual,
            limit: limits.max_input_bytes,
        });
    }
    let root: Value = serde_json::from_slice(bytes)
        .map_err(|_| IoError::InvalidDesignTokens("malformed JSON"))?;
    let object = root.as_object().ok_or(IoError::InvalidDesignTokens(
        "design tokens must be a JSON object",
    ))?;
    let plans = collection_plans(object, limits)?;
    let mut context = ParseContext {
        limits,
        tokens: Vec::new(),
    };
    for (key, value) in object {
        if key.starts_with('$') {
            continue;
        }
        check_string_bytes(key, limits)?;
        if plans.contains_key(key)
            && value
                .as_object()
                .is_some_and(|child| !child.contains_key("$value"))
        {
            if let Value::Object(child) = value {
                let inherited_type = child
                    .get("$type")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let inherited_description = child
                    .get("$description")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                for (child_key, child_value) in child {
                    if child_key.starts_with('$') {
                        continue;
                    }
                    check_string_bytes(child_key, limits)?;
                    let mut full = vec![key.clone(), child_key.clone()];
                    let mut variable = vec![child_key.clone()];
                    walk_node(
                        &mut context,
                        child_value,
                        key,
                        &mut full,
                        &mut variable,
                        inherited_type.as_deref(),
                        inherited_description.as_deref(),
                    )?;
                }
            }
        } else {
            let mut full = vec![key.clone()];
            let mut variable = vec![key.clone()];
            walk_node(
                &mut context,
                value,
                DEFAULT_COLLECTION,
                &mut full,
                &mut variable,
                None,
                None,
            )?;
        }
    }
    if context.tokens.is_empty() {
        return Err(IoError::InvalidDesignTokens("no design tokens found"));
    }
    build_document(&context, &plans)
}

fn collection_plans(
    object: &Map<String, Value>,
    limits: &IoLimits,
) -> Result<BTreeMap<String, CollectionPlan>, IoError> {
    let mut plans = BTreeMap::new();
    let Some(collections) = object
        .get(EXTENSIONS_KEY)
        .and_then(Value::as_object)
        .and_then(|extensions| extensions.get(OPENPENCIL_EXTENSION))
        .and_then(Value::as_object)
        .and_then(|openpencil| openpencil.get("collections"))
        .and_then(Value::as_object)
    else {
        return Ok(plans);
    };
    for (key, value) in collections {
        check_string_bytes(key, limits)?;
        let Some(meta) = value.as_object() else {
            continue;
        };
        let name = meta
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(key.as_str())
            .to_owned();
        check_string_bytes(&name, limits)?;
        let default_mode = meta
            .get("defaultMode")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let modes = meta
            .get("modes")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        plans.insert(
            key.clone(),
            CollectionPlan {
                name,
                default_mode,
                modes,
            },
        );
    }
    Ok(plans)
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

fn check_string_bytes(value: &str, limits: &IoLimits) -> Result<(), IoError> {
    check_limit("string bytes", value.len(), limits.max_string_bytes)
}

fn walk_node(
    context: &mut ParseContext<'_>,
    value: &Value,
    collection_key: &str,
    full_segments: &mut Vec<String>,
    variable_segments: &mut Vec<String>,
    inherited_type: Option<&str>,
    inherited_description: Option<&str>,
) -> Result<(), IoError> {
    check_limit("depth", full_segments.len(), context.limits.max_depth)?;
    let Some(object) = value.as_object() else {
        return Err(IoError::InvalidDesignTokens(
            "token group must be a JSON object",
        ));
    };
    let local_type = object
        .get("$type")
        .and_then(Value::as_str)
        .or(inherited_type);
    let local_description = object
        .get("$description")
        .and_then(Value::as_str)
        .or(inherited_description);
    if let Some(token_value) = object.get("$value") {
        parse_token(
            context,
            token_value,
            local_type,
            local_description,
            collection_key,
            full_segments,
            variable_segments,
        )?;
        return Ok(());
    }
    for (key, child) in object {
        if key.starts_with('$') {
            continue;
        }
        if key.is_empty() {
            return Err(IoError::InvalidDesignTokens("token group name is empty"));
        }
        check_string_bytes(key, context.limits)?;
        full_segments.push(key.clone());
        variable_segments.push(key.clone());
        let result = walk_node(
            context,
            child,
            collection_key,
            full_segments,
            variable_segments,
            local_type,
            local_description,
        );
        full_segments.pop();
        variable_segments.pop();
        result?;
    }
    Ok(())
}

fn parse_token(
    context: &mut ParseContext<'_>,
    token_value: &Value,
    declared_type: Option<&str>,
    description: Option<&str>,
    collection_key: &str,
    full_segments: &[String],
    variable_segments: &[String],
) -> Result<(), IoError> {
    if variable_segments.is_empty() {
        return Err(IoError::InvalidDesignTokens("token has an empty path"));
    }
    let path = variable_segments.join("/");
    check_string_bytes(&path, context.limits)?;
    if let Some(description) = description {
        check_string_bytes(description, context.limits)?;
    }
    let token_type = declared_type.map(parse_type_name).transpose()?;
    if token_type.is_none()
        && token_value.as_object().is_some_and(|object| {
            object.contains_key("fontFamily")
                || object.contains_key("fontSize")
                || object.contains_key("timingFunction")
                || object.contains_key("duration")
        })
    {
        let inferred = if token_value.as_object().is_some_and(|object| {
            object.contains_key("timingFunction") || object.contains_key("duration")
        }) {
            TokenType::Motion
        } else {
            TokenType::Typography
        };
        return parse_composite(
            context,
            token_value,
            inferred,
            description,
            collection_key,
            full_segments,
            variable_segments,
        );
    }
    if matches!(token_type, Some(TokenType::Typography | TokenType::Motion)) {
        return parse_composite(
            context,
            token_value,
            token_type.unwrap_or(TokenType::Typography),
            description,
            collection_key,
            full_segments,
            variable_segments,
        );
    }
    let kind = match token_type {
        Some(TokenType::Color) => Some(VariableType::Color),
        Some(TokenType::Number | TokenType::Dimension) => Some(VariableType::Float),
        Some(TokenType::FontWeight) => match token_value {
            Value::Number(_) => Some(VariableType::Float),
            Value::String(text) if text.trim().parse::<f32>().is_ok() => Some(VariableType::Float),
            Value::String(_) => Some(VariableType::String),
            _ => None,
        },
        Some(TokenType::FontFamily | TokenType::String) => Some(VariableType::String),
        Some(TokenType::Boolean) => Some(VariableType::Boolean),
        Some(TokenType::Typography | TokenType::Motion) | None => None,
    };
    let kind = match kind {
        Some(kind) => Some(kind),
        None => infer_kind(token_value),
    };
    let parsed = parse_value(token_value, kind, context.limits)?;
    let kind = match (kind, &parsed) {
        (Some(kind), ParsedValue::Concrete(_)) => Some(kind),
        (kind, ParsedValue::Alias(_)) => kind,
        (None, ParsedValue::Concrete(value)) => Some(value_type(value)?),
    };
    push_token(
        context,
        ParsedToken {
            collection_key: collection_key.to_owned(),
            variable_path: variable_segments.to_vec(),
            full_path: full_segments.join("."),
            kind,
            value: parsed,
            description: description.map(str::to_owned),
        },
    )
}

fn parse_composite(
    context: &mut ParseContext<'_>,
    token_value: &Value,
    token_type: TokenType,
    description: Option<&str>,
    collection_key: &str,
    full_segments: &[String],
    variable_segments: &[String],
) -> Result<(), IoError> {
    let Some(object) = token_value.as_object() else {
        return Err(IoError::InvalidDesignTokens(
            "composite token value must be an object",
        ));
    };
    if object.is_empty() {
        return Err(IoError::InvalidDesignTokens("composite token is empty"));
    }
    for (field, value) in object {
        if field.starts_with('$') {
            continue;
        }
        if field.is_empty() {
            return Err(IoError::InvalidDesignTokens(
                "composite field name is empty",
            ));
        }
        check_string_bytes(field, context.limits)?;
        let field_type = composite_field_type(token_type, field);
        let kind = match field_type {
            Some(TokenType::Color) => Some(VariableType::Color),
            Some(TokenType::Number | TokenType::Dimension) => Some(VariableType::Float),
            Some(TokenType::FontWeight) => match value {
                Value::Number(_) => Some(VariableType::Float),
                Value::String(text) if text.trim().parse::<f32>().is_ok() => {
                    Some(VariableType::Float)
                }
                Value::String(_) => Some(VariableType::String),
                _ => None,
            },
            Some(TokenType::FontFamily | TokenType::String) => Some(VariableType::String),
            Some(TokenType::Boolean) => Some(VariableType::Boolean),
            Some(TokenType::Typography | TokenType::Motion) | None => None,
        };
        let kind = match kind {
            Some(kind) => Some(kind),
            None => infer_kind(value),
        };
        let parsed = parse_value(value, kind, context.limits)?;
        let kind = match (kind, &parsed) {
            (Some(kind), ParsedValue::Concrete(_)) => Some(kind),
            (kind, ParsedValue::Alias(_)) => kind,
            (None, ParsedValue::Concrete(value)) => Some(value_type(value)?),
        };
        let mut full = full_segments.to_vec();
        full.push(field.clone());
        let mut variable = variable_segments.to_vec();
        variable.push(field.clone());
        push_token(
            context,
            ParsedToken {
                collection_key: collection_key.to_owned(),
                variable_path: variable,
                full_path: full.join("."),
                kind,
                value: parsed,
                description: description.map(str::to_owned),
            },
        )?;
    }
    Ok(())
}

fn composite_field_type(token_type: TokenType, field: &str) -> Option<TokenType> {
    match (token_type, field) {
        (TokenType::Typography, "fontFamily") => Some(TokenType::FontFamily),
        (TokenType::Typography, "fontSize" | "lineHeight" | "letterSpacing") => {
            Some(TokenType::Dimension)
        }
        (TokenType::Typography, "fontWeight") => Some(TokenType::FontWeight),
        (TokenType::Motion, "duration" | "delay") => Some(TokenType::Dimension),
        (TokenType::Motion, "timingFunction") => Some(TokenType::String),
        _ => None,
    }
}

fn push_token(context: &mut ParseContext<'_>, token: ParsedToken) -> Result<(), IoError> {
    let count = context.tokens.len().saturating_add(1);
    check_limit("tokens", count, context.limits.max_nodes)?;
    check_limit("tokens", count, context.limits.max_records)?;
    context.tokens.push(token);
    Ok(())
}

fn parse_type_name(raw: &str) -> Result<TokenType, IoError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "color" => Ok(TokenType::Color),
        "number" => Ok(TokenType::Number),
        "dimension" | "spacing" | "duration" | "lineheight" | "line-height" => {
            Ok(TokenType::Dimension)
        }
        "fontweight" | "font-weight" => Ok(TokenType::FontWeight),
        "fontfamily" | "font-family" => Ok(TokenType::FontFamily),
        "string" => Ok(TokenType::String),
        "boolean" => Ok(TokenType::Boolean),
        "typography" => Ok(TokenType::Typography),
        "motion" | "transition" => Ok(TokenType::Motion),
        _ => Err(IoError::InvalidDesignTokens("unsupported token type")),
    }
}

fn infer_kind(value: &Value) -> Option<VariableType> {
    match value {
        Value::Bool(_) => Some(VariableType::Boolean),
        Value::Number(_) => Some(VariableType::Float),
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.starts_with('{') && trimmed.ends_with('}') && trimmed.len() > 2 {
                None
            } else if trimmed.starts_with('#')
                || trimmed.starts_with("rgb(")
                || trimmed.starts_with("rgba(")
            {
                Some(VariableType::Color)
            } else {
                Some(VariableType::String)
            }
        }
        Value::Object(object) => {
            if object.contains_key("colorSpace") || object.contains_key("components") {
                Some(VariableType::Color)
            } else if object.contains_key("value") && object.contains_key("unit") {
                Some(VariableType::Float)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn parse_value(
    value: &Value,
    kind: Option<VariableType>,
    limits: &IoLimits,
) -> Result<ParsedValue, IoError> {
    if let Value::String(text) = value {
        let trimmed = text.trim();
        if trimmed.starts_with('{') && trimmed.ends_with('}') && trimmed.len() > 2 {
            let target = trimmed[1..trimmed.len() - 1].trim();
            let segments: Vec<String> = target
                .split(['.', '/'])
                .map(str::trim)
                .filter(|segment| !segment.is_empty())
                .map(str::to_owned)
                .collect();
            if segments.is_empty() {
                return Err(IoError::InvalidDesignTokens("alias reference is empty"));
            }
            return Ok(ParsedValue::Alias(segments));
        }
        check_string_bytes(text, limits)?;
    }
    let Some(kind) = kind else {
        return Err(IoError::InvalidDesignTokens(
            "token type cannot be inferred",
        ));
    };
    let concrete = match kind {
        VariableType::Color => VariableValue::Color(parse_color_value(value)?),
        VariableType::Float => VariableValue::Float(parse_float_value(value)?),
        VariableType::String => VariableValue::String(SmolStr::new(parse_string_value(value)?)),
        VariableType::Boolean => VariableValue::Boolean(value.as_bool().ok_or(
            IoError::InvalidDesignTokens("boolean token value must be a boolean"),
        )?),
    };
    Ok(ParsedValue::Concrete(concrete))
}

fn parse_string_value(value: &Value) -> Result<String, IoError> {
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Number(number) => Ok(number.to_string()),
        Value::Bool(flag) => Ok(if *flag {
            String::from("true")
        } else {
            String::from("false")
        }),
        _ => Err(IoError::InvalidDesignTokens(
            "string token value must be a scalar",
        )),
    }
}

fn parse_float_value(value: &Value) -> Result<f32, IoError> {
    match value {
        Value::Number(number) => finite_float(number.as_f64()),
        Value::String(text) => parse_dimension_text(text),
        Value::Object(object) => {
            let raw = object.get("value").ok_or(IoError::InvalidDesignTokens(
                "dimension object requires a value",
            ))?;
            let unit = object.get("unit").and_then(Value::as_str).unwrap_or("px");
            let number = match raw {
                Value::Number(number) => number.as_f64(),
                Value::String(text) => text.trim().parse::<f64>().ok(),
                _ => None,
            }
            .ok_or(IoError::InvalidDesignTokens(
                "dimension value must be numeric",
            ))?;
            let number = finite_float(Some(number))?;
            apply_unit(number, unit)
        }
        _ => Err(IoError::InvalidDesignTokens(
            "numeric token value must be a number",
        )),
    }
}

fn finite_float(value: Option<f64>) -> Result<f32, IoError> {
    let Some(value) = value else {
        return Err(IoError::InvalidDesignTokens(
            "numeric token value must be a number",
        ));
    };
    if !value.is_finite() || value < f64::from(f32::MIN) || value > f64::from(f32::MAX) {
        return Err(IoError::InvalidDesignTokens(
            "numeric token value is outside the 32-bit float range",
        ));
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the value was validated against the finite f32 range"
    )]
    let float = value as f32;
    Ok(float)
}

fn parse_dimension_text(text: &str) -> Result<f32, IoError> {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    for (suffix, unit) in [
        ("ms", "ms"),
        ("px", "px"),
        ("pt", "pt"),
        ("rem", "rem"),
        ("em", "em"),
        ("s", "s"),
    ] {
        if let Some(number) = lower.strip_suffix(suffix) {
            let value = number
                .trim()
                .parse::<f64>()
                .map_err(|_| IoError::InvalidDesignTokens("invalid dimension token value"))?;
            let value = finite_float(Some(value))?;
            return apply_unit(value, unit);
        }
    }
    lower
        .parse::<f64>()
        .ok()
        .and_then(|value| finite_float(Some(value)).ok())
        .ok_or(IoError::InvalidDesignTokens(
            "invalid dimension token value",
        ))
}

fn apply_unit(value: f32, unit: &str) -> Result<f32, IoError> {
    let scale = match unit.trim().to_ascii_lowercase().as_str() {
        "px" | "pt" | "ms" | "" | "number" | "none" => 1.0,
        "rem" | "em" => 16.0,
        "s" => 1000.0,
        _ => {
            return Err(IoError::InvalidDesignTokens(
                "unsupported dimension or duration unit",
            ));
        }
    };
    let result = value * scale;
    if result.is_finite() {
        Ok(result)
    } else {
        Err(IoError::InvalidDesignTokens(
            "dimension value is not finite",
        ))
    }
}

fn parse_color_value(value: &Value) -> Result<Color, IoError> {
    match value {
        Value::String(text) => {
            parse_color(text).ok_or(IoError::InvalidDesignTokens("invalid color token value"))
        }
        Value::Object(object) => parse_color_object(object),
        _ => Err(IoError::InvalidDesignTokens(
            "color token value must be a hex string or color object",
        )),
    }
}

fn parse_color_object(object: &Map<String, Value>) -> Result<Color, IoError> {
    let color_space = object
        .get("colorSpace")
        .and_then(Value::as_str)
        .unwrap_or("srgb");
    if !color_space.eq_ignore_ascii_case("srgb") {
        return Err(IoError::InvalidDesignTokens("unsupported color space"));
    }
    let components =
        object
            .get("components")
            .and_then(Value::as_array)
            .ok_or(IoError::InvalidDesignTokens(
                "color object requires a components array",
            ))?;
    if components.len() < 3 {
        return Err(IoError::InvalidDesignTokens(
            "color components must contain at least 3 channels",
        ));
    }
    let mut channels = [0.0f32; 4];
    for (index, component) in components.iter().take(4).enumerate() {
        let raw = component.as_f64().ok_or(IoError::InvalidDesignTokens(
            "color channel must be a number",
        ))?;
        if !raw.is_finite() || !(0.0..=1.0).contains(&raw) {
            return Err(IoError::InvalidDesignTokens(
                "sRGB color channels must be within 0.0..=1.0",
            ));
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the channel was validated within 0.0..=1.0"
        )]
        let channel = raw as f32;
        channels[index] = channel;
    }
    let alpha = match object.get("alpha") {
        Some(alpha) => {
            let raw = alpha
                .as_f64()
                .ok_or(IoError::InvalidDesignTokens("color alpha must be a number"))?;
            if !raw.is_finite() || !(0.0..=1.0).contains(&raw) {
                return Err(IoError::InvalidDesignTokens(
                    "color alpha must be within 0.0..=1.0",
                ));
            }
            #[expect(
                clippy::cast_possible_truncation,
                reason = "alpha was validated within 0.0..=1.0"
            )]
            let alpha = raw as f32;
            alpha
        }
        None if components.len() >= 4 => channels[3],
        None => 1.0,
    };
    Ok(Color::new(channels[0], channels[1], channels[2], alpha))
}

fn value_type(value: &VariableValue) -> Result<VariableType, IoError> {
    match value {
        VariableValue::Color(_) => Ok(VariableType::Color),
        VariableValue::Float(_) => Ok(VariableType::Float),
        VariableValue::String(_) => Ok(VariableType::String),
        VariableValue::Boolean(_) => Ok(VariableType::Boolean),
        VariableValue::Alias(_) => Err(IoError::InvalidDesignTokens(
            "alias cannot be a concrete value",
        )),
    }
}

struct CollectionState {
    id: VariableCollectionId,
    default_mode: ModeId,
}

struct VariableEntry {
    id: VariableId,
    collection_key: String,
    kind: VariableType,
}

fn build_document(
    context: &ParseContext<'_>,
    plans: &BTreeMap<String, CollectionPlan>,
) -> Result<Document, IoError> {
    let mut document = Document::new_named(DocumentKind::Design, "Tokens");
    let mut collection_states: BTreeMap<String, CollectionState> = BTreeMap::new();
    let mut variables: Vec<Option<VariableEntry>> =
        (0..context.tokens.len()).map(|_| None).collect();
    {
        let mut transaction = document.transaction();
        let mut required_keys: BTreeSet<String> = BTreeSet::new();
        for token in &context.tokens {
            required_keys.insert(token.collection_key.clone());
        }
        for key in &required_keys {
            let plan = plans.get(key);
            let name =
                plan.map(|plan| plan.name.as_str())
                    .unwrap_or(if key == DEFAULT_COLLECTION {
                        DEFAULT_COLLECTION
                    } else {
                        key.as_str()
                    });
            let collection = transaction.create_variable_collection(name)?;
            let default_mode = transaction
                .document()
                .get_variable_collection(&collection)
                .map(|collection| collection.default_mode.clone())
                .ok_or(IoError::InvalidValue("variable collection is missing"))?;
            if let Some(plan) = plan {
                if let Some(mode_name) = plan
                    .default_mode
                    .as_deref()
                    .filter(|mode| !mode.trim().is_empty())
                {
                    transaction.rename_variable_mode(&collection, &default_mode, mode_name)?;
                }
                let mut existing: BTreeSet<String> = BTreeSet::new();
                existing.insert(plan.default_mode.clone().unwrap_or_default());
                for mode_name in &plan.modes {
                    if mode_name.trim().is_empty() || !existing.insert(mode_name.clone()) {
                        continue;
                    }
                    transaction.add_variable_mode(&collection, mode_name.as_str())?;
                }
            }
            collection_states.insert(
                key.clone(),
                CollectionState {
                    id: collection,
                    default_mode,
                },
            );
        }
        let resolved_kinds = resolve_kinds(context)?;
        for (index, token) in context.tokens.iter().enumerate() {
            let kind = resolved_kinds[index];
            let state = collection_states
                .get(&token.collection_key)
                .ok_or(IoError::InvalidDesignTokens("collection is missing"))?;
            let name = token.variable_path.join("/");
            let variable = transaction.create_variable(&state.id, name.as_str(), kind)?;
            if let Some(description) = &token.description
                && !description.trim().is_empty()
            {
                transaction.set_variable_description(&variable, description.as_str())?;
            }
            variables[index] = Some(VariableEntry {
                id: variable,
                collection_key: token.collection_key.clone(),
                kind,
            });
        }
        for (index, token) in context.tokens.iter().enumerate() {
            let entry = variables[index]
                .as_ref()
                .ok_or(IoError::InvalidDesignTokens("variable is missing"))?;
            let state = collection_states
                .get(&entry.collection_key)
                .ok_or(IoError::InvalidDesignTokens("collection is missing"))?;
            match &token.value {
                ParsedValue::Concrete(value) => {
                    transaction.set_variable_value(
                        &entry.id,
                        &state.default_mode,
                        value.clone(),
                    )?;
                }
                ParsedValue::Alias(segments) => {
                    let target = find_alias_target(context, index, segments)?;
                    let target_entry = variables[target]
                        .as_ref()
                        .ok_or(IoError::InvalidDesignTokens("alias target is missing"))?;
                    if target_entry.kind != entry.kind {
                        return Err(IoError::InvalidDesignTokens(
                            "alias target has a different type",
                        ));
                    }
                    transaction.set_variable_alias(
                        &entry.id,
                        &state.default_mode,
                        &target_entry.id,
                    )?;
                }
            }
        }
        transaction.commit()?;
    }
    document.validate()?;
    Ok(document)
}

fn resolve_kinds(context: &ParseContext<'_>) -> Result<Vec<VariableType>, IoError> {
    let mut resolved: Vec<Option<VariableType>> = context
        .tokens
        .iter()
        .map(|token| match &token.value {
            ParsedValue::Concrete(_) => token.kind,
            ParsedValue::Alias(_) => None,
        })
        .collect();
    for index in 0..context.tokens.len() {
        let mut visiting = BTreeSet::new();
        resolve_kind_at(context, index, &mut resolved, &mut visiting)?;
    }
    let mut result = Vec::with_capacity(resolved.len());
    for kind in resolved {
        result.push(kind.ok_or(IoError::InvalidDesignTokens(
            "alias type cannot be determined",
        ))?);
    }
    Ok(result)
}

fn resolve_kind_at(
    context: &ParseContext<'_>,
    index: usize,
    resolved: &mut [Option<VariableType>],
    visiting: &mut BTreeSet<usize>,
) -> Result<VariableType, IoError> {
    if let Some(kind) = resolved.get(index).copied().flatten() {
        return Ok(kind);
    }
    if !visiting.insert(index) {
        return Err(IoError::InvalidDesignTokens("alias cycle"));
    }
    let token = context
        .tokens
        .get(index)
        .ok_or(IoError::InvalidDesignTokens("token is missing"))?;
    let kind = match (&token.value, token.kind) {
        (ParsedValue::Concrete(_), Some(kind)) | (ParsedValue::Alias(_), Some(kind)) => kind,
        (ParsedValue::Alias(segments), None) => {
            let target = find_alias_target(context, index, segments)?;
            resolve_kind_at(context, target, resolved, visiting)?
        }
        (ParsedValue::Concrete(_), None) => {
            return Err(IoError::InvalidDesignTokens(
                "token type cannot be determined",
            ));
        }
    };
    visiting.remove(&index);
    if let Some(slot) = resolved.get_mut(index) {
        *slot = Some(kind);
    }
    Ok(kind)
}

fn find_alias_target(
    context: &ParseContext<'_>,
    current: usize,
    segments: &[String],
) -> Result<usize, IoError> {
    let current_token = context
        .tokens
        .get(current)
        .ok_or(IoError::InvalidDesignTokens("token is missing"))?;
    let dotted = segments.join(".");
    let slashed = segments.join("/");
    if let Some((index, _)) = context
        .tokens
        .iter()
        .enumerate()
        .find(|(index, token)| *index != current && token.full_path == dotted)
    {
        return Ok(index);
    }
    let relative = if let Some(first) = segments.first()
        && first == &current_token.collection_key
        && segments.len() > 1
    {
        segments[1..].join("/")
    } else {
        slashed.clone()
    };
    if let Some((index, _)) = context.tokens.iter().enumerate().find(|(_, token)| {
        token.collection_key == current_token.collection_key
            && token.variable_path.join("/") == relative
    }) {
        return Ok(index);
    }
    let global: Vec<usize> = context
        .tokens
        .iter()
        .enumerate()
        .filter(|(_, token)| token.variable_path.join("/") == slashed)
        .map(|(index, _)| index)
        .collect();
    if global.len() == 1 {
        return Ok(global[0]);
    }
    Err(IoError::InvalidDesignTokens("alias target not found"))
}
