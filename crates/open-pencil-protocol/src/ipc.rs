//! Loopback TCP transport for app-to-CLI IPC.
//!
//! The server binds `127.0.0.1` on an ephemeral port, writes a private discovery file with the
//! endpoint and authentication token, and exchanges newline-delimited JSON messages. Requests are
//! wrapped in an envelope carrying the optional token; responses are plain [`IpcResponse`] values.
//! `Ping` is answered by the transport itself and needs no token; every other request requires the
//! token.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{BufReader, ErrorKind, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::framing::{
    DEFAULT_MAX_MESSAGE_BYTES, FramingError, read_ndjson_line, write_ndjson_line,
};
use crate::jsonrpc::{
    INTERNAL_ERROR, INVALID_REQUEST, JsonLimits, PARSE_ERROR, UNAUTHORIZED, parse_json_bounded,
};
use crate::{IpcRequest, IpcResponse, PROTOCOL_VERSION};

/// Environment variable with the IPC server address for clients.
pub const IPC_ADDR_ENV: &str = "OPEN_PENCIL_IPC_ADDR";
/// Environment variable with the IPC authentication token for clients.
pub const IPC_TOKEN_ENV: &str = "OPEN_PENCIL_IPC_TOKEN";
/// Environment variable overriding the discovery file path.
pub const IPC_DISCOVERY_PATH_ENV: &str = "OPEN_PENCIL_IPC_DISCOVERY";
/// Default discovery file name written under the system temporary directory.
pub const IPC_DISCOVERY_FILE_NAME: &str = "open-pencil-ipc.json";

const MAX_DISCOVERY_BYTES: usize = 16 * 1024;
const TOKEN_BYTES: usize = 32;
const ACCEPT_POLL_INTERVAL: Duration = Duration::from_millis(5);
const SERVER_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_WRITE_TIMEOUT: Duration = Duration::from_secs(5);

/// Returns the discovery file path, honouring [`IPC_DISCOVERY_PATH_ENV`].
#[must_use]
pub fn default_discovery_path() -> PathBuf {
    match std::env::var_os(IPC_DISCOVERY_PATH_ENV) {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => std::env::temp_dir().join(IPC_DISCOVERY_FILE_NAME),
    }
}

/// Discovery file contents written by [`IpcServer`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcDiscovery {
    /// Bound loopback address of the IPC server.
    pub address: SocketAddr,
    /// Authentication token required by non-`Ping` requests.
    pub token: String,
    /// Protocol version the server speaks.
    #[serde(default = "protocol_version_default")]
    pub protocol_version: u32,
}

const fn protocol_version_default() -> u32 {
    PROTOCOL_VERSION
}

impl IpcDiscovery {
    /// Loads a discovery file, returning `None` when the file does not exist.
    pub fn load(path: &Path) -> Result<Option<Self>, IpcError> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(IpcError::Discovery(format!(
                    "cannot read {}: {error}",
                    path.display()
                )));
            }
        };
        if bytes.len() > MAX_DISCOVERY_BYTES {
            return Err(IpcError::Discovery(format!(
                "{} exceeds the {MAX_DISCOVERY_BYTES}-byte discovery limit",
                path.display()
            )));
        }
        let text = String::from_utf8(bytes)
            .map_err(|_| IpcError::Discovery(format!("{} is not valid UTF-8", path.display())))?;
        let discovery: Self = serde_json::from_str(&text).map_err(|error| {
            IpcError::Discovery(format!(
                "invalid discovery file {}: {error}",
                path.display()
            ))
        })?;
        Ok(Some(discovery))
    }

    /// Loads the default discovery file, returning `None` when it does not exist.
    pub fn read_default() -> Result<Option<Self>, IpcError> {
        Self::load(&default_discovery_path())
    }
}

