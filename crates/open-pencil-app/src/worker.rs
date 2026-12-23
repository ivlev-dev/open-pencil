//! Background store worker: owns the [`LibraryCore`] and its redb catalog off the UI thread.
//!
//! The UI thread sends [`Command`]s through a channel and polls [`BackendEvent`]s with
//! `try_recv` from a Slint timer, so slow disk I/O never blocks the event loop.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, SendError, Sender};
use std::thread;

use open_pencil_graph::Document;
use open_pencil_store::DesignId;

use crate::core::{Command, LibraryCore};
use crate::error::AppError;
use crate::model::LibrarySnapshot;

/// Event sent from the store worker back to the UI controller.
#[derive(Debug, Clone)]
pub enum BackendEvent {
    /// Initial snapshot after opening and recovering the store.
    Loaded {
        /// Current presentation snapshot.
        snapshot: LibrarySnapshot,
        /// Number of recovery actions performed while opening.
        recovery_events: usize,
    },
    /// New snapshot after a successful command.
    Updated {
        /// Current presentation snapshot.
        snapshot: LibrarySnapshot,
    },
    /// Document bytes were loaded and parsed after opening a design.
    DocumentLoaded {
        /// Design whose document was requested.
        design_id: DesignId,
        /// Whether the design has never been saved before.
        is_new: bool,
        /// Parsed document, or a user-facing load/parse error.
        result: Result<Document, String>,
    },
    /// A queued document save completed and the editor can clear its dirty flag.
    DocumentSaved {
        /// Design that was saved.
        design_id: DesignId,
    },
    /// A command or startup failed; the previous snapshot stays valid.
    Failed {
        /// User-facing error message.
        message: String,
    },
}

/// Handle to the background store thread.
pub struct StoreWorker {
    commands: Sender<Command>,
    events: Receiver<BackendEvent>,
}

impl StoreWorker {
    /// Spawns the worker thread, opening the store at `data_dir` in the background.
    pub fn spawn(data_dir: Result<PathBuf, AppError>) -> Self {
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let failure_tx = event_tx.clone();
        let spawned = thread::Builder::new()
            .name("open-pencil-store".to_owned())
            .spawn(move || worker_main(data_dir, &command_rx, &event_tx));
        if let Err(error) = spawned {
            ignore_send(failure_tx.send(BackendEvent::Failed {
                message: format!("Could not start the library worker: {error}"),
            }));
        }
        Self {
            commands: command_tx,
            events: event_rx,
        }
    }

    /// Queues a command for the worker thread.
    pub fn send(&self, command: Command) -> Result<(), AppError> {
        self.commands
            .send(command)
            .map_err(|_| AppError::Unavailable("The library worker is not running.".to_owned()))
    }

    /// Returns the next pending event without blocking.
    pub fn try_recv(&self) -> Option<BackendEvent> {
        self.events.try_recv().ok()
    }
}

fn worker_main(
    data_dir: Result<PathBuf, AppError>,
    commands: &Receiver<Command>,
    events: &Sender<BackendEvent>,
) {
    let (mut core, recovery_events) = match data_dir.and_then(LibraryCore::open) {
        Ok((core, report)) => (core, report.events.len()),
        Err(error) => {
            ignore_send(events.send(BackendEvent::Failed {
                message: error.user_message(),
            }));
            return;
        }
    };

    match core.snapshot() {
        Ok(snapshot) => {
            let persisted_editor = snapshot.editor.as_ref().map(|session| session.design_id);
            ignore_send(events.send(BackendEvent::Loaded {
                snapshot,
                recovery_events,
            }));
            if let Some(design_id) = persisted_editor {
                let is_new = core.design_is_new(design_id).unwrap_or(false);
                let result = core
                    .load_document_for_editor(design_id)
                    .map_err(|error| error.user_message());
                ignore_send(events.send(BackendEvent::DocumentLoaded {
                    design_id,
                    is_new,
                    result,
                }));
            }
        }
        Err(error) => {
            ignore_send(events.send(BackendEvent::Failed {
                message: error.user_message(),
            }));
            return;
        }
    }

    while let Ok(command) = commands.recv() {
        let requested_open = match &command {
            Command::OpenDesign(id) => Some(Some(*id)),
            Command::OpenDocument { .. } => Some(None),
            _ => None,
        };
        let saved = match &command {
            Command::SaveDocument { design_id, .. } => Some(*design_id),
            _ => None,
        };
        match core.apply(command) {
            Ok(snapshot) => {
                let opened = requested_open.and_then(|direct| {
                    direct.or_else(|| snapshot.editor.as_ref().map(|session| session.design_id))
                });
                let updated = BackendEvent::Updated {
                    snapshot: snapshot.clone(),
                };
                ignore_send(events.send(updated));
                if let Some(design_id) = opened {
                    let is_new = core.design_is_new(design_id).unwrap_or(false);
                    let result = core
                        .load_document_for_editor(design_id)
                        .map_err(|error| error.user_message());
                    ignore_send(events.send(BackendEvent::DocumentLoaded {
                        design_id,
                        is_new,
                        result,
                    }));
                }
                if let Some(design_id) = saved {
                    ignore_send(events.send(BackendEvent::DocumentSaved { design_id }));
                }
            }
            Err(error) => {
                ignore_send(events.send(BackendEvent::Failed {
                    message: error.user_message(),
                }));
            }
        }
    }
}

fn ignore_send(_result: Result<(), SendError<BackendEvent>>) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ThemeMode;
    use std::time::Duration;

    #[test]
    fn worker_loads_and_applies_commands_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let worker = StoreWorker::spawn(Ok(dir.path().to_path_buf()));

        let loaded = worker.events.recv_timeout(Duration::from_secs(5)).unwrap();
        match loaded {
            BackendEvent::Loaded {
                snapshot,
                recovery_events,
            } => {
                assert_eq!(recovery_events, 0);
                assert!(snapshot.designs.is_empty());
            }
            other => panic!("expected Loaded, got {other:?}"),
        }

        worker
            .send(Command::CreateProject {
                name: "Worker project".to_owned(),
            })
            .unwrap();
        let updated = worker.events.recv_timeout(Duration::from_secs(5)).unwrap();
        match updated {
            BackendEvent::Updated { snapshot } => {
                assert_eq!(snapshot.projects.len(), 1);
                assert_eq!(snapshot.projects[0].name, "Worker project");
            }
            other => panic!("expected Updated, got {other:?}"),
        }

        worker
            .send(Command::CreateProject {
                name: "   ".to_owned(),
            })
            .unwrap();
        let failed = worker.events.recv_timeout(Duration::from_secs(5)).unwrap();
        match failed {
            BackendEvent::Failed { message } => assert_eq!(message, "Name is required."),
            other => panic!("expected Failed, got {other:?}"),
        }

        worker.send(Command::SetTheme(ThemeMode::Light)).unwrap();
        let updated = worker.events.recv_timeout(Duration::from_secs(5)).unwrap();
        match updated {
            BackendEvent::Updated { snapshot } => {
                assert_eq!(snapshot.theme, ThemeMode::Light);
            }
            other => panic!("expected Updated, got {other:?}"),
        }
    }

    #[test]
    fn worker_reports_store_open_failure() {
        let worker = StoreWorker::spawn(Err(AppError::Message("no data dir".to_owned())));
        let event = worker.events.recv_timeout(Duration::from_secs(5)).unwrap();
        match event {
            BackendEvent::Failed { message } => assert_eq!(message, "no data dir"),
            other => panic!("expected Failed, got {other:?}"),
        }
    }
}
