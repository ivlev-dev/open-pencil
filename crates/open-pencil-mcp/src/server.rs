//! In-memory and stdio `MCP` server over JSON-RPC `NDJSON`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use open_pencil_graph::DocumentKind;
use open_pencil_protocol::{
    CallToolResult, CancelRequestParams, CancelledNotificationParams, FramingError,
    GetPromptResult, INTERNAL_ERROR, INVALID_PARAMS, InitializeResult, JSONRPC_VERSION, JsonLimits,
    JsonRpcError, JsonRpcMessage, JsonRpcNotification, JsonRpcRequest, JsonRpcResponse,
    ListPromptsResult, ListResourcesResult, ListToolsResult, METHOD_NOT_FOUND, McpCapabilities,
    McpServerInfo, PARSE_ERROR, ProgressToken, PromptArgument, PromptContent, PromptDefinition,
    PromptMessage, PromptRole, PromptsCapability, REQUEST_CANCELLED, RESOURCE_NOT_FOUND,
    ReadResourceResult, RequestId, ResourceContents, ResourceDefinition, ResourcesCapability,
    SERVER_NOT_INITIALIZED, ToolAnnotations, ToolContent, ToolDefinition, ToolsCapability,
    negotiate_protocol_version, parse_message, read_ndjson_line, write_ndjson_text,
};
use open_pencil_tools::{
    FileAccess, TOOL_ACCESS_DENIED, ToolAccess, ToolContext, ToolError, ToolRegistry,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::config::McpConfig;
use crate::consent::{
    FileConsentDecision, FileConsentHandler, FileConsentMode, FileConsentRequest,
};
use crate::error::McpError;

/// URI of the document summary resource.
pub const RESOURCE_DOCUMENT_INFO_URI: &str = "openpencil://document/info";
/// URI of the document layer tree resource.
pub const RESOURCE_DOCUMENT_TREE_URI: &str = "openpencil://document/tree";
/// URI of the tool catalog resource.
pub const RESOURCE_TOOLS_URI: &str = "openpencil://tools";
/// Name of the document inspection prompt.
pub const PROMPT_INSPECT_DOCUMENT: &str = "inspect-document";
/// Name of the node editing prompt.
pub const PROMPT_EDIT_NODE: &str = "edit-node";

/// Limit for protocol version strings in initialize params.
const MAX_PROTOCOL_VERSION_BYTES: usize = 64;
/// Limit for tool names in `tools/call`.
const MAX_TOOL_NAME_BYTES: usize = 128;
/// Limit for resource URIs.
const MAX_RESOURCE_URI_BYTES: usize = 512;
/// Limit for prompt names.
const MAX_PROMPT_NAME_BYTES: usize = 128;
/// Limit for prompt argument values.
const MAX_PROMPT_ARGUMENT_BYTES: usize = 4096;
/// Maximum remembered cancelled request identifiers.
const MAX_CANCELLED_REQUESTS: usize = 1024;

/// Shared handle used to cancel in-flight or queued requests from any thread.
#[derive(Clone, Default)]
pub struct CancellationHandle {
    state: Arc<Mutex<CancellationState>>,
}

#[derive(Default)]
struct CancellationState {
    cancelled: BTreeSet<RequestId>,
    active: BTreeMap<RequestId, Arc<AtomicBool>>,
}

impl CancellationHandle {
    /// Creates an empty cancellation registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks the request as cancelled, whether it is active or still queued.
    pub fn cancel(&self, id: RequestId) {
        if id.is_null() {
            return;
        }
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(flag) = state.active.get(&id) {
            flag.store(true, Ordering::SeqCst);
            return;
        }
        if state.cancelled.len() >= MAX_CANCELLED_REQUESTS
            && let Some(oldest) = state.cancelled.iter().next().cloned()
        {
            state.cancelled.remove(&oldest);
        }
        state.cancelled.insert(id);
    }

    fn begin(&self, id: RequestId) -> ActiveRequest {
        let flag = Arc::new(AtomicBool::new(false));
        let cancelled_before_start = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let cancelled = state.cancelled.remove(&id);
            if cancelled {
                flag.store(true, Ordering::SeqCst);
            }
            state.active.insert(id.clone(), Arc::clone(&flag));
            cancelled
        };
        ActiveRequest {
            state: Arc::clone(&self.state),
            id,
            flag,
            cancelled_before_start,
        }
    }
}

