//! In-memory and stdio `MCP` server over JSON-RPC `NDJSON`.

use std::collections::BTreeSet;
use std::io::{BufRead, Write};

use open_pencil_graph::DocumentKind;
use open_pencil_protocol::{
    CallToolResult, FramingError, INTERNAL_ERROR, INVALID_PARAMS, InitializeResult,
    JSONRPC_VERSION, JsonLimits, JsonRpcError, JsonRpcMessage, JsonRpcNotification, JsonRpcRequest,
    JsonRpcResponse, ListToolsResult, METHOD_NOT_FOUND, McpCapabilities, McpServerInfo,
    PARSE_ERROR, RequestId, SERVER_NOT_INITIALIZED, ToolAnnotations, ToolContent, ToolDefinition,
    ToolsCapability, negotiate_protocol_version, parse_message, read_ndjson_line,
    write_ndjson_text,
};
use open_pencil_tools::{ToolAccess, ToolContext, ToolRegistry};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::config::McpConfig;
use crate::error::McpError;

/// Limit for protocol version strings in initialize params.
const MAX_PROTOCOL_VERSION_BYTES: usize = 64;
/// Limit for tool names in `tools/call`.
const MAX_TOOL_NAME_BYTES: usize = 128;

/// Stateful `MCP` server over one tool context.
pub struct McpServer {
    config: McpConfig,
    registry: ToolRegistry,
    context: ToolContext,
    tools_result_json: Result<String, String>,
    initialized: bool,
    client_protocol_version: Option<String>,
}

impl McpServer {
    /// Creates a server, validates the workspace root, and opens the configured document.
    pub fn new(config: McpConfig) -> Result<Self, McpError> {
        let policy = open_pencil_tools::PathPolicy::restricted(&config.root)
            .map_err(|error| McpError::Config(format!("invalid workspace root: {error}")))?;
        let mut context = ToolContext::new(DocumentKind::Design).with_path_policy(policy);
        if let Some(document) = &config.document {
            let raw = document
                .to_str()
                .ok_or_else(|| McpError::Config("document path is not valid UTF-8".to_owned()))?;
            context
                .open_document_path(raw)
                .map_err(|error| McpError::Config(format!("cannot open document: {error}")))?;
        }
        let registry = ToolRegistry::builtin();
        let tools_result_json = build_tools_result_json(&registry, &config.disabled_tools);
        Ok(Self {
            config,
            registry,
            context,
            tools_result_json,
            initialized: false,
            client_protocol_version: None,
        })
    }

    /// Creates a server with an existing context; the context keeps its own path policy.
    #[must_use]
    pub fn with_context(config: McpConfig, context: ToolContext) -> Self {
        let registry = ToolRegistry::builtin();
        let tools_result_json = build_tools_result_json(&registry, &config.disabled_tools);
        Self {
            config,
            registry,
            context,
            tools_result_json,
            initialized: false,
            client_protocol_version: None,
        }
    }

    /// Returns the server configuration.
    #[must_use]
    pub fn config(&self) -> &McpConfig {
        &self.config
    }

    /// Returns the tool registry.
    #[must_use]
    pub fn registry(&self) -> &ToolRegistry {
        &self.registry
    }

    /// Returns the tool context.
    #[must_use]
    pub fn context(&self) -> &ToolContext {
        &self.context
    }

    /// Returns mutable access to the tool context for host integrations.
    pub fn context_mut(&mut self) -> &mut ToolContext {
        &mut self.context
    }

    /// Whether the initialize handshake has completed.
    #[must_use]
    pub const fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// Returns the protocol version requested by the client once initialized.
    #[must_use]
    pub fn client_protocol_version(&self) -> Option<&str> {
        self.client_protocol_version.as_deref()
    }

    /// Handles one JSON text message and returns the response JSON line when one is due.
    ///
    /// Notifications and unexpected responses return `None`. Parse failures return a JSON-RPC
    /// error response with a `null` id so the server keeps running on malformed input.
    pub fn handle_message(&mut self, message: &str) -> Option<String> {
        let limits = JsonLimits {
            max_message_bytes: self.config.max_message_bytes,
            max_depth: self.config.max_depth,
            ..JsonLimits::default()
        };
        match parse_message(message, &limits) {
            Ok(JsonRpcMessage::Request(request)) => {
                let JsonRpcRequest {
                    id, method, params, ..
                } = request;
                let text = self.handle_request(&id, &method, params);
                if text.len() > self.config.max_response_bytes {
                    let error = JsonRpcResponse::error(
                        id,
                        JsonRpcError::new(
                            open_pencil_tools::TOOL_LIMIT_EXCEEDED,
                            format!(
                                "response exceeds the {}-byte limit",
                                self.config.max_response_bytes
                            ),
                        ),
                    );
                    Some(serialize_response(&error))
                } else {
                    Some(text)
                }
            }
            Ok(JsonRpcMessage::Notification(notification)) => {
                self.handle_notification(&notification);
                None
            }
            Ok(JsonRpcMessage::Response(_)) => None,
            Err(error) => Some(serialize_response(&error.into_response())),
        }
    }

