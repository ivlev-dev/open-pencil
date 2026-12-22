//! Strict whitelist validation of ACP elicitation form schemas and answers.
//!
//! The schema is untrusted input from the agent. Only the flat subset ACP form elicitation
//! defines is accepted; anything else fails closed with [`AcpError::InvalidSchema`].

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::error::AcpError;
use crate::question::{ElicitationContent, ElicitationValue};

/// Maximum serialized `elicitation/create` params size.
pub const MAX_ELICITATION_REQUEST_BYTES: usize = 64 * 1024;
/// Maximum serialized `accept` content size.
pub const MAX_ELICITATION_RESPONSE_BYTES: usize = 32 * 1024;
/// Maximum number of form fields.
pub const MAX_FIELDS: usize = 20;
/// Maximum options in one field.
pub const MAX_OPTIONS_PER_FIELD: usize = 50;
/// Maximum options across the whole form.
pub const MAX_TOTAL_OPTIONS: usize = 100;
/// Maximum JSON nesting depth of a form schema.
pub const MAX_SCHEMA_DEPTH: usize = 8;
/// Maximum UTF-8 bytes in a form message.
pub const MAX_MESSAGE_BYTES: usize = 4096;
/// Maximum lines in a form message.
pub const MAX_MESSAGE_LINES: usize = 32;
/// Maximum characters in a schema or option title.
pub const MAX_TITLE_CHARS: usize = 512;
/// Maximum UTF-8 bytes in a schema or option title.
pub const MAX_TITLE_BYTES: usize = 2048;
/// Maximum characters in a field label.
pub const MAX_LABEL_CHARS: usize = 256;
/// Maximum UTF-8 bytes in a field label.
pub const MAX_LABEL_BYTES: usize = 1024;
/// Maximum bytes in an enum/option value.
pub const MAX_OPTION_VALUE_BYTES: usize = 2048;
/// Maximum UTF-8 bytes in a string answer.
pub const MAX_STRING_BYTES: usize = 4096;
/// Maximum characters in a string answer.
pub const MAX_STRING_LENGTH: usize = 4096;
/// Maximum selected values in a multi-select answer.
pub const MAX_ARRAY_ITEMS: usize = 50;
/// Maximum absolute value of a number field and its bounds.
pub const MAX_NUMBER_ABS: f64 = 1e12;
/// Largest integer kept exact in JSON and JavaScript UI values.
pub const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

/// A validated elicitation form ready for static UI controls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElicitationForm {
    /// Optional flat title.
    pub title: Option<String>,
    /// Optional flat description.
    pub description: Option<String>,
    /// Whitelisted fields in schema order.
    pub fields: Vec<ElicitationField>,
}

impl ElicitationForm {
    /// Number of fields.
    #[must_use]
    pub fn field_count(&self) -> usize {
        self.fields.len()
    }

    /// Counts fields by their schema type name, for audit records.
    #[must_use]
    pub fn field_type_counts(&self) -> BTreeMap<String, usize> {
        let mut counts = BTreeMap::new();
        for field in &self.fields {
            let kind = match &field.kind {
                ElicitationFieldKind::String { .. } => "string",
                ElicitationFieldKind::Integer { .. } => "integer",
                ElicitationFieldKind::Number { .. } => "number",
                ElicitationFieldKind::Boolean { .. } => "boolean",
                ElicitationFieldKind::MultiSelect { .. } => "array",
            };
            *counts.entry(kind.to_owned()).or_insert(0) += 1;
        }
        counts
    }

    /// Whether any field looks like a secret input and must be masked/warned about.
    #[must_use]
    pub fn contains_secret_fields(&self) -> bool {
        self.fields.iter().any(|field| field.secret)
    }
}

/// One validated form field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElicitationField {
    /// Generated internal id for stable UI binding.
    pub id: String,
    /// Exact JSON property key, mapped back on submission.
    pub key: String,
    /// Display label from `title` or the property key.
    pub label: String,
    /// Optional flat description.
    pub description: Option<String>,
    /// Whether the field must be present in an `accept` answer.
    pub required: bool,
    /// Whether the field name/title looks like a password, token, or key.
    pub secret: bool,
    /// Whitelisted control kind and constraints.
    pub kind: ElicitationFieldKind,
}

/// The whitelisted kind of a form field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ElicitationFieldKind {
    /// Free text or single-select string.
    String {
        /// Minimum character length.
        min_length: usize,
        /// Effective maximum character length.
        max_length: usize,
        /// Whitelisted string format.
        format: Option<StringFormat>,
        /// Single-select choices (`enum` or `oneOf`), when present.
        options: Option<Vec<ElicitationOption>>,
        /// Validated default.
        default: Option<String>,
    },
    /// Integer within safe range.
    Integer {
        /// Inclusive minimum.
        minimum: i64,
        /// Inclusive maximum.
        maximum: i64,
        /// Validated default.
        default: Option<i64>,
    },
    /// Finite number within bounded range.
    Number {
        /// Inclusive minimum.
        minimum: f64,
        /// Inclusive maximum.
        maximum: f64,
        /// Validated default.
        default: Option<f64>,
    },
    /// Boolean toggle.
    Boolean {
        /// Validated default.
        default: Option<bool>,
    },
    /// Multi-select string choices.
    MultiSelect {
        /// Allowed string values.
        options: Vec<ElicitationOption>,
        /// Minimum selected count.
        min_items: usize,
        /// Effective maximum selected count.
        max_items: usize,
        /// Validated default.
        default: Option<Vec<String>>,
    },
}

