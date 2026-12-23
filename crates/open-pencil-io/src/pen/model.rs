use std::collections::BTreeMap;

use open_pencil_graph::{Color, VariableType, VariableValue};
use serde_json::Value;

use crate::IoError;
use crate::svg::{parse_color, to_f32};

pub(super) fn is_var_ref(value: &str) -> bool {
    value.starts_with('$') && value.len() > 1
}

pub(super) fn var_name(value: &str) -> &str {
    value.strip_prefix('$').unwrap_or(value)
}

#[derive(Debug, Clone)]
pub(super) enum Scalar {
    String(String),
    Number(f64),
    Bool(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum VarKind {
    Color,
    Number,
    String,
    Boolean,
}

impl VarKind {
    fn from_name(name: &str) -> Self {
        match name {
            "color" => Self::Color,
            "number" => Self::Number,
            "boolean" => Self::Boolean,
            _ => Self::String,
        }
    }

    pub(super) const fn variable_type(self) -> VariableType {
        match self {
            Self::Color => VariableType::Color,
            Self::Number => VariableType::Float,
            Self::String => VariableType::String,
            Self::Boolean => VariableType::Boolean,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct VariableEntry {
    value: Scalar,
    theme: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub(super) enum VariableValueDef {
    Scalar(Scalar),
    Entries(Vec<VariableEntry>),
}

#[derive(Debug, Clone)]
pub(super) struct VariableDef {
    pub(super) kind: VarKind,
    value: VariableValueDef,
}

impl VariableDef {
    pub(super) fn raw_scalar(&self, theme: &BTreeMap<String, String>) -> Option<Scalar> {
        match &self.value {
            VariableValueDef::Scalar(scalar) => Some(scalar.clone()),
            VariableValueDef::Entries(entries) => {
                let mut found = None;
                for entry in entries {
                    if entry
                        .theme
                        .iter()
                        .all(|(axis, value)| theme.get(axis) == Some(value))
                    {
                        found = Some(entry.value.clone());
                    }
                }
                found
            }
        }
    }

    pub(super) fn scalar_to_graph(&self, scalar: Option<Scalar>) -> VariableValue {
        let Some(scalar) = scalar else {
            return default_value(self.kind);
        };
        match self.kind {
            VarKind::Color => {
                let color = match scalar {
                    Scalar::String(text) => parse_color(&text).unwrap_or(Color::BLACK),
                    Scalar::Number(_) | Scalar::Bool(_) => Color::BLACK,
                };
                VariableValue::Color(color)
            }
            VarKind::Number => {
                let value = match scalar {
                    Scalar::Number(number) if number.is_finite() => number,
                    Scalar::String(text) => text
                        .trim()
                        .parse::<f64>()
                        .ok()
                        .filter(|number| number.is_finite())
                        .unwrap_or(0.0),
                    Scalar::Bool(flag) => {
                        if flag {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    Scalar::Number(_) => 0.0,
                };
                VariableValue::Float(to_f32(value))
            }
            VarKind::String => {
                let text = match scalar {
                    Scalar::String(text) => text,
                    Scalar::Number(number) => number.to_string(),
                    Scalar::Bool(flag) => flag.to_string(),
                };
                VariableValue::String(text.into())
            }
            VarKind::Boolean => {
                let flag = match scalar {
                    Scalar::Bool(flag) => flag,
                    Scalar::String(text) => text != "false",
                    Scalar::Number(number) => number != 0.0,
                };
                VariableValue::Boolean(flag)
            }
        }
    }
}

fn default_value(kind: VarKind) -> VariableValue {
    match kind {
        VarKind::Color => VariableValue::Color(Color::BLACK),
        VarKind::Number => VariableValue::Float(0.0),
        VarKind::String => VariableValue::String(Default::default()),
        VarKind::Boolean => VariableValue::Boolean(false),
    }
}

#[derive(Debug, Clone)]
pub(super) struct ThemeAxis {
    pub(super) name: String,
    pub(super) values: Vec<String>,
}

pub(super) struct ParsedRoot {
    pub(super) themes: Vec<ThemeAxis>,
    pub(super) variables: BTreeMap<String, VariableDef>,
    pub(super) children: Vec<Value>,
}

pub(super) fn parse_root(root: &Value) -> Result<ParsedRoot, IoError> {
    let object = root
        .as_object()
        .ok_or(IoError::InvalidPen("document must be a JSON object"))?;
    if let Some(version) = object.get("version")
        && !version.is_string()
    {
        return Err(IoError::InvalidPen("version must be a string"));
    }
    let themes = parse_themes(object.get("themes"))?;
    let variables = parse_variables(object.get("variables"))?;
    let children = object
        .get("children")
        .ok_or(IoError::InvalidPen("document is missing children"))?
        .as_array()
        .ok_or(IoError::InvalidPen("children must be an array"))?
        .clone();
    if children.is_empty() {
        return Err(IoError::InvalidPen("document has no layers"));
    }
    Ok(ParsedRoot {
        themes,
        variables,
        children,
    })
}

fn parse_themes(value: Option<&Value>) -> Result<Vec<ThemeAxis>, IoError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let object = value
        .as_object()
        .ok_or(IoError::InvalidPen("themes must be an object"))?;
    let mut axes = Vec::new();
    for (name, values) in object {
        let entries = values
            .as_array()
            .ok_or(IoError::InvalidPen("theme values must be an array"))?;
        let mut parsed = Vec::with_capacity(entries.len());
        for entry in entries {
            let text = entry
                .as_str()
                .ok_or(IoError::InvalidPen("theme values must be strings"))?;
            parsed.push(text.to_owned());
        }
        if !parsed.is_empty() {
            axes.push(ThemeAxis {
                name: name.clone(),
                values: parsed,
            });
        }
    }
    Ok(axes)
}

fn parse_variables(value: Option<&Value>) -> Result<BTreeMap<String, VariableDef>, IoError> {
    let Some(value) = value else {
        return Ok(BTreeMap::new());
    };
    let object = value
        .as_object()
        .ok_or(IoError::InvalidPen("variables must be an object"))?;
    let mut variables = BTreeMap::new();
    for (name, definition) in object {
        if name.is_empty() {
            return Err(IoError::InvalidPen("variable name must not be empty"));
        }
        let definition_object = definition
            .as_object()
            .ok_or(IoError::InvalidPen("variable must be an object"))?;
        let kind_name = definition_object
            .get("type")
            .and_then(Value::as_str)
            .ok_or(IoError::InvalidPen("variable is missing a string type"))?;
        let raw_value = definition_object
            .get("value")
            .ok_or(IoError::InvalidPen("variable is missing a value"))?;
        let parsed_value = parse_variable_value(raw_value)?;
        variables.insert(
            name.clone(),
            VariableDef {
                kind: VarKind::from_name(kind_name),
                value: parsed_value,
            },
        );
    }
    Ok(variables)
}

fn parse_variable_value(value: &Value) -> Result<VariableValueDef, IoError> {
    if let Some(scalar) = parse_scalar(value) {
        return Ok(VariableValueDef::Scalar(scalar));
    }
    let entries = value.as_array().ok_or(IoError::InvalidPen(
        "variable value must be a scalar or an array",
    ))?;
    let mut parsed = Vec::with_capacity(entries.len());
    for entry in entries {
        let object = entry
            .as_object()
            .ok_or(IoError::InvalidPen("variable entry must be an object"))?;
        let raw = object
            .get("value")
            .ok_or(IoError::InvalidPen("variable entry is missing a value"))?;
        let scalar = parse_scalar(raw)
            .ok_or(IoError::InvalidPen("variable entry value must be a scalar"))?;
        let theme = match object.get("theme") {
            None => BTreeMap::new(),
            Some(theme_value) => parse_string_map(theme_value, "variable theme must be an object")?,
        };
        parsed.push(VariableEntry {
            value: scalar,
            theme,
        });
    }
    Ok(VariableValueDef::Entries(parsed))
}

fn parse_scalar(value: &Value) -> Option<Scalar> {
    match value {
        Value::String(text) => Some(Scalar::String(text.clone())),
        Value::Number(number) => number
            .as_f64()
            .filter(|number| number.is_finite())
            .map(Scalar::Number),
        Value::Bool(flag) => Some(Scalar::Bool(*flag)),
        _ => None,
    }
}

pub(super) fn parse_string_map(
    value: &Value,
    error: &'static str,
) -> Result<BTreeMap<String, String>, IoError> {
    let object = value.as_object().ok_or(IoError::InvalidPen(error))?;
    let mut map = BTreeMap::new();
    for (key, entry) in object {
        let text = entry.as_str().ok_or(IoError::InvalidPen(error))?;
        map.insert(key.clone(), text.to_owned());
    }
    Ok(map)
}

pub(super) fn parse_theme_map(value: Option<&Value>) -> BTreeMap<String, String> {
    let Some(Value::Object(object)) = value else {
        return BTreeMap::new();
    };
    let mut map = BTreeMap::new();
    for (key, entry) in object {
        if let Some(text) = entry.as_str() {
            map.insert(key.clone(), text.to_owned());
        }
    }
    map
}
