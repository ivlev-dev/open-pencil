//! Shared IPC and `MCP` messages between the OpenPencil app, CLI, and `MCP` server.
//!
//! The crate defines:
//! - the app-to-CLI wire protocol version and its original `Ping`/`Pong` messages;
//! - JSON-RPC 2.0 requests, responses, notifications, and errors with bounded parsing;
//! - `MCP` wire DTOs for `initialize`, `tools/list`, and `tools/call`;
//! - bounded newline-delimited (`NDJSON`) stdio framing.
#![forbid(unsafe_code)]

mod framing;
mod ipc;
mod jsonrpc;
mod mcp;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use framing::{
    DEFAULT_MAX_MESSAGE_BYTES, FramingError, encode_ndjson_line, read_ndjson_line,
    write_ndjson_line, write_ndjson_text,
};
pub use ipc::{
    IPC_ADDR_ENV, IPC_DISCOVERY_FILE_NAME, IPC_DISCOVERY_PATH_ENV, IPC_TOKEN_ENV, IpcClient,
    IpcClientConfig, IpcDiscovery, IpcError, IpcHandler, IpcServer, IpcServerConfig,
    default_discovery_path,
};
pub use jsonrpc::{
    DEFAULT_MAX_DEPTH, DEFAULT_MAX_ID_BYTES, DEFAULT_MAX_METHOD_BYTES, INTERNAL_ERROR,
    INVALID_PARAMS, INVALID_REQUEST, JSONRPC_VERSION, JsonLimits, JsonRpcError, JsonRpcMessage,
    JsonRpcNotification, JsonRpcParseError, JsonRpcRequest, JsonRpcResponse, METHOD_NOT_FOUND,
    PARSE_ERROR, REQUEST_CANCELLED, RequestId, SERVER_ERROR, SERVER_NOT_INITIALIZED, UNAUTHORIZED,
    parse_json_bounded, parse_message, parse_message_value, parse_request_id, tool_error_data,
    tool_error_to_jsonrpc,
};
pub use mcp::{
    CallToolResult, CancelRequestParams, CancelledNotificationParams, GetPromptResult,
    InitializeResult, ListPromptsResult, ListResourcesResult, ListToolsResult,
    MCP_PROTOCOL_VERSION, McpCapabilities, McpServerInfo, ProgressToken, PromptArgument,
    PromptContent, PromptDefinition, PromptMessage, PromptRole, PromptsCapability,
    RESOURCE_NOT_FOUND, ReadResourceResult, ResourceContents, ResourceDefinition,
    ResourcesCapability, SUPPORTED_MCP_PROTOCOL_VERSIONS, ToolAnnotations, ToolContent,
    ToolDefinition, ToolsCapability, negotiate_protocol_version,
};

/// Version of the app-to-CLI-to-MCP wire protocol.
pub const PROTOCOL_VERSION: u32 = 1;

/// Request sent to a running OpenPencil app.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcRequest {
    /// Reports that the caller is alive and speaks [`PROTOCOL_VERSION`].
    Ping,
    /// Returns app metadata and the open document summary.
    DocumentInfo,
    /// Returns the layer tree of a page.
    Tree {
        /// Page id, index, or name; defaults to the current page.
        #[serde(default)]
        page: Option<String>,
        /// Maximum depth to traverse.
        #[serde(default)]
        depth: Option<usize>,
    },
    /// Returns selected node ids.
    Selection,
    /// Replaces the selection with explicit node ids.
    SelectNodes {
        /// Node identifiers to select.
        ids: Vec<String>,
    },
    /// Sets the active editor tool by index.
    SetTool {
        /// Index in the tool registry.
        index: i32,
    },
    /// Runs one registered headless tool against the open document.
    ToolCall {
        /// Registered tool name.
        name: String,
        /// JSON arguments for the tool.
        arguments: Value,
    },
    /// Undoes the latest editor history step.
    Undo,
    /// Redoes the latest undone history step.
    Redo,
    /// Saves the open document.
    Save,
    /// Exports the open document or one of its pages.
    Export {
        /// Output format such as `png`, `svg`, `fig`, `jam`, or `deck`.
        format: String,
        /// Output path; defaults to a temporary file when omitted.
        #[serde(default)]
        path: Option<String>,
        /// Page id, index, or name.
        #[serde(default)]
        page: Option<String>,
    },
    /// Opens a document by path.
    OpenDocument {
        /// Document file path.
        path: String,
    },
}

/// Response returned by a running OpenPencil app.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcResponse {
    /// Answer to [`IpcRequest::Ping`].
    Pong {
        /// Protocol version the app speaks.
        protocol_version: u32,
    },
    /// Result of a successful request.
    Result {
        /// JSON result payload.
        result: Value,
    },
    /// Structured failure for a request.
    Error {
        /// Numeric error code.
        code: i64,
        /// Human-readable error message.
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_requests_and_results_round_trip() {
        let requests = [
            IpcRequest::DocumentInfo,
            IpcRequest::Tree {
                page: Some("Page 1".to_owned()),
                depth: Some(2),
            },
            IpcRequest::Selection,
            IpcRequest::SelectNodes {
                ids: vec!["n1(g1)".to_owned()],
            },
            IpcRequest::SetTool { index: 4 },
            IpcRequest::ToolCall {
                name: "get_tree".to_owned(),
                arguments: serde_json::json!({"depth": 1}),
            },
            IpcRequest::Undo,
            IpcRequest::Redo,
            IpcRequest::Save,
            IpcRequest::Export {
                format: "svg".to_owned(),
                path: Some("out.svg".to_owned()),
                page: Some("0".to_owned()),
            },
            IpcRequest::OpenDocument {
                path: "design.fig".to_owned(),
            },
        ];
        for request in requests {
            let json = serde_json::to_string(&request).unwrap();
            let decoded: IpcRequest = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, request);
        }
        let responses = [
            IpcResponse::Result {
                result: serde_json::json!({"ok": true}),
            },
            IpcResponse::Error {
                code: -32602,
                message: "invalid arguments".to_owned(),
            },
        ];
        for response in responses {
            let json = serde_json::to_string(&response).unwrap();
            let decoded: IpcResponse = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, response);
        }
    }

    #[test]
    fn optional_request_fields_default_when_omitted() {
        let tree: IpcRequest = serde_json::from_str(r#"{"type":"tree"}"#).unwrap();
        assert_eq!(
            tree,
            IpcRequest::Tree {
                page: None,
                depth: None,
            }
        );
        let export: IpcRequest =
            serde_json::from_str(r#"{"type":"export","format":"png"}"#).unwrap();
        assert_eq!(
            export,
            IpcRequest::Export {
                format: "png".to_owned(),
                path: None,
                page: None,
            }
        );
    }

    #[test]
    fn ping_pong_round_trip_through_json() {
        let request = IpcRequest::Ping;
        let json = serde_json::to_string(&request).unwrap();
        assert_eq!(json, r#"{"type":"ping"}"#);
        let decoded: IpcRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, request);

        let response = IpcResponse::Pong {
            protocol_version: PROTOCOL_VERSION,
        };
        let json = serde_json::to_string(&response).unwrap();
        let decoded: IpcResponse = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, response);
    }
}
