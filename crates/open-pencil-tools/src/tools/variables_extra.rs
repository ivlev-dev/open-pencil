//! Extended variable, collection, mode, and binding query tools.

use open_pencil_graph::{
    ModeId, Variable, VariableCollection, VariableCollectionId, VariableId, VariableValue,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::registry::{ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args};
use crate::tools::meta::EmptyArgs;
use crate::tools::variables::{
    collection_to_json, parse_value_for_type, variable_to_json, variable_value_to_json,
};
use crate::values::{format_node_id, parse_node_id, validate_string};
use crate::{ToolContext, ToolError};

const MAX_BATCH_VARIABLES: usize = 2_000;

fn invalid(message: impl Into<String>) -> ToolError {
    ToolError::InvalidInput(message.into())
}

fn resolve_mode_for_variable(
    collection: &VariableCollection,
    mode_id: Option<&str>,
) -> Result<ModeId, ToolError> {
    match mode_id {
        Some(mode_id) => {
            let mode = ModeId::new(mode_id);
            if !collection.contains_mode(&mode) {
                return Err(invalid(format!("mode not found in collection: {mode_id}")));
            }
            Ok(mode)
        }
        None => Ok(collection.default_mode.clone()),
    }
}

fn require_variable(
    context: &ToolContext,
    id: &str,
) -> Result<(VariableId, Variable, VariableCollection), ToolError> {
    let variable_id = VariableId::new(id);
    let variable = context
        .document()
        .get_variable(&variable_id)
        .cloned()
        .ok_or_else(|| invalid(format!("variable not found: {id}")))?;
    let collection = context
        .document()
        .get_variable_collection(&variable.collection_id)
        .cloned()
        .ok_or_else(|| invalid("variable collection is missing"))?;
    Ok((variable_id, variable, collection))
}

fn require_collection(
    context: &ToolContext,
    id: &str,
) -> Result<(VariableCollectionId, VariableCollection), ToolError> {
    let collection_id = VariableCollectionId::new(id);
    let collection = context
        .document()
        .get_variable_collection(&collection_id)
        .cloned()
        .ok_or_else(|| invalid(format!("variable collection not found: {id}")))?;
    Ok((collection_id, collection))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetVariableArgs {
    pub id: String,
    pub mode_id: Option<String>,
}

#[must_use]
pub fn get_variable_tool() -> ToolDef {
    ToolDef {
        info: make_info::<GetVariableArgs>(
            "get_variable",
            "Return one variable with its values by mode and resolved value.",
            ToolCategory::Variable,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "variable": {"type": "object"},
                    "resolved": {"type": "object"}
                }),
                &["variable", "resolved"],
            ),
        ),
        handler: get_variable,
    }
}

fn get_variable(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: GetVariableArgs = parse_args("get_variable", arguments)?;
    let (variable_id, variable, _) = require_variable(context, &args.id)?;
    let mode = args.mode_id.as_deref().map(ModeId::new);
    let resolved = context
        .document()
        .resolve_variable(variable_id, mode.as_ref())?;
    Ok(json!({
        "variable": variable_to_json(&variable),
        "resolved": variable_value_to_json(&resolved),
    }))
}

#[must_use]
pub fn list_collections_tool() -> ToolDef {
    ToolDef {
        info: make_info::<EmptyArgs>(
            "list_collections",
            "List variable collections with their mode counts and variable counts.",
            ToolCategory::Variable,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "count": {"type": "integer"},
                    "collections": {"type": "array", "items": {"type": "object"}}
                }),
                &["count", "collections"],
            ),
        ),
        handler: list_collections,
    }
}

