//! `MCP` wire types shared by the server and clients.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Latest `MCP` protocol version emitted when the requested version is unknown.
pub const MCP_PROTOCOL_VERSION: &str = "2025-06-18";

/// `MCP` protocol versions this server can negotiate.
pub const SUPPORTED_MCP_PROTOCOL_VERSIONS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18"];

/// Chooses the protocol version to answer an initialize request with.
///
/// A supported requested version is echoed; anything else receives the latest version this
/// server implements, as required by the `MCP` lifecycle.
#[must_use]
pub fn negotiate_protocol_version(requested: &str) -> String {
    if SUPPORTED_MCP_PROTOCOL_VERSIONS.contains(&requested) {
        requested.to_owned()
    } else {
        MCP_PROTOCOL_VERSION.to_owned()
    }
}

/// Optional annotations describing a tool's behavior.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolAnnotations {
    /// Human-readable title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Whether the tool does not modify any state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only_hint: Option<bool>,
    /// Whether the tool may perform destructive updates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destructive_hint: Option<bool>,
    /// Whether repeated calls with the same arguments have no additional effect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotent_hint: Option<bool>,
    /// Whether the tool interacts with an open world.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_world_hint: Option<bool>,
}

/// Definition returned by `tools/list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDefinition {
    /// Unique tool name.
    pub name: String,
    /// Optional display title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Description shown to models and users.
    pub description: String,
    /// JSON Schema for the tool arguments.
    pub input_schema: Value,
    /// Optional JSON Schema for structured results.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<Value>,
    /// Optional behavior hints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<ToolAnnotations>,
}

/// One content item in a `tools/call` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ToolContent {
    /// Plain text content.
    Text {
        /// Text payload.
        text: String,
    },
    /// Base64-encoded image content.
    Image {
        /// Base64 image bytes.
        data: String,
        /// Image media type, for example `image/png`.
        #[serde(rename = "mimeType")]
        mime_type: String,
    },
}

impl ToolContent {
    /// Creates a text content item.
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    /// Creates an image content item.
    #[must_use]
    pub fn image(mime_type: impl Into<String>, data: impl Into<String>) -> Self {
        Self::Image {
            data: data.into(),
            mime_type: mime_type.into(),
        }
    }
}

/// Result of a `tools/call` request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallToolResult {
    /// Ordered result content.
    pub content: Vec<ToolContent>,
    /// Whether the tool reported an execution error.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_error: bool,
    /// Optional machine-readable structured result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured_content: Option<Value>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl CallToolResult {
    /// Creates a successful text result.
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            content: vec![ToolContent::text(text)],
            is_error: false,
            structured_content: None,
        }
    }

    /// Creates a result with explicit content and structured data.
    #[must_use]
    pub fn new(content: Vec<ToolContent>, structured_content: Option<Value>) -> Self {
        Self {
            content,
            is_error: false,
            structured_content,
        }
    }

    /// Creates an error result carrying a text message.
    #[must_use]
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            content: vec![ToolContent::text(message)],
            is_error: true,
            structured_content: None,
        }
    }
}

/// `tools/list` result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListToolsResult {
    /// Available tools.
    pub tools: Vec<ToolDefinition>,
    /// Opaque pagination cursor for the next page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// Server identity in the initialize result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerInfo {
    /// Programmatic server name.
    pub name: String,
    /// Server version.
    pub version: String,
    /// Optional display title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl McpServerInfo {
    /// Creates server info without a title.
    #[must_use]
    pub fn new(name: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            version: version.into(),
            title: None,
        }
    }
}

/// Capability declaration for `tools`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolsCapability {
    /// Whether the server can notify about tool list changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_changed: Option<bool>,
}

/// Server capabilities returned by initialize.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpCapabilities {
    /// Tool support, when advertised.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<ToolsCapability>,
}

/// Result of the `initialize` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    /// Negotiated protocol version.
    pub protocol_version: String,
    /// Advertised capabilities.
    pub capabilities: McpCapabilities,
    /// Server identity.
    pub server_info: McpServerInfo,
    /// Optional instructions for the client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tool_definition_serializes_camel_case_schema() {
        let definition = ToolDefinition {
            name: "get_node".to_owned(),
            title: None,
            description: "Read a node".to_owned(),
            input_schema: json!({"type": "object"}),
            output_schema: None,
            annotations: Some(ToolAnnotations {
                title: None,
                read_only_hint: Some(true),
                destructive_hint: None,
                idempotent_hint: None,
                open_world_hint: Some(false),
            }),
        };
        let value = serde_json::to_value(&definition).unwrap();
        assert_eq!(value["inputSchema"], json!({"type": "object"}));
        assert_eq!(value["annotations"]["readOnlyHint"], json!(true));
        assert!(value.get("outputSchema").is_none());
    }

    #[test]
    fn content_variants_serialize_as_mcp_content() {
        assert_eq!(
            serde_json::to_value(ToolContent::text("hi")).unwrap(),
            json!({"type": "text", "text": "hi"})
        );
        assert_eq!(
            serde_json::to_value(ToolContent::image("image/png", "AAA=")).unwrap(),
            json!({"type": "image", "data": "AAA=", "mimeType": "image/png"})
        );
        let result = CallToolResult::new(
            vec![
                ToolContent::text("ok"),
                ToolContent::image("image/png", "AAA="),
            ],
            Some(json!({"ok": true})),
        );
        let value = serde_json::to_value(&result).unwrap();
        assert_eq!(value["content"].as_array().unwrap().len(), 2);
        assert_eq!(value["structuredContent"], json!({"ok": true}));
        assert!(value.get("isError").is_none());
    }

    #[test]
    fn negotiates_supported_and_unknown_versions() {
        assert_eq!(negotiate_protocol_version("2024-11-05"), "2024-11-05");
        assert_eq!(
            negotiate_protocol_version("2099-01-01"),
            MCP_PROTOCOL_VERSION
        );
    }
}