    /// Serves `NDJSON` messages from a reader until EOF, writing responses to a writer.
    pub fn serve<R: BufRead, W: Write>(
        &mut self,
        reader: &mut R,
        writer: &mut W,
    ) -> Result<(), McpError> {
        loop {
            match read_ndjson_line(reader, self.config.max_message_bytes) {
                Ok(None) => return Ok(()),
                Ok(Some(line)) => {
                    if line.trim().is_empty() {
                        continue;
                    }
                    if let Some(response) = self.handle_message(&line) {
                        write_ndjson_text(writer, &response).map_err(McpError::from)?;
                    }
                }
                Err(FramingError::TooLarge { limit }) => {
                    let response = JsonRpcResponse::error(
                        RequestId::Null,
                        JsonRpcError::new(
                            PARSE_ERROR,
                            format!("message exceeds the {limit}-byte limit"),
                        ),
                    );
                    let text = serialize_response(&response);
                    write_ndjson_text(writer, &text).map_err(McpError::from)?;
                }
                Err(FramingError::InvalidUtf8) => {
                    let response = JsonRpcResponse::error(
                        RequestId::Null,
                        JsonRpcError::new(PARSE_ERROR, "message is not valid UTF-8"),
                    );
                    let text = serialize_response(&response);
                    write_ndjson_text(writer, &text).map_err(McpError::from)?;
                }
                Err(FramingError::Io(message)) => return Err(McpError::Io(message)),
                Err(FramingError::Serialize(message)) => {
                    return Err(McpError::Serialization(message));
                }
            }
        }
    }

    /// Serves the `MCP` stdio transport using the process stdin and stdout.
    pub fn serve_stdio(&mut self) -> Result<(), McpError> {
        let stdin = std::io::stdin();
        let stdout = std::io::stdout();
        let mut reader = stdin.lock();
        let mut writer = stdout.lock();
        self.serve(&mut reader, &mut writer)
    }

    fn handle_notification(&mut self, notification: &JsonRpcNotification) {
        if notification.method == "notifications/initialized" {
            self.initialized = true;
        }
    }

    fn handle_request(&mut self, id: &RequestId, method: &str, params: Option<Value>) -> String {
        match method {
            "initialize" => self.handle_initialize(id, params),
            "ping" => serialize_success_or_internal(id, &json!({})),
            "tools/list" => {
                if !self.initialized {
                    return error_text(id, SERVER_NOT_INITIALIZED, "server is not initialized");
                }
                self.handle_tools_list(id)
            }
            "tools/call" => {
                if !self.initialized {
                    return error_text(id, SERVER_NOT_INITIALIZED, "server is not initialized");
                }
                self.handle_tools_call(id, params)
            }
            other => error_text(id, METHOD_NOT_FOUND, &format!("method not found: {other}")),
        }
    }

    fn handle_initialize(&mut self, id: &RequestId, params: Option<Value>) -> String {
        let Some(params) = params else {
            return error_text(id, INVALID_PARAMS, "initialize requires params");
        };
        let parsed: InitializeParams = match serde_json::from_value(params) {
            Ok(parsed) => parsed,
            Err(error) => {
                return error_text(
                    id,
                    INVALID_PARAMS,
                    &format!("invalid initialize params: {error}"),
                );
            }
        };
        let requested = parsed.protocol_version;
        if requested.is_empty() || requested.len() > MAX_PROTOCOL_VERSION_BYTES {
            return error_text(id, INVALID_PARAMS, "invalid protocolVersion");
        }
        let negotiated = negotiate_protocol_version(&requested);
        self.initialized = true;
        self.client_protocol_version = Some(requested);
        let result = InitializeResult {
            protocol_version: negotiated,
            capabilities: McpCapabilities {
                tools: Some(ToolsCapability {
                    list_changed: Some(false),
                }),
            },
            server_info: McpServerInfo {
                name: self.config.server_name.clone(),
                version: self.config.server_version.clone(),
                title: self.config.title.clone(),
            },
            instructions: self.config.instructions.clone(),
        };
        serialize_success_or_internal(id, &result)
    }

    fn handle_tools_list(&mut self, id: &RequestId) -> String {
        match &self.tools_result_json {
            Ok(result_json) => match serialize_success_raw(id, result_json) {
                Ok(text) => text,
                Err(error) => internal_error_text(&error.to_string()),
            },
            Err(message) => internal_error_text(message),
        }
    }

