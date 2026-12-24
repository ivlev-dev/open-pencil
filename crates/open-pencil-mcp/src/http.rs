//! Loopback `HTTP` transport for the `MCP` server.
//!
//! Supported endpoints:
//! - `POST /mcp` for JSON-RPC requests; with `Accept: text/event-stream` it responds with an
//!   event stream containing progress notifications followed by the response.
//! - `GET /sse` opens an `SSE` session with an `endpoint` event, heartbeats, and `message`
//!   events for notifications and responses.
//! - `POST /messages?sessionId=...` accepts a JSON-RPC message for an `SSE` session and returns
//!   `202 Accepted`; the response arrives on the session stream.
//! - `GET /ws` upgrades to `WebSocket` (`RFC 6455`) for bidirectional JSON-RPC text frames.
//! - `GET /consent`, `GET /pending-consent`, and `POST /consent` list and resolve pending file
//!   consent requests when HTTP consent mode is enabled.
//! - `GET /health` and `GET /discovery` publish unauthenticated discovery metadata.

use std::collections::HashMap;
use std::io::{Error as IoError, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use open_pencil_protocol::{
    INTERNAL_ERROR, INVALID_REQUEST, JsonLimits, JsonRpcError, JsonRpcResponse,
    MCP_PROTOCOL_VERSION, PARSE_ERROR, RequestId, UNAUTHORIZED,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha1::{Digest, Sha1};

use crate::config::McpConfig;
use crate::consent::{
    FileConsentDecision, FileConsentHandler, FileConsentMode, FileConsentRequest,
    PendingFileConsent,
};
use crate::error::McpError;
use crate::server::{
    CancellationHandle, McpServer, ToolExecutor, cancellation_from_message, serialize_response,
};

/// Maximum size of the `HTTP` request line and headers.
const MAX_HEADER_BYTES: usize = 16 * 1024;
/// Maximum number of request headers.
const MAX_HEADER_COUNT: usize = 128;
/// Maximum time to read one request or write one response.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// Socket read poll interval, which also bounds shutdown latency.
const READ_POLL_TIMEOUT: Duration = Duration::from_millis(100);
/// Listener accept poll interval.
const ACCEPT_POLL_INTERVAL: Duration = Duration::from_millis(5);
/// Random authentication token size in bytes.
const TOKEN_BYTES: usize = 32;
/// Random SSE session identifier size in bytes.
const SESSION_ID_BYTES: usize = 16;
/// Maximum number of concurrently open SSE sessions.
const MAX_SSE_SESSIONS: usize = 32;
/// Random file consent request identifier size in bytes.
const CONSENT_REQUEST_ID_BYTES: usize = 16;
/// WebSocket handshake GUID defined by RFC 6455.
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const WS_OPCODE_CONTINUATION: u8 = 0x0;
const WS_OPCODE_TEXT: u8 = 0x1;
const WS_OPCODE_BINARY: u8 = 0x2;
const WS_OPCODE_CLOSE: u8 = 0x8;
const WS_OPCODE_PING: u8 = 0x9;
const WS_OPCODE_PONG: u8 = 0xa;

/// Loopback `HTTP` server exposing one [`McpServer`].
pub struct McpHttpServer {
    address: SocketAddr,
    shared: Arc<HttpShared>,
    listener_thread: Option<JoinHandle<()>>,
    workers: Arc<Mutex<Vec<JoinHandle<()>>>>,
    worker_thread: Option<JoinHandle<()>>,
}

#[derive(Clone)]
enum WorkerEvent {
    Notification(String),
    Response(Option<String>),
    ConsentRequest(PendingFileConsent),
}

enum WorkerMessage {
    Request {
        message: String,
        events: Sender<WorkerEvent>,
    },
    SseMessage {
        message: String,
        events: Sender<WorkerEvent>,
    },
    Shutdown,
}

struct HttpShared {
    job_tx: Sender<WorkerMessage>,
    token: String,
    shutdown: Arc<AtomicBool>,
    server_name: String,
    mcp_url: String,
    sse_url: String,
    ws_url: String,
    max_message_bytes: usize,
    max_depth: usize,
    sse_heartbeat_interval: Duration,
    tool_timeout: Duration,
    cancellations: CancellationHandle,
    sessions: Arc<Mutex<HashMap<String, Sender<WorkerEvent>>>>,
    broadcast: Arc<Broadcast>,
    consent: Option<Arc<HttpConsentBridge>>,
}

#[derive(Default)]
struct Broadcast {
    next_id: AtomicU64,
    subscribers: Mutex<HashMap<u64, Sender<WorkerEvent>>>,
}

impl Broadcast {
    fn subscribe(&self, sender: Sender<WorkerEvent>) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut subscribers = self
            .subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        subscribers.insert(id, sender);
        id
    }

    fn unsubscribe(&self, id: u64) {
        let mut subscribers = self
            .subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        subscribers.remove(&id);
    }

    fn send(&self, event: &WorkerEvent) {
        let mut subscribers = self
            .subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        subscribers.retain(|_, sender| sender.send(event.clone()).is_ok());
    }
}

struct PendingConsentEntry {
    info: PendingFileConsent,
    expires: Instant,
    waiter: Sender<FileConsentDecision>,
}

struct HttpConsentBridge {
    timeout: Duration,
    broadcast: Arc<Broadcast>,
    pending: Mutex<HashMap<String, PendingConsentEntry>>,
}

enum ConsentResolveError {
    NotFound,
}

impl HttpConsentBridge {
    fn new(timeout: Duration, broadcast: Arc<Broadcast>) -> Self {
        Self {
            timeout,
            broadcast,
            pending: Mutex::new(HashMap::new()),
        }
    }

    fn pending_requests(&self) -> Vec<PendingFileConsent> {
        let now = Instant::now();
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        pending.retain(|_, entry| entry.expires > now);
        let mut requests: Vec<PendingFileConsent> =
            pending.values().map(|entry| entry.info.clone()).collect();
        requests.sort_by(|left, right| left.request_id.cmp(&right.request_id));
        requests
    }

    fn resolve(
        &self,
        request_id: &str,
        decision: FileConsentDecision,
    ) -> Result<(), ConsentResolveError> {
        let entry = {
            let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            pending.remove(request_id)
        };
        let Some(entry) = entry else {
            return Err(ConsentResolveError::NotFound);
        };
        entry
            .waiter
            .send(decision)
            .map_err(|_| ConsentResolveError::NotFound)
    }
}

impl FileConsentHandler for HttpConsentBridge {
    fn decide(&self, request: &FileConsentRequest) -> FileConsentDecision {
        let mut bytes = [0u8; CONSENT_REQUEST_ID_BYTES];
        if getrandom::fill(&mut bytes).is_err() {
            return FileConsentDecision::Deny;
        }
        let request_id = hex_encode(&bytes);
        let info = PendingFileConsent {
            request_id: request_id.clone(),
            tool: request.tool.clone(),
            access: request.access.as_str().to_owned(),
            paths: request.paths.clone(),
        };
        let (waiter, decision_rx) = mpsc::channel();
        {
            let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            pending.insert(
                request_id.clone(),
                PendingConsentEntry {
                    info: info.clone(),
                    expires: Instant::now() + self.timeout,
                    waiter,
                },
            );
        }
        self.broadcast.send(&WorkerEvent::ConsentRequest(info));
        match decision_rx.recv_timeout(self.timeout) {
            Ok(decision) => decision,
            Err(_) => {
                let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
                pending.remove(&request_id);
                FileConsentDecision::Deny
            }
        }
    }
}

impl McpHttpServer {
    /// Binds an ephemeral loopback port on `127.0.0.1` and starts serving.
    pub fn bind(config: McpConfig) -> Result<Self, McpError> {
        Self::bind_addr(config, SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
    }

    /// Binds an ephemeral loopback port and delegates tool calls to a host executor.
    pub fn bind_with_executor(config: McpConfig, executor: ToolExecutor) -> Result<Self, McpError> {
        Self::bind_addr_with_executor(
            config,
            SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            Some(executor),
        )
    }

    /// Binds the given loopback port and starts serving.
    pub fn bind_on(config: McpConfig, port: u16) -> Result<Self, McpError> {
        Self::bind_addr(config, SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
    }

    /// Binds a loopback socket address and starts serving.
    pub fn bind_addr(config: McpConfig, address: SocketAddr) -> Result<Self, McpError> {
        Self::bind_addr_with_executor(config, address, None)
    }

    fn bind_addr_with_executor(
        config: McpConfig,
        address: SocketAddr,
        executor: Option<ToolExecutor>,
    ) -> Result<Self, McpError> {
        if !address.ip().is_loopback() {
            return Err(McpError::Config(format!(
                "HTTP transport address must be loopback: {address}"
            )));
        }
        let listener = TcpListener::bind(address)
            .map_err(|error| McpError::Http(format!("cannot bind {address}: {error}")))?;
        let local_address = listener
            .local_addr()
            .map_err(|error| McpError::Http(format!("cannot read listener address: {error}")))?;
        Self::start(config, listener, local_address, executor)
    }

    fn start(
        mut config: McpConfig,
        listener: TcpListener,
        address: SocketAddr,
        executor: Option<ToolExecutor>,
    ) -> Result<Self, McpError> {
        listener
            .set_nonblocking(true)
            .map_err(|error| McpError::Http(format!("cannot configure listener: {error}")))?;
        let token = generate_token()?;
        let shutdown = Arc::new(AtomicBool::new(false));
        let max_message_bytes = config.max_message_bytes;
        let max_depth = config.max_depth;
        let sse_heartbeat_interval = config.sse_heartbeat_interval;
        let tool_timeout = config.tool_timeout;
        let server_name = config.server_name.clone();
        let mcp_url = format!("http://{address}/mcp");
        let sse_url = format!("http://{address}/sse");
        let ws_url = format!("ws://{address}/ws");
        let broadcast = Arc::new(Broadcast::default());
        let consent =
            if config.http_consent && matches!(config.file_consent, FileConsentMode::AllowAll) {
                let bridge = Arc::new(HttpConsentBridge::new(
                    config.consent_timeout,
                    Arc::clone(&broadcast),
                ));
                let handler: Arc<dyn FileConsentHandler> = bridge.clone();
                config.file_consent = FileConsentMode::Handler(handler);
                Some(bridge)
            } else {
                None
            };
        let (job_tx, job_rx) = mpsc::channel();
        let (start_tx, start_rx) = mpsc::channel();
        let worker_thread = thread::Builder::new()
            .name(String::from("open-pencil-mcp-worker"))
            .spawn(move || worker_loop(config, executor, &job_rx, &start_tx))
            .map_err(|error| McpError::Http(format!("cannot start HTTP worker thread: {error}")))?;
        let cancellations = match start_rx.recv() {
            Ok(Ok(handle)) => handle,
            Ok(Err(error)) => {
                let _ = worker_thread.join();
                return Err(error);
            }
            Err(_) => {
                let _ = worker_thread.join();
                return Err(McpError::Http(String::from(
                    "HTTP worker stopped during startup",
                )));
            }
        };
        let shared = Arc::new(HttpShared {
            job_tx,
            token,
            shutdown: shutdown.clone(),
            server_name,
            mcp_url,
            sse_url,
            ws_url,
            max_message_bytes,
            max_depth,
            sse_heartbeat_interval,
            tool_timeout,
            cancellations,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            broadcast,
            consent,
        });
        let workers: Arc<Mutex<Vec<JoinHandle<()>>>> = Arc::new(Mutex::new(Vec::new()));
        let listener_shared = shared.clone();
        let listener_workers = workers.clone();
        let listener_shutdown = shutdown;
        let listener_thread = match thread::Builder::new()
            .name(String::from("open-pencil-mcp-http"))
            .spawn(move || {
                accept_loop(
                    &listener,
                    &listener_shared,
                    &listener_workers,
                    &listener_shutdown,
                );
            }) {
            Ok(handle) => handle,
            Err(error) => {
                let _ = shared.job_tx.send(WorkerMessage::Shutdown);
                let _ = worker_thread.join();
                return Err(McpError::Http(format!(
                    "cannot start HTTP listener thread: {error}"
                )));
            }
        };
        Ok(Self {
            address,
            shared,
            listener_thread: Some(listener_thread),
            workers,
            worker_thread: Some(worker_thread),
        })
    }

    /// Returns the bound loopback address.
    #[must_use]
    pub const fn address(&self) -> SocketAddr {
        self.address
    }

    /// Returns the `MCP` endpoint URL without credentials.
    #[must_use]
    pub fn mcp_url(&self) -> &str {
        &self.shared.mcp_url
    }

    /// Returns the `SSE` endpoint URL without credentials.
    #[must_use]
    pub fn sse_url(&self) -> &str {
        &self.shared.sse_url
    }

    /// Returns the `WebSocket` endpoint URL without credentials.
    #[must_use]
    pub fn ws_url(&self) -> &str {
        &self.shared.ws_url
    }

    /// Returns the bearer token required by the `MCP`, `SSE`, `WebSocket`, and consent endpoints.
    #[must_use]
    pub fn token(&self) -> &str {
        &self.shared.token
    }

    /// Stops the listener and joins all worker threads.
    pub fn shutdown(&mut self) {
        self.shared.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.listener_thread.take() {
            let _ = handle.join();
        }
        let handles: Vec<JoinHandle<()>> = {
            let mut workers = self.workers.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::take(&mut *workers)
        };
        for handle in handles {
            let _ = handle.join();
        }
        if let Some(handle) = self.worker_thread.take() {
            let _ = self.shared.job_tx.send(WorkerMessage::Shutdown);
            let _ = handle.join();
        }
    }
}

fn worker_loop(
    config: McpConfig,
    executor: Option<ToolExecutor>,
    receiver: &Receiver<WorkerMessage>,
    startup: &Sender<Result<CancellationHandle, McpError>>,
) {
    let server = match executor {
        Some(executor) => McpServer::with_executor(config, executor),
        None => McpServer::new(config),
    };
    let mut server = match server {
        Ok(server) => {
            let handle = server.cancellation_handle();
            if startup.send(Ok(handle)).is_err() {
                return;
            }
            server
        }
        Err(error) => {
            let _ = startup.send(Err(error));
            return;
        }
    };
    while let Ok(message) = receiver.recv() {
        match message {
            WorkerMessage::Request { message, events } => {
                let sink = events.clone();
                server.set_notification_callback(Some(Arc::new(move |text: &str| {
                    let _ = sink.send(WorkerEvent::Notification(text.to_owned()));
                })));
                let response = server.handle_message(&message);
                server.set_notification_callback(None);
                let _ = events.send(WorkerEvent::Response(response));
            }
            WorkerMessage::SseMessage { message, events } => {
                let sink = events.clone();
                server.set_notification_callback(Some(Arc::new(move |text: &str| {
                    let _ = sink.send(WorkerEvent::Notification(text.to_owned()));
                })));
                let response = server.handle_message(&message);
                server.set_notification_callback(None);
                if let Some(response) = response {
                    let _ = events.send(WorkerEvent::Response(Some(response)));
                }
            }
            WorkerMessage::Shutdown => break,
        }
    }
}

impl Drop for McpHttpServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn generate_token() -> Result<String, McpError> {
    let mut bytes = [0u8; TOKEN_BYTES];
    getrandom::fill(&mut bytes).map_err(|error| {
        McpError::Http(format!("cannot generate authentication token: {error}"))
    })?;
    Ok(hex_encode(&bytes))
}

fn generate_session_id() -> Result<String, HttpFailure> {
    let mut bytes = [0u8; SESSION_ID_BYTES];
    getrandom::fill(&mut bytes).map_err(|error| {
        failure(
            500,
            INTERNAL_ERROR,
            format!("cannot generate session id: {error}"),
        )
    })?;
    Ok(hex_encode(&bytes))
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len().saturating_mul(2));
    for &byte in bytes {
        output.push(char::from(HEX[usize::from(byte >> 4)]));
        output.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    output
}

fn accept_loop(
    listener: &TcpListener,
    shared: &Arc<HttpShared>,
    workers: &Arc<Mutex<Vec<JoinHandle<()>>>>,
    shutdown: &Arc<AtomicBool>,
) {
    while !shutdown.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                if shutdown.load(Ordering::SeqCst) {
                    break;
                }
                let connection_shared = shared.clone();
                let spawned = thread::Builder::new()
                    .name(String::from("open-pencil-mcp-http-connection"))
                    .spawn(move || handle_connection(stream, &connection_shared));
                if let Ok(handle) = spawned {
                    let mut workers = workers.lock().unwrap_or_else(PoisonError::into_inner);
                    workers.retain(|worker| !worker.is_finished());
                    workers.push(handle);
                }
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                thread::sleep(ACCEPT_POLL_INTERVAL);
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => {
                if shutdown.load(Ordering::SeqCst) {
                    break;
                }
                thread::sleep(ACCEPT_POLL_INTERVAL);
            }
        }
    }
}

#[derive(Serialize)]
struct DiscoveryDocument<'a> {
    name: &'a str,
    protocol_version: &'a str,
    mcp_url: &'a str,
    sse_url: &'a str,
    ws_url: &'a str,
    transports: [&'a str; 3],
}

struct ParsedHead {
    method: String,
    path: String,
    query: Option<String>,
    headers: HashMap<String, Vec<String>>,
    leftover: Vec<u8>,
}

struct HttpFailure {
    status: u16,
    code: i64,
    message: String,
}

impl HttpFailure {
    fn into_jsonrpc_body(self) -> Vec<u8> {
        let response =
            JsonRpcResponse::error(RequestId::Null, JsonRpcError::new(self.code, self.message));
        serialize_response(&response).into_bytes()
    }
}

fn failure(status: u16, code: i64, message: impl Into<String>) -> HttpFailure {
    HttpFailure {
        status,
        code,
        message: message.into(),
    }
}

enum RequestError {
    Closed,
    Http(HttpFailure),
}

impl RequestError {
    fn bad_request(message: impl Into<String>) -> Self {
        Self::Http(failure(400, INVALID_REQUEST, message))
    }
}

enum BodyError {
    Closed,
    Failure(HttpFailure),
}

fn handle_connection(mut stream: TcpStream, shared: &Arc<HttpShared>) {
    if stream.set_read_timeout(Some(READ_POLL_TIMEOUT)).is_err() {
        return;
    }
    if stream.set_write_timeout(Some(REQUEST_TIMEOUT)).is_err() {
        return;
    }
    let deadline = Instant::now() + REQUEST_TIMEOUT;
    let head = match read_head(&mut stream, &shared.shutdown, deadline) {
        Ok(head) => head,
        Err(RequestError::Closed) => return,
        Err(RequestError::Http(failure)) => {
            send_failure(&mut stream, failure, &[]);
            return;
        }
    };
    if head.path == "/health" || head.path == "/discovery" {
        handle_discovery(&mut stream, &head, shared);
    } else if head.path == "/mcp" {
        handle_mcp(&mut stream, &head, shared, deadline);
    } else if head.path == "/sse" {
        handle_sse(&mut stream, &head, shared);
    } else if head.path == "/messages" {
        handle_sse_messages(&mut stream, &head, shared, deadline);
    } else if head.path == "/ws" {
        handle_ws(stream, &head, shared);
    } else if head.path == "/consent" || head.path == "/pending-consent" {
        handle_consent(&mut stream, &head, shared, deadline);
    } else {
        let message = format!("not found: {}", head.path);
        send_failure(&mut stream, failure(404, INVALID_REQUEST, message), &[]);
    }
}

fn handle_discovery(stream: &mut TcpStream, head: &ParsedHead, shared: &HttpShared) {
    if head.method != "GET" {
        send_failure(
            stream,
            failure(405, INVALID_REQUEST, "method not allowed"),
            &[("Allow", "GET")],
        );
        return;
    }
    let document = DiscoveryDocument {
        name: &shared.server_name,
        protocol_version: MCP_PROTOCOL_VERSION,
        mcp_url: &shared.mcp_url,
        sse_url: &shared.sse_url,
        ws_url: &shared.ws_url,
        transports: ["streamable-http", "sse", "websocket"],
    };
    match serde_json::to_vec(&document) {
        Ok(body) => send_json(stream, 200, &body, &[]),
        Err(error) => send_failure(
            stream,
            failure(
                500,
                INTERNAL_ERROR,
                format!("cannot serialize discovery document: {error}"),
            ),
            &[],
        ),
    }
}

fn handle_mcp(stream: &mut TcpStream, head: &ParsedHead, shared: &HttpShared, deadline: Instant) {
    if head.method != "POST" {
        send_failure(
            stream,
            failure(405, INVALID_REQUEST, "method not allowed"),
            &[("Allow", "POST")],
        );
        return;
    }
    if !require_authorized(stream, &head.headers, shared) {
        return;
    }
    let text = match read_json_body(stream, head, shared, deadline) {
        Ok(text) => text,
        Err(BodyError::Closed) => return,
        Err(BodyError::Failure(failure)) => {
            send_failure(stream, failure, &[]);
            return;
        }
    };
    if let Some(request_id) = cancellation_from_message(&text, &json_limits(shared)) {
        shared.cancellations.cancel(request_id);
        let _ = write_response(stream, 202, "Accepted", None, &[], &[]);
        return;
    }
    let (event_tx, event_rx) = mpsc::channel();
    let event_stream = wants_event_stream(&head.headers);
    let stream_subscriber = event_stream.then(|| shared.broadcast.subscribe(event_tx.clone()));
    if shared
        .job_tx
        .send(WorkerMessage::Request {
            message: text,
            events: event_tx,
        })
        .is_err()
    {
        if let Some(id) = stream_subscriber {
            shared.broadcast.unsubscribe(id);
        }
        send_failure(
            stream,
            failure(500, INTERNAL_ERROR, "server worker is unavailable"),
            &[],
        );
        return;
    }
    if event_stream {
        let stream_deadline = Instant::now() + shared.tool_timeout;
        serve_post_event_stream(stream, &event_rx, stream_deadline);
        if let Some(id) = stream_subscriber {
            shared.broadcast.unsubscribe(id);
        }
        return;
    }
    match wait_for_response(&event_rx, shared.tool_timeout) {
        Ok(None) => {
            let _ = write_response(stream, 202, "Accepted", None, &[], &[]);
        }
        Ok(Some(response)) => {
            let status = response_status(&response);
            send_json(stream, status, response.as_bytes(), &[]);
        }
        Err(WaitError::Timeout) => {
            send_failure(
                stream,
                failure(408, INVALID_REQUEST, "request timed out"),
                &[],
            );
        }
        Err(WaitError::Disconnected) => {
            send_failure(
                stream,
                failure(500, INTERNAL_ERROR, "server worker is unavailable"),
                &[],
            );
        }
    }
}

fn handle_sse(stream: &mut TcpStream, head: &ParsedHead, shared: &Arc<HttpShared>) {
    if head.method != "GET" {
        send_failure(
            stream,
            failure(405, INVALID_REQUEST, "method not allowed"),
            &[("Allow", "GET")],
        );
        return;
    }
    if !require_authorized(stream, &head.headers, shared) {
        return;
    }
    let session_id = match generate_session_id() {
        Ok(id) => id,
        Err(failure) => {
            send_failure(stream, failure, &[]);
            return;
        }
    };
    let (event_tx, event_rx) = mpsc::channel::<WorkerEvent>();
    {
        let mut sessions = shared
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if sessions.len() >= MAX_SSE_SESSIONS {
            drop(sessions);
            send_failure(
                stream,
                failure(503, INTERNAL_ERROR, "too many SSE sessions"),
                &[],
            );
            return;
        }
        sessions.insert(session_id.clone(), event_tx.clone());
    }
    let subscriber_id = shared.broadcast.subscribe(event_tx.clone());
    let head_response = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\n\r\n";
    if stream.write_all(head_response.as_bytes()).is_err() || stream.flush().is_err() {
        shared.broadcast.unsubscribe(subscriber_id);
        remove_session(shared, &session_id);
        return;
    }
    let endpoint = format!("/messages?sessionId={session_id}");
    if write_sse_event(stream, "endpoint", &endpoint).is_err() {
        shared.broadcast.unsubscribe(subscriber_id);
        remove_session(shared, &session_id);
        return;
    }
    let heartbeat_interval = shared.sse_heartbeat_interval.max(Duration::from_millis(1));
    let mut next_heartbeat = Instant::now() + heartbeat_interval;
    loop {
        if shared.shutdown.load(Ordering::SeqCst) {
            break;
        }
        if Instant::now() >= next_heartbeat {
            if stream.write_all(b": heartbeat\n\n").is_err() || stream.flush().is_err() {
                break;
            }
            next_heartbeat = Instant::now() + heartbeat_interval;
        }
        let wait = heartbeat_interval.min(READ_POLL_TIMEOUT);
        match event_rx.recv_timeout(wait) {
            Ok(WorkerEvent::Notification(text)) | Ok(WorkerEvent::Response(Some(text))) => {
                if write_sse_event(stream, "message", &text).is_err() {
                    break;
                }
            }
            Ok(WorkerEvent::ConsentRequest(info)) => {
                if write_sse_event(stream, "consent-request", &consent_event_data(&info)).is_err() {
                    break;
                }
            }
            Ok(WorkerEvent::Response(None)) => {}
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    shared.broadcast.unsubscribe(subscriber_id);
    remove_session(shared, &session_id);
}

fn handle_sse_messages(
    stream: &mut TcpStream,
    head: &ParsedHead,
    shared: &HttpShared,
    deadline: Instant,
) {
    if head.method != "POST" {
        send_failure(
            stream,
            failure(405, INVALID_REQUEST, "method not allowed"),
            &[("Allow", "POST")],
        );
        return;
    }
    if !require_authorized(stream, &head.headers, shared) {
        return;
    }
    let session_id = match query_param(head.query.as_deref(), "sessionId") {
        Ok(Some(id)) if !id.is_empty() => id,
        Ok(_) => {
            send_failure(
                stream,
                failure(
                    400,
                    INVALID_REQUEST,
                    "sessionId query parameter is required",
                ),
                &[],
            );
            return;
        }
        Err(failure) => {
            send_failure(stream, failure, &[]);
            return;
        }
    };
    let events = {
        let sessions = shared
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        sessions.get(&session_id).cloned()
    };
    let Some(events) = events else {
        send_failure(
            stream,
            failure(404, INVALID_REQUEST, "unknown SSE session"),
            &[],
        );
        return;
    };
    let text = match read_json_body(stream, head, shared, deadline) {
        Ok(text) => text,
        Err(BodyError::Closed) => return,
        Err(BodyError::Failure(failure)) => {
            send_failure(stream, failure, &[]);
            return;
        }
    };
    if let Some(request_id) = cancellation_from_message(&text, &json_limits(shared)) {
        shared.cancellations.cancel(request_id);
        let _ = write_response(stream, 202, "Accepted", None, &[], &[]);
        return;
    }
    if shared
        .job_tx
        .send(WorkerMessage::SseMessage {
            message: text,
            events,
        })
        .is_err()
    {
        send_failure(
            stream,
            failure(500, INTERNAL_ERROR, "server worker is unavailable"),
            &[],
        );
        return;
    }
    let _ = write_response(stream, 202, "Accepted", None, &[], &[]);
}

#[derive(Serialize)]
struct PendingConsentDocument {
    pending: Vec<PendingFileConsent>,
}

#[derive(Deserialize)]
struct ConsentDecisionBody {
    request_id: String,
    decision: String,
}

#[derive(Serialize)]
struct ConsentDecisionDocument<'a> {
    request_id: &'a str,
    decision: &'a str,
}

fn handle_consent(
    stream: &mut TcpStream,
    head: &ParsedHead,
    shared: &HttpShared,
    deadline: Instant,
) {
    let pending_only = head.path == "/pending-consent";
    let method = head.method.as_str();
    if method == "GET" {
        if !require_authorized(stream, &head.headers, shared) {
            return;
        }
        let pending = shared
            .consent
            .as_ref()
            .map_or_else(Vec::new, |bridge| bridge.pending_requests());
        let document = PendingConsentDocument { pending };
        match serde_json::to_vec(&document) {
            Ok(body) => send_json(stream, 200, &body, &[]),
            Err(error) => send_failure(
                stream,
                failure(
                    500,
                    INTERNAL_ERROR,
                    format!("cannot serialize pending consent requests: {error}"),
                ),
                &[],
            ),
        }
        return;
    }
    if method != "POST" || pending_only {
        let allow = if pending_only { "GET" } else { "GET, POST" };
        send_failure(
            stream,
            failure(405, INVALID_REQUEST, "method not allowed"),
            &[("Allow", allow)],
        );
        return;
    }
    if !require_authorized(stream, &head.headers, shared) {
        return;
    }
    let text = match read_json_body(stream, head, shared, deadline) {
        Ok(text) => text,
        Err(BodyError::Closed) => return,
        Err(BodyError::Failure(failure)) => {
            send_failure(stream, failure, &[]);
            return;
        }
    };
    let parsed: ConsentDecisionBody = match serde_json::from_str(&text) {
        Ok(parsed) => parsed,
        Err(error) => {
            send_failure(
                stream,
                failure(
                    400,
                    INVALID_REQUEST,
                    format!("invalid consent decision body: {error}"),
                ),
                &[],
            );
            return;
        }
    };
    if parsed.request_id.is_empty() {
        send_failure(
            stream,
            failure(400, INVALID_REQUEST, "request_id is required"),
            &[],
        );
        return;
    }
    let Some(decision) = parse_consent_decision(&parsed.decision) else {
        send_failure(
            stream,
            failure(
                400,
                INVALID_REQUEST,
                "decision must be allow_once, allow_session, or deny",
            ),
            &[],
        );
        return;
    };
    let Some(bridge) = shared.consent.as_ref() else {
        send_failure(
            stream,
            failure(400, INVALID_REQUEST, "HTTP consent mode is not enabled"),
            &[],
        );
        return;
    };
    match bridge.resolve(&parsed.request_id, decision) {
        Ok(()) => {
            let document = ConsentDecisionDocument {
                request_id: &parsed.request_id,
                decision: &parsed.decision,
            };
            match serde_json::to_vec(&document) {
                Ok(body) => send_json(stream, 200, &body, &[]),
                Err(error) => send_failure(
                    stream,
                    failure(
                        500,
                        INTERNAL_ERROR,
                        format!("cannot serialize consent decision: {error}"),
                    ),
                    &[],
                ),
            }
        }
        Err(ConsentResolveError::NotFound) => send_failure(
            stream,
            failure(404, INVALID_REQUEST, "unknown consent request"),
            &[],
        ),
    }
}

fn parse_consent_decision(value: &str) -> Option<FileConsentDecision> {
    match value {
        "allow_once" => Some(FileConsentDecision::AllowOnce),
        "allow_session" => Some(FileConsentDecision::AllowSession),
        "deny" => Some(FileConsentDecision::Deny),
        _ => None,
    }
}

fn consent_event_data(info: &PendingFileConsent) -> String {
    serde_json::to_string(info).unwrap_or_else(|_| String::from("{}"))
}

fn consent_notification(info: &PendingFileConsent) -> String {
    serde_json::json!({
        "jsonrpc": "2.0",
        "method": "notifications/consentRequest",
        "params": info,
    })
    .to_string()
}

fn handle_ws(mut stream: TcpStream, head: &ParsedHead, shared: &Arc<HttpShared>) {
    if head.method != "GET" {
        send_failure(
            &mut stream,
            failure(405, INVALID_REQUEST, "method not allowed"),
            &[("Allow", "GET")],
        );
        return;
    }
    if !require_authorized(&mut stream, &head.headers, shared) {
        return;
    }
    let accept = match ws_validate_handshake(&head.headers) {
        Ok(accept) => accept,
        Err(failure) => {
            if failure.status == 426 {
                send_failure(&mut stream, failure, &[("Sec-WebSocket-Version", "13")]);
            } else {
                send_failure(&mut stream, failure, &[]);
            }
            return;
        }
    };
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    if stream.write_all(response.as_bytes()).is_err() || stream.flush().is_err() {
        return;
    }
    if stream.set_read_timeout(Some(READ_POLL_TIMEOUT)).is_err() {
        return;
    }
    let (event_tx, event_rx) = mpsc::channel::<WorkerEvent>();
    let subscriber_id = shared.broadcast.subscribe(event_tx.clone());
    let mut connection = WsConnection::new(head.leftover.clone());
    loop {
        if shared.shutdown.load(Ordering::SeqCst) {
            let _ = send_ws_close(&mut stream, 1000, "");
            break;
        }
        if !flush_ws_events(&mut stream, &event_rx) {
            break;
        }
        match read_ws_read(
            &mut connection,
            &mut stream,
            shared.max_message_bytes,
            &shared.shutdown,
        ) {
            Ok(WsRead::Text(text)) => {
                if let Some(id) = cancellation_from_message(&text, &json_limits(shared)) {
                    shared.cancellations.cancel(id);
                } else if shared
                    .job_tx
                    .send(WorkerMessage::SseMessage {
                        message: text,
                        events: event_tx.clone(),
                    })
                    .is_err()
                {
                    break;
                }
            }
            Ok(WsRead::Close) => break,
            Ok(WsRead::Idle) => {}
            Err(WsError::Closed) => break,
            Err(WsError::Protocol(code, reason)) => {
                let _ = send_ws_close(&mut stream, code, reason);
                break;
            }
        }
    }
    shared.broadcast.unsubscribe(subscriber_id);
}

fn ws_validate_handshake(headers: &HashMap<String, Vec<String>>) -> Result<String, HttpFailure> {
    if !header_has_token(headers, "upgrade", "websocket")? {
        return Err(failure(
            400,
            INVALID_REQUEST,
            "Upgrade header must request websocket",
        ));
    }
    if !header_has_token(headers, "connection", "upgrade")? {
        return Err(failure(
            400,
            INVALID_REQUEST,
            "Connection header must include Upgrade",
        ));
    }
    let version = single_header(headers, "sec-websocket-version")?;
    if version.map(str::trim) != Some("13") {
        return Err(failure(
            426,
            INVALID_REQUEST,
            "unsupported Sec-WebSocket-Version",
        ));
    }
    let Some(key) = single_header(headers, "sec-websocket-key")? else {
        return Err(failure(
            400,
            INVALID_REQUEST,
            "missing Sec-WebSocket-Key header",
        ));
    };
    let key = key.trim();
    let decoded = BASE64
        .decode(key)
        .map_err(|_| failure(400, INVALID_REQUEST, "invalid Sec-WebSocket-Key header"))?;
    if decoded.len() != 16 {
        return Err(failure(
            400,
            INVALID_REQUEST,
            "invalid Sec-WebSocket-Key header",
        ));
    }
    Ok(ws_accept(key))
}

fn header_has_token(
    headers: &HashMap<String, Vec<String>>,
    name: &str,
    token: &str,
) -> Result<bool, HttpFailure> {
    let Some(values) = headers.get(name) else {
        return Ok(false);
    };
    Ok(values
        .iter()
        .flat_map(|value| value.split(','))
        .any(|part| part.trim().eq_ignore_ascii_case(token)))
}

fn ws_accept(key: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(key.as_bytes());
    hasher.update(WS_GUID.as_bytes());
    BASE64.encode(hasher.finalize())
}

struct WsConnection {
    buffer: Vec<u8>,
    fragment: Option<(u8, Vec<u8>)>,
}

impl WsConnection {
    fn new(leftover: Vec<u8>) -> Self {
        Self {
            buffer: leftover,
            fragment: None,
        }
    }
}

enum WsRead {
    Text(String),
    Close,
    Idle,
}

enum WsError {
    Closed,
    Protocol(u16, &'static str),
}

struct WsFrame {
    fin: bool,
    opcode: u8,
    payload: Vec<u8>,
}

fn parse_ws_frame(buffer: &mut Vec<u8>, max_bytes: usize) -> Result<Option<WsFrame>, WsError> {
    if buffer.len() < 2 {
        return Ok(None);
    }
    let first = buffer[0];
    let second = buffer[1];
    if first & 0x70 != 0 {
        return Err(WsError::Protocol(1002, "reserved bits set"));
    }
    let fin = first & 0x80 != 0;
    let opcode = first & 0x0f;
    if !matches!(
        opcode,
        WS_OPCODE_CONTINUATION
            | WS_OPCODE_TEXT
            | WS_OPCODE_BINARY
            | WS_OPCODE_CLOSE
            | WS_OPCODE_PING
            | WS_OPCODE_PONG
    ) {
        return Err(WsError::Protocol(1002, "unknown opcode"));
    }
    if second & 0x80 == 0 {
        return Err(WsError::Protocol(1002, "client frames must be masked"));
    }
    let length_code = second & 0x7f;
    let (header_len, payload_len): (usize, usize) = if length_code <= 125 {
        (6, usize::from(length_code))
    } else if length_code == 126 {
        if buffer.len() < 4 {
            return Ok(None);
        }
        let raw = u16::from_be_bytes([buffer[2], buffer[3]]);
        (8, usize::from(raw))
    } else {
        if buffer.len() < 10 {
            return Ok(None);
        }
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(&buffer[2..10]);
        let raw = u64::from_be_bytes(bytes);
        if raw & (1 << 63) != 0 {
            return Err(WsError::Protocol(1002, "invalid payload length"));
        }
        let Ok(length) = usize::try_from(raw) else {
            return Err(WsError::Protocol(1009, "message exceeds size limit"));
        };
        (14, length)
    };
    let control = opcode >= WS_OPCODE_CLOSE;
    if control {
        if !fin {
            return Err(WsError::Protocol(1002, "fragmented control frame"));
        }
        if payload_len > 125 {
            return Err(WsError::Protocol(1002, "control frame exceeds 125 bytes"));
        }
    } else if payload_len > max_bytes {
        return Err(WsError::Protocol(1009, "message exceeds size limit"));
    }
    let total = header_len
        .checked_add(payload_len)
        .ok_or(WsError::Protocol(1009, "message exceeds size limit"))?;
    if buffer.len() < total {
        return Ok(None);
    }
    let mask = [
        buffer[header_len - 4],
        buffer[header_len - 3],
        buffer[header_len - 2],
        buffer[header_len - 1],
    ];
    let mut payload = buffer[header_len..total].to_vec();
    for (index, byte) in payload.iter_mut().enumerate() {
        *byte ^= mask[index % 4];
    }
    buffer.drain(..total);
    Ok(Some(WsFrame {
        fin,
        opcode,
        payload,
    }))
}

fn read_ws_read(
    connection: &mut WsConnection,
    stream: &mut TcpStream,
    max_bytes: usize,
    shutdown: &AtomicBool,
) -> Result<WsRead, WsError> {
    loop {
        if shutdown.load(Ordering::SeqCst) {
            return Ok(WsRead::Idle);
        }
        if let Some(frame) = parse_ws_frame(&mut connection.buffer, max_bytes)? {
            match frame.opcode {
                WS_OPCODE_CLOSE => {
                    let _ = send_ws_close(stream, 1000, "");
                    return Ok(WsRead::Close);
                }
                WS_OPCODE_PING => {
                    write_ws_frame(stream, WS_OPCODE_PONG, &frame.payload)
                        .map_err(|_| WsError::Closed)?;
                    continue;
                }
                WS_OPCODE_PONG => continue,
                WS_OPCODE_TEXT => {
                    if connection.fragment.is_some() {
                        return Err(WsError::Protocol(
                            1002,
                            "data frame during fragmented message",
                        ));
                    }
                    if frame.fin {
                        let text = String::from_utf8(frame.payload)
                            .map_err(|_| WsError::Protocol(1007, "message is not valid UTF-8"))?;
                        return Ok(WsRead::Text(text));
                    }
                    connection.fragment = Some((WS_OPCODE_TEXT, frame.payload));
                }
                WS_OPCODE_BINARY => {
                    return Err(WsError::Protocol(1003, "binary messages are not supported"));
                }
                WS_OPCODE_CONTINUATION => {
                    let Some((start_opcode, mut payload)) = connection.fragment.take() else {
                        return Err(WsError::Protocol(1002, "unexpected continuation frame"));
                    };
                    if payload.len().saturating_add(frame.payload.len()) > max_bytes {
                        return Err(WsError::Protocol(1009, "message exceeds size limit"));
                    }
                    payload.extend_from_slice(&frame.payload);
                    if frame.fin {
                        let text = String::from_utf8(payload)
                            .map_err(|_| WsError::Protocol(1007, "message is not valid UTF-8"))?;
                        return Ok(WsRead::Text(text));
                    }
                    connection.fragment = Some((start_opcode, payload));
                }
                _ => {}
            }
            continue;
        }
        let mut chunk = [0u8; 4096];
        match stream.read(&mut chunk) {
            Ok(0) => return Err(WsError::Closed),
            Ok(count) => connection.buffer.extend_from_slice(&chunk[..count]),
            Err(error) if is_retryable_io(&error) => return Ok(WsRead::Idle),
            Err(_) => return Err(WsError::Closed),
        }
    }
}

fn flush_ws_events(stream: &mut TcpStream, receiver: &Receiver<WorkerEvent>) -> bool {
    loop {
        match receiver.try_recv() {
            Ok(WorkerEvent::Notification(text)) | Ok(WorkerEvent::Response(Some(text))) => {
                if write_ws_frame(stream, WS_OPCODE_TEXT, text.as_bytes()).is_err() {
                    return false;
                }
            }
            Ok(WorkerEvent::ConsentRequest(info)) => {
                let text = consent_notification(&info);
                if write_ws_frame(stream, WS_OPCODE_TEXT, text.as_bytes()).is_err() {
                    return false;
                }
            }
            Ok(WorkerEvent::Response(None)) => {}
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => return false,
        }
    }
}

fn write_ws_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let length = payload.len();
    let mut header = Vec::with_capacity(10);
    header.push(0x80 | opcode);
    if length <= 125 {
        header.push(u8::try_from(length).unwrap_or(0));
    } else if let Ok(medium) = u16::try_from(length) {
        header.push(126);
        header.extend_from_slice(&medium.to_be_bytes());
    } else {
        header.push(127);
        header.extend_from_slice(&u64::try_from(length).unwrap_or(u64::MAX).to_be_bytes());
    }
    stream.write_all(&header)?;
    stream.write_all(payload)?;
    stream.flush()
}

fn send_ws_close(stream: &mut TcpStream, code: u16, reason: &str) -> std::io::Result<()> {
    let mut payload = Vec::with_capacity(2 + reason.len());
    payload.extend_from_slice(&code.to_be_bytes());
    let reason_bytes = reason.as_bytes();
    payload.extend_from_slice(&reason_bytes[..reason_bytes.len().min(123)]);
    write_ws_frame(stream, WS_OPCODE_CLOSE, &payload)
}

fn remove_session(shared: &HttpShared, session_id: &str) {
    let mut sessions = shared
        .sessions
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    sessions.remove(session_id);
}

fn json_limits(shared: &HttpShared) -> JsonLimits {
    JsonLimits {
        max_message_bytes: shared.max_message_bytes,
        max_depth: shared.max_depth,
        ..JsonLimits::default()
    }
}

fn require_authorized(
    stream: &mut TcpStream,
    headers: &HashMap<String, Vec<String>>,
    shared: &HttpShared,
) -> bool {
    match is_authorized(headers, &shared.token) {
        Ok(true) => true,
        Ok(false) => {
            send_unauthorized(stream);
            false
        }
        Err(failure) => {
            send_failure(stream, failure, &[]);
            false
        }
    }
}

fn read_json_body(
    stream: &mut TcpStream,
    head: &ParsedHead,
    shared: &HttpShared,
    deadline: Instant,
) -> Result<String, BodyError> {
    match is_json_content_type(&head.headers) {
        Ok(true) => {}
        Ok(false) => {
            return Err(BodyError::Failure(failure(
                415,
                INVALID_REQUEST,
                "Content-Type must be application/json",
            )));
        }
        Err(failure) => return Err(BodyError::Failure(failure)),
    }
    if head.headers.contains_key("transfer-encoding") {
        return Err(BodyError::Failure(failure(
            400,
            INVALID_REQUEST,
            "Transfer-Encoding is not supported",
        )));
    }
    let length = match content_length(&head.headers) {
        Ok(Some(length)) => length,
        Ok(None) => {
            return Err(BodyError::Failure(failure(
                400,
                INVALID_REQUEST,
                "Content-Length header is required",
            )));
        }
        Err(failure) => return Err(BodyError::Failure(failure)),
    };
    if length > shared.max_message_bytes {
        return Err(BodyError::Failure(failure(
            413,
            PARSE_ERROR,
            format!(
                "message exceeds the {}-byte limit",
                shared.max_message_bytes
            ),
        )));
    }
    let body = match read_body(stream, &head.leftover, length, &shared.shutdown, deadline) {
        Ok(body) => body,
        Err(RequestError::Closed) => return Err(BodyError::Closed),
        Err(RequestError::Http(failure)) => return Err(BodyError::Failure(failure)),
    };
    String::from_utf8(body)
        .map_err(|_| BodyError::Failure(failure(400, PARSE_ERROR, "message is not valid UTF-8")))
}

fn wants_event_stream(headers: &HashMap<String, Vec<String>>) -> bool {
    headers.get("accept").is_some_and(|values| {
        values
            .iter()
            .any(|value| value.to_ascii_lowercase().contains("text/event-stream"))
    })
}

fn serve_post_event_stream(
    stream: &mut TcpStream,
    receiver: &Receiver<WorkerEvent>,
    deadline: Instant,
) {
    let response_head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
    if stream.write_all(response_head.as_bytes()).is_err() || stream.flush().is_err() {
        return;
    }
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match receiver.recv_timeout(remaining) {
            Ok(WorkerEvent::Notification(text)) => {
                if write_sse_event(stream, "message", &text).is_err() {
                    return;
                }
            }
            Ok(WorkerEvent::ConsentRequest(info)) => {
                if write_sse_event(stream, "consent-request", &consent_event_data(&info)).is_err() {
                    return;
                }
            }
            Ok(WorkerEvent::Response(Some(response))) => {
                let _ = write_sse_event(stream, "message", &response);
                return;
            }
            Ok(WorkerEvent::Response(None)) => return,
            Err(RecvTimeoutError::Timeout) => {
                let response = JsonRpcResponse::error(
                    RequestId::Null,
                    JsonRpcError::new(INVALID_REQUEST, "request timed out"),
                );
                let _ = write_sse_event(stream, "message", &serialize_response(&response));
                return;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn write_sse_event(stream: &mut TcpStream, event: &str, data: &str) -> std::io::Result<()> {
    let payload = format!("event: {event}\ndata: {data}\n\n");
    stream.write_all(payload.as_bytes())?;
    stream.flush()
}

fn query_param(query: Option<&str>, name: &str) -> Result<Option<String>, HttpFailure> {
    let Some(query) = query else {
        return Ok(None);
    };
    let mut found: Option<String> = None;
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if key == name {
            if found.is_some() {
                return Err(failure(
                    400,
                    INVALID_REQUEST,
                    format!("duplicate {name} query parameter"),
                ));
            }
            found = Some(value.to_owned());
        }
    }
    Ok(found)
}

enum WaitError {
    Timeout,
    Disconnected,
}

fn wait_for_response(
    receiver: &Receiver<WorkerEvent>,
    timeout: Duration,
) -> Result<Option<String>, WaitError> {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match receiver.recv_timeout(remaining) {
            Ok(WorkerEvent::Notification(_)) | Ok(WorkerEvent::ConsentRequest(_)) => {}
            Ok(WorkerEvent::Response(response)) => return Ok(response),
            Err(RecvTimeoutError::Timeout) => return Err(WaitError::Timeout),
            Err(RecvTimeoutError::Disconnected) => return Err(WaitError::Disconnected),
        }
    }
}

fn response_status(response: &str) -> u16 {
    let Ok(value) = serde_json::from_str::<Value>(response) else {
        return 200;
    };
    let Some(code) = value
        .get("error")
        .and_then(|error| error.get("code"))
        .and_then(Value::as_i64)
    else {
        return 200;
    };
    if code == PARSE_ERROR || code == INVALID_REQUEST {
        400
    } else {
        200
    }
}

fn send_unauthorized(stream: &mut TcpStream) {
    send_failure(
        stream,
        failure(401, UNAUTHORIZED, "missing or invalid bearer token"),
        &[("WWW-Authenticate", "Bearer")],
    );
}

fn send_failure(stream: &mut TcpStream, failure: HttpFailure, extra_headers: &[(&str, &str)]) {
    let status = failure.status;
    let body = failure.into_jsonrpc_body();
    send_json(stream, status, &body, extra_headers);
}

fn send_json(stream: &mut TcpStream, status: u16, body: &[u8], extra_headers: &[(&str, &str)]) {
    let _ = write_response(
        stream,
        status,
        reason_phrase(status),
        Some("application/json"),
        extra_headers,
        body,
    );
}

fn write_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: Option<&str>,
    extra_headers: &[(&str, &str)],
    body: &[u8],
) -> std::io::Result<()> {
    let mut response = format!("HTTP/1.1 {status} {reason}\r\n");
    if let Some(content_type) = content_type {
        response.push_str(&format!("Content-Type: {content_type}\r\n"));
    }
    response.push_str(&format!("Content-Length: {}\r\n", body.len()));
    response.push_str("Connection: close\r\n");
    for (name, value) in extra_headers {
        response.push_str(&format!("{name}: {value}\r\n"));
    }
    response.push_str("\r\n");
    stream.write_all(response.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()
}

const fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        426 => "Upgrade Required",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

fn read_head(
    stream: &mut TcpStream,
    shutdown: &AtomicBool,
    deadline: Instant,
) -> Result<ParsedHead, RequestError> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        if let Some(index) = find_header_end(&buffer) {
            if index > MAX_HEADER_BYTES {
                return Err(RequestError::bad_request(
                    "request headers exceed the size limit",
                ));
            }
            let leftover = buffer[index + 4..].to_vec();
            return parse_head(&buffer[..index], leftover);
        }
        if buffer.len() > MAX_HEADER_BYTES {
            return Err(RequestError::bad_request(
                "request headers exceed the size limit",
            ));
        }
        if shutdown.load(Ordering::SeqCst) {
            return Err(RequestError::Closed);
        }
        if Instant::now() >= deadline {
            return Err(RequestError::Http(failure(
                408,
                INVALID_REQUEST,
                "request timed out",
            )));
        }
        match stream.read(&mut chunk) {
            Ok(0) => {
                return Err(RequestError::bad_request("incomplete HTTP request"));
            }
            Ok(count) => buffer.extend_from_slice(&chunk[..count]),
            Err(error) if is_retryable_io(&error) => {}
            Err(_) => return Err(RequestError::Closed),
        }
    }
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

fn parse_head(bytes: &[u8], leftover: Vec<u8>) -> Result<ParsedHead, RequestError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| RequestError::bad_request("request headers are not valid UTF-8"))?;
    let mut lines = text.split("\r\n");
    let request_line = lines
        .next()
        .ok_or_else(|| RequestError::bad_request("missing HTTP request line"))?;
    let Some((method, rest)) = request_line.split_once(' ') else {
        return Err(RequestError::bad_request("invalid HTTP request line"));
    };
    let Some((target, version)) = rest.split_once(' ') else {
        return Err(RequestError::bad_request("invalid HTTP request line"));
    };
    if method.is_empty()
        || target.is_empty()
        || version.contains(' ')
        || !method.bytes().all(|byte| byte.is_ascii_uppercase())
    {
        return Err(RequestError::bad_request("invalid HTTP request line"));
    }
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(RequestError::bad_request("unsupported HTTP version"));
    }
    if !target.starts_with('/') {
        return Err(RequestError::bad_request("invalid request target"));
    }
    let (path_part, query) = match target.split_once('?') {
        Some((path, query)) => (path, Some(query.to_owned())),
        None => (target, None),
    };
    let mut headers: HashMap<String, Vec<String>> = HashMap::new();
    let mut count = 0usize;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            return Err(RequestError::bad_request(
                "obsolete header folding is not supported",
            ));
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(RequestError::bad_request("invalid HTTP header"));
        };
        if name.is_empty() || !name.bytes().all(is_header_name_byte) {
            return Err(RequestError::bad_request("invalid HTTP header name"));
        }
        count = count.saturating_add(1);
        if count > MAX_HEADER_COUNT {
            return Err(RequestError::bad_request("too many HTTP headers"));
        }
        headers
            .entry(name.to_ascii_lowercase())
            .or_default()
            .push(value.trim().to_owned());
    }
    Ok(ParsedHead {
        method: method.to_owned(),
        path: path_part.to_owned(),
        query,
        headers,
        leftover,
    })
}

