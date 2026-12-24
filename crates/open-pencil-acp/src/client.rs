//! ACP client actor: process/transport lifecycle, session operations, questions, and policy.

mod questions;
mod session;
mod wire;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema::{
    AuthCapabilities, ClientCapabilities, CreateElicitationResponse, ElicitationAcceptAction,
    ElicitationAction, ElicitationCapabilities, ElicitationContentValue,
    ElicitationFormCapabilities, FileSystemCapabilities, Implementation, InitializeRequest,
    RequestPermissionOutcome, RequestPermissionResponse, SelectedPermissionOutcome,
};
use serde_json::{Map, Value, json};
use tokio::io::AsyncRead;
use tokio::sync::{Notify, mpsc, oneshot};

use crate::audit::{AuditConfig, AuditLogger};
use crate::elicitation::{
    ElicitationForm, MAX_ELICITATION_REQUEST_BYTES, has_disallowed_controls,
    parse_elicitation_schema, schema_hash, validate_elicitation_content,
    validate_elicitation_message,
};
use crate::error::AcpError;
use crate::event::{AcpEvent, AcpUpdate, AuditEvent, AuditKind};
use crate::framing::{LineError, LineReader};
use crate::jsonrpc::{
    INVALID_PARAMS, INVALID_REQUEST, JsonRpcId, MAX_JSON_DEPTH, METHOD_NOT_FOUND, RpcMessage,
    error_line, json_exceeds_limit, notification_line, parse_json_strict, parse_rpc_message,
    request_line, success_line,
};
use crate::policy::{
    McpServerConfig, OwnToolPolicy, has_validated_own_server, opencode_tool_identity,
    validate_mcp_servers_json,
};
use crate::question::{
    ElicitationContent, ElicitationValue, InitializeInfo, ModeKind, PermissionOption,
    PermissionOptionKind, PromptOutcome, Question, QuestionId, QuestionOutcome, QuestionRequest,
    QuestionResponse, SessionConfigOptionInfo, SessionConfigOptionKind, SessionInfo, ToolCallInfo,
    classify_mode,
};
use crate::transport::{AcpTransport, writer_task};
use crate::update::{
    clip_chars, parse_config_options, parse_session_info, parse_session_notification,
    parse_tool_call_info,
};
use wire::{mode_state, parse_initialize_response, parse_prompt_response};

const MAX_PENDING_ELICITATIONS_PER_PROCESS: usize = 4;
const MAX_PENDING_PERMISSIONS_PER_SESSION: usize = 4;
const MAX_PENDING_PERMISSIONS_PER_PROCESS: usize = 16;
const MAX_ACTIVE_TOOL_CALLS: usize = 256;
const MAX_MALFORMED_MESSAGES: usize = 16;
const MAX_PERMISSION_OPTIONS: usize = 32;
const MAX_PROMPT_BYTES: usize = 256 * 1024;
const PARSE_ERROR: i64 = -32700;
const REQUEST_CANCELLED: i64 = -32800;

/// Configuration for one ACP connection to `opencode`.
#[derive(Debug, Clone)]
pub struct AcpConfig {
    /// Isolated agent workspace used as process cwd and session cwd.
    pub workspace: PathBuf,
    /// Absolute path to the `opencode` executable; discovered on `PATH` when `None`.
    pub program: Option<PathBuf>,
    /// Deadline for initialize/session/mode requests.
    pub request_timeout: Duration,
    /// Deadline for the person to answer a tool permission request.
    pub permission_timeout: Duration,
    /// Deadline for the person to answer an elicitation form.
    pub elicitation_timeout: Duration,
    /// Optional deadline for a prompt turn; `None` keeps long turns unbounded.
    pub prompt_timeout: Option<Duration>,
    /// Maximum bytes in one incoming agent line (default 1 MiB).
    pub max_message_bytes: usize,
    /// Bounded event queue capacity.
    pub event_queue_capacity: usize,
    /// Exact URL of OpenPencil's own HTTP MCP server, when linked to sessions.
    pub own_mcp_url: Option<String>,
    /// Bearer token for OpenPencil's own HTTP MCP server.
    pub own_mcp_token: Option<String>,
    /// Policy for auto-allowing own MCP tool calls once.
    pub own_tool_policy: OwnToolPolicy,
    /// Optional private JSONL audit log for elicitation, permission, and mode decisions.
    pub audit_log: Option<AuditConfig>,
    /// Move sessions opened in never-asking/unknown modes to an asking mode before use.
    pub enforce_asking_mode: bool,
    /// Answer every tool permission request with an allow option without asking the person.
    pub auto_allow_permissions: bool,
    /// Client name advertised in `initialize`.
    pub client_name: String,
    /// Client version advertised in `initialize`.
    pub client_version: String,
}

impl AcpConfig {
    /// Creates a configuration with conservative defaults for `workspace`.
    #[must_use]
    pub fn new(workspace: impl Into<PathBuf>) -> Self {
        Self {
            workspace: workspace.into(),
            program: None,
            request_timeout: Duration::from_secs(60),
            permission_timeout: Duration::from_secs(60),
            elicitation_timeout: Duration::from_secs(300),
            prompt_timeout: None,
            max_message_bytes: 1024 * 1024,
            event_queue_capacity: 512,
            own_mcp_url: None,
            own_mcp_token: None,
            own_tool_policy: OwnToolPolicy::safe_default(),
            audit_log: None,
            enforce_asking_mode: true,
            auto_allow_permissions: false,
            client_name: "OpenPencil".to_owned(),
            client_version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }

    /// Sets an absolute path to the `opencode` executable.
    #[must_use]
    pub fn with_program(mut self, program: impl Into<PathBuf>) -> Self {
        self.program = Some(program.into());
        self
    }

    /// Sets the request timeout.
    #[must_use]
    pub fn with_request_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = timeout;
        self
    }

    /// Sets the permission question timeout.
    #[must_use]
    pub fn with_permission_timeout(mut self, timeout: Duration) -> Self {
        self.permission_timeout = timeout;
        self
    }

    /// Sets the elicitation question timeout.
    #[must_use]
    pub fn with_elicitation_timeout(mut self, timeout: Duration) -> Self {
        self.elicitation_timeout = timeout;
        self
    }