fn list_collections(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let _: EmptyArgs = parse_args("list_collections", arguments)?;
    let document = context.document();
    let collections: Vec<Value> = document
        .variable_collections()
        .values()
        .map(|collection| {
            let mut value = collection_to_json(collection);
            if let Some(object) = value.as_object_mut() {
                object.insert(
                    "variable_count".to_owned(),
                    json!(document.collection_variables(&collection.id).len()),
                );
                object.insert(
                    "active_mode".to_owned(),
                    document
                        .active_variable_mode(&collection.id)
                        .map_or(Value::Null, |mode| json!(mode.as_str())),
                );
            }
            value
        })
        .collect();
    Ok(json!({
        "count": collections.len(),
        "collections": collections,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetCollectionArgs {
    pub id: String,
}

#[must_use]
pub fn get_collection_tool() -> ToolDef {
    ToolDef {
        info: make_info::<GetCollectionArgs>(
            "get_collection",
            "Return a variable collection with its modes, active mode, and variables.",
            ToolCategory::Variable,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "collection": {"type": "object"},
                    "variables": {"type": "array", "items": {"type": "object"}}
                }),
                &["collection", "variables"],
            ),
        ),
        handler: get_collection,
    }
}

fn get_collection(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: GetCollectionArgs = parse_args("get_collection", arguments)?;
    let (collection_id, collection) = require_collection(context, &args.id)?;
    let document = context.document();
    let variables: Vec<Value> = document
        .collection_variables(&collection_id)
        .into_iter()
        .map(variable_to_json)
        .collect();
    let mut collection_value = collection_to_json(&collection);
    if let Some(object) = collection_value.as_object_mut() {
        object.insert(
            "active_mode".to_owned(),
            document
                .active_variable_mode(&collection_id)
                .map_or(Value::Null, |mode| json!(mode.as_str())),
        );
    }
    Ok(json!({
        "collection": collection_value,
        "variables": variables,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetVariableModesArgs {
    pub collection_id: Option<String>,
    pub node_id: Option<String>,
}

#[must_use]
pub fn get_variable_modes_tool() -> ToolDef {
    ToolDef {
        info: make_info::<GetVariableModesArgs>(
            "get_variable_modes",
            "Return collection modes, default and active modes, and optional node-level mode overrides.",
            ToolCategory::Variable,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "collections": {"type": "array", "items": {"type": "object"}},
                    "node_id": {"type": ["string", "null"]},
                    "node_modes": {"type": "object"}
                }),
                &["collections", "node_id", "node_modes"],
            ),
        ),
        handler: get_variable_modes,
    }
}

fn get_variable_modes(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: GetVariableModesArgs = parse_args("get_variable_modes", arguments)?;
    let document = context.document();
    let mut node_modes = Map::new();
    let node_id = match &args.node_id {
        Some(raw) => {
            let node = parse_node_id(document, raw)?;
            if let Some(node) = document.get(node) {
                for (collection, mode) in &node.variable_modes {
                    node_modes.insert(
                        collection.as_str().to_owned(),
                        Value::String(mode.as_str().to_owned()),
                    );
                }
            }
            Some(format_node_id(node))
        }
        None => None,
    };
    let collections: Vec<Value> = if let Some(raw) = &args.collection_id {
        let (_, collection) = require_collection(context, raw)?;
        let document = context.document();
        vec![collection_modes_json(&collection, document)]
    } else {
        document
            .variable_collections()
            .values()
            .map(|collection| collection_modes_json(collection, document))
            .collect()
    };
    Ok(json!({
        "collections": collections,
        "node_id": node_id,
        "node_modes": node_modes,
    }))
}

fn collection_modes_json(
    collection: &VariableCollection,
    document: &open_pencil_graph::Document,
) -> Value {
    json!({
        "collection_id": collection.id.as_str(),
        "name": collection.name.as_str(),
        "default_mode": collection.default_mode.as_str(),
        "active_mode": document.active_variable_mode(&collection.id).map(ModeId::as_str),
        "modes": collection.modes.iter().map(|mode| json!({
            "id": mode.id.as_str(),
            "name": mode.name.as_str(),
        })).collect::<Vec<_>>(),
    })
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetVariableModeArgs {
    pub collection_id: String,
    pub mode_id: Option<String>,
}

#[must_use]
pub fn set_variable_mode_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetVariableModeArgs>(
            "set_variable_mode",
            "Set or clear the document-level active mode for a variable collection.",
            ToolCategory::Variable,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "collection_id": {"type": "string"},
                    "active_mode": {"type": ["string", "null"]}
                }),
                &["collection_id", "active_mode"],
            ),
        ),
        handler: set_variable_mode,
    }
}