fn is_header_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

fn read_body(
    stream: &mut TcpStream,
    leftover: &[u8],
    length: usize,
    shutdown: &AtomicBool,
    deadline: Instant,
) -> Result<Vec<u8>, RequestError> {
    let mut body = leftover.to_vec();
    if body.len() > length {
        body.truncate(length);
    }
    let mut chunk = [0u8; 4096];
    while body.len() < length {
        if shutdown.load(Ordering::SeqCst) {
            return Err(RequestError::Closed);
        }
        if Instant::now() >= deadline {
            return Err(RequestError::Http(failure(
                408,
                INVALID_REQUEST,
                "request timed out",
            )));
        }
        let remaining = length - body.len();
        let read_len = remaining.min(chunk.len());
        match stream.read(&mut chunk[..read_len]) {
            Ok(0) => {
                return Err(RequestError::bad_request("incomplete request body"));
            }
            Ok(count) => body.extend_from_slice(&chunk[..count]),
            Err(error) if is_retryable_io(&error) => {}
            Err(_) => return Err(RequestError::Closed),
        }
    }
    Ok(body)
}

fn is_retryable_io(error: &IoError) -> bool {
    matches!(
        error.kind(),
        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
    )
}

fn single_header<'a>(
    headers: &'a HashMap<String, Vec<String>>,
    name: &str,
) -> Result<Option<&'a str>, HttpFailure> {
    match headers.get(name).map(Vec::as_slice) {
        None => Ok(None),
        Some([value]) => Ok(Some(value.as_str())),
        Some(_) => Err(failure(
            400,
            INVALID_REQUEST,
            format!("duplicate {name} header"),
        )),
    }
}

