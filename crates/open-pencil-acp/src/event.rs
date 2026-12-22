//! Events emitted by the ACP connection actor and audit records.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::jsonrpc::JsonRpcId;
use crate::question::{
    ChunkContent, QuestionId, QuestionOutcome, QuestionRequest, SessionConfigOptionInfo,
    ToolCallInfo,
};

/// One normalized `session/update` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum AcpUpdate {
    /// Streamed user message chunk.
    UserMessageChunk {
        /// Message id when the agent supplied one.
        message_id: Option<String>,
        /// Chunk content.
        content: ChunkContent,
    },
    /// Streamed agent message chunk.
    AgentMessageChunk {
        /// Message id when the agent supplied one.
        message_id: Option<String>,
        /// Chunk content.
        content: ChunkContent,
    },
    /// Streamed agent reasoning chunk.
    AgentThoughtChunk {
        /// Message id when the agent supplied one.
        message_id: Option<String>,
        /// Chunk content.
        content: ChunkContent,
    },
    /// A new tool call.
    ToolCall {
        /// Tool call data.
        tool_call: ToolCallInfo,
    },
    /// A tool call update.
    ToolCallUpdate {
        /// Tool call patch fields.
        tool_call: ToolCallInfo,
    },
    /// Execution plan snapshot.
    Plan {
        /// Plan entries.
        entries: Vec<PlanEntryInfo>,
    },
    /// Context/cost usage update.
    Usage {
        /// Context tokens used.
        used: u64,
        /// Context window size.
        size: u64,
        /// Cumulative cost amount when reported.
        cost_amount: Option<f64>,
        /// Cost currency/unit when reported.
        cost_currency: Option<String>,
    },
    /// Agent reported its current mode.
    CurrentModeUpdate {
        /// New mode id.
        mode_id: String,
    },
    /// Agent reported its configuration options.
    ConfigOptionUpdate {
        /// Complete option set.
        config_options: Vec<SessionConfigOptionInfo>,
    },
    /// Session metadata changed.
    SessionInfoUpdate {
        /// New title, when changed.
        title: Option<String>,
    },
    /// Available commands changed.
    AvailableCommands {
        /// Commands offered by the agent.
        commands: Vec<AvailableCommandInfo>,
    },
    /// A subagent session was announced or updated.
    SubagentUpdate {
        /// Child session id.
        session_id: String,
        /// Child display title.
        title: Option<String>,
        /// Child description.
        description: Option<String>,
        /// Child state status when reported.
        status: Option<String>,
    },
    /// A session update kind this client does not recognize.
    Unknown {
        /// Bounded raw kind string.
        kind: String,
    },
}

/// One execution plan entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanEntryInfo {
    /// Task description (untrusted).
    pub content: String,
    /// Priority label.
    pub priority: Option<String>,
    /// Status label.
    pub status: Option<String>,
}

/// One available command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailableCommandInfo {
    /// Command name.
    pub name: String,
    /// Command description.
    pub description: String,
}

/// An event sent to the app over the event channel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum AcpEvent {
    /// A session opened and is ready.
    SessionOpened {
        /// Session information reported by the agent.
        info: crate::question::SessionInfo,
    },
    /// A normalized agent update.
    Update {
        /// Session that sent the update.
        session_id: String,
        /// The update.
        update: AcpUpdate,
    },
    /// The agent asked a question that needs the person.
    Question(QuestionRequest),
    /// A pending question was settled or removed.
    QuestionResolved {
        /// Question id.
        question_id: QuestionId,
        /// Resolution.
        outcome: QuestionOutcome,
    },
    /// The agent attempted to enter an unsafe or unknown mode; the turn was cancelled.
    ModeViolation {
        /// Session that changed mode.
        session_id: String,
        /// Mode the agent reported.
        mode: String,
        /// Whether a revert request was sent.
        reverted: bool,
    },
    /// A privacy-preserving audit record (no field values or agent text).
    Audit(AuditEvent),
    /// A bounded diagnostic error.
    Error {
        /// Bounded static or normalized message.
        message: String,
    },
    /// The connection closed.
    Closed {
        /// Process exit code when known.
        code: Option<i32>,
        /// Whether the close was unexpected.
        unexpected: bool,
    },
}

/// Audit record kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuditKind {
    /// Elicitation question.
    Elicitation,
    /// Tool permission decision.
    Permission,
    /// Mode safety decision.
    Mode,
}

/// Privacy-preserving audit record; never contains form values, messages, or titles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEvent {
    /// Unix timestamp in milliseconds.
    pub timestamp_unix_ms: u64,
    /// Record kind.
    pub kind: AuditKind,
    /// Session id, when known.
    pub session_id: Option<String>,
    /// Tool call id, when known.
    pub tool_call_id: Option<String>,
    /// Original JSON-RPC request id, when known.
    pub request_rpc_id: Option<JsonRpcId>,
    /// Mode id, when relevant.
    pub mode: Option<String>,
    /// SHA-256 of the canonical elicitation schema, when relevant.
    pub schema_hash: Option<String>,
    /// Number of fields in the elicitation schema.
    pub field_count: Option<usize>,
    /// Counts of field types in the elicitation schema.
    pub field_type_counts: BTreeMap<String, usize>,
    /// Bounded outcome label.
    pub outcome: String,
    /// Bounded static reason label.
    pub reason: Option<String>,
    /// Time waiting for the person, in milliseconds.
    pub duration_ms: u64,
}

impl AuditEvent {
    /// Builds a minimal audit record with a current timestamp.
    #[must_use]
    pub fn new(kind: AuditKind, outcome: impl Into<String>) -> Self {
        let timestamp_unix_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| {
                u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
            });
        Self {
            timestamp_unix_ms,
            kind,
            session_id: None,
            tool_call_id: None,
            request_rpc_id: None,
            mode: None,
            schema_hash: None,
            field_count: None,
            field_type_counts: BTreeMap::new(),
            outcome: outcome.into(),
            reason: None,
            duration_ms: 0,
        }
    }
}