    /// Sets the optional prompt turn timeout.
    #[must_use]
    pub fn with_prompt_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.prompt_timeout = timeout;
        self
    }

    /// Sets the incoming line byte limit.
    #[must_use]
    pub fn with_max_message_bytes(mut self, max_message_bytes: usize) -> Self {
        self.max_message_bytes = max_message_bytes;
        self
    }

    /// Sets the event queue capacity.
    #[must_use]
    pub fn with_event_queue_capacity(mut self, capacity: usize) -> Self {
        self.event_queue_capacity = capacity;
        self
    }

    /// Sets the exact URL of OpenPencil's own HTTP MCP server.
    #[must_use]
    pub fn with_own_mcp_url(mut self, url: impl Into<String>) -> Self {
        self.own_mcp_url = Some(url.into());
        self
    }

    /// Sets the bearer token for OpenPencil's own HTTP MCP server.
    #[must_use]
    pub fn with_own_mcp_token(mut self, token: impl Into<String>) -> Self {
        self.own_mcp_token = Some(token.into());
        self
    }

    /// Sets the own-tool auto-allow policy.
    #[must_use]
    pub fn with_own_tool_policy(mut self, policy: OwnToolPolicy) -> Self {
        self.own_tool_policy = policy;
        self
    }

    /// Enables or disables moving sessions out of never-asking modes.
    #[must_use]
    pub fn with_enforce_asking_mode(mut self, enforce: bool) -> Self {
        self.enforce_asking_mode = enforce;
        self
    }

    /// Auto-allows every tool permission request without asking the person.
    #[must_use]
    pub fn with_auto_allow_permissions(mut self, auto_allow: bool) -> Self {
        self.auto_allow_permissions = auto_allow;
        self
    }

    /// Enables a private JSONL audit log for elicitation, permission, and mode decisions.
    #[must_use]
    pub fn with_audit_log(mut self, config: AuditConfig) -> Self {
        self.audit_log = Some(config);
        self
    }

    fn validate(&self) -> Result<(), AcpError> {
        if !self.workspace.is_absolute() {
            return Err(AcpError::InvalidConfig(
                "workspace must be an absolute path".to_owned(),
            ));
        }
        if self.workspace.to_str().is_none() {
            return Err(AcpError::InvalidConfig(
                "workspace path must be valid UTF-8".to_owned(),
            ));
        }
        let meta = std::fs::metadata(&self.workspace).map_err(|error| {
            AcpError::InvalidConfig(format!("workspace is unreadable: {error}"))
        })?;
        if !meta.is_dir() {
            return Err(AcpError::InvalidConfig(
                "workspace must be a directory".to_owned(),
            ));
        }
        if self.request_timeout.is_zero()
            || self.permission_timeout.is_zero()
            || self.elicitation_timeout.is_zero()
            || self.prompt_timeout.is_some_and(|timeout| timeout.is_zero())
        {
            return Err(AcpError::InvalidConfig(
                "timeouts must be greater than zero".to_owned(),
            ));
        }
        if !(512..=16 * 1024 * 1024).contains(&self.max_message_bytes) {
            return Err(AcpError::InvalidConfig(
                "max_message_bytes must be between 512 bytes and 16 MiB".to_owned(),
            ));
        }
        if !(16..=65_536).contains(&self.event_queue_capacity) {
            return Err(AcpError::InvalidConfig(
                "event_queue_capacity must be between 16 and 65536".to_owned(),
            ));
        }
        if let Some(url) = &self.own_mcp_url
            && (!(url.starts_with("http://") || url.starts_with("https://"))
                || url.len() > 2048
                || url.chars().any(|ch| ch.is_whitespace() || ch.is_control()))
        {
            return Err(AcpError::InvalidConfig(
                "own MCP URL must be a bounded HTTP(S) URL".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Event receiver returned with an [`AcpClient`].
pub type AcpEvents = mpsc::Receiver<AcpEvent>;

/// A cloneable handle to a running ACP connection actor.
#[derive(Clone)]
pub struct AcpClient {
    inner: Arc<ClientInner>,
}

struct ClientInner {
    tx: mpsc::Sender<ClientCommand>,
}

impl Drop for ClientInner {
    fn drop(&mut self) {
        let _ = self.tx.try_send(ClientCommand::Shutdown { reply: None });
    }
}

impl AcpClient {
    /// Spawns `opencode acp` in `config.workspace` and returns the client and event stream.
    pub async fn connect(config: AcpConfig) -> Result<(Self, AcpEvents), AcpError> {
        config.validate()?;
        crate::managed_config::ensure_managed_config(&config.workspace)?;
        let transport = AcpTransport::spawn_opencode(&config).await?;
        Self::start_actor(config, transport).await
    }

    /// Starts the client over an existing transport (used by tests and embedding).
    pub async fn connect_with_transport(
        config: AcpConfig,
        transport: AcpTransport,
    ) -> Result<(Self, AcpEvents), AcpError> {
        config.validate()?;
        Self::start_actor(config, transport).await
    }

    async fn start_actor(
        config: AcpConfig,
        transport: AcpTransport,
    ) -> Result<(Self, AcpEvents), AcpError> {
        let (reader, writer, control) = transport.into_parts();
        let (internal_tx, internal_rx) = mpsc::channel(256);
        let (writer_tx, writer_rx) = mpsc::channel(64);
        let (events_tx, events_rx) = mpsc::channel(config.event_queue_capacity);
        let (writer_err_tx, writer_err_rx) = mpsc::channel(4);
        tokio::spawn(writer_task(writer, writer_rx, writer_err_tx));
        let error_forward_tx = internal_tx.clone();
        tokio::spawn(async move {
            let mut writer_err_rx = writer_err_rx;
            if let Some(error) = writer_err_rx.recv().await {
                let _ = error_forward_tx
                    .send(InternalEvent::WriteError(error))
                    .await;
            }
        });
        let shutdown_notify = match control {
            Some(control) => {
                let notify = control.shutdown;
                let mut exit_rx = control.exit_rx;
                let exit_tx = internal_tx.clone();
                tokio::spawn(async move {
                    if let Some(exit) = exit_rx.recv().await {
                        let _ = exit_tx.send(InternalEvent::ProcessExited(exit.code)).await;
                    }
                });
                Some(notify)
            }
            None => None,
        };
        let reader_tx = internal_tx.clone();
        let max_bytes = config.max_message_bytes;
        tokio::spawn(reader_task(reader, max_bytes, reader_tx));
        let (command_tx, command_rx) = mpsc::channel(32);
        let audit = match &config.audit_log {
            Some(audit_config) => Some(
                AuditLogger::open(audit_config.clone())
                    .map_err(|error| AcpError::InvalidConfig(format!("audit log: {error}")))?,
            ),
            None => None,
        };
        let actor = Actor {
            config,
            audit,
            writer_tx: Some(writer_tx),
            events_tx,
            internal_tx,
            shutdown_notify,
            pending_outgoing: HashMap::new(),
            pending_questions: HashMap::new(),
            sessions: HashMap::new(),
            child_sessions: HashMap::new(),
            request_id_prefix: request_id_prefix(),
            initialized: false,
            agent_info: None,
            next_request: 0,
            next_question: 0,
            malformed_events: 0,
            process_exited: false,
            shutdown_seen: false,
        };
        tokio::spawn(actor.run(command_rx, internal_rx));
        Ok((
            Self {
                inner: Arc::new(ClientInner { tx: command_tx }),
            },
            events_rx,
        ))
    }

    async fn call<T>(
        &self,
        make: impl FnOnce(oneshot::Sender<Result<T, AcpError>>) -> ClientCommand,
    ) -> Result<T, AcpError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.inner
            .tx
            .send(make(reply_tx))
            .await
            .map_err(|_| AcpError::Closed)?;
        reply_rx.await.map_err(|_| AcpError::Closed)?
    }

    /// Performs ACP `initialize` with minimal client capabilities, including `elicitation.form`.
    pub async fn initialize(&self) -> Result<InitializeInfo, AcpError> {
        self.call(|reply| ClientCommand::Initialize { reply }).await
    }

    /// Opens a new ACP session in the configured workspace.
    pub async fn new_session(
        &self,
        mcp_servers: Vec<McpServerConfig>,
    ) -> Result<AcpSession, AcpError> {
        let info = self
            .call(|reply| ClientCommand::NewSession { mcp_servers, reply })
            .await?;
        Ok(AcpSession {
            client: self.clone(),
            info,
        })
    }

    /// Resumes an existing ACP session.
    pub async fn resume_session(
        &self,
        session_id: impl Into<String>,
        mcp_servers: Vec<McpServerConfig>,
    ) -> Result<AcpSession, AcpError> {
        let info = self
            .call(|reply| ClientCommand::ResumeSession {
                session_id: session_id.into(),
                mcp_servers,
                reply,
            })
            .await?;
        Ok(AcpSession {
            client: self.clone(),
            info,
        })
    }

    /// Loads an existing ACP session and replays its history through `session/load`.
    pub async fn load_session(
        &self,
        session_id: impl Into<String>,
        mcp_servers: Vec<McpServerConfig>,
    ) -> Result<AcpSession, AcpError> {
        let info = self
            .call(|reply| ClientCommand::LoadSession {
                session_id: session_id.into(),
                mcp_servers,
                reply,
            })
            .await?;
        Ok(AcpSession {
            client: self.clone(),
            info,
        })
    }

    /// Sends a text prompt in `session_id`; updates stream through the event receiver.
    pub async fn prompt(
        &self,
        session_id: impl Into<String>,
        text: impl Into<String>,
    ) -> Result<PromptOutcome, AcpError> {
        self.call(|reply| ClientCommand::Prompt {
            session_id: session_id.into(),
            text: text.into(),
            reply,
        })
        .await
    }

    /// Sends `session/cancel` and cancels pending questions of the session.
    pub async fn cancel(&self, session_id: impl Into<String>) -> Result<(), AcpError> {
        self.call(|reply| ClientCommand::Cancel {
            session_id: session_id.into(),
            reply,
        })
        .await
    }

    /// Answers a pending question by its app-level id.
    pub async fn answer(
        &self,
        question_id: QuestionId,
        response: QuestionResponse,
    ) -> Result<(), AcpError> {
        self.call(|reply| ClientCommand::Answer {
            question_id,
            response,
            reply,
        })
        .await
    }

    /// Changes the session mode; never-asking/unknown modes need `confirmed = true`.
    pub async fn set_mode(
        &self,
        session_id: impl Into<String>,
        mode_id: impl Into<String>,
        confirmed: bool,
    ) -> Result<(), AcpError> {
        self.call(|reply| ClientCommand::SetMode {
            session_id: session_id.into(),
            mode_id: mode_id.into(),
            confirmed,
            reply,
        })
        .await
    }

    /// Changes a session configuration option; unsafe mode values need `confirmed = true`.
    pub async fn set_config_option(
        &self,
        session_id: impl Into<String>,
        config_id: impl Into<String>,
        value: impl Into<String>,
        confirmed: bool,
    ) -> Result<Vec<SessionConfigOptionInfo>, AcpError> {
        self.call(|reply| ClientCommand::SetConfigOption {
            session_id: session_id.into(),
            config_id: config_id.into(),
            value: value.into(),
            confirmed,
            reply,
        })
        .await
    }

    /// Gracefully cancels questions, stops the agent process tree, and closes the connection.
    pub async fn shutdown(&self) -> Result<(), AcpError> {
        self.call(|reply| ClientCommand::Shutdown { reply: Some(reply) })
            .await
    }
}

/// A handle to an opened ACP session.
#[derive(Clone)]
pub struct AcpSession {
    client: AcpClient,
    info: SessionInfo,
}

impl AcpSession {
    /// The agent session id.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.info.session_id
    }

    /// Information reported when the session opened.
    #[must_use]
    pub fn info(&self) -> &SessionInfo {
        &self.info
    }

    /// Sends a text prompt in this session.
    pub async fn prompt(&self, text: impl Into<String>) -> Result<PromptOutcome, AcpError> {
        self.client.prompt(self.id(), text).await
    }

    /// Cancels this session's current turn.
    pub async fn cancel(&self) -> Result<(), AcpError> {
        self.client.cancel(self.id()).await
    }

    /// Answers a pending question from this connection.
    pub async fn answer(
        &self,
        question_id: QuestionId,
        response: QuestionResponse,
    ) -> Result<(), AcpError> {
        self.client.answer(question_id, response).await
    }

    /// Changes this session's mode.
    pub async fn set_mode(
        &self,
        mode_id: impl Into<String>,
        confirmed: bool,
    ) -> Result<(), AcpError> {
        self.client.set_mode(self.id(), mode_id, confirmed).await
    }

    /// Changes one of this session's configuration options.
    pub async fn set_config_option(
        &self,
        config_id: impl Into<String>,
        value: impl Into<String>,
        confirmed: bool,
    ) -> Result<Vec<SessionConfigOptionInfo>, AcpError> {
        self.client
            .set_config_option(self.id(), config_id, value, confirmed)
            .await
    }
}

enum ClientCommand {
    Initialize {
        reply: oneshot::Sender<Result<InitializeInfo, AcpError>>,
    },
    NewSession {
        mcp_servers: Vec<McpServerConfig>,
        reply: oneshot::Sender<Result<SessionInfo, AcpError>>,
    },
    ResumeSession {
        session_id: String,
        mcp_servers: Vec<McpServerConfig>,
        reply: oneshot::Sender<Result<SessionInfo, AcpError>>,
    },
    LoadSession {
        session_id: String,
        mcp_servers: Vec<McpServerConfig>,
        reply: oneshot::Sender<Result<SessionInfo, AcpError>>,
    },
    Prompt {
        session_id: String,
        text: String,
        reply: oneshot::Sender<Result<PromptOutcome, AcpError>>,
    },
    Cancel {
        session_id: String,
        reply: oneshot::Sender<Result<(), AcpError>>,
    },
    Answer {
        question_id: QuestionId,
        response: QuestionResponse,
        reply: oneshot::Sender<Result<(), AcpError>>,
    },
    SetMode {
        session_id: String,
        mode_id: String,
        confirmed: bool,
        reply: oneshot::Sender<Result<(), AcpError>>,
    },
    SetConfigOption {
        session_id: String,
        config_id: String,
        value: String,
        confirmed: bool,
        reply: oneshot::Sender<Result<Vec<SessionConfigOptionInfo>, AcpError>>,
    },
    Shutdown {
        reply: Option<oneshot::Sender<Result<(), AcpError>>>,
    },
}

pub(crate) enum InternalEvent {
    Message(Value),
    Malformed(String),
    LineTooLarge,
    TransportFailed(String),
    ReadClosed,
    WriteError(String),
    ProcessExited(Option<i32>),
    RequestTimeout(JsonRpcId),
    QuestionTimeout(QuestionId),
}

struct OpenSessionRequest {
    mcp_servers: Vec<McpServerConfig>,
    resume_id: Option<String>,
    load: bool,
}

enum OutgoingKind {
    Initialize {
        reply: oneshot::Sender<Result<InitializeInfo, AcpError>>,
    },
    OpenSession {
        open: OpenSessionRequest,
        reply: oneshot::Sender<Result<SessionInfo, AcpError>>,
    },
    ModeFix {
        open: OpenSessionRequest,
        session_info: SessionInfo,
        target_mode: String,
        reply: oneshot::Sender<Result<SessionInfo, AcpError>>,
    },
    Prompt {
        session_id: String,
        reply: oneshot::Sender<Result<PromptOutcome, AcpError>>,
    },
    SetMode {
        session_id: String,
        mode_id: String,
        reply: oneshot::Sender<Result<(), AcpError>>,
    },
    SetConfigOption {
        session_id: String,
        confirmed: bool,
        reply: oneshot::Sender<Result<Vec<SessionConfigOptionInfo>, AcpError>>,
    },
    ModeRevert {
        session_id: String,
        target_mode: String,
    },
}

struct PendingOutgoing {
    method: String,
    kind: OutgoingKind,
}

enum PendingQuestionKind {
    Elicitation {
        form: ElicitationForm,
        schema_hash: String,
        field_count: usize,
        field_type_counts: BTreeMap<String, usize>,
    },
    Permission {
        options: Vec<PermissionOption>,
    },
}

struct PendingQuestion {
    id: QuestionId,
    session_id: String,
    rpc_id: JsonRpcId,
    asked_at: Instant,
    tool_call_id: Option<String>,
    kind: PendingQuestionKind,
}

struct ToolRecord {
    own: bool,
    tool_name: Option<String>,
}

struct SessionState {
    info: SessionInfo,
    turn: u64,
    active_tools: HashMap<String, ToolRecord>,
    questions_allowed: bool,
    own_mcp_configured: bool,
    safe_mode: Option<String>,
}

struct ModeState {
    config_id: Option<String>,
    current: String,
    available: Vec<String>,
}

struct Actor {
    config: AcpConfig,
    audit: Option<AuditLogger>,
    writer_tx: Option<mpsc::Sender<String>>,
    events_tx: mpsc::Sender<AcpEvent>,
    internal_tx: mpsc::Sender<InternalEvent>,
    shutdown_notify: Option<Arc<Notify>>,
    pending_outgoing: HashMap<JsonRpcId, PendingOutgoing>,
    pending_questions: HashMap<QuestionId, PendingQuestion>,
    sessions: HashMap<String, SessionState>,
    child_sessions: HashMap<String, String>,
    request_id_prefix: String,
    initialized: bool,
    agent_info: Option<InitializeInfo>,
    next_request: u64,
    next_question: u64,
    malformed_events: usize,
    process_exited: bool,
    shutdown_seen: bool,
}

impl Actor {
    async fn run(
        mut self,
        mut commands: mpsc::Receiver<ClientCommand>,
        mut internal: mpsc::Receiver<InternalEvent>,
    ) {
        loop {
            tokio::select! {
                command = commands.recv() => {
                    let Some(command) = command else {
                        self.shutdown_graceful(&mut internal).await;
                        break;
                    };
                    if self.handle_command(command, &mut internal).await {
                        break;
                    }
                }
                event = internal.recv() => {
                    match event {
                        Some(event) => {
                            if self.handle_internal(event).await {
                                break;
                            }
                        }
                        None => break,
                    }
                }
            }
        }
    }

    async fn emit(&mut self, event: AcpEvent) {
        if let AcpEvent::Audit(record) = &event
            && let Some(logger) = &mut self.audit
            && let Err(error) = logger.log(record)
        {
            tracing::warn!(target: "open_pencil_acp.audit", "cannot write audit record: {error}");
        }
        if self.events_tx.send(event).await.is_err() {
            tracing::debug!(target: "open_pencil_acp.events", "event receiver dropped");
        }
    }

    async fn send_line(&mut self, line: String) -> Result<(), AcpError> {
        let Some(writer) = self.writer_tx.as_ref() else {
            return Err(AcpError::Closed);
        };
        writer
            .send(line)
            .await
            .map_err(|_| AcpError::ConnectionClosed("writer closed".to_owned()))
    }

    async fn respond_success(&mut self, id: &JsonRpcId, result: &Value) {
        match success_line(id, result) {
            Ok(line) => {
                if let Err(error) = self.send_line(line).await {
                    tracing::debug!(target: "open_pencil_acp", "could not send response: {error}");
                }
            }
            Err(error) => {
                tracing::debug!(target: "open_pencil_acp", "could not encode response: {error}");
            }
        }
    }

    async fn respond_error(&mut self, id: Option<&JsonRpcId>, code: i64, message: &str) {
        match error_line(id, code, message) {
            Ok(line) => {
                if let Err(error) = self.send_line(line).await {
                    tracing::debug!(target: "open_pencil_acp", "could not send error: {error}");
                }
            }
            Err(error) => {
                tracing::debug!(target: "open_pencil_acp", "could not encode error: {error}");
            }
        }
    }

    async fn send_notification(&mut self, method: &str, params: &Value) -> Result<(), AcpError> {
        let line = notification_line(method, params).map_err(|error| {
            AcpError::Protocol(format!("could not encode notification: {error}"))
        })?;
        self.send_line(line).await
    }

    #[expect(
        clippy::result_large_err,
        reason = "callers recover the outgoing kind to answer its oneshot when sending fails"
    )]
    async fn start_request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Option<Duration>,
        kind: OutgoingKind,
    ) -> Result<JsonRpcId, (AcpError, OutgoingKind)> {
        let id = JsonRpcId::String(format!("{}-{}", self.request_id_prefix, self.next_request));
        self.next_request = self.next_request.wrapping_add(1);
        let line = match request_line(&id, method, &params) {
            Ok(line) => line,
            Err(error) => {
                return Err((
                    AcpError::Protocol(format!("could not encode request: {error}")),
                    kind,
                ));
            }
        };
        if let Err(error) = self.send_line(line).await {
            return Err((error, kind));
        }
        self.pending_outgoing.insert(
            id.clone(),
            PendingOutgoing {
                method: method.to_owned(),
                kind,
            },
        );
        if let Some(timeout) = timeout {
            let timer_tx = self.internal_tx.clone();
            let timer_id = id.clone();
            tokio::spawn(async move {
                tokio::time::sleep(timeout).await;
                let _ = timer_tx.send(InternalEvent::RequestTimeout(timer_id)).await;
            });
        }
        Ok(id)
    }

    fn next_question_id(&mut self) -> QuestionId {
        let id = QuestionId::new(self.next_question);
        self.next_question = self.next_question.wrapping_add(1);
        id
    }

    fn spawn_question_timer(&self, id: QuestionId, timeout: Duration) {
        let timer_tx = self.internal_tx.clone();
        tokio::spawn(async move {
            tokio::time::sleep(timeout).await;
            let _ = timer_tx.send(InternalEvent::QuestionTimeout(id)).await;
        });
    }

    fn fail_outgoing(&self, kind: OutgoingKind, error: AcpError) {
        match kind {
            OutgoingKind::Initialize { reply } => {
                let _ = reply.send(Err(error));
            }
            OutgoingKind::OpenSession { reply, .. } => {
                let _ = reply.send(Err(error));
            }
            OutgoingKind::ModeFix { reply, .. } => {
                let _ = reply.send(Err(error));
            }
            OutgoingKind::Prompt { reply, .. } => {
                let _ = reply.send(Err(error));
            }
            OutgoingKind::SetMode { reply, .. } => {
                let _ = reply.send(Err(error));
            }
            OutgoingKind::SetConfigOption { reply, .. } => {
                let _ = reply.send(Err(error));
            }
            OutgoingKind::ModeRevert { .. } => {}
        }
    }

    fn fail_all_outgoing(&mut self, reason: &str) {
        let pending: Vec<PendingOutgoing> = self
            .pending_outgoing
            .drain()
            .map(|(_, value)| value)
            .collect();
        for pending in pending {
            let error = AcpError::ConnectionClosed(reason.to_owned());
            self.fail_outgoing(pending.kind, error);
        }
    }

    async fn handle_command(
        &mut self,
        command: ClientCommand,
        internal: &mut mpsc::Receiver<InternalEvent>,
    ) -> bool {
        match command {
            ClientCommand::Initialize { reply } => {
                if let Some(info) = &self.agent_info {
                    let _ = reply.send(Ok(info.clone()));
                    return false;
                }
                let already_pending = self
                    .pending_outgoing
                    .values()
                    .any(|pending| matches!(pending.kind, OutgoingKind::Initialize { .. }));
                if already_pending {
                    let _ = reply.send(Err(AcpError::InvalidParams(
                        "initialize is already in progress".to_owned(),
                    )));
                    return false;
                }
                let mut capability_meta = Map::new();
                capability_meta.insert(
                    "opencode/child-session-updates".to_owned(),
                    Value::Bool(true),
                );
                let capabilities = ClientCapabilities::new()
                    .fs(FileSystemCapabilities::new()
                        .read_text_file(false)
                        .write_text_file(false))
                    .terminal(false)
                    .auth(AuthCapabilities::new().terminal(false))
                    .elicitation(
                        ElicitationCapabilities::new().form(ElicitationFormCapabilities::new()),
                    )
                    .meta(capability_meta);
                let request = InitializeRequest::new(ProtocolVersion::V1)
                    .client_capabilities(capabilities)
                    .client_info(Implementation::new(
                        self.config.client_name.clone(),
                        self.config.client_version.clone(),
                    ));
                let params = match serde_json::to_value(&request) {
                    Ok(params) => params,
                    Err(error) => {
                        let _ = reply.send(Err(AcpError::Protocol(format!(
                            "could not encode initialize: {error}"
                        ))));
                        return false;
                    }
                };
                let timeout = Some(self.config.request_timeout);
                if let Err((error, kind)) = self
                    .start_request(
                        "initialize",
                        params,
                        timeout,
                        OutgoingKind::Initialize { reply },
                    )
                    .await
                {
                    self.fail_outgoing(kind, error);
                }
                false
            }
            ClientCommand::NewSession { mcp_servers, reply } => {
                if !self.initialized {
                    let _ = reply.send(Err(AcpError::NotInitialized));
                    return false;
                }
                let servers_json = match validate_mcp_servers_json(
                    &mcp_servers,
                    self.config.own_mcp_url.as_deref(),
                ) {
                    Ok(value) => value,
                    Err(error) => {
                        let _ = reply.send(Err(error));
                        return false;
                    }
                };
                let Some(workspace) = self.config.workspace.to_str() else {
                    let _ = reply.send(Err(AcpError::InvalidConfig(
                        "workspace is not valid UTF-8".to_owned(),
                    )));
                    return false;
                };
                let params = json!({ "cwd": workspace, "mcpServers": servers_json });
                let timeout = Some(self.config.request_timeout);
                if let Err((error, kind)) = self
                    .start_request(
                        "session/new",
                        params,
                        timeout,
                        OutgoingKind::OpenSession {
                            open: OpenSessionRequest {
                                mcp_servers,
                                resume_id: None,
                                load: false,
                            },
                            reply,
                        },
                    )
                    .await
                {
                    self.fail_outgoing(kind, error);
                }
                false
            }
            ClientCommand::ResumeSession {
                session_id,
                mcp_servers,
                reply,
            } => {
                if !self.initialized {
                    let _ = reply.send(Err(AcpError::NotInitialized));
                    return false;
                }
                if !self
                    .agent_info
                    .as_ref()
                    .is_some_and(|info| info.resume_session)
                {
                    let _ = reply.send(Err(AcpError::Protocol(
                        "agent does not advertise session/resume".to_owned(),
                    )));
                    return false;
                }
                if session_id.is_empty() || session_id.len() > 256 {
                    let _ = reply.send(Err(AcpError::InvalidParams(
                        "invalid session id".to_owned(),
                    )));
                    return false;
                }
                let servers_json = match validate_mcp_servers_json(
                    &mcp_servers,
                    self.config.own_mcp_url.as_deref(),
                ) {
                    Ok(value) => value,
                    Err(error) => {
                        let _ = reply.send(Err(error));
                        return false;
                    }
                };
                let Some(workspace) = self.config.workspace.to_str() else {
                    let _ = reply.send(Err(AcpError::InvalidConfig(
                        "workspace is not valid UTF-8".to_owned(),
                    )));
                    return false;
                };
                let params = json!({
                    "sessionId": session_id,
                    "cwd": workspace,
                    "mcpServers": servers_json,
                });
                let timeout = Some(self.config.request_timeout);
                if let Err((error, kind)) = self
                    .start_request(
                        "session/resume",
                        params,
                        timeout,
                        OutgoingKind::OpenSession {
                            open: OpenSessionRequest {
                                mcp_servers,
                                resume_id: Some(session_id),
                                load: false,
                            },
                            reply,
                        },
                    )
                    .await
                {
                    self.fail_outgoing(kind, error);
                }
                false
            }
            ClientCommand::LoadSession {
                session_id,
                mcp_servers,
                reply,
            } => {
                if !self.initialized {
                    let _ = reply.send(Err(AcpError::NotInitialized));
                    return false;
                }
                if !self
                    .agent_info
                    .as_ref()
                    .is_some_and(|info| info.load_session)
                {
                    let _ = reply.send(Err(AcpError::Protocol(
                        "agent does not advertise session/load".to_owned(),
                    )));
                    return false;
                }
                if session_id.is_empty() || session_id.len() > 256 {
                    let _ = reply.send(Err(AcpError::InvalidParams(
                        "invalid session id".to_owned(),
                    )));
                    return false;
                }
                let servers_json = match validate_mcp_servers_json(
                    &mcp_servers,
                    self.config.own_mcp_url.as_deref(),
                ) {
                    Ok(value) => value,
                    Err(error) => {
                        let _ = reply.send(Err(error));
                        return false;
                    }
                };
                let Some(workspace) = self.config.workspace.to_str() else {
                    let _ = reply.send(Err(AcpError::InvalidConfig(
                        "workspace is not valid UTF-8".to_owned(),
                    )));
                    return false;
                };
                let params = json!({
                    "sessionId": session_id,
                    "cwd": workspace,
                    "mcpServers": servers_json,
                });
                let timeout = Some(self.config.request_timeout);
                if let Err((error, kind)) = self
                    .start_request(
                        "session/load",
                        params,
                        timeout,
                        OutgoingKind::OpenSession {
                            open: OpenSessionRequest {
                                mcp_servers,
                                resume_id: Some(session_id),
                                load: true,
                            },
                            reply,
                        },
                    )
                    .await
                {
                    self.fail_outgoing(kind, error);
                }
                false
            }
            ClientCommand::Prompt {
                session_id,
                text,
                reply,
            } => {
                if !self.initialized {
                    let _ = reply.send(Err(AcpError::NotInitialized));
                    return false;
                }
                let Some(session) = self.sessions.get_mut(&session_id) else {
                    let _ = reply.send(Err(AcpError::UnknownSession(session_id)));
                    return false;
                };
                if text.len() > MAX_PROMPT_BYTES {
                    let _ = reply.send(Err(AcpError::InvalidParams(
                        "prompt exceeds byte limit".to_owned(),
                    )));
                    return false;
                }
                session.questions_allowed = true;
                let params = json!({
                    "sessionId": session_id,
                    "prompt": [{ "type": "text", "text": text }],
                });
                let timeout = self.config.prompt_timeout;
                if let Err((error, kind)) = self
                    .start_request(
                        "session/prompt",
                        params,
                        timeout,
                        OutgoingKind::Prompt { session_id, reply },
                    )
                    .await
                {
                    self.fail_outgoing(kind, error);
                }
                false
            }
            ClientCommand::Cancel { session_id, reply } => {
                let Some(session) = self.sessions.get_mut(&session_id) else {
                    let _ = reply.send(Err(AcpError::UnknownSession(session_id)));
                    return false;
                };
                session.turn = session.turn.wrapping_add(1);
                session.questions_allowed = false;
                let result = self
                    .send_notification("session/cancel", &json!({ "sessionId": session_id }))
                    .await;
                self.cancel_questions_for_session(&session_id, "session_cancel")
                    .await;
                let _ = reply.send(result);
                false
            }
            ClientCommand::Answer {
                question_id,
                response,
                reply,
            } => {
                self.handle_answer(question_id, response, reply).await;
                false
            }
            ClientCommand::SetMode {
                session_id,
                mode_id,
                confirmed,
                reply,
            } => {
                if !self.initialized {
                    let _ = reply.send(Err(AcpError::NotInitialized));
                    return false;
                }
                if !self.sessions.contains_key(&session_id) {
                    let _ = reply.send(Err(AcpError::UnknownSession(session_id)));
                    return false;
                }
                if mode_id.is_empty()
                    || mode_id.len() > 128
                    || has_disallowed_controls(&mode_id, false)
                {
                    let _ = reply.send(Err(AcpError::InvalidParams("invalid mode id".to_owned())));
                    return false;
                }
                if classify_mode(&mode_id) != ModeKind::Asks && !confirmed {
                    let _ = reply.send(Err(AcpError::UnsafeModeRequiresConfirmation(mode_id)));
                    return false;
                }
                let params = json!({ "sessionId": session_id, "modeId": mode_id });
                let timeout = Some(self.config.request_timeout);
                if let Err((error, kind)) = self
                    .start_request(
                        "session/set_mode",
                        params,
                        timeout,
                        OutgoingKind::SetMode {
                            session_id,
                            mode_id,
                            reply,
                        },
                    )
                    .await
                {
                    self.fail_outgoing(kind, error);
                }
                false
            }
            ClientCommand::SetConfigOption {
                session_id,
                config_id,
                value,
                confirmed,
                reply,
            } => {
                if !self.initialized {
                    let _ = reply.send(Err(AcpError::NotInitialized));
                    return false;
                }
                let Some(session) = self.sessions.get(&session_id) else {
                    let _ = reply.send(Err(AcpError::UnknownSession(session_id)));
                    return false;
                };
                if config_id.is_empty()
                    || config_id.len() > 128
                    || value.is_empty()
                    || value.len() > 1024
                    || has_disallowed_controls(&config_id, false)
                    || has_disallowed_controls(&value, false)
                {
                    let _ = reply.send(Err(AcpError::InvalidParams(
                        "invalid config option".to_owned(),
                    )));
                    return false;
                }
                if let Some(mode) = mode_state(&session.info)
                    && mode.config_id.as_deref() == Some(config_id.as_str())
                    && classify_mode(&value) != ModeKind::Asks
                    && !confirmed
                {
                    let _ = reply.send(Err(AcpError::UnsafeModeRequiresConfirmation(value)));
                    return false;
                }
                let params = json!({
                    "sessionId": session_id,
                    "configId": config_id,
                    "value": value,
                });
                let timeout = Some(self.config.request_timeout);
                if let Err((error, kind)) = self
                    .start_request(
                        "session/set_config_option",
                        params,
                        timeout,
                        OutgoingKind::SetConfigOption {
                            session_id,
                            confirmed,
                            reply,
                        },
                    )
                    .await
                {
                    self.fail_outgoing(kind, error);
                }
                false
            }
            ClientCommand::Shutdown { reply } => {
                self.shutdown_graceful(internal).await;
                if let Some(reply) = reply {
                    let _ = reply.send(Ok(()));
                }
                true
            }
        }
    }

    async fn handle_internal(&mut self, event: InternalEvent) -> bool {
        match event {
            InternalEvent::Message(value) => {
                self.handle_message(value).await;
                false
            }
            InternalEvent::Malformed(detail) => {
                tracing::debug!(target: "open_pencil_acp", "malformed agent JSON: {detail}");
                self.malformed_events += 1;
                self.respond_error(None, PARSE_ERROR, "parse error").await;
                if self.malformed_events > MAX_MALFORMED_MESSAGES {
                    self.close_unexpected("too many malformed messages", None)
                        .await;
                    return true;
                }
                false
            }
            InternalEvent::LineTooLarge => {
                let message = format!(
                    "agent message exceeded {} bytes",
                    self.config.max_message_bytes
                );
                self.emit_error(message.clone()).await;
                self.close_unexpected(&message, None).await;
                true
            }
            InternalEvent::TransportFailed(reason) => {
                self.emit_error("agent transport failed".to_owned()).await;
                self.close_unexpected(&reason, None).await;
                true
            }
            InternalEvent::ReadClosed => {
                self.close_unexpected("agent closed the connection", None)
                    .await;
                true
            }
            InternalEvent::WriteError(detail) => {
                tracing::debug!(target: "open_pencil_acp", "write to agent failed: {detail}");
                self.emit_error("could not write to agent".to_owned()).await;
                self.close_unexpected("agent stdin closed", None).await;
                true
            }
            InternalEvent::ProcessExited(code) => {
                self.process_exited = true;
                if self.shutdown_seen {
                    return false;
                }
                self.close_unexpected("agent process exited", code).await;
                true
            }
            InternalEvent::RequestTimeout(id) => self.handle_request_timeout(id).await,
            InternalEvent::QuestionTimeout(id) => {
                self.timeout_question(id).await;
                false
            }
        }
    }

    async fn emit_error(&mut self, message: String) {
        self.emit(AcpEvent::Error { message }).await;
    }

    async fn handle_message(&mut self, value: Value) {
        match parse_rpc_message(value) {
            Ok(RpcMessage::Request { id, method, params }) => {
                self.handle_request(id, &method, params).await;
            }
            Ok(RpcMessage::Notification { method, params }) => {
                self.handle_notification(&method, params).await;
            }
            Ok(RpcMessage::Response { id, result }) => {
                self.handle_response(id, Ok(result)).await;
            }
            Ok(RpcMessage::Error { id, code, message }) => {
                self.handle_response(id, Err(AcpError::Rpc { code, message }))
                    .await;
            }
            Err(error) => {
                self.respond_error(error.id.as_ref(), error.code, &error.message)
                    .await;
            }
        }
    }

    async fn handle_request(&mut self, id: JsonRpcId, method: &str, params: Value) {
        match method {
            "elicitation/create" => self.handle_elicitation(id, params).await,
            "session/request_permission" => self.handle_permission(id, params).await,
            _ => {
                self.respond_error(Some(&id), METHOD_NOT_FOUND, "method not supported")
                    .await;
            }
        }
    }

    async fn handle_notification(&mut self, method: &str, params: Value) {
        match method {
            "session/update" => self.handle_session_update(params).await,
            "$/cancel_request" => {
                if let Some(request_id) = params
                    .get("requestId")
                    .and_then(|value| JsonRpcId::parse(value).ok())
                    && let Some(pending) = self.pending_outgoing.remove(&request_id)
                {
                    self.fail_outgoing(
                        pending.kind,
                        AcpError::Rpc {
                            code: REQUEST_CANCELLED,
                            message: "request cancelled by agent".to_owned(),
                        },
                    );
                }
            }
            _ => {
                tracing::debug!(target: "open_pencil_acp", "ignoring unknown notification `{method}`");
            }
        }
    }

    async fn handle_response(&mut self, id: JsonRpcId, response: Result<Value, AcpError>) {
        let Some(pending) = self.pending_outgoing.remove(&id) else {
            return;
        };
        let method = pending.method;
        match pending.kind {
            OutgoingKind::Initialize { reply } => {
                let result = match response {
                    Ok(value) => parse_initialize_response(&value),
                    Err(error) => Err(error),
                };
                match result {
                    Ok(info) => {
                        self.initialized = true;
                        self.agent_info = Some(info.clone());
                        let _ = reply.send(Ok(info));
                    }
                    Err(error) => {
                        tracing::debug!(
                            target: "open_pencil_acp",
                            "initialize response failed: {error}"
                        );
                        let _ = reply.send(Err(error));
                    }
                }
            }
            OutgoingKind::OpenSession { open, reply } => {
                self.continue_open_session(open, reply, response).await;
            }
            OutgoingKind::ModeFix {
                open,
                session_info,
                target_mode,
                reply,
            } => {
                self.handle_mode_fix(open, session_info, target_mode, reply, response)
                    .await;
            }
            OutgoingKind::Prompt { reply, .. } => {
                let result = match response {
                    Ok(value) => parse_prompt_response(&value),
                    Err(error) => Err(error),
                };
                let _ = reply.send(result);
            }
            OutgoingKind::SetMode {
                session_id,
                mode_id,
                reply,
            } => {
                let result = match response {
                    Ok(_) => {
                        if let Some(session) = self.sessions.get_mut(&session_id) {
                            if let Some(modes) = &mut session.info.modes {
                                modes.current_mode_id = mode_id.clone();
                            }
                            if classify_mode(&mode_id) == ModeKind::Asks {
                                session.safe_mode = Some(mode_id);
                            }
                        }
                        Ok(())
                    }
                    Err(error) => Err(error),
                };
                let _ = reply.send(result);
            }
            OutgoingKind::SetConfigOption {
                session_id,
                confirmed,
                reply,
            } => {
                self.handle_set_config_response(session_id, confirmed, reply, response)
                    .await;
            }
            OutgoingKind::ModeRevert {
                session_id,
                target_mode,
            } => match response {
                Ok(_) => {
                    if let Some(session) = self.sessions.get_mut(&session_id)
                        && let Some(modes) = &mut session.info.modes
                    {
                        modes.current_mode_id = target_mode.clone();
                    }
                    self.emit(AcpEvent::Update {
                        session_id: session_id.clone(),
                        update: AcpUpdate::CurrentModeUpdate {
                            mode_id: target_mode,
                        },
                    })
                    .await;
                }
                Err(error) => {
                    tracing::debug!(
                        target: "open_pencil_acp",
                        "mode revert `{method}` failed: {error}"
                    );
                    self.emit_error("could not revert agent to an asking mode".to_owned())
                        .await;
                }
            },
        }
    }

    async fn shutdown_graceful(&mut self, internal: &mut mpsc::Receiver<InternalEvent>) {
        if self.shutdown_seen {
            return;
        }
        self.shutdown_seen = true;
        self.cancel_all_questions("shutdown").await;
        self.fail_all_outgoing("shutdown");
        self.writer_tx.take();
        if let Some(notify) = self.shutdown_notify.clone() {
            notify.notify_one();
            let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
            let mut code = None;
            while !self.process_exited {
                match tokio::time::timeout_at(deadline, internal.recv()).await {
                    Ok(Some(InternalEvent::ProcessExited(exit_code))) => {
                        self.process_exited = true;
                        code = exit_code;
                    }
                    Ok(Some(_)) => {}
                    Ok(None) | Err(_) => break,
                }
            }
            self.emit(AcpEvent::Closed {
                code,
                unexpected: false,
            })
            .await;
        } else {
            self.emit(AcpEvent::Closed {
                code: None,
                unexpected: false,
            })
            .await;
        }
    }

    async fn close_unexpected(&mut self, reason: &str, code: Option<i32>) {
        if self.shutdown_seen {
            return;
        }
        self.shutdown_seen = true;
        self.cancel_all_questions("connection_closed").await;
        self.fail_all_outgoing(reason);
        self.writer_tx.take();
        if let Some(notify) = self.shutdown_notify.take() {
            notify.notify_one();
        }
        self.emit(AcpEvent::Closed {
            code,
            unexpected: true,
        })
        .await;
    }
}