fn set_variable_mode(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetVariableModeArgs = parse_args("set_variable_mode", arguments)?;
    let (collection_id, collection) = require_collection(context, &args.collection_id)?;
    let mode = match &args.mode_id {
        Some(raw) => {
            let mode = ModeId::new(raw.as_str());
            if !collection.contains_mode(&mode) {
                return Err(invalid(format!("mode not found in collection: {raw}")));
            }
            Some(mode)
        }
        None => None,
    };
    context.transact("Set variable mode", |tx| {
        tx.set_active_variable_mode(&collection_id, mode.as_ref())?;
        Ok(())
    })?;
    Ok(json!({
        "collection_id": args.collection_id,
        "active_mode": args.mode_id,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetVariableValueItem {
    pub id: String,
    pub mode_id: Option<String>,
    pub value: Value,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetVariablesArgs {
    pub variables: Vec<SetVariableValueItem>,
}

#[must_use]
pub fn set_variables_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetVariablesArgs>(
            "set_variables",
            "Set values for multiple variables atomically in one transaction.",
            ToolCategory::Variable,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "updated": {"type": "integer"},
                    "ids": {"type": "array", "items": {"type": "string"}}
                }),
                &["updated", "ids"],
            ),
        ),
        handler: set_variables,
    }
}

fn set_variables(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetVariablesArgs = parse_args("set_variables", arguments)?;
    if args.variables.is_empty() {
        return Err(invalid("set_variables requires at least one variable"));
    }
    if args.variables.len() > MAX_BATCH_VARIABLES {
        return Err(ToolError::LimitExceeded(format!(
            "set_variables exceeds the {MAX_BATCH_VARIABLES}-variable limit"
        )));
    }
    let mut prepared = Vec::with_capacity(args.variables.len());
    for item in &args.variables {
        let (id, variable, collection) = require_variable(context, &item.id)?;
        let mode = resolve_mode_for_variable(&collection, item.mode_id.as_deref())?;
        let value: VariableValue = parse_value_for_type(variable.variable_type, &item.value)?;
        prepared.push((id, mode, value));
    }
    context.transact("Set variables", |tx| {
        for (id, mode, value) in &prepared {
            tx.set_variable_value(id, mode, value.clone())?;
        }
        Ok(())
    })?;
    Ok(json!({
        "updated": prepared.len(),
        "ids": args.variables.iter().map(|item| item.id.clone()).collect::<Vec<_>>(),
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetBindingsArgs {
    pub node_id: Option<String>,
    pub variable_id: Option<String>,
    pub limit: Option<usize>,
}

#[must_use]
pub fn get_bindings_tool() -> ToolDef {
    ToolDef {
        info: make_info::<GetBindingsArgs>(
            "get_bindings",
            "List node variable bindings with resolved values, optionally filtered by node or variable.",
            ToolCategory::Variable,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "count": {"type": "integer"},
                    "total": {"type": "integer"},
                    "truncated": {"type": "boolean"},
                    "bindings": {"type": "array", "items": {"type": "object"}}
                }),
                &["count", "total", "truncated", "bindings"],
            ),
        ),
        handler: get_bindings,
    }
}

fn get_bindings(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: GetBindingsArgs = parse_args("get_bindings", arguments)?;
    let max_results = context.limits().max_find_results.max(1);
    let limit = args.limit.unwrap_or(200).clamp(1, max_results);
    let document = context.document();
    let node_filter = match &args.node_id {
        Some(raw) => Some(parse_node_id(document, raw)?),
        None => None,
    };
    let variable_filter = args.variable_id.as_deref();
    let mut total = 0usize;
    let mut bindings = Vec::new();
    for node in document.nodes() {
        if let Some(filter) = node_filter
            && node.id != filter
        {
            continue;
        }
        for (key, variable_id) in &node.bound_variables {
            if let Some(filter) = variable_filter
                && variable_id.as_str() != filter
            {
                continue;
            }
            total += 1;
            if bindings.len() >= limit {
                continue;
            }
            let variable = document.get_variable(variable_id);
            let resolved = match document.resolve_variable_for_node(variable_id.clone(), node.id) {
                Ok(value) => variable_value_to_json(&value),
                Err(error) => json!({"kind": "error", "message": error.to_string()}),
            };
            bindings.push(json!({
                "node_id": format_node_id(node.id),
                "node_name": node.name.as_str(),
                "key": key.as_str(),
                "variable_id": variable_id.as_str(),
                "variable_name": variable.map(|variable| variable.name.as_str()),
                "variable_type": variable.map(|variable| json!(variable.variable_type)),
                "resolved": resolved,
            }));
        }
    }
    Ok(json!({
        "count": bindings.len(),
        "total": total,
        "truncated": total > bindings.len(),
        "bindings": bindings,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetNodeVariableModeArgs {
    pub node_id: String,
    pub collection_id: String,
    pub mode_id: Option<String>,
}

#[must_use]
pub fn set_node_variable_mode_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetNodeVariableModeArgs>(
            "set_node_variable_mode",
            "Set or clear a node's mode override for a variable collection.",
            ToolCategory::Variable,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "node_id": {"type": "string"},
                    "collection_id": {"type": "string"},
                    "mode_id": {"type": ["string", "null"]}
                }),
                &["node_id", "collection_id", "mode_id"],
            ),
        ),
        handler: set_node_variable_mode,
    }
}

