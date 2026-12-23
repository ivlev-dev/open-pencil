use std::collections::{BTreeMap, BTreeSet};

use open_pencil_graph::{
    Document, ModeId, Variable, VariableCollectionId, VariableId, VariableType, VariableValue,
};
use serde_json::{Map, Value, json};

use crate::spec::design::format_color;
use crate::{IoError, IoLimits};

const EXTENSIONS_KEY: &str = "$extensions";
const OPENPENCIL_EXTENSION: &str = "openpencil";

struct CollectionPlan {
    key: String,
    name: String,
    modes: Vec<String>,
    default_mode: Option<String>,
}

struct VariablePlan {
    segments: Vec<String>,
    full_path: String,
}

pub(super) fn export(document: &Document, limits: &IoLimits) -> Result<String, IoError> {
    document.validate()?;
    let mut collections = Vec::new();
    let mut used_keys = BTreeSet::new();
    let mut collection_keys: BTreeMap<VariableCollectionId, String> = BTreeMap::new();
    for collection in document.variable_collections().values() {
        check_string(collection.name.as_str(), limits)?;
        let mut key = collection.name.to_string();
        if used_keys.contains(&key) {
            key = format!("{} {}", collection.name, collection.id);
        }
        used_keys.insert(key.clone());
        collections.push((
            collection.id.clone(),
            CollectionPlan {
                key: key.clone(),
                name: collection.name.to_string(),
                modes: collection
                    .modes
                    .iter()
                    .map(|mode| mode.name.to_string())
                    .collect(),
                default_mode: collection
                    .mode_name(&collection.default_mode)
                    .map(str::to_owned),
            },
        ));
        collection_keys.insert(collection.id.clone(), key);
    }

    let mut variable_plans: BTreeMap<VariableId, VariablePlan> = BTreeMap::new();
    let mut used_paths = BTreeSet::new();
    for collection in document.variable_collections().values() {
        let key = collection_keys
            .get(&collection.id)
            .cloned()
            .unwrap_or_default();
        for variable in document.collection_variables(&collection.id) {
            let segments = split_segments(variable.name.as_str())?;
            let mut full = String::from(&key);
            for segment in &segments {
                full.push('.');
                full.push_str(segment);
            }
            if !used_paths.insert(full.clone()) {
                return Err(IoError::InvalidDesignTokens("duplicate token path"));
            }
            variable_plans.insert(
                variable.id.clone(),
                VariablePlan {
                    segments,
                    full_path: full,
                },
            );
        }
    }

    let mut root = Map::new();
    let mut extension_collections = Map::new();
    let mut token_count = 0usize;
    for (collection_id, plan) in &collections {
        let mut tree = Map::new();
        let mut variables = document.collection_variables(collection_id);
        variables.sort_by(|left, right| left.name.cmp(&right.name));
        for variable in variables {
            token_count = token_count.saturating_add(1);
            check_count("tokens", token_count, limits.max_nodes)?;
            check_count("tokens", token_count, limits.max_records)?;
            check_string(variable.name.as_str(), limits)?;
            let plan = variable_plans
                .get(&variable.id)
                .ok_or(IoError::InvalidValue(
                    "variable is missing from the export plan",
                ))?;
            let token = build_token(document, variable, &variable_plans, limits)?;
            insert_token(&mut tree, &plan.segments, token)?;
        }
        root.insert(plan.key.clone(), Value::Object(tree));
        extension_collections.insert(
            plan.key.clone(),
            json!({
                "name": plan.name,
                "modes": plan.modes,
                "defaultMode": plan.default_mode,
            }),
        );
    }
    if !extension_collections.is_empty() {
        let mut openpencil = Map::new();
        openpencil.insert(
            String::from("collections"),
            Value::Object(extension_collections),
        );
        let mut extensions = Map::new();
        extensions.insert(
            String::from(OPENPENCIL_EXTENSION),
            Value::Object(openpencil),
        );
        root.insert(String::from(EXTENSIONS_KEY), Value::Object(extensions));
    }
    let text = serde_json::to_string_pretty(&Value::Object(root))
        .map_err(|_| IoError::InvalidDesignTokens("could not serialize design tokens"))?;
    let actual = u64::try_from(text.len()).unwrap_or(u64::MAX);
    if actual > limits.max_output_bytes {
        return Err(IoError::OutputTooLarge {
            actual,
            limit: limits.max_output_bytes,
        });
    }
    Ok(text)
}

