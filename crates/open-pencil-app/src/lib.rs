//! Slint desktop shell for OpenPencil.
//!
//! The crate is split into a framework-neutral library controller (`core`), a background store
//! worker (`worker`), presentation view models (`model`), the Slint bridge (`controller`), and the
//! Slint UI in `ui/` (Material 3 tokens, components, library and editor shell). Business logic
//! stays in Rust; Slint only renders snapshots and forwards user actions as callbacks.
// Slint's generated item-tree code carries internal `#[allow(unsafe_code)]`, so the app denies
// unsafe in hand-written code instead of forbidding it crate-wide.
#![deny(unsafe_code)]

pub mod ai;
pub mod canvas;
pub mod clipboard;
pub mod controller;
pub mod core;
pub mod error;
pub mod export;
pub mod gpu_surface;
pub mod i18n;
pub mod inline_text;
pub mod inspector;
pub mod integration;
pub mod ipc;
pub mod model;
pub mod questions;
mod render_worker;
mod selection;
pub mod session;
pub mod worker;

pub use controller::AppController;
pub use core::LibraryCore;
pub use error::AppError;
pub use model::{DesignRow, EditorSession, LibrarySnapshot, ProjectRow, ThemeMode};
pub use questions::{QuestionQueue, QuestionView};
pub use worker::{BackendEvent, StoreWorker};

#[expect(
    clippy::allow_attributes,
    reason = "Slint's generated bindings carry bare allow attributes"
)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::todo,
    clippy::unimplemented,
    reason = "Slint's generated item-tree code uses unwrap and todo internally"
)]
mod generated {
    slint::include_modules!();
}

pub use generated::*;

/// Selects the Slint backend, builds the main window, and runs the app.
pub fn run() -> Result<(), slint::PlatformError> {
    gpu_surface::configure_backend()?;
    let targets = integration::launch_targets(std::env::args().skip(1));
    if let Ok(true) = integration::forward_to_running_instance(&targets) {
        return Ok(());
    }
    let app = AppController::new()?;
    app.handle_startup_targets(&targets);
    app.run()
}

#[cfg(test)]
mod ui_tests;

#[cfg(test)]
mod flow_tests;

#[cfg(test)]
mod ipc_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use slint::{ComponentHandle, Model};

    #[test]
    fn material_window_instantiates_and_applies_a_snapshot() {
        i_slint_backend_testing::init_no_event_loop();
        let dir = tempfile::tempdir().unwrap();
        let app = AppController::new_inline(dir.path()).unwrap();
        let window = app.window();
        let state = window.global::<AppState>();
        assert!(!state.get_loading());
        assert_eq!(state.get_section_title().as_str(), "Recent files");
        assert_eq!(state.get_projects().row_count(), 0);
        assert_eq!(state.get_designs().row_count(), 0);
        assert!(app.show().is_ok());
    }
}
