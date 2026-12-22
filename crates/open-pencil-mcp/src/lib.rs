//! `MCP` server for OpenPencil tools over stdio and in-memory transports.
//!
//! The server speaks newline-delimited JSON-RPC 2.0 and implements the `MCP` lifecycle
//! (`initialize`, `notifications/initialized`, `ping`), `tools/list`, and `tools/call`. It owns
//! one [`ToolContext`] whose file tools are restricted to the configured workspace root. Protocol
//! messages are written only by [`McpServer::serve`]; nothing is logged to stdout.
#![forbid(unsafe_code)]

mod config;
mod error;
mod server;

#[cfg(test)]
mod tests;

pub use config::{DEFAULT_MAX_DEPTH, DEFAULT_MAX_RESPONSE_BYTES, McpConfig};
pub use error::McpError;
pub use server::McpServer;
