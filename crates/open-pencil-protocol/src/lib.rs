//! Shared IPC and `MCP` messages between the OpenPencil app, CLI, and `MCP` server.
//!
//! The crate defines:
//! - the app-to-CLI wire protocol version and its original `Ping`/`Pong` messages;
//! - JSON-RPC 2.0 requests, responses, notifications, and errors with bounded parsing;
//! - `MCP` wire DTOs for `initialize`, `tools/list`, and `tools/call`;
//! - bounded newline-delimited (`NDJSON`) stdio framing.
#![forbid(unsafe_code)]

mod framing;
mod jsonrpc;
mod mcp;

use serde::{Deserialize, Serialize};

pub use framing::{
    DEFAULT_MAX_MESSAGE_BYTES, FramingError, encode_ndjson_line, read_ndjson_line,
    write_ndjson_line, write_ndjson_text,
};
pub use jsonrpc::{
    DEFAULT_MAX_DEPTH, DEFAULT_MAX_ID_BYTES, DEFAULT_MAX_METHOD_BYTES, INTERNAL_ERROR,
    INVALID_PARAMS, INVALID_REQUEST, JSONRPC_VERSION, JsonLimits, JsonRpcError, JsonRpcMessage,
    JsonRpcNotification, JsonRpcParseError, JsonRpcRequest, JsonRpcResponse, METHOD_NOT_FOUND,
    PARSE_ERROR, RequestId, SERVER_ERROR, SERVER_NOT_INITIALIZED, parse_json_bounded,
    parse_message, parse_message_value, parse_request_id,
};
pub use mcp::{
    CallToolResult, InitializeResult, ListToolsResult, MCP_PROTOCOL_VERSION, McpCapabilities,
    McpServerInfo, SUPPORTED_MCP_PROTOCOL_VERSIONS, ToolAnnotations, ToolContent, ToolDefinition,
    ToolsCapability, negotiate_protocol_version,
};

/// Version of the app-to-CLI-to-MCP wire protocol.
pub const PROTOCOL_VERSION: u32 = 1;

/// Request sent to a running OpenPencil app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcRequest {
    /// Reports that the caller is alive and speaks [`PROTOCOL_VERSION`].
    Ping,
}

/// Response returned by a running OpenPencil app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcResponse {
    /// Answer to [`IpcRequest::Ping`].
    Pong {
        /// Protocol version the app speaks.
        protocol_version: u32,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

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
