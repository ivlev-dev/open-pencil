//! Server metadata and tool listing.

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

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

fn list_tools(_context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let _: EmptyArgs = parse_args("list_tools", arguments)?;
    let registry = ToolRegistry::builtin();
    let tools: Vec<Value> = registry
        .definitions()
        .into_iter()
        .map(|info| {
            json!({
                "name": info.name,
                "description": info.description,
                "category": info.category.as_str(),
                "policy": {
                    "access": info.policy.access.as_str(),
                    "read_only": info.policy.access == ToolAccess::ReadOnly,
                    "file_access": info.policy.file_access.as_str(),
                    "network": info.policy.network,
                },
                "input_schema": info.input_schema,
                "output_schema": info.output_schema,
            })
        })
        .collect();
    Ok(json!({
        "count": tools.len(),
        "tools": tools,
    }))
}
