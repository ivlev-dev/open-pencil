//! Variables, collections, modes, aliases, values, and bindings tools.

use open_pencil_graph::{ModeId, VariableCollectionId, VariableId, VariableType, VariableValue};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::registry::{ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args};
use crate::tools::meta::EmptyArgs;
use crate::values::{format_color, format_node_id, parse_color, parse_node_id};
use crate::{ToolContext, ToolError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolVariableType {
    Color,
    Float,
    String,
    Boolean,
}

impl ToolVariableType {
    pub(crate) const fn to_graph(self) -> VariableType {
        match self {
            Self::Color => VariableType::Color,
            Self::Float => VariableType::Float,
            Self::String => VariableType::String,
            Self::Boolean => VariableType::Boolean,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateCollectionArgs {
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CollectionIdArgs {
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddModeArgs {
    pub collection_id: String,
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateVariableArgs {
    pub collection_id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub variable_type: ToolVariableType,
    pub value: Option<Value>,
    pub mode_id: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VariableIdArgs {
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetVariableValueArgs {
    pub id: String,
    pub mode_id: Option<String>,
    pub value: Value,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetVariableAliasArgs {
    pub id: String,
    pub mode_id: Option<String>,
    pub target_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResolveVariableArgs {
    pub id: String,
    pub mode_id: Option<String>,
    pub node_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BindVariableArgs {
    pub node_id: String,
    pub key: String,
    pub variable_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UnbindVariableArgs {
    pub node_id: String,
    pub key: String,
}

pub(crate) fn variable_value_to_json(value: &VariableValue) -> Value {
    match value {
        VariableValue::Color(color) => json!({"kind": "color", "value": format_color(*color)}),
        VariableValue::Float(number) => json!({"kind": "float", "value": number}),
        VariableValue::String(text) => json!({"kind": "string", "value": text.as_str()}),
        VariableValue::Boolean(flag) => json!({"kind": "boolean", "value": flag}),
        VariableValue::Alias(alias) => {
            json!({"kind": "alias", "variable_id": alias.variable_id.as_str()})
        }
    }
}

pub(crate) fn parse_value_for_type(
    variable_type: VariableType,
    value: &Value,
) -> Result<VariableValue, ToolError> {
    match variable_type {
        VariableType::Color => {
            let text = value.as_str().ok_or_else(|| {
                ToolError::InvalidInput("color variable value must be a CSS hex string".to_owned())
            })?;
            Ok(VariableValue::Color(parse_color(text)?))
        }
        VariableType::Float => {
            let number = value.as_f64().ok_or_else(|| {
                ToolError::InvalidInput("float variable value must be a number".to_owned())
            })?;
            if !number.is_finite() || number < f64::from(f32::MIN) || number > f64::from(f32::MAX) {
                return Err(ToolError::InvalidInput(
                    "float variable value must be a finite 32-bit float".to_owned(),
                ));
            }
            #[expect(
                clippy::cast_possible_truncation,
                reason = "range was validated against f32 before the cast"
            )]
            Ok(VariableValue::Float(number as f32))
        }
        VariableType::String => {
            let text = value.as_str().ok_or_else(|| {
                ToolError::InvalidInput("string variable value must be a string".to_owned())
            })?;
            Ok(VariableValue::String(text.to_owned().into()))
        }
        VariableType::Boolean => {
            let flag = value.as_bool().ok_or_else(|| {
                ToolError::InvalidInput("boolean variable value must be true or false".to_owned())
            })?;
            Ok(VariableValue::Boolean(flag))
        }
    }
}

pub(crate) fn variable_to_json(variable: &open_pencil_graph::Variable) -> Value {
    let values: serde_json::Map<String, Value> = variable
        .values_by_mode
        .iter()
        .map(|(mode, value)| (mode.as_str().to_owned(), variable_value_to_json(value)))
        .collect();
    json!({
        "id": variable.id.as_str(),
        "collection_id": variable.collection_id.as_str(),
        "name": variable.name.as_str(),
        "type": match variable.variable_type {
            VariableType::Color => "color",
            VariableType::Float => "float",
            VariableType::String => "string",
            VariableType::Boolean => "boolean",
        },
        "description": variable.description.as_str(),
        "hidden": variable.hidden,
        "remote": variable.remote,
        "values_by_mode": values,
    })
}

pub(crate) fn collection_to_json(collection: &open_pencil_graph::VariableCollection) -> Value {
    json!({
        "id": collection.id.as_str(),
        "name": collection.name.as_str(),
        "default_mode": collection.default_mode.as_str(),
        "modes": collection.modes.iter().map(|mode| json!({
            "id": mode.id.as_str(),
            "name": mode.name.as_str(),
        })).collect::<Vec<_>>(),
        "remote": collection.remote,
        "hidden": collection.hidden,
    })
}

/// Descriptor for the `list_variables` tool.
#[must_use]
pub fn list_variables_tool() -> ToolDef {
    ToolDef {
        info: make_info::<EmptyArgs>(
            "list_variables",
            "List variable collections, modes, active modes, and variables with their values.",
            ToolCategory::Variable,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "collections": {"type": "array", "items": {"type": "object"}},
                    "variables": {"type": "array", "items": {"type": "object"}},
                    "active_modes": {"type": "object"}
                }),
                &["collections", "variables", "active_modes"],
            ),
        ),
        handler: list_variables,
    }
}

fn list_variables(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let _: EmptyArgs = parse_args("list_variables", arguments)?;
    let document = context.document();
    let collections: Vec<Value> = document
        .variable_collections()
        .values()
        .map(collection_to_json)
        .collect();
    let variables: Vec<Value> = document
        .variables()
        .values()
        .map(variable_to_json)
        .collect();
    let active_modes: serde_json::Map<String, Value> = document
        .active_variable_modes()
        .iter()
        .map(|(collection, mode)| {
            (
                collection.as_str().to_owned(),
                Value::String(mode.as_str().to_owned()),
            )
        })
        .collect();
    Ok(json!({
        "collections": collections,
        "variables": variables,
        "active_modes": active_modes,
    }))
}

/// Descriptor for the `create_variable_collection` tool.
#[must_use]
pub fn create_variable_collection_tool() -> ToolDef {
    ToolDef {
        info: make_info::<CreateCollectionArgs>(
            "create_variable_collection",
            "Create a variable collection with a default mode.",
            ToolCategory::Variable,
            ToolPolicy::mutating(),
            output_object(json!({"collection": {"type": "object"}}), &["collection"]),
        ),
        handler: create_variable_collection,
    }
}

fn create_variable_collection(
    context: &mut ToolContext,
    arguments: &Value,
) -> Result<Value, ToolError> {
    let args: CreateCollectionArgs = parse_args("create_variable_collection", arguments)?;
    let id = context.transact("Create variable collection", |tx| {
        Ok(tx.create_variable_collection(args.name)?)
    })?;
    let collection = context
        .document()
        .get_variable_collection(&id)
        .cloned()
        .ok_or_else(|| ToolError::InvalidInput("created collection is missing".to_owned()))?;
    Ok(json!({"collection": collection_to_json(&collection)}))
}

/// Descriptor for the `delete_variable_collection` tool.
#[must_use]
pub fn delete_variable_collection_tool() -> ToolDef {
    ToolDef {
        info: make_info::<CollectionIdArgs>(
            "delete_variable_collection",
            "Delete a variable collection together with its variables and bindings.",
            ToolCategory::Variable,
            ToolPolicy::mutating(),
            output_object(json!({"deleted": {"type": "string"}}), &["deleted"]),
        ),
        handler: delete_variable_collection,
    }
}

fn delete_variable_collection(
    context: &mut ToolContext,
    arguments: &Value,
) -> Result<Value, ToolError> {
    let args: CollectionIdArgs = parse_args("delete_variable_collection", arguments)?;
    let id = VariableCollectionId::new(args.id.as_str());
    context.transact("Delete variable collection", |tx| {
        tx.delete_variable_collection(&id)?;
        Ok(())
    })?;
    Ok(json!({"deleted": args.id}))
}

/// Descriptor for the `add_variable_mode` tool.
#[must_use]
pub fn add_variable_mode_tool() -> ToolDef {
    ToolDef {
        info: make_info::<AddModeArgs>(
            "add_variable_mode",
            "Add a mode to a variable collection.",
            ToolCategory::Variable,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "collection_id": {"type": "string"},
                    "mode": {"type": "object"}
                }),
                &["collection_id", "mode"],
            ),
        ),
        handler: add_variable_mode,
    }
}

fn add_variable_mode(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: AddModeArgs = parse_args("add_variable_mode", arguments)?;
    let collection_id = VariableCollectionId::new(args.collection_id.as_str());
    let name = args.name;
    let mode = context.transact("Add variable mode", |tx| {
        Ok(tx.add_variable_mode(&collection_id, name)?)
    })?;
    Ok(json!({
        "collection_id": args.collection_id,
        "mode": {"id": mode.as_str(), "name": context.document().get_variable_collection(&collection_id).and_then(|collection| collection.mode_name(&mode).map(str::to_owned))}
    }))
}

/// Descriptor for the `create_variable` tool.
#[must_use]
pub fn create_variable_tool() -> ToolDef {
    ToolDef {
        info: make_info::<CreateVariableArgs>(
            "create_variable",
            "Create a typed variable in a collection, optionally setting its initial value.",
            ToolCategory::Variable,
            ToolPolicy::mutating(),
            output_object(json!({"variable": {"type": "object"}}), &["variable"]),
        ),
        handler: create_variable,
    }
}

fn create_variable(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: CreateVariableArgs = parse_args("create_variable", arguments)?;
    let collection_id = VariableCollectionId::new(args.collection_id.as_str());
    let collection = context
        .document()
        .get_variable_collection(&collection_id)
        .cloned()
        .ok_or_else(|| {
            ToolError::InvalidInput(format!(
                "variable collection not found: {}",
                args.collection_id
            ))
        })?;
    let mode: ModeId = match &args.mode_id {
        Some(mode_id) => {
            let mode = ModeId::new(mode_id.as_str());
            if !collection.contains_mode(&mode) {
                return Err(ToolError::InvalidInput(format!(
                    "mode not found in collection: {mode_id}"
                )));
            }
            mode
        }
        None => collection.default_mode.clone(),
    };
    let variable_type = args.variable_type.to_graph();
    let initial = match &args.value {
        Some(value) => Some(parse_value_for_type(variable_type, value)?),
        None => None,
    };
    let name = args.name;
    let description = args.description;
    let id = context.transact("Create variable", |tx| {
        let id = tx.create_variable(&collection_id, name, variable_type)?;
        if let Some(value) = initial {
            tx.set_variable_value(&id, &mode, value)?;
        }
        if let Some(description) = description {
            tx.set_variable_description(&id, description)?;
        }
        Ok(id)
    })?;
    let variable = context
        .document()
        .get_variable(&id)
        .cloned()
        .ok_or_else(|| ToolError::InvalidInput("created variable is missing".to_owned()))?;
    Ok(json!({"variable": variable_to_json(&variable)}))
}

/// Descriptor for the `delete_variable` tool.
#[must_use]
pub fn delete_variable_tool() -> ToolDef {
    ToolDef {
        info: make_info::<VariableIdArgs>(
            "delete_variable",
            "Delete a variable and remove bindings that refer to it.",
            ToolCategory::Variable,
            ToolPolicy::mutating(),
            output_object(json!({"deleted": {"type": "string"}}), &["deleted"]),
        ),
        handler: delete_variable,
    }
}

fn delete_variable(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: VariableIdArgs = parse_args("delete_variable", arguments)?;
    let id = VariableId::new(args.id.as_str());
    context.transact("Delete variable", |tx| {
        tx.delete_variable(&id)?;
        Ok(())
    })?;
    Ok(json!({"deleted": args.id}))
}

/// Descriptor for the `set_variable_value` tool.
#[must_use]
pub fn set_variable_value_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetVariableValueArgs>(
            "set_variable_value",
            "Set a variable value in a mode; the value type follows the variable's declared type.",
            ToolCategory::Variable,
            ToolPolicy::mutating(),
            output_object(json!({"variable": {"type": "object"}}), &["variable"]),
        ),
        handler: set_variable_value,
    }
}

fn set_variable_value(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetVariableValueArgs = parse_args("set_variable_value", arguments)?;
    let id = VariableId::new(args.id.as_str());
    let variable = context
        .document()
        .get_variable(&id)
        .cloned()
        .ok_or_else(|| ToolError::InvalidInput(format!("variable not found: {}", args.id)))?;
    let collection = context
        .document()
        .get_variable_collection(&variable.collection_id)
        .cloned()
        .ok_or_else(|| ToolError::InvalidInput("variable collection is missing".to_owned()))?;
    let mode = match &args.mode_id {
        Some(mode_id) => {
            let mode = ModeId::new(mode_id.as_str());
            if !collection.contains_mode(&mode) {
                return Err(ToolError::InvalidInput(format!(
                    "mode not found in collection: {mode_id}"
                )));
            }
            mode
        }
        None => collection.default_mode.clone(),
    };
    let value = parse_value_for_type(variable.variable_type, &args.value)?;
    context.transact("Set variable value", |tx| {
        tx.set_variable_value(&id, &mode, value)?;
        Ok(())
    })?;
    let updated = context
        .document()
        .get_variable(&id)
        .cloned()
        .ok_or_else(|| ToolError::InvalidInput("variable is missing".to_owned()))?;
    Ok(json!({"variable": variable_to_json(&updated)}))
}

/// Descriptor for the `set_variable_alias` tool.
#[must_use]
pub fn set_variable_alias_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetVariableAliasArgs>(
            "set_variable_alias",
            "Point a variable mode at another variable as an alias.",
            ToolCategory::Variable,
            ToolPolicy::mutating(),
            output_object(json!({"variable": {"type": "object"}}), &["variable"]),
        ),
        handler: set_variable_alias,
    }
}

fn set_variable_alias(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetVariableAliasArgs = parse_args("set_variable_alias", arguments)?;
    let id = VariableId::new(args.id.as_str());
    let target = VariableId::new(args.target_id.as_str());
    let variable = context
        .document()
        .get_variable(&id)
        .cloned()
        .ok_or_else(|| ToolError::InvalidInput(format!("variable not found: {}", args.id)))?;
    let collection = context
        .document()
        .get_variable_collection(&variable.collection_id)
        .cloned()
        .ok_or_else(|| ToolError::InvalidInput("variable collection is missing".to_owned()))?;
    let mode = match &args.mode_id {
        Some(mode_id) => {
            let mode = ModeId::new(mode_id.as_str());
            if !collection.contains_mode(&mode) {
                return Err(ToolError::InvalidInput(format!(
                    "mode not found in collection: {mode_id}"
                )));
            }
            mode
        }
        None => collection.default_mode.clone(),
    };
    context.transact("Alias variable", |tx| {
        tx.set_variable_alias(&id, &mode, &target)?;
        Ok(())
    })?;
    let updated = context
        .document()
        .get_variable(&id)
        .cloned()
        .ok_or_else(|| ToolError::InvalidInput("variable is missing".to_owned()))?;
    Ok(json!({"variable": variable_to_json(&updated)}))
}

/// Descriptor for the `resolve_variable` tool.
#[must_use]
pub fn resolve_variable_tool() -> ToolDef {
    ToolDef {
        info: make_info::<ResolveVariableArgs>(
            "resolve_variable",
            "Resolve a variable, optionally in a mode or for a specific node's mode overrides.",
            ToolCategory::Variable,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "value": {"type": "object"}
                }),
                &["id", "value"],
            ),
        ),
        handler: resolve_variable,
    }
}