/// A whitelisted string format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StringFormat {
    /// Email address.
    Email,
    /// URI with scheme.
    Uri,
    /// `YYYY-MM-DD` date.
    Date,
    /// RFC 3339 date-time.
    DateTime,
}

/// One enum or titled enum option.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElicitationOption {
    /// Exact value returned in the answer.
    pub value: String,
    /// Display label.
    pub title: String,
    /// Optional description.
    pub description: Option<String>,
}

/// Parses and validates an untrusted `requestedSchema` JSON value.
pub fn parse_elicitation_schema(schema: &Value) -> Result<ElicitationForm, AcpError> {
    if json_depth(schema) > MAX_SCHEMA_DEPTH {
        return Err(AcpError::InvalidSchema(format!(
            "schema nested deeper than {MAX_SCHEMA_DEPTH}"
        )));
    }
    let root = schema
        .as_object()
        .ok_or_else(|| AcpError::InvalidSchema("schema must be an object".to_owned()))?;
    check_keys(
        root,
        &[
            "type",
            "title",
            "description",
            "properties",
            "required",
            "_meta",
        ],
        "schema",
    )?;
    if let Some(value) = root.get("type") {
        let value = value
            .as_str()
            .ok_or_else(|| AcpError::InvalidSchema("schema type must be a string".to_owned()))?;
        if value != "object" {
            return Err(AcpError::InvalidSchema(
                "schema type must be `object`".to_owned(),
            ));
        }
    }
    let title = match root.get("title") {
        Some(Value::Null) | None => None,
        Some(value) => Some(parse_title(value, "schema title")?),
    };
    let description = match root.get("description") {
        Some(Value::Null) | None => None,
        Some(value) => Some(parse_description(value, "schema description")?),
    };
    let properties = root
        .get("properties")
        .and_then(Value::as_object)
        .ok_or_else(|| AcpError::InvalidSchema("schema properties must be an object".to_owned()))?;
    if properties.is_empty() {
        return Err(AcpError::InvalidSchema(
            "schema must define at least one field".to_owned(),
        ));
    }
    if properties.len() > MAX_FIELDS {
        return Err(AcpError::InvalidSchema(format!(
            "schema has more than {MAX_FIELDS} fields"
        )));
    }

    let required = parse_required(root.get("required"), properties)?;
    let mut fields = Vec::with_capacity(properties.len());
    let mut total_options = 0usize;
    for (index, (key, property)) in properties.iter().enumerate() {
        validate_property_key(key, index)?;
        let mut field = parse_property(key, property, index)?;
        field.required = required.contains(key.as_str());
        total_options = total_options
            .checked_add(field_option_count(&field))
            .ok_or_else(|| AcpError::InvalidSchema("option count overflow".to_owned()))?;
        if total_options > MAX_TOTAL_OPTIONS {
            return Err(AcpError::InvalidSchema(format!(
                "schema has more than {MAX_TOTAL_OPTIONS} options"
            )));
        }
        fields.push(field);
    }

    Ok(ElicitationForm {
        title,
        description,
        fields,
    })
}

/// Validates a user answer against the stored form schema.
pub fn validate_elicitation_content(
    form: &ElicitationForm,
    content: &ElicitationContent,
) -> Result<(), AcpError> {
    let fields: BTreeMap<&str, &ElicitationField> = form
        .fields
        .iter()
        .map(|field| (field.key.as_str(), field))
        .collect();
    for key in content.keys() {
        if !fields.contains_key(key.as_str()) {
            return Err(AcpError::InvalidElicitationResponse(
                "answer contains an unknown field".to_owned(),
            ));
        }
    }
    for field in &form.fields {
        match content.get(&field.key) {
            Some(value) => validate_field_value(field, value)?,
            None if field.required => {
                return Err(AcpError::InvalidElicitationResponse(
                    "answer is missing a required field".to_owned(),
                ));
            }
            None => {}
        }
    }
    let encoded = serde_json::to_vec(content).map_err(|error| {
        AcpError::InvalidElicitationResponse(format!("could not encode answer: {error}"))
    })?;
    if encoded.len() > MAX_ELICITATION_RESPONSE_BYTES {
        return Err(AcpError::InvalidElicitationResponse(format!(
            "answer exceeds {MAX_ELICITATION_RESPONSE_BYTES} bytes"
        )));
    }
    Ok(())
}

/// SHA-256 of the compact canonical schema JSON, as lowercase hex.
#[must_use]
pub fn schema_hash(schema: &Value) -> String {
    let canonical = canonical_json(schema);
    let encoded = serde_json::to_vec(&canonical).unwrap_or_default();
    let digest = Sha256::digest(&encoded);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn canonical_json(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(canonical_json).collect()),
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut canonical = Map::new();
            for key in keys {
                if let Some(value) = map.get(key) {
                    canonical.insert(key.clone(), canonical_json(value));
                }
            }
            Value::Object(canonical)
        }
        other => other.clone(),
    }
}

/// Validates the untrusted `message` field of an elicitation request.
pub(crate) fn validate_elicitation_message(message: &str) -> Result<(), &'static str> {
    if message.trim().is_empty() {
        return Err("message must not be empty");
    }
    if message.len() > MAX_MESSAGE_BYTES {
        return Err("message exceeds byte limit");
    }
    if message.lines().count() > MAX_MESSAGE_LINES {
        return Err("message has too many lines");
    }
    if has_disallowed_controls(message, true) {
        return Err("message contains control or bidi characters");
    }
    Ok(())
}