struct ActiveRequest {
    state: Arc<Mutex<CancellationState>>,
    id: RequestId,
    flag: Arc<AtomicBool>,
    cancelled_before_start: bool,
}

impl ActiveRequest {
    fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.flag)
    }
}

impl Drop for ActiveRequest {
    fn drop(&mut self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.active.remove(&self.id);
    }
}

/// Callback receiving each serialized server notification.
pub type NotificationCallback = Arc<dyn Fn(&str) + Send + Sync>;

/// Host-supplied tool executor that runs tools outside the server's own context.
pub type ToolExecutor = Arc<dyn Fn(&str, &Value) -> Result<Value, ToolError> + Send + Sync>;

type NotificationHandler = NotificationCallback;

#[derive(Clone, Default)]
struct NotificationBus {
    inner: Arc<Mutex<NotificationState>>,
}

#[derive(Default)]
struct NotificationState {
    handler: Option<NotificationHandler>,
    pending: Vec<String>,
}

impl NotificationBus {
    fn set_handler(&self, handler: Option<NotificationHandler>) {
        let mut state = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        state.handler = handler;
    }

    fn emit(&self, notification: &JsonRpcNotification) {
        let text = serialize_notification(notification);
        let handler = {
            let state = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            state.handler.clone()
        };
        if let Some(handler) = handler {
            handler(&text);
        } else {
            let mut state = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            state.pending.push(text);
        }
    }

    fn take_pending(&self) -> Vec<String> {
        let mut state = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut state.pending)
    }
}

type ConsentCacheKey = (String, String, Vec<String>);

