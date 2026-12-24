//! Background canvas render thread with latest-request coalescing.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use open_pencil_graph::{Color, Document, NodeId};
use open_pencil_render::RenderError;

use crate::canvas::{CanvasEngine, RawCanvasFrame};

/// A render request handed to the background canvas thread.
struct RenderJob {
    generation: u64,
    document: Arc<Document>,
    page: NodeId,
    viewport: open_pencil_editor::Viewport,
    background: Color,
    quality: f32,
    logical_size: (f32, f32),
    pixel_scale: f32,
}

enum RenderCommand {
    Job(RenderJob),
    #[cfg(feature = "wgpu")]
    SetGpu {
        device: slint::wgpu_30::wgpu::Device,
        queue: slint::wgpu_30::wgpu::Queue,
    },
    ClearGpu,
}

/// Result produced by the background canvas thread.
pub enum RenderOutput {
    /// A successfully rendered frame tagged with its request generation.
    Frame {
        /// Request generation.
        generation: u64,
        /// Raw frame to import on the UI thread.
        frame: RawCanvasFrame,
        /// Time spent building and rendering the frame.
        elapsed: Duration,
    },
    /// A render failure tagged with its request generation.
    Error {
        /// Request generation.
        generation: u64,
        /// Human-readable error message.
        message: String,
    },
}

/// Owns the background canvas thread and its channels.
pub struct RenderWorker {
    commands: Sender<RenderCommand>,
    results: Receiver<RenderOutput>,
}

impl RenderWorker {
    /// Starts the background canvas thread.
    pub fn spawn() -> Result<Self, RenderError> {
        let (command_tx, command_rx) = mpsc::channel();
        let (result_tx, result_rx) = mpsc::channel();
        thread::Builder::new()
            .name(String::from("open-pencil-canvas"))
            .spawn(move || run_worker(&command_rx, &result_tx))
            .map_err(|_| RenderError::GpuResource("could not start the canvas render thread"))?;
        Ok(Self {
            commands: command_tx,
            results: result_rx,
        })
    }

    /// Queues a frame; the worker coalesces queued jobs to the latest request.
    pub fn request(&self, request: RenderRequest) {
        let command = RenderCommand::Job(RenderJob {
            generation: request.generation,
            document: request.document,
            page: request.page,
            viewport: request.viewport,
            background: request.background,
            quality: request.quality,
            logical_size: request.logical_size,
            pixel_scale: request.pixel_scale,
        });
        let _sent = self.commands.send(command);
    }

    /// Installs the shared Slint GPU device/queue in the render thread.
    #[cfg(feature = "wgpu")]
    pub fn set_gpu(
        &self,
        device: slint::wgpu_30::wgpu::Device,
        queue: slint::wgpu_30::wgpu::Queue,
    ) {
        let _sent = self.commands.send(RenderCommand::SetGpu { device, queue });
    }

    /// Drops the GPU renderer in the render thread.
    pub fn clear_gpu(&self) {
        let _sent = self.commands.send(RenderCommand::ClearGpu);
    }

    /// Drains completed render outputs without blocking.
    pub fn try_recv(&self) -> Option<RenderOutput> {
        self.results.try_recv().ok()
    }
}

/// Parameters for one canvas render request.
pub struct RenderRequest {
    /// Monotonic request generation.
    pub generation: u64,
    /// Immutable document snapshot shared across frames.
    pub document: Arc<Document>,
    /// Page to render.
    pub page: NodeId,
    /// Editor pan/zoom viewport.
    pub viewport: open_pencil_editor::Viewport,
    /// Canvas background color.
    pub background: Color,
    /// Quality scale in `0.25..=1.0`.
    pub quality: f32,
    /// Logical canvas dimensions.
    pub logical_size: (f32, f32),
    /// Device pixel scale.
    pub pixel_scale: f32,
}

fn run_worker(commands: &Receiver<RenderCommand>, results: &Sender<RenderOutput>) {
    let mut engine = CanvasEngine::new();
    while let Ok(command) = commands.recv() {
        let mut pending = None;
        let mut apply_command = Some(command);
        while let Some(command) = apply_command.take() {
            match command {
                RenderCommand::Job(job) => pending = Some(job),
                #[cfg(feature = "wgpu")]
                RenderCommand::SetGpu { device, queue } => {
                    let _installed = engine.install_gpu(&device, &queue);
                }
                RenderCommand::ClearGpu => engine.clear_gpu(),
            }
            apply_command = match commands.try_recv() {
                Ok(next) => Some(next),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            };
        }
        let Some(job) = pending else {
            continue;
        };
        engine.set_viewport_size(job.logical_size.0, job.logical_size.1, job.pixel_scale);
        let started = Instant::now();
        let rendered = engine.render_raw(
            &job.document,
            job.page,
            job.viewport,
            job.background,
            job.quality,
        );
        let elapsed = started.elapsed();
        let output = match rendered {
            Ok(frame) => RenderOutput::Frame {
                generation: job.generation,
                frame,
                elapsed,
            },
            Err(error) => RenderOutput::Error {
                generation: job.generation,
                message: error.to_string(),
            },
        };
        if results.send(output).is_err() {
            return;
        }
    }
}