/// Failures while configuring, running, or talking to the IPC transport.
#[derive(Debug, Error)]
pub enum IpcError {
    /// Invalid transport configuration or input.
    #[error("IPC configuration error: {0}")]
    Config(String),
    /// Connecting to the remote endpoint failed.
    #[error("cannot connect to IPC server: {0}")]
    Connect(String),
    /// Discovery file could not be read or parsed.
    #[error("IPC discovery error: {0}")]
    Discovery(String),
    /// Stream input/output failed.
    #[error("IPC i/o error: {0}")]
    Io(String),
    /// Peer sent a malformed or unexpected message.
    #[error("IPC protocol error: {0}")]
    Protocol(String),
    /// Peer sent JSON that could not be decoded.
    #[error("invalid JSON message: {0}")]
    Json(String),
    /// The request did not finish within the configured timeout.
    #[error("IPC request timed out")]
    Timeout,
    /// Authentication token was missing or wrong.
    #[error("IPC authentication failed")]
    Unauthorized,
    /// Newline-delimited framing failed.
    #[error(transparent)]
    Framing(#[from] FramingError),
}

impl IpcError {
    /// JSON-RPC-style error code associated with this failure.
    #[must_use]
    pub const fn code(&self) -> i64 {
        match self {
            Self::Unauthorized => UNAUTHORIZED,
            Self::Json(_) => PARSE_ERROR,
            Self::Framing(FramingError::TooLarge { .. } | FramingError::InvalidUtf8) => PARSE_ERROR,
            Self::Framing(FramingError::Serialize(_)) => INTERNAL_ERROR,
            Self::Config(_) | Self::Discovery(_) | Self::Protocol(_) => INVALID_REQUEST,
            Self::Connect(_) | Self::Io(_) | Self::Timeout | Self::Framing(FramingError::Io(_)) => {
                INVALID_REQUEST
            }
        }
    }
}

/// Server-side request handler invoked for every authenticated non-`Ping` request.
pub trait IpcHandler: Send + Sync {
    /// Produces the response for one request.
    fn handle(&self, request: IpcRequest) -> IpcResponse;
}

impl<F> IpcHandler for F
where
    F: Fn(IpcRequest) -> IpcResponse + Send + Sync,
{
    fn handle(&self, request: IpcRequest) -> IpcResponse {
        self(request)
    }
}

impl<T: IpcHandler + ?Sized> IpcHandler for Arc<T> {
    fn handle(&self, request: IpcRequest) -> IpcResponse {
        (**self).handle(request)
    }
}

/// Configuration for [`IpcServer`].
#[derive(Debug, Clone)]
pub struct IpcServerConfig {
    /// Address to bind; must be loopback.
    pub address: SocketAddr,
    /// Maximum accepted NDJSON request size in bytes.
    pub max_message_bytes: usize,
    /// Discovery file path; `None` disables discovery file creation.
    pub discovery_path: Option<PathBuf>,
}

impl Default for IpcServerConfig {
    fn default() -> Self {
        Self {
            address: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            max_message_bytes: DEFAULT_MAX_MESSAGE_BYTES,
            discovery_path: Some(default_discovery_path()),
        }
    }
}

impl IpcServerConfig {
    /// Creates the default server configuration.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the bind address.
    #[must_use]
    pub fn with_address(mut self, address: SocketAddr) -> Self {
        self.address = address;
        self
    }

    /// Sets the maximum accepted message size in bytes.
    #[must_use]
    pub fn with_max_message_bytes(mut self, max_message_bytes: usize) -> Self {
        self.max_message_bytes = max_message_bytes;
        self
    }

    /// Sets the discovery file path.
    #[must_use]
    pub fn with_discovery_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.discovery_path = Some(path.into());
        self
    }

    /// Disables the discovery file.
    #[must_use]
    pub fn without_discovery(mut self) -> Self {
        self.discovery_path = None;
        self
    }
}

/// Configuration for [`IpcClient`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpcClientConfig {
    /// Timeout for establishing a TCP connection.
    pub connect_timeout: Duration,
    /// Timeout for reading one response line.
    pub read_timeout: Duration,
    /// Timeout for writing one request line.
    pub write_timeout: Duration,
    /// Maximum accepted response size in bytes.
    pub max_message_bytes: usize,
}

impl Default for IpcClientConfig {
    fn default() -> Self {
        Self {
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            read_timeout: DEFAULT_READ_TIMEOUT,
            write_timeout: DEFAULT_WRITE_TIMEOUT,
            max_message_bytes: DEFAULT_MAX_MESSAGE_BYTES,
        }
    }
}

#[derive(Debug, Deserialize)]
struct WireRequest {
    #[serde(default)]
    token: Option<String>,
    request: IpcRequest,
}

#[derive(Debug, Serialize)]
struct WireRequestRef<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    token: Option<&'a str>,
    request: &'a IpcRequest,
}