/// Checks whether text contains a control or bidi override character.
pub(crate) fn has_disallowed_controls(text: &str, allow_newlines: bool) -> bool {
    text.chars().any(|ch| {
        if allow_newlines && matches!(ch, '\n' | '\t') {
            return false;
        }
        ch.is_control() || is_bidi_control(ch)
    })
}

fn is_bidi_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

fn validate_text(
    value: &str,
    max_bytes: usize,
    max_chars: usize,
    max_lines: Option<usize>,
    allow_newlines: bool,
) -> Result<(), AcpError> {
    let bytes = value.len();
    let chars = value.chars().count();
    if bytes > max_bytes || chars > max_chars {
        return Err(AcpError::InvalidSchema(
            "text field exceeds length limit".to_owned(),
        ));
    }
    if let Some(lines) = max_lines
        && value.lines().count() > lines
    {
        return Err(AcpError::InvalidSchema(
            "text field has too many lines".to_owned(),
        ));
    }
    if has_disallowed_controls(value, allow_newlines) {
        return Err(AcpError::InvalidSchema(
            "text field contains control or bidi characters".to_owned(),
        ));
    }
    Ok(())
}

fn parse_title(value: &Value, what: &str) -> Result<String, AcpError> {
    let text = value
        .as_str()
        .ok_or_else(|| AcpError::InvalidSchema(format!("{what} must be a string")))?;
    if text.is_empty() {
        return Err(AcpError::InvalidSchema(format!("{what} must not be empty")));
    }
    validate_text(text, MAX_TITLE_BYTES, MAX_TITLE_CHARS, Some(1), false)?;
    Ok(text.to_owned())
}

fn parse_description(value: &Value, what: &str) -> Result<String, AcpError> {
    let text = value
        .as_str()
        .ok_or_else(|| AcpError::InvalidSchema(format!("{what} must be a string")))?;
    if text.is_empty() {
        return Err(AcpError::InvalidSchema(format!("{what} must not be empty")));
    }
    validate_text(text, MAX_TITLE_BYTES, MAX_TITLE_CHARS, Some(16), true)?;
    Ok(text.to_owned())
}

fn parse_label(value: &Value, what: &str) -> Result<String, AcpError> {
    let text = value
        .as_str()
        .ok_or_else(|| AcpError::InvalidSchema(format!("{what} must be a string")))?;
    if text.is_empty() {
        return Err(AcpError::InvalidSchema(format!("{what} must not be empty")));
    }
    validate_text(text, MAX_LABEL_BYTES, MAX_LABEL_CHARS, Some(1), false)?;
    Ok(text.to_owned())
}

fn validate_property_key(key: &str, index: usize) -> Result<(), AcpError> {
    let chars = key.chars().count();
    if chars == 0 || chars > 64 || key.trim().is_empty() {
        return Err(AcpError::InvalidSchema(format!(
            "property {index} key length is invalid"
        )));
    }
    if has_disallowed_controls(key, false) {
        return Err(AcpError::InvalidSchema(format!(
            "property {index} key contains control or bidi characters"
        )));
    }
    Ok(())
}

fn parse_required(
    value: Option<&Value>,
    properties: &Map<String, Value>,
) -> Result<BTreeSet<String>, AcpError> {
    let mut required = BTreeSet::new();
    let Some(value) = value else {
        return Ok(required);
    };
    if value.is_null() {
        return Ok(required);
    }
    let items = value
        .as_array()
        .ok_or_else(|| AcpError::InvalidSchema("required must be an array".to_owned()))?;
    if items.len() > properties.len() {
        return Err(AcpError::InvalidSchema(
            "required names more fields than exist".to_owned(),
        ));
    }
    for item in items {
        let key = item.as_str().ok_or_else(|| {
            AcpError::InvalidSchema("required entries must be strings".to_owned())
        })?;
        if !properties.contains_key(key) {
            return Err(AcpError::InvalidSchema(
                "required names an unknown property".to_owned(),
            ));
        }
        if !required.insert(key.to_owned()) {
            return Err(AcpError::InvalidSchema(
                "required contains a duplicate property".to_owned(),
            ));
        }
    }
    Ok(required)
}

fn check_keys(map: &Map<String, Value>, allowed: &[&str], what: &str) -> Result<(), AcpError> {
    for key in map.keys() {
        if key == "_meta" {
            continue;
        }
        if !allowed.contains(&key.as_str()) {
            return Err(AcpError::InvalidSchema(format!(
                "{what} contains unsupported field"
            )));
        }
    }
    Ok(())
}

