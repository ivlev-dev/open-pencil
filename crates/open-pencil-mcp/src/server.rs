//! In-memory and stdio `MCP` server over JSON-RPC `NDJSON`.

use std::io::{BufRead, Write};

use open_pencil_graph::DocumentKind;
use open_pencil_protocol::{
    CallToolResult, FramingError, INTERNAL_ERROR, INVALID_PARAMS, InitializeResult, JsonLimits,
    JsonRpcError, JsonRpcMessage, JsonRpcNotification, JsonRpcRequest, JsonRpcResponse,
    ListToolsResult, METHOD_NOT_FOUND, McpCapabilities, McpServerInfo, PARSE_ERROR, RequestId,
    SERVER_NOT_INITIALIZED, ToolAnnotations, ToolContent, ToolDefinition, ToolsCapability,
    negotiate_protocol_version, parse_message, read_ndjson_line, write_ndjson_text,
};
use open_pencil_tools::{ToolAccess, ToolContext, ToolRegistry};
use serde::Deserialize;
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
        Ok(Self {
            config,
            registry: ToolRegistry::builtin(),
            context,
            initialized: false,
            client_protocol_version: None,
        })
    }

    /// Creates a server with an existing context; the context keeps its own path policy.
    #[must_use]
    pub fn with_context(config: McpConfig, context: ToolContext) -> Self {
        Self {
            config,
            registry: ToolRegistry::builtin(),
            context,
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
                let request_id = request.id.clone();
                let response = self.handle_request(&request);
                let text = serialize_response(&response);
                if text.len() > self.config.max_response_bytes {
                    let error = JsonRpcResponse::error(
                        request_id,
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

    fn handle_request(&mut self, request: &JsonRpcRequest) -> JsonRpcResponse {
        let id = request.id.clone();
        match request.method.as_str() {
            "initialize" => self.handle_initialize(id, request.params.as_ref()),
            "ping" => JsonRpcResponse::success(id, json!({})),
            "tools/list" => {
                if !self.initialized {
                    return JsonRpcResponse::error(
                        id,
                        JsonRpcError::new(SERVER_NOT_INITIALIZED, "server is not initialized"),
                    );
                }
                self.handle_tools_list(id)
            }
            "tools/call" => {
                if !self.initialized {
                    return JsonRpcResponse::error(
                        id,
                        JsonRpcError::new(SERVER_NOT_INITIALIZED, "server is not initialized"),
                    );
                }
                self.handle_tools_call(id, request.params.as_ref())
            }
            other => JsonRpcResponse::error(
                id,
                JsonRpcError::new(METHOD_NOT_FOUND, format!("method not found: {other}")),
            ),
        }
    }

    fn handle_initialize(&mut self, id: RequestId, params: Option<&Value>) -> JsonRpcResponse {
        let Some(params) = params else {
            return error_response(id, INVALID_PARAMS, "initialize requires params");
        };
        let parsed: InitializeParams = match serde_json::from_value(params.clone()) {
            Ok(parsed) => parsed,
            Err(error) => {
                return error_response(
                    id,
                    INVALID_PARAMS,
                    &format!("invalid initialize params: {error}"),
                );
            }
        };
        let requested = parsed.protocol_version;
        if requested.is_empty() || requested.len() > MAX_PROTOCOL_VERSION_BYTES {
            return error_response(id, INVALID_PARAMS, "invalid protocolVersion");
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
        JsonRpcResponse::success_serializable(id, &result)
            .unwrap_or_else(|error| jsonrpc_internal_error(&error.to_string()))
    }

    fn handle_tools_list(&mut self, id: RequestId) -> JsonRpcResponse {
        let tools: Vec<ToolDefinition> = self
            .registry
            .definitions()
            .into_iter()
            .filter(|info| !self.config.disabled_tools.contains(info.name))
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
        JsonRpcResponse::success_serializable(id, &result)
            .unwrap_or_else(|error| jsonrpc_internal_error(&error.to_string()))
    }

    fn handle_tools_call(&mut self, id: RequestId, params: Option<&Value>) -> JsonRpcResponse {
        let Some(Value::Object(object)) = params else {
            return error_response(id, INVALID_PARAMS, "tools/call params must be an object");
        };
        let Some(Value::String(name)) = object.get("name") else {
            return error_response(id, INVALID_PARAMS, "tools/call requires a tool name");
        };
        if name.is_empty() || name.len() > MAX_TOOL_NAME_BYTES {
            return error_response(id, INVALID_PARAMS, "invalid tool name");
        }
        if self.config.disabled_tools.contains(name) {
            return error_response(id, INVALID_PARAMS, &format!("tool is disabled: {name}"));
        }
        let arguments = match object.get("arguments") {
            None | Some(Value::Null) => Value::Object(Map::new()),
            Some(Value::Object(map)) => Value::Object(map.clone()),
            Some(_) => {
                return error_response(id, INVALID_PARAMS, "tool arguments must be an object");
            }
        };
        match self.registry.execute(&mut self.context, name, arguments) {
            Ok(value) => {
                let result = call_tool_result(&value);
                JsonRpcResponse::success_serializable(id, &result)
                    .unwrap_or_else(|error| jsonrpc_internal_error(&error.to_string()))
            }
            Err(error) => {
                let data = json!({"tool": name});
                JsonRpcResponse::error(
                    id,
                    JsonRpcError::with_data(error.code(), error.to_string(), data),
                )
            }
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InitializeParams {
    protocol_version: String,
}

fn error_response(id: RequestId, code: i64, message: &str) -> JsonRpcResponse {
    JsonRpcResponse::error(id, JsonRpcError::new(code, message))
}

fn jsonrpc_internal_error(message: &str) -> JsonRpcResponse {
    JsonRpcResponse::error(
        RequestId::Null,
        JsonRpcError::new(INTERNAL_ERROR, format!("serialization failed: {message}")),
    )
}

fn serialize_response(response: &JsonRpcResponse) -> String {
    serde_json::to_string(response).unwrap_or_else(|_| {
        String::from(
            r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32603,"message":"serialization failed"}}"#,
        )
    })
}

fn call_tool_result(value: &Value) -> CallToolResult {
    if let Some(image) = value.get("image").and_then(Value::as_object)
        && let (Some(mime_type), Some(data)) = (
            image.get("mime_type").and_then(Value::as_str),
            image.get("base64").and_then(Value::as_str),
        )
    {
        let mut sanitized = value.clone();
        if let Some(object) = sanitized.as_object_mut() {
            object.remove("image");
        }
        let text = serde_json::to_string(&sanitized).unwrap_or_else(|_| String::from("{}"));
        return CallToolResult::new(
            vec![ToolContent::image(mime_type, data), ToolContent::text(text)],
            Some(sanitized),
        );
    }
    let text = serde_json::to_string(value).unwrap_or_else(|_| String::from("{}"));
    CallToolResult::new(vec![ToolContent::text(text)], Some(value.clone()))
}