fn request_id_prefix() -> String {
    let mut nonce = [0u8; 8];
    if getrandom::fill(&mut nonce).is_ok() {
        let mut prefix = String::from("openpencil-");
        for byte in nonce {
            prefix.push_str(&format!("{byte:02x}"));
        }
        return prefix;
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    format!("openpencil-{}-{nanos}", std::process::id())
}

async fn reader_task(
    reader: Box<dyn AsyncRead + Unpin + Send>,
    max_bytes: usize,
    tx: mpsc::Sender<InternalEvent>,
) {
    let mut lines = LineReader::new(reader, max_bytes);
    loop {
        match lines.next_line().await {
            Ok(Some(line)) => {
                let event = match parse_json_strict(line, MAX_JSON_DEPTH) {
                    Ok(value) => InternalEvent::Message(value),
                    Err(error) => InternalEvent::Malformed(error.0),
                };
                if tx.send(event).await.is_err() {
                    return;
                }
            }
            Ok(None) => {
                let _ = tx.send(InternalEvent::ReadClosed).await;
                return;
            }
            Err(LineError::TooLarge) => {
                let _ = tx.send(InternalEvent::LineTooLarge).await;
                return;
            }
            Err(LineError::Io(error)) => {
                let _ = tx.send(InternalEvent::TransportFailed(error)).await;
                return;
            }
            Err(LineError::InvalidUtf8) | Err(LineError::IncompleteLine) => {
                let _ = tx
                    .send(InternalEvent::TransportFailed(
                        "invalid line framing from agent".to_owned(),
                    ))
                    .await;
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_modes_and_parses_initialize() {
        assert_eq!(classify_mode("build"), ModeKind::Asks);
        assert_eq!(classify_mode("plan"), ModeKind::Asks);
        assert_eq!(classify_mode("auto"), ModeKind::NeverAsks);
        assert_eq!(classify_mode("custom"), ModeKind::Unknown);

        let info = parse_initialize_response(&json!({
            "protocolVersion": 1,
            "agentInfo": {"name": "opencode", "version": "2.1.0"},
            "agentCapabilities": {"loadSession": true, "sessionCapabilities": {"resume": {}}}
        }))
        .unwrap();
        assert_eq!(info.protocol_version, 1);
        assert_eq!(info.agent_name, "opencode");
        assert!(info.load_session);
        assert!(info.resume_session);
        assert!(parse_initialize_response(&json!({"protocolVersion": 2})).is_err());
        assert!(
            parse_initialize_response(&json!({
                "protocolVersion": 1,
                "agentInfo": { "name": "opencode", "version": "1.9.0" }
            }))
            .is_err()
        );
        assert!(
            parse_initialize_response(&json!({
                "protocolVersion": 1,
                "agentInfo": { "name": "opencode" }
            }))
            .is_err()
        );
    }
}
