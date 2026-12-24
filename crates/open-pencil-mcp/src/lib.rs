//! `MCP` server for OpenPencil tools over stdio, in-memory, and loopback `HTTP`/`WebSocket` transports.
//!
//! The server speaks newline-delimited JSON-RPC 2.0 and implements the `MCP` lifecycle
//! (`initialize`, `notifications/initialized`, `ping`), `tools/list`, `tools/call`, resources,
//! prompts, progress notifications, cancellation, and file access consent. It owns one
//! [`ToolContext`] whose file tools are restricted to the configured workspace root. Protocol
//! messages are written only by [`McpServer::serve`] or the `HTTP` transport; nothing is logged to
//! stdout.
//!
//! The loopback `HTTP` transport exposes `POST /mcp` (JSON or `text/event-stream` responses when
//! selected with `Accept`), the `SSE` transport (`GET /sse` plus `POST /messages?sessionId=...`),
//! the `WebSocket` transport (`GET /ws`), consent endpoints at `GET /consent`, `GET /pending-consent`,
//! and `POST /consent`, and unauthenticated discovery at `GET /health` and `GET /discovery`.
#![forbid(unsafe_code)]

mod config;
mod consent;
mod error;
mod http;
mod server;

#[cfg(test)]
mod tests;

pub use config::{
    DEFAULT_MAX_DEPTH, DEFAULT_MAX_RESPONSE_BYTES, DEFAULT_PROGRESS_INTERVAL,
    DEFAULT_SSE_HEARTBEAT_INTERVAL, DEFAULT_TOOL_TIMEOUT, McpConfig,
};
pub use consent::{
    DEFAULT_CONSENT_TIMEOUT, FileConsentDecision, FileConsentHandler, FileConsentMode,
    FileConsentRequest, PendingFileConsent,
};
pub use error::McpError;
pub use http::McpHttpServer;
pub use server::{CancellationHandle, McpServer, NotificationCallback, ToolExecutor};
