//! AI assistant plumbing: chat transcript normalization and the background ACP worker.
//!
//! The UI never touches `opencode` directly. [`AiWorker`] owns a Tokio runtime on a dedicated
//! thread, lazily connects to `opencode acp`, forwards typed [`AcpEvent`]s to the controller, and
//! accepts prompts, cancellations, and question answers over an unbounded command channel.

use std::sync::mpsc::{self, Receiver, SendError, Sender};
use std::thread;

use open_pencil_acp::{
    AcpClient, AcpConfig, AcpError, AcpEvent, AcpSession, AcpUpdate, ChunkContent, PromptOutcome,
    QuestionId, QuestionResponse, ToolCallInfo,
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

/// One transcript message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    /// Message role.
    pub role: ChatRole,
    /// Plain text content.
    pub text: String,
    /// Tool call id for tool messages, so streaming updates replace the same entry.
    pub tool_call_id: Option<String>,
}

/// Chat transcript with streaming-chunk coalescing.
#[derive(Debug, Default, Clone)]
pub struct ChatTranscript {
    messages: Vec<ChatMessage>,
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

    /// Appends a message, merging consecutive streaming chunks of the same role.
    fn push(&mut self, role: ChatRole, text: String) {
        if self.merge_chunk(role, &text) {
            return;
        }
        self.messages.push(ChatMessage {
            role,
            text,
            tool_call_id: None,
        });
        if self.messages.len() > 600 {
            let overflow = self.messages.len() - 600;
            self.messages.drain(..overflow);
        }
    }

    fn merge_chunk(&mut self, role: ChatRole, text: &str) -> bool {
        if let Some(last) = self.messages.last_mut()
            && last.role == role
            && last.tool_call_id.is_none()
            && matches!(role, ChatRole::User | ChatRole::Agent | ChatRole::Thought)
        {
            last.text.push_str(text);
            return true;
        }
        false
    }

    fn push_chunk(&mut self, role: ChatRole, text: &str) {
        if self.merge_chunk(role, text) {
            return;
        }
        self.push(role, text.to_owned());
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
                self.messages.push(ChatMessage {
                    role: ChatRole::Info,
                    text,
                    tool_call_id: None,
                });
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
        let text = format_tool_call(tool_call);
        if let Some(existing) = self.messages.iter_mut().rev().find(|message| {
            message.role == ChatRole::Tool
                && message.tool_call_id.as_deref() == Some(tool_call.tool_call_id.as_str())
        }) {
            existing.text = text;
            return;
        }
        self.messages.push(ChatMessage {
            role: ChatRole::Tool,
            text,
            tool_call_id: Some(tool_call.tool_call_id.clone()),
        });
    }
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

fn format_tool_call(tool_call: &ToolCallInfo) -> String {
    let name = tool_call
        .title
        .as_deref()
        .or(tool_call.name.as_deref())
        .unwrap_or("Tool call");
    let status = tool_call.status.as_deref().unwrap_or("pending");
    format!("{name} — {status}")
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
    let result = async {
        let (client, events) = AcpClient::connect(config)
            .await
            .map_err(|error| friendly_error(&error))?;
        if let Err(error) = client.initialize().await {
            let message = friendly_error(&error);
            drop_result(client.shutdown().await);
            return Err(message);
        }
        let session = match client.new_session(Vec::new()).await {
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
        assert_eq!(messages[2].role, ChatRole::Agent);
        assert_eq!(messages[2].text, "Here you go");
        assert_eq!(messages[3].role, ChatRole::Tool);
        assert_eq!(messages[3].text, "Read file — completed");
        assert_eq!(messages[4].role, ChatRole::Info);
        assert!(messages[4].text.contains("Plan:"));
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