fn parse_property(key: &str, value: &Value, index: usize) -> Result<ElicitationField, AcpError> {
    let object = value
        .as_object()
        .ok_or_else(|| AcpError::InvalidSchema(format!("property {index} must be an object")))?;
    let kind_name = object
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| AcpError::InvalidSchema(format!("property {index} type is missing")))?;
    let title = match object.get("title") {
        Some(Value::Null) | None => None,
        Some(value) => Some(parse_label(value, "property title")?),
    };
    let description = match object.get("description") {
        Some(Value::Null) | None => None,
        Some(value) => Some(parse_description(value, "property description")?),
    };
    let kind = match kind_name {
        "string" => parse_string_kind(object, index)?,
        "integer" => parse_integer_kind(object, index)?,
        "number" => parse_number_kind(object, index)?,
        "boolean" => parse_boolean_kind(object, index)?,
        "array" => parse_array_kind(object, index)?,
        _ => {
            return Err(AcpError::InvalidSchema(format!(
                "property {index} has an unsupported type"
            )));
        }
    };
    let label = title.unwrap_or_else(|| key.to_owned());
    let secret = looks_secret(key) || looks_secret(&label);
    Ok(ElicitationField {
        id: format!("field-{index}"),
        key: key.to_owned(),
        label,
        description,
        required: false,
        secret,
        kind,
    })
}

