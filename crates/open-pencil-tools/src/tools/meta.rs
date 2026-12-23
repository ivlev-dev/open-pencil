//! Server metadata and tool listing.

use std::sync::OnceLock;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::registry::{
    ToolAccess, ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args,
};
use crate::{ToolContext, ToolError, ToolRegistry};

/// Empty argument object.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EmptyArgs {}

/// Descriptor for the `server_info` tool.
#[must_use]
pub fn server_info_tool() -> ToolDef {
    ToolDef {
        info: make_info::<EmptyArgs>(
            "server_info",
            "Return OpenPencil version and server metadata.",
            ToolCategory::Meta,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "name": {"type": "string"},
                    "version": {"type": "string"},
                    "protocol_version": {"type": "integer"},
                }),
                &["name", "version", "protocol_version"],
            ),
        ),
        handler: server_info,
    }
}

fn server_info(_context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let _: EmptyArgs = parse_args("server_info", arguments)?;
    Ok(json!({
        "name": "open-pencil",
        "version": env!("CARGO_PKG_VERSION"),
        "protocol_version": 1,
    }))
}

/// Descriptor for the `list_tools` tool.
#[must_use]
pub fn list_tools_tool() -> ToolDef {
    ToolDef {
        info: make_info::<EmptyArgs>(
            "list_tools",
            "List all available headless tools with their schemas and policies.",
            ToolCategory::Meta,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "count": {"type": "integer"},
                    "tools": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": {"type": "string"},
                                "description": {"type": "string"},
                                "category": {"type": "string"},
                                "policy": {"type": "object"},
                                "input_schema": {"type": "object"},
                                "output_schema": {"type": "object"}
                            }
                        }
                    }
                }),
                &["count", "tools"],
            ),
        ),
        handler: list_tools,
    }
}

static BUILTIN_TOOLS: OnceLock<ToolRegistry> = OnceLock::new();

fn list_tools(_context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let _: EmptyArgs = parse_args("list_tools", arguments)?;
    let registry = BUILTIN_TOOLS.get_or_init(ToolRegistry::builtin);
    let mut tools = Vec::with_capacity(registry.len());
    for def in registry.tools() {
        let info = &def.info;
        let mut policy = Map::with_capacity(4);
        policy.insert(
            "access".to_owned(),
            Value::String(info.policy.access.as_str().to_owned()),
        );
        policy.insert(
            "read_only".to_owned(),
            Value::Bool(info.policy.access == ToolAccess::ReadOnly),
        );
        policy.insert(
            "file_access".to_owned(),
            Value::String(info.policy.file_access.as_str().to_owned()),
        );
        policy.insert("network".to_owned(), Value::Bool(info.policy.network));
        let mut tool = Map::with_capacity(7);
        tool.insert("name".to_owned(), Value::String(info.name.to_owned()));
        tool.insert(
            "description".to_owned(),
            Value::String(info.description.to_owned()),
        );
        tool.insert(
            "category".to_owned(),
            Value::String(info.category.as_str().to_owned()),
        );
        tool.insert("policy".to_owned(), Value::Object(policy));
        tool.insert("input_schema".to_owned(), info.input_schema.clone());
        tool.insert("output_schema".to_owned(), info.output_schema.clone());
        tools.push(Value::Object(tool));
    }
    let mut object = Map::with_capacity(2);
    object.insert(
        "count".to_owned(),
        Value::from(u64::try_from(tools.len()).unwrap_or(u64::MAX)),
    );
    object.insert("tools".to_owned(), Value::Array(tools));
    Ok(Value::Object(object))
}