fn set_node_variable_mode(
    context: &mut ToolContext,
    arguments: &Value,
) -> Result<Value, ToolError> {
    let args: SetNodeVariableModeArgs = parse_args("set_node_variable_mode", arguments)?;
    let node = parse_node_id(context.document(), &args.node_id)?;
    let (collection_id, collection) = require_collection(context, &args.collection_id)?;
    let mode = match &args.mode_id {
        Some(raw) => {
            let mode = ModeId::new(raw.as_str());
            if !collection.contains_mode(&mode) {
                return Err(invalid(format!("mode not found in collection: {raw}")));
            }
            Some(mode)
        }
        None => None,
    };
    context.transact("Set node variable mode", |tx| {
        tx.set_node_variable_mode(node, &collection_id, mode.as_ref())?;
        Ok(())
    })?;
    Ok(json!({
        "node_id": format_node_id(node),
        "collection_id": args.collection_id,
        "mode_id": args.mode_id,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateVariableArgs {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<String>,
}

#[must_use]
pub fn update_variable_tool() -> ToolDef {
    ToolDef {
        info: make_info::<UpdateVariableArgs>(
            "update_variable",
            "Rename a variable or change its description.",
            ToolCategory::Variable,
            ToolPolicy::mutating(),
            output_object(json!({"variable": {"type": "object"}}), &["variable"]),
        ),
        handler: update_variable,
    }
}

fn update_variable(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: UpdateVariableArgs = parse_args("update_variable", arguments)?;
    if args.name.is_none() && args.description.is_none() {
        return Err(invalid("update_variable requires name or description"));
    }
    let limits = context.limits().clone();
    if let Some(name) = &args.name {
        if name.trim().is_empty() {
            return Err(invalid("variable name must not be empty"));
        }
        validate_string("name", name, limits.max_name_bytes)?;
    }
    if let Some(description) = &args.description {
        validate_string("description", description, limits.max_text_bytes)?;
    }
    let (variable_id, _, _) = require_variable(context, &args.id)?;
    context.transact("Update variable", |tx| {
        if let Some(name) = &args.name {
            tx.rename_variable(&variable_id, name.as_str())?;
        }
        if let Some(description) = &args.description {
            tx.set_variable_description(&variable_id, description.as_str())?;
        }
        Ok(())
    })?;
    let variable = context
        .document()
        .get_variable(&variable_id)
        .cloned()
        .ok_or_else(|| invalid("variable is missing"))?;
    Ok(json!({"variable": variable_to_json(&variable)}))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateCollectionArgs {
    pub id: String,
    pub name: String,
}

#[must_use]
pub fn update_collection_tool() -> ToolDef {
    ToolDef {
        info: make_info::<UpdateCollectionArgs>(
            "update_collection",
            "Rename a variable collection.",
            ToolCategory::Variable,
            ToolPolicy::mutating(),
            output_object(json!({"collection": {"type": "object"}}), &["collection"]),
        ),
        handler: update_collection,
    }
}

fn update_collection(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: UpdateCollectionArgs = parse_args("update_collection", arguments)?;
    if args.name.trim().is_empty() {
        return Err(invalid("collection name must not be empty"));
    }
    validate_string("name", &args.name, context.limits().max_name_bytes)?;
    let (collection_id, _) = require_collection(context, &args.id)?;
    context.transact("Update collection", |tx| {
        tx.rename_variable_collection(&collection_id, args.name.as_str())?;
        Ok(())
    })?;
    let collection = context
        .document()
        .get_variable_collection(&collection_id)
        .cloned()
        .ok_or_else(|| invalid("variable collection is missing"))?;
    Ok(json!({"collection": collection_to_json(&collection)}))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveVariableModeArgs {
    pub collection_id: String,
    pub mode_id: String,
}

#[must_use]
pub fn remove_variable_mode_tool() -> ToolDef {
    ToolDef {
        info: make_info::<RemoveVariableModeArgs>(
            "remove_variable_mode",
            "Remove a non-default mode and its per-variable values from a collection.",
            ToolCategory::Variable,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "collection_id": {"type": "string"},
                    "removed_mode": {"type": "string"},
                    "modes": {"type": "array", "items": {"type": "object"}}
                }),
                &["collection_id", "removed_mode", "modes"],
            ),
        ),
        handler: remove_variable_mode,
    }
}

fn remove_variable_mode(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: RemoveVariableModeArgs = parse_args("remove_variable_mode", arguments)?;
    let (collection_id, collection) = require_collection(context, &args.collection_id)?;
    let mode = ModeId::new(args.mode_id.as_str());
    if !collection.contains_mode(&mode) {
        return Err(invalid(format!(
            "mode not found in collection: {}",
            args.mode_id
        )));
    }
    if collection.default_mode == mode {
        return Err(invalid("cannot remove the default mode"));
    }
    context.transact("Remove variable mode", |tx| {
        tx.remove_variable_mode(&collection_id, &mode)?;
        Ok(())
    })?;
    let updated = context
        .document()
        .get_variable_collection(&collection_id)
        .cloned()
        .ok_or_else(|| invalid("variable collection is missing"))?;
    Ok(json!({
        "collection_id": args.collection_id,
        "removed_mode": args.mode_id,
        "modes": updated.modes.iter().map(|mode| json!({
            "id": mode.id.as_str(),
            "name": mode.name.as_str(),
        })).collect::<Vec<_>>(),
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetDefaultVariableModeArgs {
    pub collection_id: String,
    pub mode_id: String,
}

#[must_use]
pub fn set_default_variable_mode_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetDefaultVariableModeArgs>(
            "set_default_variable_mode",
            "Set the default mode of a variable collection.",
            ToolCategory::Variable,
            ToolPolicy::mutating(),
            output_object(json!({"collection": {"type": "object"}}), &["collection"]),
        ),
        handler: set_default_variable_mode,
    }
}

fn set_default_variable_mode(
    context: &mut ToolContext,
    arguments: &Value,
) -> Result<Value, ToolError> {
    let args: SetDefaultVariableModeArgs = parse_args("set_default_variable_mode", arguments)?;
    let (collection_id, collection) = require_collection(context, &args.collection_id)?;
    let mode = ModeId::new(args.mode_id.as_str());
    if !collection.contains_mode(&mode) {
        return Err(invalid(format!(
            "mode not found in collection: {}",
            args.mode_id
        )));
    }
    context.transact("Set default variable mode", |tx| {
        tx.set_default_variable_mode(&collection_id, &mode)?;
        Ok(())
    })?;
    let updated = context
        .document()
        .get_variable_collection(&collection_id)
        .cloned()
        .ok_or_else(|| invalid("variable collection is missing"))?;
    Ok(json!({"collection": collection_to_json(&updated)}))
}
