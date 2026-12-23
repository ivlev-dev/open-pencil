//! Questions asked of the person and the answers sent back to the agent.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::elicitation::ElicitationForm;
use crate::jsonrpc::JsonRpcId;

/// Identifies one pending question inside a client connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct QuestionId(pub u64);

impl QuestionId {
    /// Creates a question id from its numeric value.
    #[must_use]
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// Returns the numeric value.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// A question asked of the person, together with its app-level id and session turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionRequest {
    /// App-level question id used to answer it.
    pub id: QuestionId,
    /// Session turn in which the agent asked.
    pub turn: u64,
    /// The concrete question.
    pub question: Question,
}

/// What an agent (or another trusted host surface) asks the person.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Question {
    /// Permission to run a tool call, with ACP's offered options.
    ToolPermission {
        /// Session that asked.
        session_id: String,
        /// JSON-RPC id of the agent request.
        request_id: JsonRpcId,
        /// Tool call as known from the agent's report.
        tool_call: ToolCallInfo,
        /// Options offered by the agent, checked against the answer.
        options: Vec<PermissionOption>,
    },
    /// A form from `elicitation/create`.
    Elicitation {
        /// JSON-RPC id of the elicitation request.
        request_id: JsonRpcId,
        /// Session that asked.
        session_id: String,
        /// Active tool call this elicitation belongs to, when the agent named one.
        tool_call_id: Option<String>,
        /// Untrusted message from the agent; render as bounded plain text.
        message: String,
        /// Whitelisted form schema mapped to static UI controls.
        schema: ElicitationForm,
        /// SHA-256 of the canonical requested schema (audit only).
        schema_hash: String,
    },
    /// Confirmation before switching a session to a mode that never asks.
    ModeChange {
        /// Session whose mode would change.
        session_id: String,
        /// Current mode id, when known.
        current_mode: Option<String>,
        /// Requested mode id.
        requested_mode: String,
        /// Optional reason shown to the person.
        reason: Option<String>,
    },
    /// Consent for a file access outside the document's own capabilities.
    FileConsent {
        /// Session that asks.
        session_id: String,
        /// Tool call that asks, when known.
        tool_call_id: Option<String>,
        /// Exact path the person is asked about.
        path: String,
        /// Whether the tool wants to write.
        write: bool,
        /// Optional reason shown to the person.
        reason: Option<String>,
    },
}

impl Question {
    /// The session this question belongs to.
    #[must_use]
    pub fn session_id(&self) -> &str {
        match self {
            Self::ToolPermission { session_id, .. }
            | Self::Elicitation { session_id, .. }
            | Self::ModeChange { session_id, .. }
            | Self::FileConsent { session_id, .. } => session_id,
        }
    }
}

/// The person's answer to a question.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum QuestionResponse {
    /// Accept an elicitation form with validated content, or confirm a mode change with empty content.
    Accept {
        /// Field values keyed by the exact schema property key.
        content: ElicitationContent,
    },
    /// Decline an elicitation, permission, or mode change.
    Decline,
    /// Cancel an elicitation, permission, or turn-bound question.
    Cancel,
    /// Select one of the tool permission's offered option ids.
    Permission {
        /// One of the `option_id` values offered in the question.
        option_id: String,
    },
}

/// Flat elicitation answer values; nested objects and `null` are rejected.
#[derive(Debug, Clone, PartialEq)]
pub enum ElicitationValue {
    /// String value.
    String(String),
    /// Integer value.
    Integer(i64),
    /// Finite floating-point value.
    Number(f64),
    /// Boolean value.
    Boolean(bool),
    /// Multi-select string array.
    StringArray(Vec<String>),
}

