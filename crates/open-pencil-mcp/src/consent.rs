//! File access consent policy for tools that read or write files.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use open_pencil_tools::FileAccess;
use serde::Serialize;

/// Default time to wait for a file consent decision.
pub const DEFAULT_CONSENT_TIMEOUT: Duration = Duration::from_secs(30);

/// Description of a tool call that needs file access consent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileConsentRequest {
    /// Tool requesting access.
    pub tool: String,
    /// Kind of filesystem access required by the tool.
    pub access: FileAccess,
    /// File paths found in the tool arguments.
    pub paths: Vec<String>,
}

/// Public description of a pending file consent request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PendingFileConsent {
    /// Identifier used to resolve the request.
    pub request_id: String,
    /// Tool requesting access.
    pub tool: String,
    /// Kind of filesystem access required by the tool.
    pub access: String,
    /// File paths found in the tool arguments.
    pub paths: Vec<String>,
}

/// Decision returned by a [`FileConsentHandler`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileConsentDecision {
    /// Allow this single call only.
    AllowOnce,
    /// Allow this call and matching calls for the rest of the server session.
    AllowSession,
    /// Reject the call.
    Deny,
}

/// Callback that approves or denies filesystem access for an `MCP` tool call.
///
/// The wait for a decision is bounded by the configured consent timeout; a handler that ignores
/// the timeout keeps its detached thread until its callback returns.
pub trait FileConsentHandler: Send + Sync {
    /// Returns the decision for one file access request.
    fn decide(&self, request: &FileConsentRequest) -> FileConsentDecision;
}

impl<F> FileConsentHandler for F
where
    F: Fn(&FileConsentRequest) -> FileConsentDecision + Send + Sync,
{
    fn decide(&self, request: &FileConsentRequest) -> FileConsentDecision {
        self(request)
    }
}

/// How file access consent is evaluated.
#[derive(Clone, Default)]
pub enum FileConsentMode {
    /// Approve every file access request without asking a handler.
    #[default]
    AllowAll,
    /// Reject every file access request.
    DenyAll,
    /// Ask the configured handler and wait up to the configured timeout.
    Handler(Arc<dyn FileConsentHandler>),
}

impl fmt::Debug for FileConsentMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AllowAll => formatter.write_str("AllowAll"),
            Self::DenyAll => formatter.write_str("DenyAll"),
            Self::Handler(_) => formatter.write_str("Handler(..)"),
        }
    }
}
