//! Server configuration and capabilities.

use std::collections::BTreeSet;
use std::path::PathBuf;

use open_pencil_protocol::DEFAULT_MAX_MESSAGE_BYTES;

/// Default maximum serialized response size in bytes.
pub const DEFAULT_MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;
/// Default maximum JSON nesting depth accepted from a client.
pub const DEFAULT_MAX_DEPTH: usize = 64;

/// Configuration for one `MCP` server instance.
#[derive(Debug, Clone)]
pub struct McpConfig {
    /// Server name reported in `initialize`.
    pub server_name: String,
    /// Server version reported in `initialize`.
    pub server_version: String,
    /// Optional display title in `initialize`.
    pub title: Option<String>,
    /// Optional instructions returned by `initialize`.
    pub instructions: Option<String>,
    /// Workspace root that file tools may access.
    pub root: PathBuf,
    /// Optional document opened before serving.
    pub document: Option<PathBuf>,
    /// Maximum input message size in bytes.
    pub max_message_bytes: usize,
    /// Maximum serialized response size in bytes.
    pub max_response_bytes: usize,
    /// Maximum JSON nesting depth accepted from a client.
    pub max_depth: usize,
    /// Tool names hidden from `tools/list` and rejected by `tools/call`.
    pub disabled_tools: BTreeSet<String>,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            server_name: String::from("open-pencil"),
            server_version: env!("CARGO_PKG_VERSION").to_owned(),
            title: Some(String::from("OpenPencil")),
            instructions: Some(String::from(
                "Use these tools to inspect, edit, render, and convert OpenPencil documents.",
            )),
            root: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            document: None,
            max_message_bytes: DEFAULT_MAX_MESSAGE_BYTES,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
            max_depth: DEFAULT_MAX_DEPTH,
            disabled_tools: BTreeSet::new(),
        }
    }
}

impl McpConfig {
    /// Creates a configuration rooted at the current working directory.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the workspace root.
    #[must_use]
    pub fn with_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.root = root.into();
        self
    }

    /// Sets a document to open at startup.
    #[must_use]
    pub fn with_document(mut self, document: impl Into<PathBuf>) -> Self {
        self.document = Some(document.into());
        self
    }

    /// Sets the input message size limit.
    #[must_use]
    pub const fn with_max_message_bytes(mut self, bytes: usize) -> Self {
        self.max_message_bytes = bytes;
        self
    }

    /// Sets the response size limit.
    #[must_use]
    pub const fn with_max_response_bytes(mut self, bytes: usize) -> Self {
        self.max_response_bytes = bytes;
        self
    }

    /// Sets the maximum JSON nesting depth.
    #[must_use]
    pub const fn with_max_depth(mut self, depth: usize) -> Self {
        self.max_depth = depth;
        self
    }

    /// Disables a tool by name.
    #[must_use]
    pub fn without_tool(mut self, name: impl Into<String>) -> Self {
        self.disabled_tools.insert(name.into());
        self
    }
}