struct ServerShared {
    handler: Arc<dyn IpcHandler>,
    token: String,
    max_message_bytes: usize,
    shutdown: AtomicBool,
}

struct ConnectionRegistry {
    connections: Mutex<HashMap<u64, TcpStream>>,
    workers: Mutex<Vec<JoinHandle<()>>>,
    next_id: AtomicU64,
}

impl ConnectionRegistry {
    fn new() -> Self {
        Self {
            connections: Mutex::new(HashMap::new()),
            workers: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
        }
    }
}

/// Loopback TCP IPC server.
pub struct IpcServer {
    address: SocketAddr,
    token: String,
    discovery_path: Option<PathBuf>,
    shared: Arc<ServerShared>,
    registry: Arc<ConnectionRegistry>,
    listener_thread: Option<JoinHandle<()>>,
}

impl IpcServer {
    /// Binds the default loopback endpoint using the default configuration.
    pub fn bind<H>(handler: H) -> Result<Self, IpcError>
    where
        H: IpcHandler + 'static,
    {
        Self::bind_with(IpcServerConfig::default(), handler)
    }

    /// Binds the endpoint described by `config`.
    pub fn bind_with<H>(config: IpcServerConfig, handler: H) -> Result<Self, IpcError>
    where
        H: IpcHandler + 'static,
    {
        if !config.address.ip().is_loopback() {
            return Err(IpcError::Config(format!(
                "IPC server address must be loopback: {}",
                config.address
            )));
        }
        if config.max_message_bytes == 0 {
            return Err(IpcError::Config(String::from(
                "max_message_bytes must be greater than zero",
            )));
        }
        let listener = TcpListener::bind(config.address)
            .map_err(|error| IpcError::Io(format!("cannot bind {}: {error}", config.address)))?;
        let address = listener
            .local_addr()
            .map_err(|error| IpcError::Io(format!("cannot read listener address: {error}")))?;
        listener
            .set_nonblocking(true)
            .map_err(|error| IpcError::Io(format!("cannot configure IPC listener: {error}")))?;
        let token = generate_token()?;
        if let Some(path) = &config.discovery_path {
            let discovery = IpcDiscovery {
                address,
                token: token.clone(),
                protocol_version: PROTOCOL_VERSION,
            };
            write_discovery(path, &discovery)?;
        }
        let shared = Arc::new(ServerShared {
            handler: Arc::new(handler),
            token: token.clone(),
            max_message_bytes: config.max_message_bytes,
            shutdown: AtomicBool::new(false),
        });
        let registry = Arc::new(ConnectionRegistry::new());
        let listener_shared = shared.clone();
        let listener_registry = registry.clone();
        let listener_thread = match thread::Builder::new()
            .name(String::from("open-pencil-ipc-listener"))
            .spawn(move || {
                accept_loop(&listener, &listener_shared, &listener_registry);
            }) {
            Ok(handle) => handle,
            Err(error) => {
                if let Some(path) = &config.discovery_path {
                    remove_discovery_if_owned(path, address, &token);
                }
                return Err(IpcError::Io(format!(
                    "cannot start IPC listener thread: {error}"
                )));
            }
        };
        Ok(Self {
            address,
            token,
            discovery_path: config.discovery_path,
            shared,
            registry,
            listener_thread: Some(listener_thread),
        })
    }

    /// Returns the bound loopback address.
    #[must_use]
    pub const fn address(&self) -> SocketAddr {
        self.address
    }

    /// Returns the authentication token required by non-`Ping` requests.
    #[must_use]
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Returns the discovery file path, when discovery is enabled.
    #[must_use]
    pub fn discovery_path(&self) -> Option<&Path> {
        self.discovery_path.as_deref()
    }