/// Stateful `MCP` server over one tool context.
pub struct McpServer {
    config: McpConfig,
    registry: ToolRegistry,
    context: ToolContext,
    executor: Option<ToolExecutor>,
    tools_result_json: Option<Result<String, String>>,
    initialized: bool,
    client_protocol_version: Option<String>,
    cancellations: CancellationHandle,
    notifications: NotificationBus,
    session_consents: BTreeSet<ConsentCacheKey>,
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
        let tools_result_json = Some(build_tools_result_json(&registry, &config.disabled_tools));
        Ok(Self {
            config,
            registry,
            context,
            executor: None,
            tools_result_json,
            initialized: false,
            client_protocol_version: None,
            cancellations: CancellationHandle::new(),
            notifications: NotificationBus::default(),
            session_consents: BTreeSet::new(),
        })
    }

    /// Creates a server with an existing context; the context keeps its own path policy.
    #[must_use]
    pub fn with_context(config: McpConfig, context: ToolContext) -> Self {
        let registry = ToolRegistry::builtin();
        let tools_result_json = Some(build_tools_result_json(&registry, &config.disabled_tools));
        Self {
            config,
            registry,
            context,
            executor: None,
            tools_result_json,
            initialized: false,
            client_protocol_version: None,
            cancellations: CancellationHandle::new(),
            notifications: NotificationBus::default(),
            session_consents: BTreeSet::new(),
        }
    }

    /// Creates a server whose tool calls are delegated to a host executor.
    pub fn with_executor(config: McpConfig, executor: ToolExecutor) -> Result<Self, McpError> {
        let policy = open_pencil_tools::PathPolicy::restricted(&config.root)
            .map_err(|error| McpError::Config(format!("invalid workspace root: {error}")))?;
        let context = ToolContext::new(DocumentKind::Design).with_path_policy(policy);
        let registry = ToolRegistry::builtin();
        let tools_result_json = Some(build_tools_result_json(&registry, &config.disabled_tools));
        Ok(Self {
            config,
            registry,
            context,
            executor: Some(executor),
            tools_result_json,
            initialized: false,
            client_protocol_version: None,
            cancellations: CancellationHandle::new(),
            notifications: NotificationBus::default(),
            session_consents: BTreeSet::new(),
        })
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

    /// Returns mutable access to the tool registry for host integrations.
    pub fn registry_mut(&mut self) -> &mut ToolRegistry {
        self.tools_result_json = None;
        &mut self.registry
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

    /// Returns a clone of the cancellation handle shared with transports.
    #[must_use]
    pub fn cancellation_handle(&self) -> CancellationHandle {
        self.cancellations.clone()
    }

    /// Installs a callback that receives every serialized server notification.
    ///
    /// Without a callback, notifications accumulate until drained with [`Self::take_notifications`].
    pub fn set_notification_callback(&mut self, callback: Option<NotificationCallback>) {
        self.notifications.set_handler(callback);
    }

    /// Drains queued serialized notifications emitted without a callback.
    pub fn take_notifications(&mut self) -> Vec<String> {
        self.notifications.take_pending()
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

    /// Serves `NDJSON` messages from a reader until EOF, writing responses and notifications to a
    /// writer.
    pub fn serve<R: BufRead + Send, W: Write + Send>(
        &mut self,
        reader: &mut R,
        writer: &mut W,
    ) -> Result<(), McpError> {
        let limits = JsonLimits {
            max_message_bytes: self.config.max_message_bytes,
            max_depth: self.config.max_depth,
            ..JsonLimits::default()
        };
        let (line_tx, line_rx) = mpsc::channel::<String>();
        let (event_tx, event_rx) = mpsc::channel::<ReadEvent>();
        let notification_tx = line_tx.clone();
        self.notifications
            .set_handler(Some(Arc::new(move |line: &str| {
                let _ = notification_tx.send(line.to_owned());
            })));
        let cancellations = self.cancellations.clone();
        thread::scope(|scope| {
            let writer_handle = scope.spawn(move || -> Result<(), McpError> {
                while let Ok(line) = line_rx.recv() {
                    write_ndjson_text(writer, &line)?;
                }
                Ok(())
            });
            let reader_handle = scope.spawn(move || {
                read_loop(reader, &limits, &cancellations, &event_tx);
            });
            let mut outcome: Result<(), McpError> = Ok(());
            while let Ok(event) = event_rx.recv() {
                match event {
                    ReadEvent::Message(line) => {
                        if line.trim().is_empty() {
                            continue;
                        }
                        if let Some(response) = self.handle_message(&line) {
                            let _ = line_tx.send(response);
                        }
                    }
                    ReadEvent::ProtocolError(line) => {
                        let _ = line_tx.send(line);
                    }
                    ReadEvent::Error(error) => {
                        outcome = Err(error);
                        break;
                    }
                }
            }
            self.notifications.set_handler(None);
            drop(line_tx);
            let write_result = writer_handle.join().unwrap_or_else(|_| {
                Err(McpError::Io(String::from("stdio writer thread panicked")))
            });
            let _ = reader_handle.join();
            outcome.and(write_result)
        })
    }

    /// Serves the `MCP` stdio transport using the process stdin and stdout.
    pub fn serve_stdio(&mut self) -> Result<(), McpError> {
        let mut reader = std::io::BufReader::new(std::io::stdin());
        let mut writer = std::io::stdout();
        self.serve(&mut reader, &mut writer)
    }

    fn handle_notification(&mut self, notification: &JsonRpcNotification) {
        match notification.method.as_str() {
            "notifications/initialized" => self.initialized = true,
            "notifications/cancelled" | "$/cancelRequest" => {
                if let Some(id) = cancellation_from_notification(notification) {
                    self.cancellations.cancel(id);
                }
            }
            _ => {}
        }
    }

    fn require_initialized(&self, id: &RequestId) -> Option<String> {
        if self.initialized {
            return None;
        }
        Some(error_text(
            id,
            SERVER_NOT_INITIALIZED,
            "server is not initialized",
        ))
    }

    fn handle_request(&mut self, id: &RequestId, method: &str, params: Option<Value>) -> String {
        let active = self.cancellations.begin(id.clone());
        if active.cancelled_before_start {
            return error_text(id, REQUEST_CANCELLED, "request cancelled");
        }
        let text = self.dispatch_request(id, method, params, &active);
        if active.is_cancelled() {
            return error_text(id, REQUEST_CANCELLED, "request cancelled");
        }
        text
    }

    fn dispatch_request(
        &mut self,
        id: &RequestId,
        method: &str,
        params: Option<Value>,
        active: &ActiveRequest,
    ) -> String {
        match method {
            "initialize" => self.handle_initialize(id, params),
            "ping" => serialize_success_or_internal(id, &json!({})),
            "tools/list" => {
                if let Some(response) = self.require_initialized(id) {
                    return response;
                }
                self.handle_tools_list(id)
            }
            "tools/call" => {
                if let Some(response) = self.require_initialized(id) {
                    return response;
                }
                self.handle_tools_call(id, params, active)
            }
            "resources/list" => {
                if let Some(response) = self.require_initialized(id) {
                    return response;
                }
                self.handle_resources_list(id)
            }
            "resources/read" => {
                if let Some(response) = self.require_initialized(id) {
                    return response;
                }
                self.handle_resources_read(id, params)
            }
            "prompts/list" => {
                if let Some(response) = self.require_initialized(id) {
                    return response;
                }
                self.handle_prompts_list(id)
            }
            "prompts/get" => {
                if let Some(response) = self.require_initialized(id) {
                    return response;
                }
                self.handle_prompts_get(id, params)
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
                resources: Some(ResourcesCapability {
                    subscribe: Some(false),
                    list_changed: Some(false),
                }),
                prompts: Some(PromptsCapability {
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

    fn tool_definitions(&self) -> Vec<ToolDefinition> {
        self.registry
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
            .collect()
    }

    fn handle_tools_list(&mut self, id: &RequestId) -> String {
        if self.tools_result_json.is_none() {
            let computed = build_tools_result_json(&self.registry, &self.config.disabled_tools);
            self.tools_result_json = Some(computed);
        }
        match self.tools_result_json.as_ref() {
            Some(Ok(result_json)) => match serialize_success_raw(id, result_json) {
                Ok(text) => text,
                Err(error) => internal_error_text(&error.to_string()),
            },
            Some(Err(message)) => internal_error_text(message),
            None => internal_error_text("tool catalog is unavailable"),
        }
    }

    fn execute_tool(&mut self, name: &str, arguments: Value) -> Result<Value, ToolError> {
        if let Some(executor) = &self.executor {
            if self.registry.get(name).is_none() {
                return Err(ToolError::UnknownTool(name.to_owned()));
            }
            return executor(name, &arguments);
        }
        self.registry.execute(&mut self.context, name, arguments)
    }

    fn handle_tools_call(
        &mut self,
        id: &RequestId,
        params: Option<Value>,
        active: &ActiveRequest,
    ) -> String {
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
        let progress_token = match validate_progress_token(&object) {
            Ok(token) => token,
            Err(message) => return error_text(id, INVALID_PARAMS, &message),
        };
        let arguments = match object.remove("arguments") {
            None | Some(Value::Null) => Value::Object(Map::new()),
            Some(Value::Object(map)) => Value::Object(map),
            Some(_) => {
                return error_text(id, INVALID_PARAMS, "tool arguments must be an object");
            }
        };
        if active.is_cancelled() {
            return error_text(id, REQUEST_CANCELLED, "request cancelled");
        }
        let file_access = self
            .registry
            .get(&name)
            .map_or(FileAccess::None, |def| def.info.policy.file_access);
        if file_access != FileAccess::None {
            let paths = extract_file_paths(&arguments);
            if let Err(outcome) = self.authorize_file_access(&name, file_access, &paths) {
                return consent_denied_text(id, &name, file_access, &paths, outcome);
            }
        }
        if active.is_cancelled() {
            return error_text(id, REQUEST_CANCELLED, "request cancelled");
        }
        if let Some(token) = &progress_token {
            self.emit_progress(token, 0.0, Some(1.0), format!("starting {name}"));
        }
        let mut ticker = progress_token.as_ref().map(|token| {
            ProgressTicker::start(
                token.clone(),
                name.clone(),
                self.notifications.clone(),
                active.flag(),
                self.config.progress_interval,
            )
        });
        let execution = self.execute_tool(&name, arguments);
        if let Some(ticker) = ticker.take() {
            ticker.finish();
        }
        if active.is_cancelled() {
            return error_text(id, REQUEST_CANCELLED, "request cancelled");
        }
        let succeeded = execution.is_ok();
        if let Some(token) = &progress_token {
            let message = if succeeded {
                format!("completed {name}")
            } else {
                format!("failed {name}")
            };
            self.emit_progress(token, 1.0, Some(1.0), message);
        }
        match execution {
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

    fn emit_progress(
        &self,
        token: &ProgressToken,
        progress: f64,
        total: Option<f64>,
        message: String,
    ) {
        self.notifications.emit(&progress_notification(
            token.clone(),
            progress,
            total,
            message,
        ));
    }

    fn authorize_file_access(
        &mut self,
        tool: &str,
        access: FileAccess,
        paths: &[String],
    ) -> Result<(), ConsentOutcome> {
        let key = (tool.to_owned(), access.as_str().to_owned(), paths.to_vec());
        if self.session_consents.contains(&key) {
            return Ok(());
        }
        let mode = self.config.file_consent.clone();
        match mode {
            FileConsentMode::AllowAll => Ok(()),
            FileConsentMode::DenyAll => Err(ConsentOutcome::Denied),
            FileConsentMode::Handler(handler) => {
                let request = FileConsentRequest {
                    tool: tool.to_owned(),
                    access,
                    paths: paths.to_vec(),
                };
                match wait_for_consent(handler, request, self.config.consent_timeout) {
                    ConsentDecisionResult::Decision(FileConsentDecision::AllowOnce) => Ok(()),
                    ConsentDecisionResult::Decision(FileConsentDecision::AllowSession) => {
                        self.session_consents.insert(key);
                        Ok(())
                    }
                    ConsentDecisionResult::Decision(FileConsentDecision::Deny) => {
                        Err(ConsentOutcome::Denied)
                    }
                    ConsentDecisionResult::Timeout => Err(ConsentOutcome::TimedOut),
                    ConsentDecisionResult::Failed => Err(ConsentOutcome::HandlerFailed),
                }
            }
        }
    }

    fn handle_resources_list(&mut self, id: &RequestId) -> String {
        let result = ListResourcesResult {
            resources: vec![
                ResourceDefinition {
                    uri: RESOURCE_DOCUMENT_INFO_URI.to_owned(),
                    name: String::from("document-info"),
                    title: Some(String::from("Document info")),
                    description: Some(String::from(
                        "Current document metadata, counts, page, selection, and history state.",
                    )),
                    mime_type: Some(String::from("application/json")),
                },
                ResourceDefinition {
                    uri: RESOURCE_DOCUMENT_TREE_URI.to_owned(),
                    name: String::from("document-tree"),
                    title: Some(String::from("Document tree")),
                    description: Some(String::from(
                        "Layer tree of the current page with bounded depth and node count.",
                    )),
                    mime_type: Some(String::from("application/json")),
                },
                ResourceDefinition {
                    uri: RESOURCE_TOOLS_URI.to_owned(),
                    name: String::from("tools"),
                    title: Some(String::from("Tool schemas")),
                    description: Some(String::from(
                        "Available tools with input and output JSON Schemas.",
                    )),
                    mime_type: Some(String::from("application/json")),
                },
            ],
            next_cursor: None,
        };
        serialize_success_or_internal(id, &result)
    }

    fn handle_resources_read(&mut self, id: &RequestId, params: Option<Value>) -> String {
        let Some(Value::Object(object)) = params else {
            return error_text(
                id,
                INVALID_PARAMS,
                "resources/read params must be an object",
            );
        };
        let Some(Value::String(uri)) = object.get("uri") else {
            return error_text(id, INVALID_PARAMS, "resources/read requires a uri");
        };
        if uri.is_empty() || uri.len() > MAX_RESOURCE_URI_BYTES {
            return error_text(id, INVALID_PARAMS, "invalid resource uri");
        }
        match uri.as_str() {
            RESOURCE_DOCUMENT_INFO_URI => self.resource_from_tool(id, uri, "document_info"),
            RESOURCE_DOCUMENT_TREE_URI => self.resource_from_tool(id, uri, "get_tree"),
            RESOURCE_TOOLS_URI => {
                let value = json!({"tools": self.tool_definitions()});
                resource_result(id, uri, &value)
            }
            other => error_text(
                id,
                RESOURCE_NOT_FOUND,
                &format!("unknown resource: {other}"),
            ),
        }
    }

    fn resource_from_tool(&mut self, id: &RequestId, uri: &str, tool: &str) -> String {
        match self.execute_tool(tool, Value::Object(Map::new())) {
            Ok(value) => resource_result(id, uri, &value),
            Err(error) => serialize_response(&JsonRpcResponse::error(
                id.clone(),
                JsonRpcError::with_data(error.code(), error.to_string(), json!({"resource": uri})),
            )),
        }
    }

    fn handle_prompts_list(&mut self, id: &RequestId) -> String {
        let result = ListPromptsResult {
            prompts: vec![
                PromptDefinition {
                    name: PROMPT_INSPECT_DOCUMENT.to_owned(),
                    title: Some(String::from("Inspect document")),
                    description: Some(String::from(
                        "Inspect the current document structure, selection, and tools.",
                    )),
                    arguments: vec![PromptArgument {
                        name: String::from("focus"),
                        description: Some(String::from(
                            "Optional node id or page name to focus the inspection on.",
                        )),
                        required: false,
                    }],
                },
                PromptDefinition {
                    name: PROMPT_EDIT_NODE.to_owned(),
                    title: Some(String::from("Edit node")),
                    description: Some(String::from("Plan and apply a change to a document node.")),
                    arguments: vec![
                        PromptArgument {
                            name: String::from("node_id"),
                            description: Some(String::from("Identifier of the node to edit.")),
                            required: true,
                        },
                        PromptArgument {
                            name: String::from("change"),
                            description: Some(String::from("Description of the change to apply.")),
                            required: true,
                        },
                    ],
                },
            ],
            next_cursor: None,
        };
        serialize_success_or_internal(id, &result)
    }

    fn handle_prompts_get(&mut self, id: &RequestId, params: Option<Value>) -> String {
        let Some(Value::Object(object)) = params else {
            return error_text(id, INVALID_PARAMS, "prompts/get params must be an object");
        };
        let Some(Value::String(name)) = object.get("name") else {
            return error_text(id, INVALID_PARAMS, "prompts/get requires a prompt name");
        };
        if name.is_empty() || name.len() > MAX_PROMPT_NAME_BYTES {
            return error_text(id, INVALID_PARAMS, "invalid prompt name");
        }
        let arguments = match parse_prompt_arguments(object.get("arguments")) {
            Ok(arguments) => arguments,
            Err(message) => return error_text(id, INVALID_PARAMS, message),
        };
        match name.as_str() {
            PROMPT_INSPECT_DOCUMENT => {
                let text = match arguments.get("focus") {
                    Some(focus) if !focus.is_empty() => format!(
                        "Inspect the current OpenPencil document, focusing on {focus}. Start with the {RESOURCE_DOCUMENT_INFO_URI} resource and get_tree, then summarize pages, selection, and relevant node details."
                    ),
                    _ => format!(
                        "Inspect the current OpenPencil document. Start with the {RESOURCE_DOCUMENT_INFO_URI} resource and get_tree, then summarize pages, selection, and relevant node details."
                    ),
                };
                prompt_result(id, "Inspect the current OpenPencil document.", text)
            }
            PROMPT_EDIT_NODE => {
                let Some(node_id) = arguments.get("node_id") else {
                    return error_text(
                        id,
                        INVALID_PARAMS,
                        "prompt edit-node requires argument node_id",
                    );
                };
                let Some(change) = arguments.get("change") else {
                    return error_text(
                        id,
                        INVALID_PARAMS,
                        "prompt edit-node requires argument change",
                    );
                };
                if node_id.is_empty() || change.is_empty() {
                    return error_text(id, INVALID_PARAMS, "prompt arguments must not be empty");
                }
                let text = format!(
                    "Edit node {node_id} in the current OpenPencil document: {change}. Read the node with get_node first, apply the change with update_node, and verify the result."
                );
                prompt_result(id, "Edit a node in the OpenPencil document.", text)
            }
            other => error_text(id, INVALID_PARAMS, &format!("unknown prompt: {other}")),
        }
    }
}

enum ReadEvent {
    Message(String),
    ProtocolError(String),
    Error(McpError),
}

fn read_loop<R: BufRead>(
    reader: &mut R,
    limits: &JsonLimits,
    cancellations: &CancellationHandle,
    events: &Sender<ReadEvent>,
) {
    loop {
        match read_ndjson_line(reader, limits.max_message_bytes) {
            Ok(None) => break,
            Ok(Some(line)) => {
                if let Some(id) = cancellation_from_message(&line, limits) {
                    cancellations.cancel(id);
                    continue;
                }
                if events.send(ReadEvent::Message(line)).is_err() {
                    break;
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
                if events
                    .send(ReadEvent::ProtocolError(serialize_response(&response)))
                    .is_err()
                {
                    break;
                }
            }
            Err(FramingError::InvalidUtf8) => {
                let response = JsonRpcResponse::error(
                    RequestId::Null,
                    JsonRpcError::new(PARSE_ERROR, "message is not valid UTF-8"),
                );
                if events
                    .send(ReadEvent::ProtocolError(serialize_response(&response)))
                    .is_err()
                {
                    break;
                }
            }
            Err(FramingError::Io(message)) => {
                let _ = events.send(ReadEvent::Error(McpError::Io(message)));
                break;
            }
            Err(FramingError::Serialize(message)) => {
                let _ = events.send(ReadEvent::Error(McpError::Serialization(message)));
                break;
            }
        }
    }
}

/// Extracts a cancellation request id from a raw JSON-RPC notification line.
pub(crate) fn cancellation_from_message(message: &str, limits: &JsonLimits) -> Option<RequestId> {
    if !message.contains("notifications/cancelled") && !message.contains("$/cancelRequest") {
        return None;
    }
    match parse_message(message, limits) {
        Ok(JsonRpcMessage::Notification(notification)) => {
            cancellation_from_notification(&notification)
        }
        _ => None,
    }
}

fn cancellation_from_notification(notification: &JsonRpcNotification) -> Option<RequestId> {
    match notification.method.as_str() {
        "notifications/cancelled" => {
            let params = notification.params.as_ref()?;
            serde_json::from_value::<CancelledNotificationParams>(params.clone())
                .ok()
                .map(|parsed| parsed.request_id)
        }
        "$/cancelRequest" => {
            let params = notification.params.as_ref()?;
            serde_json::from_value::<CancelRequestParams>(params.clone())
                .ok()
                .map(|parsed| parsed.id)
        }
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum ConsentOutcome {
    Denied,
    TimedOut,
    HandlerFailed,
}

enum ConsentDecisionResult {
    Decision(FileConsentDecision),
    Timeout,
    Failed,
}

fn wait_for_consent(
    handler: Arc<dyn FileConsentHandler>,
    request: FileConsentRequest,
    timeout: Duration,
) -> ConsentDecisionResult {
    let (tx, rx) = mpsc::channel();
    let spawned = thread::Builder::new()
        .name(String::from("open-pencil-mcp-consent"))
        .spawn(move || {
            let decision = handler.decide(&request);
            let _ = tx.send(decision);
        });
    if spawned.is_err() {
        return ConsentDecisionResult::Failed;
    }
    match rx.recv_timeout(timeout) {
        Ok(decision) => ConsentDecisionResult::Decision(decision),
        Err(RecvTimeoutError::Timeout) => ConsentDecisionResult::Timeout,
        Err(RecvTimeoutError::Disconnected) => ConsentDecisionResult::Failed,
    }
}

fn extract_file_paths(arguments: &Value) -> Vec<String> {
    let Some(object) = arguments.as_object() else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    for key in ["path", "output", "input"] {
        if let Some(Value::String(path)) = object.get(key)
            && !path.is_empty()
        {
            paths.push(path.clone());
        }
    }
    paths
}

fn consent_denied_text(
    id: &RequestId,
    tool: &str,
    access: FileAccess,
    paths: &[String],
    outcome: ConsentOutcome,
) -> String {
    let (reason, detail) = match outcome {
        ConsentOutcome::Denied => ("denied", "file access consent denied"),
        ConsentOutcome::TimedOut => ("timeout", "file access consent timed out"),
        ConsentOutcome::HandlerFailed => ("handler_failed", "file access consent handler failed"),
    };
    let message = format!("access denied: {detail} for tool {tool}");
    serialize_response(&JsonRpcResponse::error(
        id.clone(),
        JsonRpcError::with_data(
            TOOL_ACCESS_DENIED,
            message,
            json!({
                "tool": tool,
                "access": access.as_str(),
                "paths": paths,
                "reason": reason
            }),
        ),
    ))
}

struct ProgressTicker {
    stop: Option<Sender<()>>,
    handle: Option<JoinHandle<()>>,
}

impl ProgressTicker {
    fn start(
        token: ProgressToken,
        tool: String,
        notifications: NotificationBus,
        cancelled: Arc<AtomicBool>,
        interval: Duration,
    ) -> Self {
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let interval = interval.max(Duration::from_millis(1));
        let handle = thread::Builder::new()
            .name(String::from("open-pencil-mcp-progress"))
            .spawn(move || {
                let mut tick: u32 = 0;
                loop {
                    match stop_rx.recv_timeout(interval) {
                        Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                    if cancelled.load(Ordering::SeqCst) {
                        break;
                    }
                    tick = tick.saturating_add(1);
                    let progress = f64::from(tick.min(90)) / 100.0;
                    notifications.emit(&progress_notification(
                        token.clone(),
                        progress,
                        Some(1.0),
                        format!("running {tool}"),
                    ));
                }
            })
            .ok();
        Self {
            stop: Some(stop_tx),
            handle,
        }
    }

    fn stop_and_join(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }

    fn finish(mut self) {
        self.stop_and_join();
    }
}

impl Drop for ProgressTicker {
    fn drop(&mut self) {
        self.stop_and_join();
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

pub(crate) fn serialize_response(response: &JsonRpcResponse) -> String {
    serde_json::to_string(response).unwrap_or_else(|_| {
        String::from(
            r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32603,"message":"serialization failed"}}"#,
        )
    })
}

fn serialize_notification(notification: &JsonRpcNotification) -> String {
    serde_json::to_string(notification)
        .unwrap_or_else(|_| String::from(r#"{"jsonrpc":"2.0","method":"notifications/progress"}"#))
}

fn progress_notification(
    token: ProgressToken,
    progress: f64,
    total: Option<f64>,
    message: String,
) -> JsonRpcNotification {
    let mut params = Map::new();
    params.insert(
        "progressToken".to_owned(),
        serde_json::to_value(token).unwrap_or(Value::Null),
    );
    params.insert("progress".to_owned(), json!(progress));
    if let Some(total) = total {
        params.insert("total".to_owned(), json!(total));
    }
    params.insert("message".to_owned(), Value::String(message));
    JsonRpcNotification {
        jsonrpc: JSONRPC_VERSION.to_owned(),
        method: String::from("notifications/progress"),
        params: Some(Value::Object(params)),
    }
}

fn validate_progress_token(object: &Map<String, Value>) -> Result<Option<ProgressToken>, String> {
    let Some(meta) = object.get("_meta") else {
        return Ok(None);
    };
    if meta.is_null() {
        return Ok(None);
    }
    let Some(meta) = meta.as_object() else {
        return Err(String::from("_meta must be an object"));
    };
    let Some(token) = meta.get("progressToken") else {
        return Ok(None);
    };
    if token.is_null() {
        return Ok(None);
    }
    ProgressToken::from_value(token).map(Some)
}

fn parse_prompt_arguments(value: Option<&Value>) -> Result<BTreeMap<String, String>, &'static str> {
    let Some(value) = value else {
        return Ok(BTreeMap::new());
    };
    if value.is_null() {
        return Ok(BTreeMap::new());
    }
    let Some(object) = value.as_object() else {
        return Err("prompt arguments must be an object");
    };
    let mut arguments = BTreeMap::new();
    for (key, value) in object {
        if key.is_empty() || key.len() > MAX_PROMPT_NAME_BYTES {
            return Err("invalid prompt argument name");
        }
        let Some(text) = value.as_str() else {
            return Err("prompt argument values must be strings");
        };
        if text.len() > MAX_PROMPT_ARGUMENT_BYTES {
            return Err("prompt argument value exceeds the size limit");
        }
        arguments.insert(key.clone(), text.to_owned());
    }
    Ok(arguments)
}

fn resource_result(id: &RequestId, uri: &str, value: &Value) -> String {
    let text = serde_json::to_string(value).unwrap_or_else(|_| String::from("{}"));
    let result = ReadResourceResult {
        contents: vec![ResourceContents {
            uri: uri.to_owned(),
            mime_type: Some(String::from("application/json")),
            text: Some(text),
            blob: None,
        }],
    };
    serialize_success_or_internal(id, &result)
}

fn prompt_result(id: &RequestId, description: &str, text: String) -> String {
    let result = GetPromptResult {
        description: Some(description.to_owned()),
        messages: vec![PromptMessage {
            role: PromptRole::User,
            content: PromptContent::Text { text },
        }],
    };
    serialize_success_or_internal(id, &result)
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
