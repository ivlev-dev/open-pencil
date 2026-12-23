//! Design tokens (DTCG JSON and CSS) export and import tools.

use std::collections::{BTreeMap, HashSet};

use open_pencil_graph::{
    Color, ModeId, VariableCollectionId, VariableId, VariableType, VariableValue,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::context::{BudgetHandle, read_bounded_bytes};
use crate::policy::write_atomic;
use crate::registry::{
    FileAccess, ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args,
};
use crate::tools::variables::ToolVariableType;
use crate::values::{format_color, parse_color, validate_string};
use crate::{ToolContext, ToolError};

const MAX_TOKENS: usize = 5_000;
const MAX_TOKEN_DEPTH: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TokenFormatArg {
    Dtcg,
    Css,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportDesignTokensArgs {
    pub format: Option<TokenFormatArg>,
    pub collection: Option<String>,
    #[serde(rename = "type")]
    pub variable_type: Option<ToolVariableType>,
    pub output: Option<String>,
}

#[must_use]
pub fn export_design_tokens_tool() -> ToolDef {
    ToolDef {
        info: make_info::<ExportDesignTokensArgs>(
            "export_design_tokens",
            "Export document variables as DTCG JSON or CSS custom properties, optionally writing a file.",
            ToolCategory::Token,
            ToolPolicy::mutating().with_file_access(FileAccess::Write),
            output_object(
                json!({
                    "format": {"type": "string"},
                    "token_count": {"type": "integer"},
                    "issues": {"type": "array", "items": {"type": "string"}},
                    "output": {"type": ["string", "null"]},
                    "tokens": {"type": ["object", "null"]},
                    "json": {"type": ["string", "null"]},
                    "path": {"type": ["string", "null"]}
                }),
                &["format", "token_count", "issues"],
            ),
        ),
        handler: export_design_tokens,
    }
}

fn dtcg_type_name(variable_type: VariableType) -> &'static str {
    match variable_type {
        VariableType::Color => "color",
        VariableType::Float => "number",
        VariableType::String => "string",
        VariableType::Boolean => "boolean",
    }
}

fn dtcg_value(value: &VariableValue) -> Option<Value> {
    match value {
        VariableValue::Color(color) => Some(Value::String(format_color(*color))),
        VariableValue::Float(number) => Some(json!(number)),
        VariableValue::String(text) => Some(Value::String(text.to_string())),
        VariableValue::Boolean(flag) => Some(Value::Bool(*flag)),
        VariableValue::Alias(_) => None,
    }
}

fn sanitize_css_name(name: &str) -> String {
    let mut result = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            result.push(ch.to_ascii_lowercase());
        } else {
            result.push('-');
        }
    }
    let trimmed = result.trim_matches('-');
    if trimmed.is_empty() {
        "token".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn insert_dtcg_token(
    root: &mut Map<String, Value>,
    path: &[&str],
    token: Value,
) -> Result<(), String> {
    let Some((last, parents)) = path.split_last() else {
        return Err("token path is empty".to_owned());
    };
    let mut current = root;
    for segment in parents {
        let entry = current
            .entry((*segment).to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        let Value::Object(object) = entry else {
            return Err(format!("token path collides at {segment}"));
        };
        if object.contains_key("$value") {
            return Err(format!("token path collides with token at {segment}"));
        }
        current = object;
    }
    if current.contains_key(*last) {
        return Err(format!("duplicate token path: {}", path.join(".")));
    }
    current.insert((*last).to_owned(), token);
    Ok(())
}

fn css_value(variable_type: VariableType, value: &VariableValue) -> Option<String> {
    match (variable_type, value) {
        (_, VariableValue::Color(color)) => Some(format_color(*color)),
        (_, VariableValue::Float(number)) => Some(format!("{number}")),
        (_, VariableValue::String(text)) => Some(text.to_string()),
        (_, VariableValue::Boolean(flag)) => Some(if *flag { "true" } else { "false" }.to_owned()),
        (_, VariableValue::Alias(_)) => None,
    }
}

fn export_design_tokens(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: ExportDesignTokensArgs = parse_args("export_design_tokens", arguments)?;
    let format = args.format.unwrap_or(TokenFormatArg::Dtcg);
    if let Some(collection) = &args.collection {
        validate_string("collection", collection, context.limits().max_query_bytes)?;
    }
    let limits = context.limits().clone();
    let budget = context.budget();
    let document = context.document();
    let collection_filter = args.collection.as_ref().map(|filter| filter.to_lowercase());
    let type_filter = args.variable_type.map(ToolVariableType::to_graph);
    let mut roots_order: Vec<VariableCollectionId> = Vec::new();
    for collection in document.variable_collections().values() {
        budget.charge(1)?;
        if let Some(filter) = &collection_filter
            && !collection.name.to_lowercase().contains(filter)
        {
            continue;
        }
        roots_order.push(collection.id.clone());
    }
    let mut issues = Vec::new();
    let mut token_count = 0usize;
    let mut dtcg_root = Map::new();
    let mut css_lines: Vec<String> = Vec::new();
    let mut used_collection_keys: HashSet<String> = HashSet::new();
    for collection_id in &roots_order {
        budget.charge(1)?;
        let Some(collection) = document.get_variable_collection(collection_id) else {
            continue;
        };
        let mut collection_key = collection.name.to_string();
        if used_collection_keys.contains(&collection_key) {
            collection_key = format!("{} {}", collection.name, collection.id);
        }
        used_collection_keys.insert(collection_key.clone());
        let mut collection_map = Map::new();
        for variable in document.collection_variables(collection_id) {
            budget.charge(1)?;
            if let Some(filter) = type_filter
                && variable.variable_type != filter
            {
                continue;
            }
            let value = match document.resolve_variable(variable.id.clone(), None) {
                Ok(value) => value,
                Err(error) => {
                    issues.push(format!("{}: {error}", variable.name));
                    continue;
                }
            };
            match format {
                TokenFormatArg::Dtcg => {
                    let Some(dtcg) = dtcg_value(&value) else {
                        issues.push(format!("{}: unresolved alias", variable.name));
                        continue;
                    };
                    let segments: Vec<&str> = variable
                        .name
                        .split(['/', '.'])
                        .filter(|segment| !segment.is_empty())
                        .collect();
                    if segments.is_empty() {
                        issues.push("variable has an empty token path".to_owned());
                        continue;
                    }
                    let mut token = Map::new();
                    token.insert(
                        "$type".to_owned(),
                        Value::String(dtcg_type_name(variable.variable_type).to_owned()),
                    );
                    token.insert("$value".to_owned(), dtcg);
                    if !variable.description.trim().is_empty() {
                        token.insert(
                            "$description".to_owned(),
                            Value::String(variable.description.to_string()),
                        );
                    }
                    if let Err(reason) =
                        insert_dtcg_token(&mut collection_map, &segments, Value::Object(token))
                    {
                        issues.push(format!("{}: {reason}", variable.name));
                        continue;
                    }
                    token_count += 1;
                }
                TokenFormatArg::Css => {
                    let Some(css) = css_value(variable.variable_type, &value) else {
                        issues.push(format!("{}: unresolved alias", variable.name));
                        continue;
                    };
                    let css_name = format!("--{}", sanitize_css_name(variable.name.as_str()));
                    css_lines.push(format!("  {css_name}: {css};"));
                    token_count += 1;
                }
            }
        }
        if !collection_map.is_empty() {
            dtcg_root.insert(collection_key, Value::Object(collection_map));
        }
    }
    let (output_text, tokens_value, json_value) = match format {
        TokenFormatArg::Dtcg => {
            let tokens = Value::Object(dtcg_root);
            let text = serde_json::to_string_pretty(&tokens)
                .map_err(|error| ToolError::Serialization(error.to_string()))?;
            (text.clone(), tokens, Some(text))
        }
        TokenFormatArg::Css => {
            let text = if css_lines.is_empty() {
                String::new()
            } else {
                format!(":root {{\n{}\n}}", css_lines.join("\n"))
            };
            (text.clone(), Value::Null, None)
        }
    };
    let mut written_path = None;
    if let Some(output) = &args.output {
        context.check_budget()?;
        let resolved = context.path_policy().resolve_write(output)?;
        context.check_budget()?;
        let bytes = output_text.as_bytes();
        let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if actual > limits.io_limits.max_output_bytes {
            return Err(ToolError::LimitExceeded(format!(
                "output is {actual} bytes, over the {}-byte limit",
                limits.io_limits.max_output_bytes
            )));
        }
        write_atomic(&resolved, bytes)?;
        context.check_budget()?;
        written_path = Some(resolved.display().to_string());
    }
    let output_field = match format {
        TokenFormatArg::Css => Value::String(output_text),
        TokenFormatArg::Dtcg => Value::Null,
    };
    Ok(json!({
        "format": match format { TokenFormatArg::Dtcg => "dtcg", TokenFormatArg::Css => "css" },
        "token_count": token_count,
        "issues": issues,
        "output": output_field,
        "tokens": tokens_value,
        "json": json_value,
        "path": written_path,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportDesignTokensArgs {
    pub tokens: Option<Value>,
    pub path: Option<String>,
    pub collection: Option<String>,
    pub mode: Option<String>,
}

#[derive(Debug, Clone)]
enum ParsedValue {
    Concrete(VariableValue),
    Alias(String),
}

#[derive(Debug, Clone)]
struct ParsedToken {
    path: String,
    kind: VariableType,
    value: ParsedValue,
    description: Option<String>,
}

fn parse_type_name(raw: &str) -> Option<VariableType> {
    match raw.to_ascii_lowercase().as_str() {
        "color" => Some(VariableType::Color),
        "number" | "dimension" | "fontweight" | "font-weight" | "spacing" => {
            Some(VariableType::Float)
        }
        "string" | "fontfamily" | "font-family" => Some(VariableType::String),
        "boolean" => Some(VariableType::Boolean),
        _ => None,
    }
}

fn parse_dtcg_value(value: &Value, kind: VariableType) -> Result<ParsedValue, String> {
    if let Some(text) = value.as_str() {
        let trimmed = text.trim();
        if trimmed.starts_with('{') && trimmed.ends_with('}') && trimmed.len() > 2 {
            let target = trimmed[1..trimmed.len() - 1].trim().replace('.', "/");
            if target.is_empty() {
                return Err("alias reference is empty".to_owned());
            }
            return Ok(ParsedValue::Alias(target));
        }
        return match kind {
            VariableType::Color => parse_color(trimmed)
                .map(|color| ParsedValue::Concrete(VariableValue::Color(color)))
                .map_err(|error| error.to_string()),
            VariableType::Float => {
                let number_text = trimmed
                    .strip_suffix("px")
                    .or_else(|| trimmed.strip_suffix("pt"))
                    .unwrap_or(trimmed)
                    .trim();
                let number = number_text
                    .parse::<f32>()
                    .map_err(|_| format!("invalid numeric token value: {text}"))?;
                finite_float(number)
            }
            VariableType::String => {
                Ok(ParsedValue::Concrete(VariableValue::String(trimmed.into())))
            }
            VariableType::Boolean => match trimmed {
                "true" => Ok(ParsedValue::Concrete(VariableValue::Boolean(true))),
                "false" => Ok(ParsedValue::Concrete(VariableValue::Boolean(false))),
                _ => Err(format!("invalid boolean token value: {text}")),
            },
        };
    }
    match kind {
        VariableType::Color => parse_dtcg_color(value),
        VariableType::Float => {
            let number = value
                .as_f64()
                .ok_or_else(|| "numeric token value must be a number".to_owned())?;
            if !number.is_finite() || number < f64::from(f32::MIN) || number > f64::from(f32::MAX) {
                return Err("numeric token value is outside the 32-bit float range".to_owned());
            }
            #[expect(
                clippy::cast_possible_truncation,
                reason = "the range was validated against f32 before the cast"
            )]
            finite_float(number as f32)
        }
        VariableType::String => value
            .as_str()
            .map(|text| ParsedValue::Concrete(VariableValue::String(text.into())))
            .ok_or_else(|| "string token value must be a string".to_owned()),
        VariableType::Boolean => value
            .as_bool()
            .map(|flag| ParsedValue::Concrete(VariableValue::Boolean(flag)))
            .ok_or_else(|| "boolean token value must be a boolean".to_owned()),
    }
}

fn finite_float(number: f32) -> Result<ParsedValue, String> {
    if !number.is_finite() {
        return Err("numeric token value must be finite".to_owned());
    }
    Ok(ParsedValue::Concrete(VariableValue::Float(number)))
}

fn parse_dtcg_color(value: &Value) -> Result<ParsedValue, String> {
    let Some(object) = value.as_object() else {
        return Err("color token value must be a hex string or color object".to_owned());
    };
    let Some(components) = object.get("components").and_then(Value::as_array) else {
        return Err("color object requires a components array".to_owned());
    };
    if components.len() < 3 {
        return Err("color components must contain at least 3 channels".to_owned());
    }
    let mut channels = [0.0f32; 3];
    for (index, channel) in components.iter().take(3).enumerate() {
        let raw = channel
            .as_f64()
            .ok_or_else(|| "color channel must be a number".to_owned())?;
        if !raw.is_finite() {
            return Err("color channel must be finite".to_owned());
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "channel values are within 0..=1 before the cast"
        )]
        let value = raw as f32;
        if !(0.0..=1.0).contains(&value) {
            return Err("sRGB color channels must be within 0.0..=1.0".to_owned());
        }
        channels[index] = value;
    }
    let alpha = match object.get("alpha") {
        Some(alpha) => {
            let raw = alpha
                .as_f64()
                .ok_or_else(|| "color alpha must be a number".to_owned())?;
            if !raw.is_finite() || !(0.0..=1.0).contains(&raw) {
                return Err("color alpha must be within 0.0..=1.0".to_owned());
            }
            #[expect(
                clippy::cast_possible_truncation,
                reason = "alpha is validated within 0..=1 before the cast"
            )]
            let value = raw as f32;
            value
        }
        None => 1.0,
    };
    Ok(ParsedValue::Concrete(VariableValue::Color(Color::new(
        channels[0],
        channels[1],
        channels[2],
        alpha,
    ))))
}

fn flatten_tokens(
    value: &Value,
    segments: &mut Vec<String>,
    inherited_type: Option<VariableType>,
    seen: &mut HashSet<String>,
    tokens: &mut Vec<ParsedToken>,
    issues: &mut Vec<String>,
    budget: &BudgetHandle,
) -> Result<(), ToolError> {
    budget.charge(1)?;
    if segments.len() > MAX_TOKEN_DEPTH {
        return Err(ToolError::LimitExceeded(format!(
            "design token nesting exceeds the {MAX_TOKEN_DEPTH}-level limit"
        )));
    }
    let Some(object) = value.as_object() else {
        return Ok(());
    };
    let local_type = object
        .get("$type")
        .and_then(Value::as_str)
        .and_then(|raw| {
            let parsed = parse_type_name(raw);
            if parsed.is_none() {
                issues.push(format!("unsupported $type: {raw}"));
            }
            parsed
        })
        .or(inherited_type);
    if let Some(token_value) = object.get("$value") {
        let path = segments.join("/");
        if path.is_empty() {
            issues.push("skipped token with empty path".to_owned());
            return Ok(());
        }
        if !seen.insert(path.clone()) {
            issues.push(format!("duplicate token path: {path}"));
            return Ok(());
        }
        if tokens.len() >= MAX_TOKENS {
            return Err(ToolError::LimitExceeded(format!(
                "design tokens exceed the {MAX_TOKENS}-token limit"
            )));
        }
        let kind = match local_type {
            Some(kind) => kind,
            None => infer_type(token_value),
        };
        let description = object
            .get("$description")
            .and_then(Value::as_str)
            .map(str::to_owned);
        match parse_dtcg_value(token_value, kind) {
            Ok(parsed) => tokens.push(ParsedToken {
                path,
                kind,
                value: parsed,
                description,
            }),
            Err(reason) => issues.push(format!("{path}: {reason}")),
        }
        return Ok(());
    }
    for (key, child) in object {
        if key.starts_with('$') {
            continue;
        }
        if key.is_empty() {
            issues.push("skipped empty token group name".to_owned());
            continue;
        }
        segments.push(key.clone());
        flatten_tokens(child, segments, local_type, seen, tokens, issues, budget)?;
        segments.pop();
    }
    Ok(())
}

fn infer_type(value: &Value) -> VariableType {
    match value {
        Value::Number(_) => VariableType::Float,
        Value::Bool(_) => VariableType::Boolean,
        Value::String(text) if text.trim().starts_with('#') => VariableType::Color,
        _ => VariableType::String,
    }
}

#[must_use]
pub fn import_design_tokens_tool() -> ToolDef {
    ToolDef {
        info: make_info::<ImportDesignTokensArgs>(
            "import_design_tokens",
            "Import W3C design token (DTCG) JSON from a path or inline object as variables in a collection.",
            ToolCategory::Token,
            ToolPolicy::mutating().with_file_access(FileAccess::Read),
            output_object(
                json!({
                    "collection_id": {"type": "string"},
                    "collection_name": {"type": "string"},
                    "mode_id": {"type": "string"},
                    "token_count": {"type": "integer"},
                    "created": {"type": "integer"},
                    "updated": {"type": "integer"},
                    "skipped": {"type": "integer"},
                    "issues": {"type": "array", "items": {"type": "string"}}
                }),
                &[
                    "collection_id",
                    "collection_name",
                    "mode_id",
                    "token_count",
                    "created",
                    "updated",
                    "skipped",
                    "issues",
                ],
            ),
        ),
        handler: import_design_tokens,
    }
}

fn import_design_tokens(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: ImportDesignTokensArgs = parse_args("import_design_tokens", arguments)?;
    if args.tokens.is_some() == args.path.is_some() {
        return Err(ToolError::InvalidInput(
            "import_design_tokens requires exactly one of tokens or path".to_owned(),
        ));
    }
    let collection_name = args
        .collection
        .clone()
        .unwrap_or_else(|| "Tokens".to_owned());
    validate_string(
        "collection",
        &collection_name,
        context.limits().max_name_bytes,
    )?;
    if collection_name.trim().is_empty() {
        return Err(ToolError::InvalidInput(
            "collection name must not be empty".to_owned(),
        ));
    }
    if let Some(mode) = &args.mode {
        validate_string("mode", mode, context.limits().max_name_bytes)?;
        if mode.trim().is_empty() {
            return Err(ToolError::InvalidInput(
                "mode name must not be empty".to_owned(),
            ));
        }
    }
    let input: Value = if let Some(value) = &args.tokens {
        value.clone()
    } else if let Some(path) = &args.path {
        context.check_budget()?;
        let resolved = context.path_policy().resolve_read(path)?;
        context.check_budget()?;
        let file = std::fs::File::open(&resolved)
            .map_err(|error| ToolError::io_from("open design tokens", &error))?;
        let bytes = read_bounded_bytes(
            file,
            context.limits().io_limits.max_input_bytes,
            "read design tokens",
        )?;
        context.check_budget()?;
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| ToolError::InvalidInput("design token file must be UTF-8".to_owned()))?;
        serde_json::from_str(text).map_err(|error| {
            ToolError::InvalidInput(format!("invalid design token JSON: {error}"))
        })?
    } else {
        return Err(ToolError::InvalidInput(
            "import_design_tokens requires tokens or path".to_owned(),
        ));
    };
    if !input.is_object() {
        return Err(ToolError::InvalidInput(
            "design tokens must be a JSON object".to_owned(),
        ));
    }
    let budget = context.budget();
    let mut issues = Vec::new();
    let mut tokens = Vec::new();
    let mut seen = HashSet::new();
    let mut segments = Vec::new();
    flatten_tokens(
        &input,
        &mut segments,
        None,
        &mut seen,
        &mut tokens,
        &mut issues,
        &budget,
    )?;
    if tokens.is_empty() {
        return Err(ToolError::InvalidInput(
            "no design tokens found in input".to_owned(),
        ));
    }
    let max_name_bytes = context.limits().max_name_bytes;
    let mode_name = args.mode.clone();
    let result = context.transact("Import design tokens", |tx| {
        let existing_collection = tx
            .document()
            .variable_collections()
            .values()
            .find(|collection| collection.name.as_str() == collection_name)
            .map(|collection| (collection.id.clone(), collection.default_mode.clone()));
        let (collection_id, default_mode) = match existing_collection {
            Some((id, mode)) => (id, mode),
            None => {
                let id = tx.create_variable_collection(collection_name.as_str())?;
                let mode = tx
                    .document()
                    .get_variable_collection(&id)
                    .map(|collection| collection.default_mode.clone())
                    .ok_or_else(|| {
                        ToolError::InvalidInput("created collection is missing".to_owned())
                    })?;
                (id, mode)
            }
        };
        let target_mode: ModeId = match &mode_name {
            Some(name) => {
                let collection = tx
                    .document()
                    .get_variable_collection(&collection_id)
                    .cloned()
                    .ok_or_else(|| {
                        ToolError::InvalidInput("variable collection is missing".to_owned())
                    })?;
                match collection
                    .modes
                    .iter()
                    .find(|mode| mode.name.as_str() == name.as_str())
                    .map(|mode| mode.id.clone())
                {
                    Some(mode) => mode,
                    None => tx.add_variable_mode(&collection_id, name.as_str())?,
                }
            }
            None => default_mode,
        };
        let existing: BTreeMap<String, (VariableId, VariableType)> = tx
            .document()
            .collection_variables(&collection_id)
            .into_iter()
            .map(|variable| {
                (
                    variable.name.to_string(),
                    (variable.id.clone(), variable.variable_type),
                )
            })
            .collect();
        let mut known: BTreeMap<String, (VariableId, VariableType)> = existing.clone();
        let mut created = 0usize;
        let mut updated = 0usize;
        let mut skipped = 0usize;
        let mut alias_tokens: Vec<&ParsedToken> = Vec::new();
        for token in &tokens {
            budget.charge(1)?;
            if validate_string("token", &token.path, max_name_bytes).is_err() {
                issues.push(format!("{}: token name is too long", token.path));
                skipped += 1;
                continue;
            }
            let token_id = match known.get(&token.path) {
                Some((id, kind)) => {
                    if *kind != token.kind {
                        issues.push(format!(
                            "{}: existing variable has a different type",
                            token.path
                        ));
                        skipped += 1;
                        continue;
                    }
                    updated += 1;
                    id.clone()
                }
                None => {
                    let id = tx.create_variable(&collection_id, token.path.as_str(), token.kind)?;
                    known.insert(token.path.clone(), (id.clone(), token.kind));
                    created += 1;
                    id
                }
            };
            if let Some(description) = &token.description {
                tx.set_variable_description(&token_id, description.as_str())?;
            }
            match &token.value {
                ParsedValue::Concrete(value) => {
                    tx.set_variable_value(&token_id, &target_mode, value.clone())?;
                }
                ParsedValue::Alias(_) => alias_tokens.push(token),
            }
        }
        for token in alias_tokens {
            budget.charge(1)?;
            let ParsedValue::Alias(target_path) = &token.value else {
                continue;
            };
            let Some((target_id, target_kind)) = known.get(target_path) else {
                issues.push(format!(
                    "{}: alias target not found: {target_path}",
                    token.path
                ));
                skipped += 1;
                continue;
            };
            if *target_kind != token.kind {
                issues.push(format!("{}: alias target has a different type", token.path));
                skipped += 1;
                continue;
            }
            let token_id = known
                .get(&token.path)
                .map(|(id, _)| id.clone())
                .ok_or_else(|| ToolError::InvalidInput("token is missing".to_owned()))?;
            tx.set_variable_alias(&token_id, &target_mode, target_id)?;
        }
        let variable_count = tx.document().collection_variables(&collection_id).len();
        Ok((
            collection_id,
            target_mode,
            created,
            updated,
            skipped,
            variable_count,
        ))
    })?;
    let (collection_id, mode_id, created, updated, skipped, variable_count) = result;
    Ok(json!({
        "collection_id": collection_id.as_str(),
        "collection_name": collection_name,
        "mode_id": mode_id.as_str(),
        "token_count": variable_count,
        "created": created,
        "updated": updated,
        "skipped": skipped,
        "issues": issues,
    }))
}