impl Serialize for ElicitationValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::String(value) => serializer.serialize_str(value),
            Self::Integer(value) => serializer.serialize_i64(*value),
            Self::Number(value) => {
                if !value.is_finite() {
                    return Err(serde::ser::Error::custom("non-finite number"));
                }
                serializer.serialize_f64(*value)
            }
            Self::Boolean(value) => serializer.serialize_bool(*value),
            Self::StringArray(values) => values.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for ElicitationValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ValueVisitor;

        impl<'de> serde::de::Visitor<'de> for ValueVisitor {
            type Value = ElicitationValue;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a string, finite number, boolean, or string array")
            }

            fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
                Ok(ElicitationValue::Boolean(value))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
                Ok(ElicitationValue::Integer(value))
            }

            fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Self::Value, E> {
                i64::try_from(value)
                    .map(ElicitationValue::Integer)
                    .map_err(|_| E::custom("integer out of range"))
            }

            fn visit_f64<E: serde::de::Error>(self, value: f64) -> Result<Self::Value, E> {
                if value.is_finite() {
                    Ok(ElicitationValue::Number(value))
                } else {
                    Err(E::custom("number must be finite"))
                }
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
                Ok(ElicitationValue::String(value.to_owned()))
            }

            fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
                Ok(ElicitationValue::String(value))
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut access: A,
            ) -> Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                while let Some(value) = access.next_element::<String>()? {
                    values.push(value);
                }
                Ok(ElicitationValue::StringArray(values))
            }

            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Err(E::custom("null is not an elicitation value"))
            }

            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Err(E::custom("null is not an elicitation value"))
            }
        }

        deserializer.deserialize_any(ValueVisitor)
    }
}

/// Elicitation form values keyed by the exact property key.
pub type ElicitationContent = BTreeMap<String, ElicitationValue>;

/// An option offered by a `session/request_permission` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionOption {
    /// Option id returned when selected.
    pub option_id: String,
    /// Untrusted display label.
    pub name: String,
    /// ACP kind, or the raw unknown value.
    pub kind: PermissionOptionKind,
}

/// The classification of a permission option.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermissionOptionKind {
    /// Allow this one call.
    AllowOnce,
    /// Allow and remember.
    AllowAlways,
    /// Reject this one call.
    RejectOnce,
    /// Reject and remember.
    RejectAlways,
    /// Unknown or future kind; never selected automatically.
    Other(String),
}

impl PermissionOptionKind {
    /// Parses an ACP option kind.
    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value {
            "allow_once" => Self::AllowOnce,
            "allow_always" => Self::AllowAlways,
            "reject_once" => Self::RejectOnce,
            "reject_always" => Self::RejectAlways,
            other => Self::Other(other.to_owned()),
        }
    }

    /// Returns the wire name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::AllowOnce => "allow_once",
            Self::AllowAlways => "allow_always",
            Self::RejectOnce => "reject_once",
            Self::RejectAlways => "reject_always",
            Self::Other(value) => value,
        }
    }

    /// Whether this option allows exactly one call.
    #[must_use]
    pub fn is_allow_once(&self) -> bool {
        matches!(self, Self::AllowOnce)
    }

    /// Whether this option rejects a call.
    #[must_use]
    pub fn is_reject(&self) -> bool {
        matches!(self, Self::RejectOnce | Self::RejectAlways)
    }
}

impl Serialize for PermissionOptionKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for PermissionOptionKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Ok(Self::parse(&value))
    }
}

/// A tool call as reported by `session/update` or `session/request_permission`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallInfo {
    /// Unique id within the session.
    pub tool_call_id: String,
    /// Untrusted title from the agent.
    pub title: Option<String>,
    /// Programmatic name from the agent.
    pub name: Option<String>,
    /// Tool kind, e.g. `execute` or `read`.
    pub kind: Option<String>,
    /// Tool status, e.g. `pending` or `completed`.
    pub status: Option<String>,
    /// Content produced by the call, bounded.
    pub content: Vec<ToolCallContentInfo>,
    /// Locations touched by the call, bounded.
    pub locations: Vec<ToolCallLocationInfo>,
    /// Raw input when it fit the bound; never interpreted as instructions.
    pub raw_input: Option<Value>,
    /// Whether raw input was omitted for size.
    pub raw_input_truncated: bool,
    /// Raw output when it fit the bound; never interpreted as instructions.
    pub raw_output: Option<Value>,
    /// Whether raw output was omitted for size.
    pub raw_output_truncated: bool,
}