fn is_authorized(headers: &HashMap<String, Vec<String>>, token: &str) -> Result<bool, HttpFailure> {
    let Some(value) = single_header(headers, "authorization")? else {
        return Ok(false);
    };
    let Some((scheme, credential)) = value.split_once(' ') else {
        return Ok(false);
    };
    if !scheme.eq_ignore_ascii_case("bearer") {
        return Ok(false);
    }
    Ok(constant_time_eq(
        credential.trim().as_bytes(),
        token.as_bytes(),
    ))
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (left, right) in left.iter().zip(right) {
        difference |= left ^ right;
    }
    difference == 0
}

fn is_json_content_type(headers: &HashMap<String, Vec<String>>) -> Result<bool, HttpFailure> {
    let Some(value) = single_header(headers, "content-type")? else {
        return Ok(false);
    };
    let media_type = value.split(';').next().unwrap_or(value).trim();
    Ok(media_type.eq_ignore_ascii_case("application/json"))
}

fn content_length(headers: &HashMap<String, Vec<String>>) -> Result<Option<usize>, HttpFailure> {
    let Some(values) = headers.get("content-length") else {
        return Ok(None);
    };
    let mut parsed: Option<usize> = None;
    for value in values {
        let trimmed = value.trim();
        if trimmed.is_empty() || !trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(failure(400, INVALID_REQUEST, "invalid Content-Length"));
        }
        let Ok(length) = trimmed.parse::<usize>() else {
            return Err(failure(
                413,
                PARSE_ERROR,
                "Content-Length exceeds the size limit",
            ));
        };
        if let Some(previous) = parsed {
            if previous != length {
                return Err(failure(
                    400,
                    INVALID_REQUEST,
                    "conflicting Content-Length headers",
                ));
            }
        } else {
            parsed = Some(length);
        }
    }
    Ok(parsed)
}