    /// Stops the listener, closes active connections, and removes its discovery file.
    pub fn shutdown(&mut self) {
        self.shared.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.listener_thread.take() {
            let _ = handle.join();
        }
        let streams: Vec<TcpStream> = {
            let mut connections = self
                .registry
                .connections
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            connections.drain().map(|(_, stream)| stream).collect()
        };
        for stream in streams {
            let _ = stream.shutdown(Shutdown::Both);
        }
        let handles: Vec<JoinHandle<()>> = {
            let mut workers = self
                .registry
                .workers
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            std::mem::take(&mut *workers)
        };
        for handle in handles {
            let _ = handle.join();
        }
        if let Some(path) = &self.discovery_path {
            remove_discovery_if_owned(path, self.address, &self.token);
        }
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Loopback TCP IPC client.
pub struct IpcClient {
    reader: BufReader<TcpStream>,
    token: Option<String>,
    max_message_bytes: usize,
}

impl IpcClient {
    /// Connects to an IPC server with default timeouts.
    pub fn connect<A: ToSocketAddrs>(address: A, token: Option<&str>) -> Result<Self, IpcError> {
        Self::connect_with_config(address, token, IpcClientConfig::default())
    }

    /// Connects to an IPC server with explicit timeouts and message limits.
    pub fn connect_with_config<A: ToSocketAddrs>(
        address: A,
        token: Option<&str>,
        config: IpcClientConfig,
    ) -> Result<Self, IpcError> {
        if config.max_message_bytes == 0 {
            return Err(IpcError::Config(String::from(
                "max_message_bytes must be greater than zero",
            )));
        }
        let addresses = address
            .to_socket_addrs()
            .map_err(|error| IpcError::Connect(error.to_string()))?
            .collect::<Vec<_>>();
        if addresses.is_empty() {
            return Err(IpcError::Connect(String::from(
                "address resolved to no endpoints",
            )));
        }
        let mut last_error = None;
        let mut stream = None;
        for candidate in addresses {
            match TcpStream::connect_timeout(&candidate, config.connect_timeout) {
                Ok(connected) => {
                    stream = Some(connected);
                    break;
                }
                Err(error) => last_error = Some(error),
            }
        }
        let stream = match stream {
            Some(stream) => stream,
            None => {
                let message = last_error.map_or_else(
                    || String::from("connection failed"),
                    |error| error.to_string(),
                );
                return Err(IpcError::Connect(message));
            }
        };
        stream
            .set_read_timeout(Some(config.read_timeout))
            .map_err(|error| IpcError::Io(format!("cannot set read timeout: {error}")))?;
        stream
            .set_write_timeout(Some(config.write_timeout))
            .map_err(|error| IpcError::Io(format!("cannot set write timeout: {error}")))?;
        Ok(Self {
            reader: BufReader::new(stream),
            token: token.filter(|value| !value.is_empty()).map(str::to_owned),
            max_message_bytes: config.max_message_bytes,
        })
    }

    /// Sends one request and waits for its response.
    pub fn send(&mut self, request: &IpcRequest) -> Result<IpcResponse, IpcError> {
        let wire = WireRequestRef {
            token: self.token.as_deref(),
            request,
        };
        write_ndjson_line(self.reader.get_mut(), &wire).map_err(map_framing)?;
        let line = read_ndjson_line(&mut self.reader, self.max_message_bytes)
            .map_err(map_framing)?
            .ok_or_else(|| IpcError::Io(String::from("connection closed before response")))?;
        serde_json::from_str(&line).map_err(|error| IpcError::Json(error.to_string()))
    }
}

fn map_framing(error: FramingError) -> IpcError {
    match error {
        FramingError::Io(message)
            if message.contains("timed out")
                || message.contains("WouldBlock")
                || message.contains("Resource temporarily unavailable") =>
        {
            IpcError::Timeout
        }
        other => IpcError::from(other),
    }
}

fn generate_token() -> Result<String, IpcError> {
    let mut bytes = [0u8; TOKEN_BYTES];
    getrandom::fill(&mut bytes)
        .map_err(|error| IpcError::Config(format!("cannot generate IPC token: {error}")))?;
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

fn write_discovery(path: &Path, discovery: &IpcDiscovery) -> Result<(), IpcError> {
    let mut text = serde_json::to_string(discovery)
        .map_err(|error| IpcError::Discovery(format!("cannot serialize discovery: {error}")))?;
    text.push('\n');
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|error| {
        IpcError::Discovery(format!(
            "cannot open discovery file {}: {error}",
            path.display()
        ))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let permissions = std::fs::Permissions::from_mode(0o600);
        file.set_permissions(permissions).map_err(|error| {
            IpcError::Discovery(format!(
                "cannot set permissions on {}: {error}",
                path.display()
            ))
        })?;
    }
    file.write_all(text.as_bytes()).map_err(|error| {
        IpcError::Discovery(format!(
            "cannot write discovery file {}: {error}",
            path.display()
        ))
    })?;
    file.flush().map_err(|error| {
        IpcError::Discovery(format!(
            "cannot flush discovery file {}: {error}",
            path.display()
        ))
    })
}

fn remove_discovery_if_owned(path: &Path, address: SocketAddr, token: &str) {
    let Ok(Some(discovery)) = IpcDiscovery::load(path) else {
        return;
    };
    if discovery.address == address && discovery.token == token {
        let _ = std::fs::remove_file(path);
    }
}

fn accept_loop(
    listener: &TcpListener,
    shared: &Arc<ServerShared>,
    registry: &Arc<ConnectionRegistry>,
) {
    while !shared.shutdown.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                if shared.shutdown.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(clone) = stream.try_clone() else {
                    continue;
                };
                let id = registry.next_id.fetch_add(1, Ordering::Relaxed);
                {
                    let mut connections = registry
                        .connections
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    connections.insert(id, clone);
                }
                let connection_shared = shared.clone();
                let connection_registry = registry.clone();
                let spawned = thread::Builder::new()
                    .name(String::from("open-pencil-ipc-connection"))
                    .spawn(move || {
                        handle_connection(stream, &connection_shared);
                        let mut connections = connection_registry
                            .connections
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        connections.remove(&id);
                    });
                match spawned {
                    Ok(handle) => {
                        let mut workers = registry
                            .workers
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        workers.retain(|worker| !worker.is_finished());
                        workers.push(handle);
                    }
                    Err(_) => {
                        let mut connections = registry
                            .connections
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        connections.remove(&id);
                    }
                }
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                thread::sleep(ACCEPT_POLL_INTERVAL);
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => {
                if shared.shutdown.load(Ordering::SeqCst) {
                    break;
                }
                thread::sleep(ACCEPT_POLL_INTERVAL);
            }
        }
    }
}

fn handle_connection(stream: TcpStream, shared: &ServerShared) {
    let _ = stream.set_write_timeout(Some(SERVER_WRITE_TIMEOUT));
    let mut reader = BufReader::new(stream);
    let limits = JsonLimits {
        max_message_bytes: shared.max_message_bytes,
        ..JsonLimits::default()
    };
    loop {
        if shared.shutdown.load(Ordering::SeqCst) {
            break;
        }
        let line = match read_ndjson_line(&mut reader, shared.max_message_bytes) {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(FramingError::TooLarge { limit }) => {
                let response = IpcResponse::Error {
                    code: PARSE_ERROR,
                    message: format!("message exceeds the {limit}-byte limit"),
                };
                let _ = write_ndjson_line(reader.get_mut(), &response);
                break;
            }
            Err(FramingError::InvalidUtf8) => {
                let response = IpcResponse::Error {
                    code: PARSE_ERROR,
                    message: String::from("message is not valid UTF-8"),
                };
                let _ = write_ndjson_line(reader.get_mut(), &response);
                break;
            }
            Err(FramingError::Serialize(_) | FramingError::Io(_)) => break,
        };
        if line.is_empty() {
            continue;
        }
        let response = process_line(&line, shared, &limits);
        if write_ndjson_line(reader.get_mut(), &response).is_err() {
            break;
        }
    }
}

fn process_line(line: &str, shared: &ServerShared, limits: &JsonLimits) -> IpcResponse {
    let value = match parse_json_bounded(line, limits) {
        Ok(value) => value,
        Err(error) => {
            return IpcResponse::Error {
                code: error.code,
                message: error.message,
            };
        }
    };
    let wire: WireRequest = match serde_json::from_value::<WireRequest>(value) {
        Ok(wire) => wire,
        Err(error) => {
            return IpcResponse::Error {
                code: INVALID_REQUEST,
                message: format!("invalid IPC request: {error}"),
            };
        }
    };
    if !matches!(wire.request, IpcRequest::Ping) {
        let authorized = wire
            .token
            .as_deref()
            .is_some_and(|token| constant_time_eq(token.as_bytes(), shared.token.as_bytes()));
        if !authorized {
            return IpcResponse::Error {
                code: UNAUTHORIZED,
                message: String::from("unauthorized: missing or invalid IPC token"),
            };
        }
    }
    match wire.request {
        IpcRequest::Ping => IpcResponse::Pong {
            protocol_version: PROTOCOL_VERSION,
        },
        request => shared.handler.handle(request),
    }
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (left_byte, right_byte) in left.iter().zip(right) {
        difference |= left_byte ^ right_byte;
    }
    difference == 0
}