/// One content item of a tool call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ToolCallContentInfo {
    /// Standard content block.
    Content {
        /// Text, image, audio, or resource content.
        content: ChunkContent,
    },
    /// File diff.
    Diff {
        /// Path of the modified file.
        path: String,
        /// Previous text, when provided.
        old_text: Option<String>,
        /// New text.
        new_text: String,
    },
    /// Embedded terminal reference (rejected by this client).
    Terminal {
        /// Terminal id.
        terminal_id: String,
    },
    /// Reference to another session.
    Session {
        /// Referenced session id.
        session_id: String,
    },
    /// Unknown content kind.
    Other {
        /// Raw kind string.
        kind: String,
    },
}

/// A file location touched by a tool call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallLocationInfo {
    /// Path claimed by the agent; untrusted.
    pub path: String,
    /// Optional line number.
    pub line: Option<u32>,
}

/// A streamed or embedded content block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ChunkContent {
    /// Plain text chunk (untrusted).
    Text {
        /// Text payload.
        text: String,
    },
    /// Base64 image.
    Image {
        /// Base64 payload.
        data: String,
        /// MIME type claimed by the agent.
        mime_type: String,
    },
    /// Base64 audio.
    Audio {
        /// Base64 payload.
        data: String,
        /// MIME type claimed by the agent.
        mime_type: String,
    },
    /// Reference to a resource.
    ResourceLink {
        /// Resource URI (never opened automatically).
        uri: String,
        /// Display name.
        name: Option<String>,
        /// MIME type.
        mime_type: Option<String>,
    },
    /// Embedded resource.
    Resource {
        /// Resource URI.
        uri: Option<String>,
        /// Text content when present.
        text: Option<String>,
    },
    /// Unknown content block.
    Other {
        /// Raw type string.
        kind: String,
    },
}

/// A session configuration option exposed for the composer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionConfigOptionInfo {
    /// Option id used with `session/set_config_option`.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Optional description.
    pub description: Option<String>,
    /// ACP category, e.g. `mode` or `model`.
    pub category: Option<String>,
    /// Current value and choices.
    pub kind: SessionConfigOptionKind,
}

/// The kind of a session configuration option.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum SessionConfigOptionKind {
    /// Single-value selector.
    Select {
        /// Current value id.
        current_value: String,
        /// Selectable values.
        values: Vec<SessionConfigValueInfo>,
    },
    /// Boolean toggle.
    Boolean {
        /// Current value.
        current_value: bool,
    },
    /// Unknown or unsupported option payload.
    Unknown,
}

/// One selectable value of a session configuration option.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionConfigValueInfo {
    /// Value id.
    pub value: String,
    /// Display name.
    pub name: String,
    /// Optional description.
    pub description: Option<String>,
}

/// A session mode offered by the agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionModeInfo {
    /// Mode id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Optional description.
    pub description: Option<String>,
}

/// Session mode state from `modes` or the mode config option.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionModesInfo {
    /// Current mode id.
    pub current_mode_id: String,
    /// Available modes.
    pub available_modes: Vec<SessionModeInfo>,
}

/// Information about an opened ACP session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    /// Agent session id.
    pub session_id: String,
    /// Whether `session/resume` was used.
    pub resumed: bool,
    /// Mode state reported by the agent, when any.
    pub modes: Option<SessionModesInfo>,
    /// Configuration options reported by the agent.
    pub config_options: Vec<SessionConfigOptionInfo>,
}

/// The result of a prompt turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptOutcome {
    /// ACP stop reason, e.g. `end_turn` or `cancelled`.
    pub stop_reason: String,
}