fn split_segments(name: &str) -> Result<Vec<String>, IoError> {
    let segments: Vec<String> = name
        .split(['/', '.'])
        .filter(|segment| !segment.is_empty())
        .map(str::to_owned)
        .collect();
    if segments.is_empty() {
        return Err(IoError::InvalidDesignTokens(
            "variable has an empty token path",
        ));
    }
    Ok(segments)
}

fn check_string(value: &str, limits: &IoLimits) -> Result<(), IoError> {
    check_count("string bytes", value.len(), limits.max_string_bytes)
}

fn check_count(kind: &'static str, actual: usize, limit: usize) -> Result<(), IoError> {
    if actual > limit {
        return Err(IoError::LimitExceeded {
            kind,
            limit: u64::try_from(limit).unwrap_or(u64::MAX),
            actual: u64::try_from(actual).unwrap_or(u64::MAX),
        });
    }
    Ok(())
}

fn build_token(
    document: &Document,
    variable: &Variable,
    plans: &BTreeMap<VariableId, VariablePlan>,
    limits: &IoLimits,
) -> Result<Value, IoError> {
    let default_mode: Option<&ModeId> = document
        .get_variable_collection(&variable.collection_id)
        .map(|collection| &collection.default_mode);
    let raw_value = default_mode
        .and_then(|mode| variable.values_by_mode.get(mode))
        .or_else(|| variable.values_by_mode.values().next());
    let value = match raw_value {
        Some(VariableValue::Alias(alias)) => {
            if let Some(target) = plans.get(&alias.variable_id) {
                Value::String(format!("{{{}}}", target.full_path))
            } else {
                return Err(IoError::InvalidDesignTokens("alias target is missing"));
            }
        }
        Some(value) => {
            if let VariableValue::String(text) = value {
                check_string(text.as_str(), limits)?;
            }
            encode_value(value)?
        }
        None => return Err(IoError::InvalidDesignTokens("variable has no value")),
    };
    let mut token = Map::new();
    token.insert(
        String::from("$type"),
        Value::String(String::from(type_name(variable.variable_type))),
    );
    token.insert(String::from("$value"), value);
    if !variable.description.trim().is_empty() {
        check_string(variable.description.as_str(), limits)?;
        token.insert(
            String::from("$description"),
            Value::String(variable.description.to_string()),
        );
    }
    Ok(Value::Object(token))
}

fn type_name(variable_type: VariableType) -> &'static str {
    match variable_type {
        VariableType::Color => "color",
        VariableType::Float => "number",
        VariableType::String => "string",
        VariableType::Boolean => "boolean",
    }
}

fn encode_value(value: &VariableValue) -> Result<Value, IoError> {
    match value {
        VariableValue::Color(color) => {
            if !color.is_finite() {
                return Err(IoError::InvalidDesignTokens("color value is not finite"));
            }
            Ok(Value::String(format_color(*color)))
        }
        VariableValue::Float(number) => {
            let number = serde_json::Number::from_f64(f64::from(*number))
                .ok_or(IoError::InvalidDesignTokens("number value is not finite"))?;
            Ok(Value::Number(number))
        }
        VariableValue::String(text) => Ok(Value::String(text.to_string())),
        VariableValue::Boolean(flag) => Ok(Value::Bool(*flag)),
        VariableValue::Alias(_) => Err(IoError::InvalidDesignTokens(
            "nested alias cannot be encoded",
        )),
    }
}

fn insert_token(
    root: &mut Map<String, Value>,
    segments: &[String],
    token: Value,
) -> Result<(), IoError> {
    let Some((last, parents)) = segments.split_last() else {
        return Err(IoError::InvalidDesignTokens("token path is empty"));
    };
    let mut current = root;
    for segment in parents {
        let entry = current
            .entry(segment.clone())
            .or_insert_with(|| Value::Object(Map::new()));
        let Value::Object(object) = entry else {
            return Err(IoError::InvalidDesignTokens(
                "token path collides with a token",
            ));
        };
        if object.contains_key("$value") {
            return Err(IoError::InvalidDesignTokens(
                "token path collides with a token",
            ));
        }
        current = object;
    }
    if current.contains_key(last) {
        return Err(IoError::InvalidDesignTokens("duplicate token path"));
    }
    current.insert(last.clone(), token);
    Ok(())
}