fn looks_secret(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "password",
        "passwd",
        "secret",
        "token",
        "api_key",
        "apikey",
        "api-key",
        "private_key",
        "privatekey",
        "credential",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn parse_string_kind(
    object: &Map<String, Value>,
    index: usize,
) -> Result<ElicitationFieldKind, AcpError> {
    check_keys(
        object,
        &[
            "type",
            "title",
            "description",
            "minLength",
            "maxLength",
            "pattern",
            "format",
            "default",
            "enum",
            "oneOf",
        ],
        "string property",
    )?;
    if object.contains_key("pattern") {
        return Err(AcpError::InvalidSchema(format!(
            "property {index} pattern is not supported"
        )));
    }
    let min_length = parse_usize_opt(object.get("minLength"), "minLength")?.unwrap_or(0);
    let declared_max =
        parse_usize_opt(object.get("maxLength"), "maxLength")?.unwrap_or(MAX_STRING_LENGTH);
    let max_length = declared_max.min(MAX_STRING_LENGTH);
    if min_length > max_length {
        return Err(AcpError::InvalidSchema(format!(
            "property {index} has minLength greater than maxLength"
        )));
    }
    let format = match object.get("format") {
        Some(Value::Null) | None => None,
        Some(Value::String(value)) => Some(parse_string_format(value)?),
        Some(_) => {
            return Err(AcpError::InvalidSchema(format!(
                "property {index} format must be a string"
            )));
        }
    };
    let enum_value = object.get("enum").filter(|value| !value.is_null());
    let one_of_value = object.get("oneOf").filter(|value| !value.is_null());
    let options = match (enum_value, one_of_value) {
        (Some(_), Some(_)) => {
            return Err(AcpError::InvalidSchema(format!(
                "property {index} cannot set both enum and oneOf"
            )));
        }
        (Some(value), None) => Some(parse_plain_enum(value, index)?),
        (None, Some(value)) => Some(parse_titled_enum(value, "oneOf", index)?),
        (None, None) => None,
    };
    let default = match object.get("default") {
        Some(Value::Null) | None => None,
        Some(Value::String(value)) => {
            validate_string_value(value, min_length, max_length, format, options.as_deref())
                .map_err(|reason| {
                    AcpError::InvalidSchema(format!("property {index} default {reason}"))
                })?;
            Some(value.clone())
        }
        Some(_) => {
            return Err(AcpError::InvalidSchema(format!(
                "property {index} default must be a string"
            )));
        }
    };
    Ok(ElicitationFieldKind::String {
        min_length,
        max_length,
        format,
        options,
        default,
    })
}

fn parse_string_format(value: &str) -> Result<StringFormat, AcpError> {
    match value {
        "email" => Ok(StringFormat::Email),
        "uri" => Ok(StringFormat::Uri),
        "date" => Ok(StringFormat::Date),
        "date-time" => Ok(StringFormat::DateTime),
        _ => Err(AcpError::InvalidSchema(
            "unsupported string format".to_owned(),
        )),
    }
}

fn parse_plain_enum(value: &Value, index: usize) -> Result<Vec<ElicitationOption>, AcpError> {
    let items = value.as_array().ok_or_else(|| {
        AcpError::InvalidSchema(format!("property {index} enum must be an array"))
    })?;
    check_option_count(items.len(), index)?;
    let mut seen = BTreeSet::new();
    let mut options = Vec::with_capacity(items.len());
    for item in items {
        let value = item
            .as_str()
            .ok_or_else(|| AcpError::InvalidSchema("enum values must be strings".to_owned()))?;
        validate_option_value(value)?;
        if !seen.insert(value.to_owned()) {
            return Err(AcpError::InvalidSchema("duplicate enum value".to_owned()));
        }
        options.push(ElicitationOption {
            value: value.to_owned(),
            title: value.to_owned(),
            description: None,
        });
    }
    Ok(options)
}

fn parse_titled_enum(
    value: &Value,
    field: &str,
    index: usize,
) -> Result<Vec<ElicitationOption>, AcpError> {
    let items = value.as_array().ok_or_else(|| {
        AcpError::InvalidSchema(format!("property {index} {field} must be an array"))
    })?;
    check_option_count(items.len(), index)?;
    let mut seen = BTreeSet::new();
    let mut options = Vec::with_capacity(items.len());
    for item in items {
        let object = item
            .as_object()
            .ok_or_else(|| AcpError::InvalidSchema(format!("{field} entries must be objects")))?;
        check_keys(object, &["const", "title", "description"], field)?;
        let value = object
            .get("const")
            .and_then(Value::as_str)
            .ok_or_else(|| AcpError::InvalidSchema(format!("{field} entry needs const")))?;
        validate_option_value(value)?;
        if !seen.insert(value.to_owned()) {
            return Err(AcpError::InvalidSchema("duplicate enum option".to_owned()));
        }
        let title = parse_title(
            object
                .get("title")
                .ok_or_else(|| AcpError::InvalidSchema("option title is missing".to_owned()))?,
            "option title",
        )?;
        let description = match object.get("description") {
            Some(Value::Null) | None => None,
            Some(value) => Some(parse_description(value, "option description")?),
        };
        options.push(ElicitationOption {
            value: value.to_owned(),
            title,
            description,
        });
    }
    Ok(options)
}

fn check_option_count(count: usize, index: usize) -> Result<(), AcpError> {
    if count == 0 || count > MAX_OPTIONS_PER_FIELD {
        return Err(AcpError::InvalidSchema(format!(
            "property {index} option count is outside 1..={MAX_OPTIONS_PER_FIELD}"
        )));
    }
    Ok(())
}

fn validate_option_value(value: &str) -> Result<(), AcpError> {
    if value.is_empty() {
        return Err(AcpError::InvalidSchema(
            "option value must not be empty".to_owned(),
        ));
    }
    if value.len() > MAX_OPTION_VALUE_BYTES {
        return Err(AcpError::InvalidSchema(
            "option value exceeds length limit".to_owned(),
        ));
    }
    if has_disallowed_controls(value, false) {
        return Err(AcpError::InvalidSchema(
            "option value contains control or bidi characters".to_owned(),
        ));
    }
    Ok(())
}

fn parse_integer_kind(
    object: &Map<String, Value>,
    index: usize,
) -> Result<ElicitationFieldKind, AcpError> {
    check_keys(
        object,
        &[
            "type",
            "title",
            "description",
            "minimum",
            "maximum",
            "default",
        ],
        "integer property",
    )?;
    let minimum =
        parse_i64_opt(object.get("minimum"), "minimum", index)?.unwrap_or(-MAX_SAFE_INTEGER);
    let maximum =
        parse_i64_opt(object.get("maximum"), "maximum", index)?.unwrap_or(MAX_SAFE_INTEGER);
    if minimum < -MAX_SAFE_INTEGER || maximum > MAX_SAFE_INTEGER || minimum > maximum {
        return Err(AcpError::InvalidSchema(format!(
            "property {index} has invalid integer bounds"
        )));
    }
    let default = match object.get("default") {
        Some(Value::Null) | None => None,
        Some(value) => {
            let number = value.as_i64().ok_or_else(|| {
                AcpError::InvalidSchema("integer default must be an integer".to_owned())
            })?;
            if number < minimum || number > maximum {
                return Err(AcpError::InvalidSchema(
                    "integer default is outside bounds".to_owned(),
                ));
            }
            Some(number)
        }
    };
    Ok(ElicitationFieldKind::Integer {
        minimum,
        maximum,
        default,
    })
}

fn parse_number_kind(
    object: &Map<String, Value>,
    index: usize,
) -> Result<ElicitationFieldKind, AcpError> {
    check_keys(
        object,
        &[
            "type",
            "title",
            "description",
            "minimum",
            "maximum",
            "default",
        ],
        "number property",
    )?;
    let minimum =
        parse_f64_opt(object.get("minimum"), "minimum", index)?.unwrap_or(-MAX_NUMBER_ABS);
    let maximum = parse_f64_opt(object.get("maximum"), "maximum", index)?.unwrap_or(MAX_NUMBER_ABS);
    if minimum.abs() > MAX_NUMBER_ABS || maximum.abs() > MAX_NUMBER_ABS || minimum > maximum {
        return Err(AcpError::InvalidSchema(format!(
            "property {index} has invalid number bounds"
        )));
    }
    let default = match object.get("default") {
        Some(Value::Null) | None => None,
        Some(value) => {
            let number = parse_f64_value(value, index)?;
            if number < minimum || number > maximum {
                return Err(AcpError::InvalidSchema(
                    "number default is outside bounds".to_owned(),
                ));
            }
            Some(number)
        }
    };
    Ok(ElicitationFieldKind::Number {
        minimum,
        maximum,
        default,
    })
}

fn parse_boolean_kind(
    object: &Map<String, Value>,
    index: usize,
) -> Result<ElicitationFieldKind, AcpError> {
    check_keys(
        object,
        &["type", "title", "description", "default"],
        "boolean property",
    )?;
    let default = match object.get("default") {
        Some(Value::Null) | None => None,
        Some(Value::Bool(value)) => Some(*value),
        Some(_) => {
            return Err(AcpError::InvalidSchema(format!(
                "property {index} default must be a boolean"
            )));
        }
    };
    Ok(ElicitationFieldKind::Boolean { default })
}

fn parse_array_kind(
    object: &Map<String, Value>,
    index: usize,
) -> Result<ElicitationFieldKind, AcpError> {
    check_keys(
        object,
        &[
            "type",
            "title",
            "description",
            "items",
            "minItems",
            "maxItems",
            "default",
        ],
        "array property",
    )?;
    let items = object
        .get("items")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            AcpError::InvalidSchema(format!("property {index} items must be an object"))
        })?;
    check_keys(items, &["type", "enum", "anyOf"], "array items")?;
    if let Some(items_type) = items.get("type")
        && items_type.as_str() != Some("string")
    {
        return Err(AcpError::InvalidSchema(format!(
            "property {index} array items must be strings"
        )));
    }
    let options = match (items.get("enum"), items.get("anyOf")) {
        (Some(_), Some(_)) => {
            return Err(AcpError::InvalidSchema(
                "array items cannot set both enum and anyOf".to_owned(),
            ));
        }
        (Some(value), None) => parse_plain_enum(value, index)?,
        (None, Some(value)) => parse_titled_enum(value, "anyOf", index)?,
        (None, None) => {
            return Err(AcpError::InvalidSchema(format!(
                "property {index} array items need enum or anyOf"
            )));
        }
    };
    let min_items = parse_usize_opt(object.get("minItems"), "minItems")?.unwrap_or(0);
    let declared_max =
        parse_usize_opt(object.get("maxItems"), "maxItems")?.unwrap_or(MAX_ARRAY_ITEMS);
    let max_items = declared_max.min(MAX_ARRAY_ITEMS);
    if min_items > max_items {
        return Err(AcpError::InvalidSchema(format!(
            "property {index} has minItems greater than maxItems"
        )));
    }
    let allowed: BTreeSet<&str> = options.iter().map(|option| option.value.as_str()).collect();
    let default = match object.get("default") {
        Some(Value::Null) | None => None,
        Some(Value::Array(items)) => {
            if items.len() < min_items || items.len() > max_items {
                return Err(AcpError::InvalidSchema(
                    "array default count is outside bounds".to_owned(),
                ));
            }
            let mut values = Vec::with_capacity(items.len());
            let mut seen = BTreeSet::new();
            for item in items {
                let value = item.as_str().ok_or_else(|| {
                    AcpError::InvalidSchema("array default must hold strings".to_owned())
                })?;
                if !allowed.contains(value) {
                    return Err(AcpError::InvalidSchema(
                        "array default contains an unknown option".to_owned(),
                    ));
                }
                if !seen.insert(value.to_owned()) {
                    return Err(AcpError::InvalidSchema(
                        "array default contains a duplicate".to_owned(),
                    ));
                }
                values.push(value.to_owned());
            }
            Some(values)
        }
        Some(_) => {
            return Err(AcpError::InvalidSchema(
                "array default must be an array".to_owned(),
            ));
        }
    };
    Ok(ElicitationFieldKind::MultiSelect {
        options,
        min_items,
        max_items,
        default,
    })
}