/// ACP connection capabilities that passed validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeInfo {
    /// Negotiated protocol version (must be 1).
    pub protocol_version: u16,
    /// Agent implementation name.
    pub agent_name: String,
    /// Agent implementation version, when provided.
    pub agent_version: Option<String>,
    /// Whether `session/load` is advertised.
    pub load_session: bool,
    /// Whether `session/resume` is advertised.
    pub resume_session: bool,
    /// Whether `session/request_permission` and `elicitation/create` can flow (informational).
    pub image_prompts: bool,
    /// Whether audio prompt content is advertised.
    pub audio_prompts: bool,
    /// Whether embedded resource context is advertised.
    pub embedded_context: bool,
}

/// A queued question outcome emitted to the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QuestionOutcome {
    /// Accepted with validated content (or confirmed for a mode change).
    Accepted,
    /// Declined by the person.
    Declined,
    /// Cancelled by stop, shutdown, tool completion, or invalid state.
    Cancelled,
    /// Reached its deadline.
    TimedOut,
}

/// ACP mode classification for an agent's mode value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModeKind {
    /// Known mode that asks before tools.
    Asks,
    /// Known mode that never asks before tools.
    NeverAsks,
    /// Unknown mode; treated as requiring confirmation.
    Unknown,
}

/// Classifies a mode id for the supported `opencode` agent.
///
/// `OpenCode`'s known modes are `build` (asks) and `plan` (read/plan). Any other value is unknown
/// and therefore unsafe until the person confirms it.
#[must_use]
pub fn classify_mode(mode: &str) -> ModeKind {
    match mode {
        "build" | "plan" => ModeKind::Asks,
        "bypassPermissions" | "auto" | "yolo" | "agent-full-access" => ModeKind::NeverAsks,
        _ => ModeKind::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_known_and_unknown_modes() {
        assert_eq!(classify_mode("build"), ModeKind::Asks);
        assert_eq!(classify_mode("plan"), ModeKind::Asks);
        for mode in ["bypassPermissions", "auto", "yolo", "agent-full-access"] {
            assert_eq!(classify_mode(mode), ModeKind::NeverAsks, "{mode}");
        }
        for mode in ["", "Build", "custom", "read-only"] {
            assert_eq!(classify_mode(mode), ModeKind::Unknown, "{mode}");
        }
    }

    #[test]
    fn questions_and_responses_round_trip_json() {
        let request = QuestionRequest {
            id: QuestionId::new(3),
            turn: 2,
            question: Question::ToolPermission {
                session_id: "s1".to_owned(),
                request_id: JsonRpcId::Number(9),
                tool_call: ToolCallInfo {
                    tool_call_id: "c1".to_owned(),
                    title: Some("Run".to_owned()),
                    ..ToolCallInfo::default()
                },
                options: vec![PermissionOption {
                    option_id: "once".to_owned(),
                    name: "Allow once".to_owned(),
                    kind: PermissionOptionKind::AllowOnce,
                }],
            },
        };
        let json = serde_json::to_string(&request).unwrap();
        let decoded: QuestionRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, request);

        let mut content = BTreeMap::new();
        content.insert(
            "name".to_owned(),
            ElicitationValue::String("Ada".to_owned()),
        );
        content.insert("count".to_owned(), ElicitationValue::Integer(2));
        content.insert("ratio".to_owned(), ElicitationValue::Number(1.5));
        content.insert("ok".to_owned(), ElicitationValue::Boolean(true));
        content.insert(
            "tags".to_owned(),
            ElicitationValue::StringArray(vec!["a".to_owned()]),
        );
        let response = QuestionResponse::Accept { content };
        let json = serde_json::to_string(&response).unwrap();
        let decoded: QuestionResponse = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, response);
        assert!(serde_json::from_str::<QuestionResponse>(r#"{"kind":"decline"}"#).is_ok());
        assert!(serde_json::from_str::<ElicitationValue>("null").is_err());
        assert!(serde_json::from_str::<ElicitationValue>(r#"{"nested":true}"#).is_err());
    }
}
