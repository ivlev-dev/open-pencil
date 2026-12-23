//! ACP client for `opencode` used by OpenPencil.
//!
//! The crate owns the untrusted-process boundary: spawning `opencode acp` without a shell, bounded
//! newline-delimited JSON-RPC, capability negotiation with only `elicitation.form`, session and
//! prompt lifecycle, strict elicitation form validation, tool permission questions, unsafe-mode
//! enforcement, and the managed `OpenCode` configuration written into the agent workspace.
//!
//! The app receives typed [`AcpEvent`] values over an [`AcpClient`] event channel, renders native
//! question dialogs, and sends answers back through [`AcpClient::answer`]. No raw agent JSON is
//! forwarded to the UI.
#![forbid(unsafe_code)]

mod audit;
mod client;
mod elicitation;
mod error;
mod event;
mod framing;
mod jsonrpc;
mod managed_config;
mod policy;
mod question;
mod transport;
mod update;

pub use audit::{AuditConfig, AuditError, AuditLogger, redact_sensitive};
pub use client::{AcpClient, AcpConfig, AcpEvents, AcpSession};
pub use elicitation::{
    ElicitationField, ElicitationFieldKind, ElicitationForm, ElicitationOption, StringFormat,
};
pub use error::AcpError;
pub use event::{AcpEvent, AcpUpdate, AuditEvent, AuditKind, AvailableCommandInfo, PlanEntryInfo};
pub use jsonrpc::JsonRpcId;
pub use managed_config::{ensure_managed_config, managed_permissions};
pub use policy::{McpHeader, McpServerConfig, OPEN_PENCIL_MCP_SERVER, OwnToolPolicy};
pub use question::{
    ChunkContent, ElicitationContent, ElicitationValue, InitializeInfo, ModeKind, PermissionOption,
    PermissionOptionKind, PromptOutcome, Question, QuestionId, QuestionOutcome, QuestionRequest,
    QuestionResponse, SessionConfigOptionInfo, SessionConfigOptionKind, SessionConfigValueInfo,
    SessionInfo, SessionModeInfo, SessionModesInfo, ToolCallContentInfo, ToolCallInfo,
    ToolCallLocationInfo, classify_mode,
};
pub use transport::AcpTransport;
