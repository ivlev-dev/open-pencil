//! AI assistant plumbing: chat transcript normalization and the background ACP worker.
//!
//! The UI never touches `opencode` directly. [`AiWorker`] owns a Tokio runtime on a dedicated
//! thread, lazily connects to `opencode acp`, forwards typed [`AcpEvent`]s to the controller, and
//! accepts prompts, cancellations, and question answers over an unbounded command channel.

use std::sync::mpsc::{self, Receiver, SendError, Sender};
use std::thread;
use std::time::Instant;

use open_pencil_acp::{
    AcpClient, AcpConfig, AcpError, AcpEvent, AcpSession, AcpUpdate, ChunkContent, McpHeader,
    McpServerConfig, OPEN_PENCIL_MCP_SERVER, PromptOutcome, QuestionId, QuestionResponse,
    ToolCallInfo,
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::error::AppError;

/// Presentation role of one transcript entry (numeric values match Slint `chat-messages`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatRole {
    /// User prompt.
    User,
    /// Agent answer chunk.
    Agent,
    /// Agent reasoning/thought chunk.
    Thought,
    /// Tool call or tool update.
    Tool,
    /// Error banner.
    Error,
    /// Informational status/usage/plan entry.
    Info,
}

impl ChatRole {
    /// Numeric role passed to Slint.
    pub const fn as_i32(self) -> i32 {
        match self {
            Self::User => 0,
            Self::Agent => 1,
            Self::Thought => 2,
            Self::Tool => 3,
            Self::Error => 4,
            Self::Info => 5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToolState {
    #[default]
    Pending,
    Running,
    Completed,
    Failed,
}

impl ToolState {
    #[must_use]
    pub const fn as_i32(self) -> i32 {
        match self {
            Self::Pending => 0,
            Self::Running => 1,
            Self::Completed => 2,
            Self::Failed => 3,
        }
    }

    fn from_acp(status: &str) -> Self {
        match status {
            "in_progress" | "in-progress" | "running" => Self::Running,
            "completed" | "done" => Self::Completed,
            "failed" | "error" | "cancelled" | "canceled" => Self::Failed,
            _ => Self::Pending,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatBlockKind {
    Text,
    Code,
    Heading,
}

impl ChatBlockKind {
    #[must_use]
    pub const fn as_i32(self) -> i32 {
        match self {
            Self::Text => 0,
            Self::Code => 1,
            Self::Heading => 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatBlock {
    pub kind: ChatBlockKind,
    pub text: String,
    pub language: String,
}

/// One transcript message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    /// Message role.
    pub role: ChatRole,
    /// Plain text content.
    pub text: String,
    /// Tool call id for tool messages, so streaming updates replace the same entry.
    pub tool_call_id: Option<String>,
    pub id: u64,
    pub streaming: bool,
    pub reasoning_seconds: Option<u32>,
    pub tool_state: ToolState,
    pub tool_title: Option<String>,
}

/// Chat transcript with streaming-chunk coalescing.
#[derive(Debug, Default, Clone)]
pub struct ChatTranscript {
    messages: Vec<ChatMessage>,
    next_id: u64,
    thought_started: Option<Instant>,
}

impl ChatTranscript {
    /// Creates an empty transcript.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the messages in display order.
    #[must_use]
    pub fn messages(&self) -> &[ChatMessage] {
        &self.messages
    }

    /// Number of messages.
    #[must_use]
    pub fn len(&self) -> usize {
        self.messages.len()
    }

    /// Whether the transcript is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    /// Appends a user prompt.
    pub fn push_user(&mut self, text: impl Into<String>) {
        self.push(ChatRole::User, text.into());
    }

    /// Appends an error message.
    pub fn push_error(&mut self, text: impl Into<String>) {
        self.push(ChatRole::Error, text.into());
    }

    /// Appends an informational message.
    pub fn push_info(&mut self, text: impl Into<String>) {
        self.push(ChatRole::Info, text.into());
    }

    /// Stops streaming on the active entry and finalizes its reasoning duration.
    pub fn finish_streaming(&mut self) {
        self.finalize_active();
    }

    /// Appends a message, merging consecutive streaming chunks of the same role.
    fn push(&mut self, role: ChatRole, text: String) {
        if self.merge_chunk(role, &text, false) {
            return;
        }
        self.finalize_active();
        self.append(role, text, None, false, ToolState::Pending, None);
    }

    fn append(
        &mut self,
        role: ChatRole,
        text: String,
        tool_call_id: Option<String>,
        streaming: bool,
        tool_state: ToolState,
        tool_title: Option<String>,
    ) {
        self.next_id = self.next_id.saturating_add(1);
        self.messages.push(ChatMessage {
            role,
            text,
            tool_call_id,
            id: self.next_id,
            streaming,
            reasoning_seconds: None,
            tool_state,
            tool_title,
        });
        if self.messages.len() > 600 {
            let overflow = self.messages.len() - 600;
            self.messages.drain(..overflow);
        }
    }

    fn merge_chunk(&mut self, role: ChatRole, text: &str, streaming: bool) -> bool {
        let mut start_thought = false;
        let merged = if let Some(last) = self.messages.last_mut()
            && last.role == role
            && last.tool_call_id.is_none()
            && matches!(role, ChatRole::User | ChatRole::Agent | ChatRole::Thought)
        {
            last.text.push_str(text);
            if streaming {
                last.streaming = true;
            }
            if role == ChatRole::Thought && self.thought_started.is_none() {
                start_thought = true;
            }
            true
        } else {
            false
        };
        if start_thought {
            self.thought_started = Some(Instant::now());
        }
        merged
    }

    fn finalize_active(&mut self) {
        let started = if let Some(last) = self.messages.last_mut() {
            if last.streaming {
                last.streaming = false;
                if last.role == ChatRole::Thought {
                    self.thought_started.take()
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        if let Some(started) = started
            && let Some(last) = self.messages.last_mut()
        {
            last.reasoning_seconds = Some(elapsed_seconds(started));
        }
        self.thought_started = None;
    }

    fn push_chunk(&mut self, role: ChatRole, text: &str) {
        let streaming = matches!(role, ChatRole::Agent | ChatRole::Thought);
        if self.merge_chunk(role, text, streaming) {
            return;
        }
        self.finalize_active();
        let is_thought = role == ChatRole::Thought;
        self.append(
            role,
            text.to_owned(),
            None,
            streaming,
            ToolState::Pending,
            None,
        );
        if is_thought {
            self.thought_started = Some(Instant::now());
        }
    }

    /// Applies one normalized ACP session update to the transcript.
    pub fn apply_update(&mut self, update: &AcpUpdate) {
        match update {
            AcpUpdate::UserMessageChunk { content, .. } => {
                if self
                    .messages
                    .last()
                    .is_some_and(|last| last.role == ChatRole::User)
                {
                    return;
                }
                match content {
                    ChunkContent::Text { text } => self.push_chunk(ChatRole::User, text),
                    other => self.push(ChatRole::User, chunk_text(other)),
                }
            }
            AcpUpdate::AgentMessageChunk { content, .. } => match content {
                ChunkContent::Text { text } => self.push_chunk(ChatRole::Agent, text),
                other => self.push(ChatRole::Agent, chunk_text(other)),
            },
            AcpUpdate::AgentThoughtChunk { content, .. } => match content {
                ChunkContent::Text { text } => self.push_chunk(ChatRole::Thought, text),
                other => self.push(ChatRole::Thought, chunk_text(other)),
            },
            AcpUpdate::ToolCall { tool_call } => {
                self.push_or_update_tool(tool_call);
            }
            AcpUpdate::ToolCallUpdate { tool_call } => {
                self.push_or_update_tool(tool_call);
            }
            AcpUpdate::Plan { entries } => {
                let lines = entries
                    .iter()
                    .map(|entry| {
                        format!(
                            "{} {} ({})",
                            entry.status.as_deref().unwrap_or("•"),
                            entry.content,
                            entry.priority.as_deref().unwrap_or("normal")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                if !lines.is_empty() {
                    self.push(ChatRole::Info, format!("Plan:\n{lines}"));
                }
            }
            AcpUpdate::Usage {
                used,
                size,
                cost_amount,
                cost_currency,
                ..
            } => {
                let mut text = format!("Context: {used} / {size} tokens");
                if let Some(amount) = cost_amount {
                    text.push_str(&format!(
                        " · cost {amount:.4} {}",
                        cost_currency.as_deref().unwrap_or("")
                    ));
                }
                self.push(ChatRole::Info, text);
            }
            AcpUpdate::CurrentModeUpdate { mode_id } => {
                self.push(ChatRole::Info, format!("Mode: {mode_id}"));
            }
            AcpUpdate::ConfigOptionUpdate { .. } => {}
            AcpUpdate::SessionInfoUpdate { title: Some(title) } => {
                self.push(ChatRole::Info, format!("Session: {title}"));
            }
            AcpUpdate::SessionInfoUpdate { title: None } | AcpUpdate::AvailableCommands { .. } => {}
            AcpUpdate::SubagentUpdate {
                session_id,
                title,
                status,
                ..
            } => {
                self.push(
                    ChatRole::Info,
                    format!(
                        "Subagent {}: {} [{}]",
                        title.as_deref().unwrap_or(session_id),
                        title.as_deref().unwrap_or("working"),
                        status.as_deref().unwrap_or("unknown")
                    ),
                );
            }
            AcpUpdate::Unknown { kind } => {
                self.push(ChatRole::Info, format!("Unsupported update: {kind}"));
            }
        }
    }

    fn push_or_update_tool(&mut self, tool_call: &ToolCallInfo) {
        let raw_status = tool_call.status.as_deref().unwrap_or("pending");
        let state = ToolState::from_acp(raw_status);
        let title = tool_call
            .title
            .as_deref()
            .filter(|title| !title.trim().is_empty())
            .or(tool_call
                .name
                .as_deref()
                .filter(|name| !name.trim().is_empty()))
            .map(str::to_owned);
        self.finalize_active();
        if let Some(existing) = self.messages.iter_mut().rev().find(|message| {
            message.role == ChatRole::Tool
                && message.tool_call_id.as_deref() == Some(tool_call.tool_call_id.as_str())
        }) {
            if let Some(title) = title {
                existing.tool_title = Some(title);
            }
            existing.tool_state = state;
            let display_title = existing
                .tool_title
                .as_deref()
                .unwrap_or("Tool call")
                .to_owned();
            existing.text = format!("{display_title} — {raw_status}");
            return;
        }
        let display_title = title.unwrap_or_else(|| "Tool call".to_owned());
        let text = format!("{display_title} — {raw_status}");
        self.append(
            ChatRole::Tool,
            text,
            Some(tool_call.tool_call_id.clone()),
            false,
            state,
            Some(display_title),
        );
    }
}

fn elapsed_seconds(started: Instant) -> u32 {
    let seconds = started.elapsed().as_secs().max(1);
    u32::try_from(seconds).unwrap_or(u32::MAX)
}

pub fn message_blocks(source: &str) -> Vec<ChatBlock> {
    let mut blocks = Vec::new();
    let mut prose: Vec<String> = Vec::new();
    let mut code: Vec<String> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut language = String::new();

    for raw_line in source.lines() {
        if let Some((marker, length)) = fence {
            if let Some((next_marker, next_length, _)) = parse_fence(raw_line)
                && next_marker == marker
                && next_length >= length
            {
                flush_code(&mut code, &mut language, &mut blocks);
                fence = None;
                continue;
            }
            code.push(raw_line.to_owned());
            continue;
        }
        if let Some((marker, length, info)) = parse_fence(raw_line) {
            flush_prose(&mut prose, &mut blocks);
            fence = Some((marker, length));
            language = info
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            code.clear();
            continue;
        }
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            flush_prose(&mut prose, &mut blocks);
            continue;
        }
        if let Some(heading) = heading_text(trimmed) {
            flush_prose(&mut prose, &mut blocks);
            if !heading.is_empty() {
                blocks.push(ChatBlock {
                    kind: ChatBlockKind::Heading,
                    text: heading,
                    language: String::new(),
                });
            }
            continue;
        }
        if is_horizontal_rule(trimmed) {
            flush_prose(&mut prose, &mut blocks);
            continue;
        }
        if is_table_separator(trimmed) {
            continue;
        }
        let cleaned = clean_block_line(raw_line);
        if !cleaned.trim().is_empty() {
            prose.push(cleaned);
        }
    }
    if fence.is_some() {
        flush_code(&mut code, &mut language, &mut blocks);
    }
    flush_prose(&mut prose, &mut blocks);
    blocks
}

fn parse_fence(line: &str) -> Option<(char, usize, &str)> {
    let trimmed = line.trim_start();
    let marker = trimmed.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let length = trimmed.chars().take_while(|c| *c == marker).count();
    if length < 3 {
        return None;
    }
    Some((marker, length, &trimmed[length..]))
}

fn flush_code(code: &mut Vec<String>, language: &mut String, blocks: &mut Vec<ChatBlock>) {
    let start = code
        .iter()
        .position(|line| !line.trim().is_empty())
        .unwrap_or(code.len());
    let end = code
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map_or(start, |index| index + 1);
    if start < end {
        blocks.push(ChatBlock {
            kind: ChatBlockKind::Code,
            text: code[start..end].join("\n"),
            language: std::mem::take(language),
        });
    } else {
        language.clear();
    }
    code.clear();
}

fn flush_prose(prose: &mut Vec<String>, blocks: &mut Vec<ChatBlock>) {
    let text = prose.join("\n");
    let trimmed = text.trim();
    if !trimmed.is_empty() {
        blocks.push(ChatBlock {
            kind: ChatBlockKind::Text,
            text: trimmed.to_owned(),
            language: String::new(),
        });
    }
    prose.clear();
}

fn heading_text(trimmed: &str) -> Option<String> {
    let count = trimmed.chars().take_while(|c| *c == '#').count();
    if count == 0 || count > 6 {
        return None;
    }
    let rest = &trimmed[count..];
    if rest.chars().next().is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    let content = rest.trim().trim_end_matches('#').trim_end();
    if content.is_empty() {
        return Some(String::new());
    }
    Some(clean_inline(content))
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    let mut chars = compact.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    compact.len() >= 3 && matches!(first, '-' | '*' | '_') && chars.all(|c| c == first)
}

fn is_table_separator(trimmed: &str) -> bool {
    trimmed.contains('-')
        && trimmed
            .chars()
            .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

fn clean_block_line(line: &str) -> String {
    let indent_len = line.len() - line.trim_start().len();
    let indent = &line[..indent_len];
    let trimmed = line.trim_start();
    let cleaned = if let Some(rest) = trimmed.strip_prefix('>') {
        format!("{indent}│ {}", clean_inline(rest.trim_start()))
    } else if let Some(rest) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
    {
        format!("{indent}• {}", clean_inline(rest))
    } else {
        format!("{indent}{}", clean_inline(trimmed))
    };
    cleaned.trim_end().to_owned()
}

fn clean_inline(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        let current = chars[index];
        match current {
            '\\' if index + 1 < chars.len() => {
                index += 1;
                out.push(chars[index]);
                index += 1;
            }
            '`' | '*' => {
                while index < chars.len() && chars[index] == current {
                    index += 1;
                }
            }
            '_' | '~' if chars.get(index + 1) == Some(&current) => {
                while index < chars.len() && chars[index] == current {
                    index += 1;
                }
            }
            '!' if chars.get(index + 1) == Some(&'[') => {
                if let Some((label, url, next)) = parse_link(&chars, index + 1) {
                    if !label.is_empty() {
                        out.push_str(&clean_inline(&label));
                    } else if !url.is_empty() {
                        out.push_str(&url);
                    } else {
                        out.push_str("[image]");
                    }
                    index = next;
                } else {
                    out.push(current);
                    index += 1;
                }
            }
            '[' => {
                if let Some((label, url, next)) = parse_link(&chars, index) {
                    let label = clean_inline(&label);
                    if label.is_empty() {
                        out.push_str(&url);
                    } else if url.is_empty() || url == label {
                        out.push_str(&label);
                    } else {
                        out.push_str(&label);
                        out.push_str(" (");
                        out.push_str(&url);
                        out.push(')');
                    }
                    index = next;
                } else {
                    out.push(current);
                    index += 1;
                }
            }
            _ => {
                out.push(current);
                index += 1;
            }
        }
    }
    out
}

fn parse_link(chars: &[char], start: usize) -> Option<(String, String, usize)> {
    if chars.get(start) != Some(&'[') {
        return None;
    }
    let close = chars
        .get(start + 1..)?
        .iter()
        .position(|c| *c == ']')?
        .saturating_add(start + 1);
    if chars.get(close + 1) != Some(&'(') {
        return None;
    }
    let url_close = chars
        .get(close + 2..)?
        .iter()
        .position(|c| *c == ')')?
        .saturating_add(close + 2);
    let label = chars[start + 1..close].iter().collect();
    let url = chars[close + 2..url_close].iter().collect::<String>();
    Some((label, url.trim().to_owned(), url_close + 1))
}

fn chunk_text(content: &ChunkContent) -> String {
    match content {
        ChunkContent::Text { text } => text.clone(),
        ChunkContent::Image { mime_type, .. } => format!("[image: {mime_type}]"),
        ChunkContent::Audio { mime_type, .. } => format!("[audio: {mime_type}]"),
        ChunkContent::ResourceLink { uri, name, .. } => {
            format!("[resource: {} ({uri})]", name.as_deref().unwrap_or("link"))
        }
        ChunkContent::Resource { uri, text } => {
            if let Some(text) = text {
                let mut short: String = text.chars().take(400).collect();
                if text.chars().count() > 400 {
                    short.push('…');
                }
                short
            } else {
                format!(
                    "[embedded resource: {}]",
                    uri.as_deref().unwrap_or("unknown")
                )
            }
        }
        ChunkContent::Other { kind } => format!("[{kind}]"),
    }
}

/// Commands sent from the UI controller to the AI worker.
#[derive(Debug)]
pub enum AiCommand {
    /// Explicitly connect (send also connects lazily).
    Connect,
    /// Send a prompt; connects first when needed.
    SendPrompt(String),
    /// Cancel the active prompt turn.
    Stop,
    /// Answer a pending question.
    Answer {
        /// Question being answered.
        question_id: QuestionId,
        /// Validated response.
        response: QuestionResponse,
    },
    /// Shut down the agent connection and worker thread.
    Shutdown,
}

/// Connection state shown in the AI panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiStatus {
    /// No agent connection yet.
    Disconnected,
    /// Spawning/initializing the agent.
    Connecting,
    /// Connected with an active session.
    Connected,
}

/// Events sent from the AI worker to the UI controller.
#[derive(Debug, Clone)]
pub enum AiEvent {
    /// Connection status changed.
    Status {
        /// New status.
        status: AiStatus,
        /// User-facing status line.
        message: String,
    },
    /// Whether a prompt turn or connection attempt is in progress.
    Busy(bool),
    /// A typed ACP event from the agent.
    Acp(Box<AcpEvent>),
    /// A prompt turn completed.
    PromptFinished {
        /// ACP stop reason.
        stop_reason: String,
    },
    /// A worker-side operation failed.
    Error(String),
}

/// Handle to the background ACP worker thread.
pub struct AiWorker {
    commands: UnboundedSender<AiCommand>,
    events: Receiver<AiEvent>,
}

impl AiWorker {
    /// Spawns the AI worker thread with the given ACP configuration.
    pub fn spawn(config: AcpConfig) -> Self {
        let (command_tx, command_rx) = unbounded_channel();
        let (event_tx, event_rx) = mpsc::channel();
        let failure_tx = event_tx.clone();
        let spawned = thread::Builder::new()
            .name("open-pencil-ai".to_owned())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        ignore_send(event_tx.send(AiEvent::Error(format!(
                            "Could not start the AI runtime: {error}"
                        ))));
                        return;
                    }
                };
                runtime.block_on(worker_main(config, command_rx, event_tx));
            });
        if let Err(error) = spawned {
            ignore_send(failure_tx.send(AiEvent::Error(format!(
                "Could not start the AI worker: {error}"
            ))));
        }
        Self {
            commands: command_tx,
            events: event_rx,
        }
    }

    /// Queues a command for the AI worker.
    pub fn send(&self, command: AiCommand) -> Result<(), AppError> {
        self.commands
            .send(command)
            .map_err(|_| AppError::Unavailable("The AI worker is not running.".to_owned()))
    }

    /// Returns the next pending AI event without blocking.
    pub fn try_recv(&self) -> Option<AiEvent> {
        self.events.try_recv().ok()
    }
}

struct ConnectOutcome {
    client: AcpClient,
    session: AcpSession,
    events: open_pencil_acp::AcpEvents,
}

fn ignore_send<T>(_result: Result<(), SendError<T>>) {}

fn friendly_error(error: &AcpError) -> String {
    match error {
        AcpError::AgentNotInstalled(program) => format!(
            "`opencode` was not found ({program}). Install opencode and make sure it is on PATH."
        ),
        other => format!("AI agent error: {other}"),
    }
}

async fn connect_task(
    config: AcpConfig,
    result_tx: UnboundedSender<Result<ConnectOutcome, String>>,
) {
    let mcp_servers = match (&config.own_mcp_url, &config.own_mcp_token) {
        (Some(url), Some(token)) => vec![McpServerConfig {
            name: OPEN_PENCIL_MCP_SERVER.to_owned(),
            url: url.clone(),
            headers: vec![McpHeader {
                name: "Authorization".to_owned(),
                value: format!("Bearer {token}"),
            }],
        }],
        _ => Vec::new(),
    };
    let result = async {
        let (client, events) = AcpClient::connect(config)
            .await
            .map_err(|error| friendly_error(&error))?;
        if let Err(error) = client.initialize().await {
            let message = friendly_error(&error);
            drop_result(client.shutdown().await);
            return Err(message);
        }
        let session = match client.new_session(mcp_servers).await {
            Ok(session) => session,
            Err(error) => {
                let message = friendly_error(&error);
                drop_result(client.shutdown().await);
                return Err(message);
            }
        };
        Ok(ConnectOutcome {
            client,
            session,
            events,
        })
    }
    .await;
    drop_result(result_tx.send(result));
}

fn drop_result<T>(_result: T) {}

async fn prompt_task(
    session: AcpSession,
    text: String,
    result_tx: UnboundedSender<Result<PromptOutcome, AcpError>>,
) {
    let result = session.prompt(text).await;
    drop_result(result_tx.send(result));
}

async fn event_forwarder(mut events: open_pencil_acp::AcpEvents, tx: UnboundedSender<AcpEvent>) {
    while let Some(event) = events.recv().await {
        if tx.send(event).is_err() {
            break;
        }
    }
}

async fn worker_main(
    config: AcpConfig,
    mut commands: UnboundedReceiver<AiCommand>,
    ui_events: Sender<AiEvent>,
) {
    let (connect_tx, mut connect_rx) = unbounded_channel();
    let (prompt_tx, mut prompt_rx) = unbounded_channel();
    let (acp_tx, mut acp_rx) = unbounded_channel();

    let mut client: Option<AcpClient> = None;
    let mut session: Option<AcpSession> = None;
    let mut connecting = false;
    let mut busy = false;
    let mut pending_prompts: std::collections::VecDeque<String> = std::collections::VecDeque::new();

    loop {
        tokio::select! {
            command = commands.recv() => {
                let Some(command) = command else {
                    break;
                };
                match command {
                    AiCommand::Connect => {
                        if client.is_none() && !connecting {
                            connecting = true;
                            busy = true;
                            ignore_send(ui_events.send(AiEvent::Status {
                                status: AiStatus::Connecting,
                                message: "Connecting to opencode…".to_owned(),
                            }));
                            ignore_send(ui_events.send(AiEvent::Busy(true)));
                            tokio::spawn(connect_task(config.clone(), connect_tx.clone()));
                        }
                    }
                    AiCommand::SendPrompt(text) => {
                        pending_prompts.push_back(text);
                        if client.is_none() && !connecting {
                            connecting = true;
                            busy = true;
                            ignore_send(ui_events.send(AiEvent::Status {
                                status: AiStatus::Connecting,
                                message: "Connecting to opencode…".to_owned(),
                            }));
                            ignore_send(ui_events.send(AiEvent::Busy(true)));
                            tokio::spawn(connect_task(config.clone(), connect_tx.clone()));
                        } else if !connecting
                            && !busy
                            && let Some(next) = pending_prompts.pop_front()
                        {
                            start_prompt(next, &mut busy, session.clone(), &prompt_tx, &ui_events);
                        }
                    }
                    AiCommand::Stop => {
                        pending_prompts.clear();
                        if let Some(active) = session.clone() {
                            tokio::spawn(async move {
                                drop_result(active.cancel().await);
                            });
                        }
                        if !busy {
                            ignore_send(ui_events.send(AiEvent::Busy(false)));
                        }
                    }
                    AiCommand::Answer { question_id, response } => {
                        if let Some(active) = client.clone() {
                            let error_tx = ui_events.clone();
                            tokio::spawn(async move {
                                if let Err(error) = active.answer(question_id, response).await {
                                    ignore_send(error_tx.send(AiEvent::Error(friendly_error(&error))));
                                }
                            });
                        } else {
                            ignore_send(ui_events.send(AiEvent::Error(
                                "No AI connection is active to answer this question.".to_owned(),
                            )));
                        }
                    }
                    AiCommand::Shutdown => {
                        if let Some(active) = client.take() {
                            drop_result(active.shutdown().await);
                        }
                        break;
                    }
                }
            }
            result = connect_rx.recv() => {
                connecting = false;
                if let Some(result) = result {
                    match result {
                        Ok(outcome) => {
                            client = Some(outcome.client);
                            session = Some(outcome.session);
                            tokio::spawn(event_forwarder(outcome.events, acp_tx.clone()));
                            ignore_send(ui_events.send(AiEvent::Status {
                                status: AiStatus::Connected,
                                message: "Connected to opencode".to_owned(),
                            }));
                            if let Some(next) = pending_prompts.pop_front() {
                                start_prompt(next, &mut busy, session.clone(), &prompt_tx, &ui_events);
                            } else {
                                busy = false;
                                ignore_send(ui_events.send(AiEvent::Busy(false)));
                            }
                        }
                        Err(message) => {
                            busy = false;
                            pending_prompts.clear();
                            ignore_send(ui_events.send(AiEvent::Status {
                                status: AiStatus::Disconnected,
                                message: "Not connected".to_owned(),
                            }));
                            ignore_send(ui_events.send(AiEvent::Error(message)));
                            ignore_send(ui_events.send(AiEvent::Busy(false)));
                        }
                    }
                }
            }
            result = prompt_rx.recv() => {
                busy = false;
                if let Some(result) = result {
                    match result {
                        Ok(outcome) => {
                            ignore_send(ui_events.send(AiEvent::PromptFinished {
                                stop_reason: outcome.stop_reason,
                            }));
                            ignore_send(ui_events.send(AiEvent::Busy(false)));
                        }
                        Err(error) => {
                            ignore_send(ui_events.send(AiEvent::Error(friendly_error(&error))));
                            ignore_send(ui_events.send(AiEvent::Busy(false)));
                        }
                    }
                }
                if let Some(next) = pending_prompts.pop_front() {
                    busy = true;
                    ignore_send(ui_events.send(AiEvent::Busy(true)));
                    start_prompt(next, &mut busy, session.clone(), &prompt_tx, &ui_events);
                }
            }
            event = acp_rx.recv() => {
                let Some(event) = event else {
                    continue;
                };
                let closed = matches!(event, AcpEvent::Closed { .. });
                ignore_send(ui_events.send(AiEvent::Acp(Box::new(event))));
                if closed {
                    client = None;
                    session = None;
                    connecting = false;
                    busy = false;
                    pending_prompts.clear();
                    ignore_send(ui_events.send(AiEvent::Status {
                        status: AiStatus::Disconnected,
                        message: "Disconnected".to_owned(),
                    }));
                    ignore_send(ui_events.send(AiEvent::Busy(false)));
                }
            }
        }
    }

    if let Some(active) = client.take() {
        drop_result(active.shutdown().await);
    }
}

fn start_prompt(
    text: String,
    busy: &mut bool,
    session: Option<AcpSession>,
    prompt_tx: &UnboundedSender<Result<PromptOutcome, AcpError>>,
    ui_events: &Sender<AiEvent>,
) {
    let Some(session) = session else {
        *busy = false;
        ignore_send(ui_events.send(AiEvent::Error("No AI session is available.".to_owned())));
        ignore_send(ui_events.send(AiEvent::Busy(false)));
        return;
    };
    *busy = true;
    ignore_send(ui_events.send(AiEvent::Busy(true)));
    tokio::spawn(prompt_task(session, text, prompt_tx.clone()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_pencil_acp::{AcpUpdate, PlanEntryInfo, ToolCallInfo};

    #[test]
    fn transcript_coalesces_streaming_chunks_and_updates_tool_calls() {
        let mut transcript = ChatTranscript::new();
        transcript.push_user("Design a card");
        transcript.apply_update(&AcpUpdate::AgentThoughtChunk {
            message_id: None,
            content: ChunkContent::Text {
                text: "Thinking".to_owned(),
            },
        });
        transcript.apply_update(&AcpUpdate::AgentThoughtChunk {
            message_id: None,
            content: ChunkContent::Text {
                text: "…".to_owned(),
            },
        });
        transcript.apply_update(&AcpUpdate::AgentMessageChunk {
            message_id: None,
            content: ChunkContent::Text {
                text: "Here".to_owned(),
            },
        });
        transcript.apply_update(&AcpUpdate::AgentMessageChunk {
            message_id: None,
            content: ChunkContent::Text {
                text: " you go".to_owned(),
            },
        });
        transcript.apply_update(&AcpUpdate::ToolCall {
            tool_call: ToolCallInfo {
                tool_call_id: "t1".to_owned(),
                title: Some("Read file".to_owned()),
                status: Some("pending".to_owned()),
                ..ToolCallInfo::default()
            },
        });
        transcript.apply_update(&AcpUpdate::ToolCallUpdate {
            tool_call: ToolCallInfo {
                tool_call_id: "t1".to_owned(),
                title: Some("Read file".to_owned()),
                status: Some("completed".to_owned()),
                ..ToolCallInfo::default()
            },
        });
        transcript.apply_update(&AcpUpdate::Plan {
            entries: vec![PlanEntryInfo {
                content: "Inspect".to_owned(),
                priority: Some("high".to_owned()),
                status: Some("completed".to_owned()),
            }],
        });

        let messages = transcript.messages();
        assert_eq!(messages.len(), 5);
        assert_eq!(messages[0].role, ChatRole::User);
        assert_eq!(messages[1].role, ChatRole::Thought);
        assert_eq!(messages[1].text, "Thinking…");
        assert!(!messages[1].streaming);
        assert!(
            messages[1]
                .reasoning_seconds
                .is_some_and(|seconds| seconds >= 1)
        );
        assert_eq!(messages[2].role, ChatRole::Agent);
        assert_eq!(messages[2].text, "Here you go");
        assert!(!messages[2].streaming);
        assert_eq!(messages[3].role, ChatRole::Tool);
        assert_eq!(messages[3].text, "Read file — completed");
        assert_eq!(messages[3].tool_state, ToolState::Completed);
        assert_eq!(messages[3].tool_title.as_deref(), Some("Read file"));
        assert_eq!(messages[4].role, ChatRole::Info);
        assert!(messages[4].text.contains("Plan:"));
    }

    #[test]
    fn transcript_tracks_streaming_state_and_preserves_tool_title() {
        let mut transcript = ChatTranscript::new();
        transcript.push_user("Hello");
        transcript.apply_update(&AcpUpdate::AgentThoughtChunk {
            message_id: None,
            content: ChunkContent::Text {
                text: "Plan".to_owned(),
            },
        });
        assert!(transcript.messages()[1].streaming);
        transcript.apply_update(&AcpUpdate::ToolCall {
            tool_call: ToolCallInfo {
                tool_call_id: "t1".to_owned(),
                title: Some("Edit layer".to_owned()),
                status: Some("in_progress".to_owned()),
                ..ToolCallInfo::default()
            },
        });
        assert!(!transcript.messages()[1].streaming);
        assert_eq!(transcript.messages()[2].tool_state, ToolState::Running);
        transcript.apply_update(&AcpUpdate::ToolCallUpdate {
            tool_call: ToolCallInfo {
                tool_call_id: "t1".to_owned(),
                status: Some("failed".to_owned()),
                ..ToolCallInfo::default()
            },
        });
        let tool = &transcript.messages()[2];
        assert_eq!(tool.tool_title.as_deref(), Some("Edit layer"));
        assert_eq!(tool.tool_state, ToolState::Failed);
        assert_eq!(tool.text, "Edit layer — failed");
    }

    #[test]
    fn markdown_blocks_split_prose_headings_and_code() {
        let blocks = message_blocks(
            "# Title\n\nHello **bold** and `code` [link](https://example.test).\n\n- one\n- two\n\n```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n\n> note",
        );
        assert_eq!(blocks.len(), 5);
        assert_eq!(blocks[0].kind, ChatBlockKind::Heading);
        assert_eq!(blocks[0].text, "Title");
        assert_eq!(blocks[1].kind, ChatBlockKind::Text);
        assert_eq!(
            blocks[1].text,
            "Hello bold and code link (https://example.test)."
        );
        assert_eq!(blocks[2].text, "• one\n• two");
        assert_eq!(blocks[3].kind, ChatBlockKind::Code);
        assert_eq!(blocks[3].language, "rust");
        assert_eq!(blocks[3].text, "fn main() {\n    println!(\"hi\");\n}");
        assert_eq!(blocks[4].text, "│ note");
    }

    #[test]
    fn markdown_blocks_keep_unclosed_code_fence_while_streaming() {
        let blocks = message_blocks("Intro\n```js\nconst a = 1;");
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].text, "Intro");
        assert_eq!(blocks[1].kind, ChatBlockKind::Code);
        assert_eq!(blocks[1].language, "js");
        assert_eq!(blocks[1].text, "const a = 1;");
    }

    #[test]
    fn transcript_renders_non_text_chunks_as_placeholders() {
        let mut transcript = ChatTranscript::new();
        transcript.apply_update(&AcpUpdate::AgentMessageChunk {
            message_id: None,
            content: ChunkContent::Image {
                data: String::new(),
                mime_type: "image/png".to_owned(),
            },
        });
        transcript.apply_update(&AcpUpdate::AgentMessageChunk {
            message_id: None,
            content: ChunkContent::ResourceLink {
                uri: "file:///tmp/a".to_owned(),
                name: Some("A".to_owned()),
                mime_type: None,
            },
        });
        assert_eq!(transcript.len(), 1);
        assert!(transcript.messages()[0].text.contains("[image: image/png]"));
        assert!(transcript.messages()[0].text.contains("file:///tmp/a"));
    }
}