    fn handle_tools_call(&mut self, id: &RequestId, params: Option<Value>) -> String {
        let Some(Value::Object(mut object)) = params else {
            return error_text(id, INVALID_PARAMS, "tools/call params must be an object");
        };
        let Some(Value::String(name)) = object.remove("name") else {
            return error_text(id, INVALID_PARAMS, "tools/call requires a tool name");
        };
        if name.is_empty() || name.len() > MAX_TOOL_NAME_BYTES {
            return error_text(id, INVALID_PARAMS, "invalid tool name");
        }
        if self.config.disabled_tools.contains(name.as_str()) {
            return error_text(id, INVALID_PARAMS, &format!("tool is disabled: {name}"));
        }
        let arguments = match object.remove("arguments") {
            None | Some(Value::Null) => Value::Object(Map::new()),
            Some(Value::Object(map)) => Value::Object(map),
            Some(_) => {
                return error_text(id, INVALID_PARAMS, "tool arguments must be an object");
            }
        };
        match self.registry.execute(&mut self.context, &name, arguments) {
            Ok(value) => {
                let result = call_tool_result(value);
                serialize_success_or_internal(id, &result)
            }
            Err(error) => {
                let data = json!({"tool": name});
                let response = JsonRpcResponse::error(
                    id.clone(),
                    JsonRpcError::with_data(error.code(), error.to_string(), data),
                );
                serialize_response(&response)
            }
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InitializeParams {
    protocol_version: String,
}

#[derive(Serialize)]
struct SuccessResponse<'a, T: Serialize> {
    jsonrpc: &'static str,
    id: &'a RequestId,
    result: &'a T,
}

fn error_text(id: &RequestId, code: i64, message: &str) -> String {
    serialize_response(&JsonRpcResponse::error(
        id.clone(),
        JsonRpcError::new(code, message),
    ))
}

fn jsonrpc_internal_error(message: &str) -> JsonRpcResponse {
    JsonRpcResponse::error(
        RequestId::Null,
        JsonRpcError::new(INTERNAL_ERROR, format!("serialization failed: {message}")),
    )
}

fn internal_error_text(message: &str) -> String {
    serialize_response(&jsonrpc_internal_error(message))
}

fn serialize_success<T: Serialize>(
    id: &RequestId,
    result: &T,
) -> Result<String, serde_json::Error> {
    serde_json::to_string(&SuccessResponse {
        jsonrpc: JSONRPC_VERSION,
        id,
        result,
    })
}

fn serialize_success_or_internal<T: Serialize>(id: &RequestId, result: &T) -> String {
    match serialize_success(id, result) {
        Ok(text) => text,
        Err(error) => internal_error_text(&error.to_string()),
    }
}

fn serialize_success_raw(id: &RequestId, result_json: &str) -> Result<String, serde_json::Error> {
    let id_json = serde_json::to_string(id)?;
    let mut text = String::with_capacity(result_json.len() + id_json.len() + 32);
    text.push_str("{\"jsonrpc\":\"2.0\",\"id\":");
    text.push_str(&id_json);
    text.push_str(",\"result\":");
    text.push_str(result_json);
    text.push('}');
    Ok(text)
}

fn serialize_response(response: &JsonRpcResponse) -> String {
    serde_json::to_string(response).unwrap_or_else(|_| {
        String::from(
            r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32603,"message":"serialization failed"}}"#,
        )
    })
}

fn build_tools_result_json(
    registry: &ToolRegistry,
    disabled_tools: &BTreeSet<String>,
) -> Result<String, String> {
    let tools: Vec<ToolDefinition> = registry
        .definitions()
        .into_iter()
        .filter(|info| !disabled_tools.contains(info.name))
        .map(|info| ToolDefinition {
            name: info.name.to_owned(),
            title: None,
            description: info.description.to_owned(),
            input_schema: info.input_schema,
            output_schema: Some(info.output_schema),
            annotations: Some(ToolAnnotations {
                title: None,
                read_only_hint: Some(info.policy.access == ToolAccess::ReadOnly),
                destructive_hint: None,
                idempotent_hint: None,
                open_world_hint: Some(info.policy.network),
            }),
        })
        .collect();
    let result = ListToolsResult {
        tools,
        next_cursor: None,
    };
    let value = serde_json::to_value(&result).map_err(|error| error.to_string())?;
    serde_json::to_string(&value).map_err(|error| error.to_string())
}

fn call_tool_result(value: Value) -> CallToolResult {
    if let Some(image) = value.get("image").and_then(Value::as_object)
        && let (Some(mime_type), Some(data)) = (
            image.get("mime_type").and_then(Value::as_str),
            image.get("base64").and_then(Value::as_str),
        )
    {
        let mime_type = mime_type.to_owned();
        let data = data.to_owned();
        let mut sanitized = value;
        if let Some(object) = sanitized.as_object_mut() {
            object.remove("image");
        }
        let text = serde_json::to_string(&sanitized).unwrap_or_else(|_| String::from("{}"));
        return CallToolResult::new(
            vec![ToolContent::image(mime_type, data), ToolContent::text(text)],
            Some(sanitized),
        );
    }
    let text = serde_json::to_string(&value).unwrap_or_else(|_| String::from("{}"));
    CallToolResult::new(vec![ToolContent::text(text)], Some(value))
}