fn parse_usize_opt(value: Option<&Value>, what: &str) -> Result<Option<usize>, AcpError> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => {
            let number = value.as_u64().ok_or_else(|| {
                AcpError::InvalidSchema(format!("{what} must be a non-negative integer"))
            })?;
            let converted = usize::try_from(number)
                .map_err(|_| AcpError::InvalidSchema(format!("{what} is out of range")))?;
            Ok(Some(converted))
        }
    }
}

fn parse_i64_opt(value: Option<&Value>, what: &str, index: usize) -> Result<Option<i64>, AcpError> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => {
            let number = value.as_i64().ok_or_else(|| {
                AcpError::InvalidSchema(format!("property {index} {what} must be an integer"))
            })?;
            Ok(Some(number))
        }
    }
}

fn parse_f64_opt(value: Option<&Value>, what: &str, index: usize) -> Result<Option<f64>, AcpError> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => Ok(Some(parse_f64_value(value, index).map_err(|_| {
            AcpError::InvalidSchema(format!("property {index} {what} must be a finite number"))
        })?)),
    }
}

fn parse_f64_value(value: &Value, index: usize) -> Result<f64, AcpError> {
    let number = value.as_f64().ok_or_else(|| {
        AcpError::InvalidSchema(format!("property {index} value must be a number"))
    })?;
    if !number.is_finite() {
        return Err(AcpError::InvalidSchema(format!(
            "property {index} value must be finite"
        )));
    }
    Ok(number)
}

fn field_option_count(field: &ElicitationField) -> usize {
    match &field.kind {
        ElicitationFieldKind::String {
            options: Some(options),
            ..
        }
        | ElicitationFieldKind::MultiSelect { options, .. } => options.len(),
        _ => 0,
    }
}

