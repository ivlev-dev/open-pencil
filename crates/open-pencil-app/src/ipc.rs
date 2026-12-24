//! App-side IPC server: background listener that forwards requests to the UI thread.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use open_pencil_protocol::{
    INTERNAL_ERROR, IpcError, IpcHandler, IpcRequest, IpcResponse, IpcServer, IpcServerConfig,
};

/// Environment variable that disables the app IPC server when set to `0`.
pub const IPC_DISABLE_ENV: &str = "OPEN_PENCIL_IPC";
/// Default maximum wait for the UI thread to answer one IPC request.
pub const IPC_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// One request queued for the UI thread with its response channel.
pub struct IpcJob {
    /// Incoming authenticated request.
    pub request: IpcRequest,
    /// Channel used to deliver the response.
    pub reply: SyncSender<IpcResponse>,
}

/// Running IPC server bound to the UI request queue.
pub struct IpcService {
    jobs_tx: Sender<IpcJob>,
    jobs_rx: Mutex<Receiver<IpcJob>>,
    timeout: Duration,
    server: Mutex<Option<IpcServer>>,
    address: SocketAddr,
    discovery_path: Option<PathBuf>,
}

impl IpcService {
    /// Binds the IPC server and starts its listener thread.
    pub fn start(config: IpcServerConfig, timeout: Duration) -> Result<Arc<Self>, IpcError> {
        let (jobs_tx, jobs_rx) = mpsc::channel::<IpcJob>();
        let handler = IpcDispatcher {
            jobs_tx: jobs_tx.clone(),
            timeout,
        };
        let discovery_path = config.discovery_path.clone();
        let server = IpcServer::bind_with(config, handler)?;
        let address = server.address();
        Ok(Arc::new(Self {
            jobs_tx,
            jobs_rx: Mutex::new(jobs_rx),
            timeout,
            server: Mutex::new(Some(server)),
            address,
            discovery_path,
        }))
    }

    /// Starts the default server unless [`IPC_DISABLE_ENV`] disables it.
    pub fn start_default() -> Result<Option<Arc<Self>>, IpcError> {
        if !ipc_enabled() {
            return Ok(None);
        }
        Self::start(IpcServerConfig::default(), IPC_REQUEST_TIMEOUT).map(Some)
    }

    /// Returns the bound loopback address.
    #[must_use]
    pub const fn address(&self) -> SocketAddr {
        self.address
    }

    /// Returns the discovery file path, when enabled.
    #[must_use]
    pub fn discovery_path(&self) -> Option<&Path> {
        self.discovery_path.as_deref()
    }

    /// Queues a request for the UI thread and waits for its response.
    #[must_use]
    pub fn request(&self, request: IpcRequest) -> IpcResponse {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        if self
            .jobs_tx
            .send(IpcJob {
                request,
                reply: reply_tx,
            })
            .is_err()
        {
            return IpcResponse::Error {
                code: INTERNAL_ERROR,
                message: String::from("IPC server is shutting down"),
            };
        }
        match reply_rx.recv_timeout(self.timeout) {
            Ok(response) => response,
            Err(_) => IpcResponse::Error {
                code: INTERNAL_ERROR,
                message: String::from("the app did not answer the IPC request"),
            },
        }
    }

    /// Pops the next pending job without blocking.
    pub fn next_job(&self) -> Option<IpcJob> {
        let receiver = self.jobs_rx.lock().unwrap_or_else(PoisonError::into_inner);
        receiver.try_recv().ok()
    }

    /// Stops the listener and removes the discovery file.
    pub fn shutdown(&self) {
        let server = self
            .server
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(mut server) = server {
            server.shutdown();
        }
    }
}

impl Drop for IpcService {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Whether the IPC server should start under the current environment.
#[must_use]
pub fn ipc_enabled() -> bool {
    std::env::var_os(IPC_DISABLE_ENV).is_none_or(|value| value != "0")
}

struct IpcDispatcher {
    jobs_tx: Sender<IpcJob>,
    timeout: Duration,
}

impl IpcHandler for IpcDispatcher {
    fn handle(&self, request: IpcRequest) -> IpcResponse {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        if self
            .jobs_tx
            .send(IpcJob {
                request,
                reply: reply_tx,
            })
            .is_err()
        {
            return IpcResponse::Error {
                code: INTERNAL_ERROR,
                message: String::from("IPC server is shutting down"),
            };
        }
        match reply_rx.recv_timeout(self.timeout) {
            Ok(response) => response,
            Err(_) => IpcResponse::Error {
                code: INTERNAL_ERROR,
                message: String::from("the app did not answer the IPC request"),
            },
        }
    }
}
