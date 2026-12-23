//! Server configuration and capabilities.

use std::collections::BTreeSet;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use open_pencil_protocol::DEFAULT_MAX_MESSAGE_BYTES;

use crate::consent::{
    DEFAULT_CONSENT_TIMEOUT, FileConsentDecision, FileConsentHandler, FileConsentMode,
    FileConsentRequest,
};

/// Default maximum serialized response size in bytes.
pub const DEFAULT_MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;
/// Default maximum JSON nesting depth accepted from a client.
pub const DEFAULT_MAX_DEPTH: usize = 64;
/// Default interval between periodic progress notifications for long tool calls.
pub const DEFAULT_PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
/// Default interval between `SSE` heartbeat comments.
pub const DEFAULT_SSE_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(15);
/// Default maximum time an `HTTP` tool call waits for a response.
pub const DEFAULT_TOOL_TIMEOUT: Duration = Duration::from_secs(30);

/// Configuration for one `MCP` server instance.
#[derive(Clone)]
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
    /// Policy for confirming file access requested by tools.
    pub file_consent: FileConsentMode,
    /// Maximum time to wait for a file consent handler decision.
    pub consent_timeout: Duration,
    /// Interval between periodic progress notifications for long tool calls.
    pub progress_interval: Duration,
    /// Interval between `SSE` heartbeat comments.
    pub sse_heartbeat_interval: Duration,
    /// Whether file consent requests are resolved through `HTTP` consent endpoints.
    pub http_consent: bool,
    /// Maximum time an `HTTP` tool call waits for a response.
    pub tool_timeout: Duration,
}

impl fmt::Debug for McpConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("McpConfig")
            .field("server_name", &self.server_name)
            .field("server_version", &self.server_version)
            .field("title", &self.title)
            .field("instructions", &self.instructions)
            .field("root", &self.root)
            .field("document", &self.document)
            .field("max_message_bytes", &self.max_message_bytes)
            .field("max_response_bytes", &self.max_response_bytes)
            .field("max_depth", &self.max_depth)
            .field("disabled_tools", &self.disabled_tools)
            .field("file_consent", &self.file_consent)
            .field("consent_timeout", &self.consent_timeout)
            .field("progress_interval", &self.progress_interval)
            .field("sse_heartbeat_interval", &self.sse_heartbeat_interval)
            .field("http_consent", &self.http_consent)
            .field("tool_timeout", &self.tool_timeout)
            .finish()
    }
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
            file_consent: FileConsentMode::AllowAll,
            consent_timeout: DEFAULT_CONSENT_TIMEOUT,
            progress_interval: DEFAULT_PROGRESS_INTERVAL,
            sse_heartbeat_interval: DEFAULT_SSE_HEARTBEAT_INTERVAL,
            http_consent: false,
            tool_timeout: DEFAULT_TOOL_TIMEOUT,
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

    /// Approves all file access requests without invoking a handler.
    #[must_use]
    pub fn with_file_consent_allow_all(mut self) -> Self {
        self.file_consent = FileConsentMode::AllowAll;
        self
    }

    /// Rejects all file access requests.
    #[must_use]
    pub fn with_file_consent_deny_all(mut self) -> Self {
        self.file_consent = FileConsentMode::DenyAll;
        self
    }

    /// Installs a file consent handler.
    #[must_use]
    pub fn with_file_consent_handler(mut self, handler: Arc<dyn FileConsentHandler>) -> Self {
        self.file_consent = FileConsentMode::Handler(handler);
        self
    }

    /// Installs a closure as the file consent handler.
    #[must_use]
    pub fn with_file_consent_callback<F>(mut self, callback: F) -> Self
    where
        F: Fn(&FileConsentRequest) -> FileConsentDecision + Send + Sync + 'static,
    {
        self.file_consent = FileConsentMode::Handler(Arc::new(callback));
        self
    }

    /// Sets the timeout for file consent decisions.
    #[must_use]
    pub const fn with_consent_timeout(mut self, timeout: Duration) -> Self {
        self.consent_timeout = timeout;
        self
    }

    /// Sets the interval between periodic progress notifications for long tool calls.
    #[must_use]
    pub const fn with_progress_interval(mut self, interval: Duration) -> Self {
        self.progress_interval = interval;
        self
    }

    /// Sets the interval between `SSE` heartbeat comments.
    #[must_use]
    pub const fn with_sse_heartbeat_interval(mut self, interval: Duration) -> Self {
        self.sse_heartbeat_interval = interval;
        self
    }

    /// Resolves file consent requests through the `HTTP` consent endpoints.
    #[must_use]
    pub const fn with_http_consent(mut self) -> Self {
        self.http_consent = true;
        self
    }

    /// Sets the maximum time an `HTTP` tool call waits for a response.
    ///
    /// A timed-out tool call keeps running on the worker until it finishes or receives a
    /// cancellation notification.
    #[must_use]
    pub const fn with_tool_timeout(mut self, timeout: Duration) -> Self {
        self.tool_timeout = timeout;
        self
    }
}