fn validate_field_value(
    field: &ElicitationField,
    value: &ElicitationValue,
) -> Result<(), AcpError> {
    match (&field.kind, value) {
        (
            ElicitationFieldKind::String {
                min_length,
                max_length,
                format,
                options,
                ..
            },
            ElicitationValue::String(text),
        ) => validate_string_value(text, *min_length, *max_length, *format, options.as_deref()),
        (
            ElicitationFieldKind::Integer {
                minimum, maximum, ..
            },
            ElicitationValue::Integer(number),
        ) => {
            if number < minimum || number > maximum {
                Err(AcpError::InvalidElicitationResponse(
                    "integer value is outside bounds".to_owned(),
                ))
            } else {
                Ok(())
            }
        }
        (
            ElicitationFieldKind::Number {
                minimum, maximum, ..
            },
            ElicitationValue::Number(number),
        ) => {
            if !number.is_finite() || number < minimum || number > maximum {
                Err(AcpError::InvalidElicitationResponse(
                    "number value is outside bounds".to_owned(),
                ))
            } else {
                Ok(())
            }
        }
        (
            ElicitationFieldKind::Number {
                minimum, maximum, ..
            },
            ElicitationValue::Integer(number),
        ) => {
            let number = *number as f64;
            if !number.is_finite() || number < *minimum || number > *maximum {
                Err(AcpError::InvalidElicitationResponse(
                    "number value is outside bounds".to_owned(),
                ))
            } else {
                Ok(())
            }
        }
        (ElicitationFieldKind::Boolean { .. }, ElicitationValue::Boolean(_)) => Ok(()),
        (
            ElicitationFieldKind::MultiSelect {
                options,
                min_items,
                max_items,
                ..
            },
            ElicitationValue::StringArray(values),
        ) => {
            if values.len() < *min_items || values.len() > *max_items {
                return Err(AcpError::InvalidElicitationResponse(
                    "array value count is outside bounds".to_owned(),
                ));
            }
            let allowed: BTreeSet<&str> =
                options.iter().map(|option| option.value.as_str()).collect();
            let mut seen = BTreeSet::new();
            for item in values {
                if !allowed.contains(item.as_str()) {
                    return Err(AcpError::InvalidElicitationResponse(
                        "array value contains an unknown option".to_owned(),
                    ));
                }
                if !seen.insert(item.as_str()) {
                    return Err(AcpError::InvalidElicitationResponse(
                        "array value contains a duplicate option".to_owned(),
                    ));
                }
            }
            Ok(())
        }
        _ => Err(AcpError::InvalidElicitationResponse(
            "value type does not match the schema".to_owned(),
        )),
    }
}

fn validate_string_value(
    value: &str,
    min_length: usize,
    max_length: usize,
    format: Option<StringFormat>,
    options: Option<&[ElicitationOption]>,
) -> Result<(), AcpError> {
    if value.len() > MAX_STRING_BYTES {
        return Err(AcpError::InvalidElicitationResponse(
            "string value exceeds byte limit".to_owned(),
        ));
    }
    let chars = value.chars().count();
    if chars < min_length || chars > max_length {
        return Err(AcpError::InvalidElicitationResponse(
            "string value length is outside bounds".to_owned(),
        ));
    }
    if has_disallowed_controls(value, true) {
        return Err(AcpError::InvalidElicitationResponse(
            "string value contains control or bidi characters".to_owned(),
        ));
    }
    if let Some(options) = options
        && !options.iter().any(|option| option.value == value)
    {
        return Err(AcpError::InvalidElicitationResponse(
            "string value is not an offered option".to_owned(),
        ));
    }
    if let Some(format) = format
        && !matches_format(value, format)
    {
        return Err(AcpError::InvalidElicitationResponse(
            "string value does not match its format".to_owned(),
        ));
    }
    Ok(())
}

fn matches_format(value: &str, format: StringFormat) -> bool {
    match format {
        StringFormat::Email => is_email(value),
        StringFormat::Uri => is_uri(value),
        StringFormat::Date => is_date(value),
        StringFormat::DateTime => is_date_time(value),
    }
}

fn is_email(value: &str) -> bool {
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !local.contains('@')
        && !domain.contains('@')
        && !value.contains(char::is_whitespace)
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains("..")
}

fn is_uri(value: &str) -> bool {
    if value.contains(char::is_whitespace) || value.len() < 3 {
        return false;
    }
    let Some((scheme, rest)) = value.split_once(':') else {
        return false;
    };
    if rest.is_empty() || scheme.is_empty() {
        return false;
    }
    let mut chars = scheme.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'))
}

fn is_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !value.is_ascii()
        || !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit())
    {
        return false;
    }
    let Ok(year) = value[0..4].parse::<u32>() else {
        return false;
    };
    let Ok(month) = value[5..7].parse::<u32>() else {
        return false;
    };
    let Ok(day) = value[8..10].parse::<u32>() else {
        return false;
    };
    valid_date(year, month, day)
}

fn valid_date(year: u32, month: u32, day: u32) -> bool {
    let leap = (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=max_day).contains(&day)
}

fn is_date_time(value: &str) -> bool {
    let Some((date, rest)) = value.split_once(['T', 't']) else {
        return false;
    };
    if !is_date(date) {
        return false;
    }
    let (time, offset) = match rest.strip_suffix(['Z', 'z']) {
        Some(time) => (time, None),
        None => {
            let Some(pos) = rest.rfind(['+', '-']) else {
                return false;
            };
            (&rest[..pos], Some(&rest[pos..]))
        }
    };
    let (clock, fraction) = match time.split_once('.') {
        Some((clock, fraction)) => (clock, Some(fraction)),
        None => (time, None),
    };
    if clock.len() != 8
        || !clock.is_ascii()
        || clock.as_bytes()[2] != b':'
        || clock.as_bytes()[5] != b':'
        || !clock
            .as_bytes()
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 2 | 5) || byte.is_ascii_digit())
    {
        return false;
    }
    let Ok(hour) = clock[0..2].parse::<u32>() else {
        return false;
    };
    let Ok(minute) = clock[3..5].parse::<u32>() else {
        return false;
    };
    let Ok(second) = clock[6..8].parse::<u32>() else {
        return false;
    };
    if hour > 23 || minute > 59 || second > 60 {
        return false;
    }
    if let Some(fraction) = fraction
        && (fraction.is_empty() || !fraction.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return false;
    }
    if let Some(offset) = offset {
        let Some((sign, digits)) = offset.split_at_checked(1) else {
            return false;
        };
        if !matches!(sign, "+" | "-")
            || digits.len() != 5
            || !digits.is_ascii()
            || digits.as_bytes()[2] != b':'
            || !digits[0..2].bytes().all(|byte| byte.is_ascii_digit())
            || !digits[3..5].bytes().all(|byte| byte.is_ascii_digit())
        {
            return false;
        }
        let Ok(offset_hour) = digits[0..2].parse::<u32>() else {
            return false;
        };
        let Ok(offset_minute) = digits[3..5].parse::<u32>() else {
            return false;
        };
        if offset_hour > 23 || offset_minute > 59 {
            return false;
        }
    }
    true
}

