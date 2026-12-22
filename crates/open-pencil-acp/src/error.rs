//! Errors returned by the ACP client.

use thiserror::Error;

/// Everything that can fail while running the `OpenCode` ACP client.
#[derive(Debug, Error)]
pub enum AcpError {
    /// The `opencode` executable could not be found.
    #[error("agent executable is not installed: {0}")]
    AgentNotInstalled(String),
    /// The agent process could not be started.
    #[error("could not spawn agent process: {0}")]
    Spawn(String),
    /// The client configuration is invalid.
    #[error("invalid ACP configuration: {0}")]
    InvalidConfig(String),
    /// The transport failed.
    #[error("ACP transport failed: {0}")]
    Transport(String),
    /// An operation needs an initialized connection.
    #[error("ACP connection is not initialized")]
    NotInitialized,
    /// A session id is not active in this connection.
    #[error("unknown ACP session: {0}")]
    UnknownSession(String),
    /// The agent answered with a JSON-RPC error.
    #[error("agent returned JSON-RPC error {code}: {message}")]
    Rpc {
        /// JSON-RPC error code.
        code: i64,
        /// Bounded error message.
        message: String,
    },
    /// An outgoing request exceeded its deadline.
    #[error("ACP request timed out: {method}")]
    Timeout {
        /// Request method that timed out.
        method: String,
    },
    /// The connection closed before the operation completed.
    #[error("ACP connection closed: {0}")]
    ConnectionClosed(String),
    /// The agent sent a malformed or unexpected message.
    #[error("ACP protocol error: {0}")]
    Protocol(String),
    /// One line from the agent exceeded the configured limit.
    #[error("ACP message exceeds the {limit} byte limit")]
    MessageTooLarge {
        /// Configured maximum line size.
        limit: usize,
    },
    /// The agent sent invalid request parameters.
    #[error("invalid ACP params: {0}")]
    InvalidParams(String),
    /// An elicitation form schema was rejected by the whitelist validator.
    #[error("invalid elicitation schema: {0}")]
    InvalidSchema(String),
    /// An elicitation answer did not match the stored schema.
    #[error("invalid elicitation response: {0}")]
    InvalidElicitationResponse(String),
    /// A question answer did not fit the pending question.
    #[error("invalid question response: {0}")]
    InvalidQuestionResponse(String),
    /// Switching to a mode that never asks needs an explicit human confirmation.
    #[error("mode requires explicit confirmation: {0}")]
    UnsafeModeRequiresConfirmation(String),
    /// A session could not be moved out of an unsafe mode.
    #[error("session cannot be moved to an asking mode: {0}")]
    UnsafeModeUnavailable(String),
    /// The managed `OpenCode` configuration in the workspace was rejected.
    #[error("managed `OpenCode` configuration rejected: {0}")]
    ManagedConfig(String),
    /// The client handle is no longer connected to the actor.
    #[error("ACP client is closed")]
    Closed,
}