fn resolve_variable(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: ResolveVariableArgs = parse_args("resolve_variable", arguments)?;
    let id = VariableId::new(args.id.as_str());
    let document = context.document();
    let resolved = if let Some(node_id) = &args.node_id {
        let node = parse_node_id(document, node_id)?;
        document.resolve_variable_for_node(id.clone(), node)?
    } else {
        let mode = args.mode_id.as_deref().map(ModeId::new);
        document.resolve_variable(id.clone(), mode.as_ref())?
    };
    Ok(json!({
        "id": args.id,
        "value": variable_value_to_json(&resolved),
    }))
}

/// Descriptor for the `bind_variable` tool.
#[must_use]
pub fn bind_variable_tool() -> ToolDef {
    ToolDef {
        info: make_info::<BindVariableArgs>(
            "bind_variable",
            "Bind a node property key to a variable with a matching type.",
            ToolCategory::Variable,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "node_id": {"type": "string"},
                    "key": {"type": "string"},
                    "variable_id": {"type": "string"}
                }),
                &["node_id", "key", "variable_id"],
            ),
        ),
        handler: bind_variable,
    }
}

fn bind_variable(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: BindVariableArgs = parse_args("bind_variable", arguments)?;
    let node = parse_node_id(context.document(), &args.node_id)?;
    let variable = VariableId::new(args.variable_id.as_str());
    let key = args.key;
    context.transact("Bind variable", |tx| {
        tx.bind_variable(node, key.as_str(), &variable)?;
        Ok(())
    })?;
    Ok(json!({
        "node_id": format_node_id(node),
        "key": key,
        "variable_id": args.variable_id,
    }))
}

/// Descriptor for the `unbind_variable` tool.
#[must_use]
pub fn unbind_variable_tool() -> ToolDef {
    ToolDef {
        info: make_info::<UnbindVariableArgs>(
            "unbind_variable",
            "Remove a variable binding from a node property key.",
            ToolCategory::Variable,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "node_id": {"type": "string"},
                    "key": {"type": "string"}
                }),
                &["node_id", "key"],
            ),
        ),
        handler: unbind_variable,
    }
}

fn unbind_variable(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: UnbindVariableArgs = parse_args("unbind_variable", arguments)?;
    let node = parse_node_id(context.document(), &args.node_id)?;
    let key = args.key;
    context.transact("Unbind variable", |tx| {
        tx.unbind_variable(node, key.as_str())?;
        Ok(())
    })?;
    Ok(json!({
        "node_id": format_node_id(node),
        "key": key,
    }))
}