fn json_depth(value: &Value) -> usize {
    match value {
        Value::Array(items) => 1 + items.iter().map(json_depth).max().unwrap_or(0),
        Value::Object(map) => 1 + map.values().map(json_depth).max().unwrap_or(0),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({
            "type": "object",
            "title": "Export options",
            "properties": {
                "format": { "type": "string", "title": "Format", "enum": ["pdf", "svg"], "default": "pdf" },
                "pages": { "type": "integer", "minimum": 1, "maximum": 20, "default": 1 },
                "scale": { "type": "number", "minimum": 0.5, "maximum": 4.0 },
                "bleed": { "type": "boolean", "default": false },
                "layers": {
                    "type": "array",
                    "items": { "anyOf": [
                        { "const": "a", "title": "Layer A" },
                        { "const": "b", "title": "Layer B" }
                    ]},
                    "minItems": 1,
                    "maxItems": 2,
                    "default": ["a"]
                }
            },
            "required": ["format"]
        })
    }

    #[test]
    fn parses_whitelisted_schema_and_validates_content() {
        let form = parse_elicitation_schema(&schema()).expect("schema parses");
        assert_eq!(form.field_count(), 5);
        assert_eq!(form.field_type_counts().get("string"), Some(&1));
        assert!(form.fields[0].required);
        assert!(!form.fields[1].required);
        let mut content = ElicitationContent::new();
        content.insert(
            "format".to_owned(),
            ElicitationValue::String("svg".to_owned()),
        );
        content.insert("pages".to_owned(), ElicitationValue::Integer(2));
        content.insert("scale".to_owned(), ElicitationValue::Number(1.5));
        content.insert("bleed".to_owned(), ElicitationValue::Boolean(true));
        content.insert(
            "layers".to_owned(),
            ElicitationValue::StringArray(vec!["a".to_owned()]),
        );
        validate_elicitation_content(&form, &content).expect("content valid");
    }

    #[test]
    fn rejects_unsupported_and_hostile_schemas() {
        for bad in [
            json!({"type":"object","properties":{"x":{"type":"object"}}}),
            json!({"type":"object","properties":{"x":{"type":"string","pattern":"a.*"}}}),
            json!({"type":"object","properties":{"x":{"type":"string","pattern":"a"}}}),
            json!({"type":"object","properties":{}}),
            json!({"type":"array","properties":{"x":{"type":"string"}}}),
            json!({"type":"object","properties":{"x":{"$ref":"#/x"}}}),
            json!({"type":"object","properties":{"x":{"type":"string","enum":["a"],"oneOf":[{"const":"b","title":"B"}]}}}),
            json!({"type":"object","properties":{"x":{"type":"integer","minimum":5,"maximum":1}}}),
            json!({"type":"object","properties":{"x":{"type":"number","minimum":1e30}}}),
            json!({"type":"object","properties":{"x":{"type":"string","minLength":5000}}}),
            json!({"type":"object","properties":{"x":{"type":"array","items":{"type":"object"}}}}),
            json!({"type":"object","properties":{"x":{"type":"string"}},"required":["x","x"]}),
            json!({"type":"object","properties":{"x":{"type":"string"}},"required":["y"]}),
            json!({"type":"object","properties":{"":"string"}}),
            json!({"type":"object","properties":{"x":{"type":"string"}},"additionalProperties":false}),
        ] {
            assert!(
                parse_elicitation_schema(&bad).is_err(),
                "schema should be rejected: {bad}"
            );
        }
    }

    #[test]
    fn rejects_invalid_content_and_secret_marking() {
        let form = parse_elicitation_schema(&schema()).expect("schema parses");
        let mut content = ElicitationContent::new();
        content.insert(
            "format".to_owned(),
            ElicitationValue::String("png".to_owned()),
        );
        assert!(validate_elicitation_content(&form, &content).is_err());
        content.insert(
            "format".to_owned(),
            ElicitationValue::String("pdf".to_owned()),
        );
        content.insert("extra".to_owned(), ElicitationValue::Boolean(true));
        assert!(validate_elicitation_content(&form, &content).is_err());

        let secret = parse_elicitation_schema(&json!({
            "type":"object",
            "properties": {"api_token": {"type":"string"}}
        }))
        .expect("secret field schema parses");
        assert!(secret.contains_secret_fields());
    }

    #[test]
    fn validates_formats() {
        assert!(is_email("a@example.com"));
        assert!(!is_email("a@example"));
        assert!(is_uri("https://example.com/x"));
        assert!(!is_uri("not a uri"));
        assert!(is_date("2024-02-29"));
        assert!(!is_date("2023-02-29"));
        assert!(is_date_time("2024-02-29T12:30:00Z"));
        assert!(is_date_time("2024-02-29T12:30:00.123+03:00"));
        assert!(!is_date_time("2024-02-29 12:30:00"));
    }
}
