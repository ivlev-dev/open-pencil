//! Slint binding layer: owns the main window, translates `AppActions` callbacks into library,
//! editor, canvas, and ACP actions, and pushes view models into `AppState`.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::mpsc::{self, SyncSender};
use std::time::{Duration, Instant};

use open_pencil_acp::{AcpConfig, AcpEvent};
#[cfg(test)]
use open_pencil_acp::{QuestionId, QuestionRequest, QuestionResponse};
use open_pencil_editor::{Editor, EditorError, Tool, Viewport};
use open_pencil_graph::{
    Color, Document, DocumentError, DocumentKind as GraphDocumentKind, Node, NodeId, NodeKind,
    PaintKind, Point, Rect, Size, TextAlign, TextPayload, Transform, VariableCollectionId,
    VariableId, VariableType, VariableValue, VerticalAlign,
};
use open_pencil_mcp::{McpConfig, McpHttpServer, ToolExecutor};
use open_pencil_protocol::{
    INTERNAL_ERROR, INVALID_PARAMS, INVALID_REQUEST, IpcRequest, IpcResponse,
};
use open_pencil_store::{DesignId, DesignKind, DesignSort, ProjectId, Store};
use open_pencil_text::TextEngine;
use open_pencil_tools::{
    DEFAULT_MAX_RENDER_PIXELS, RenderOptions, ToolContext, ToolError, ToolRegistry,
    render_document_png,
};
use slint::{
    ComponentHandle, DataTransfer, Image, Model, ModelRc, SharedString, Timer, TimerMode, VecModel,
};

use crate::ai::{
    AiCommand, AiEvent, AiStatus, AiWorker, ChatMessage, ChatRole, ChatTranscript, message_blocks,
};
use crate::canvas::{
    CanvasEngine, DEFAULT_CANVAS_HEIGHT, DEFAULT_CANVAS_WIDTH, FIT_PADDING, hit_test,
    hit_test_rect, normalize_rect,
};
use crate::clipboard::{
    ClipboardBackend, ClipboardContent, FallbackClipboard, build_clipboard_content, paste_content,
    selection_svg,
};
use crate::core::{Command, LibraryCore, graph_document_kind};
use crate::error::AppError;
use crate::export::export_document;
use crate::i18n::{self, ALL_LOCALES, Locale};
use crate::inline_text::{InlineTextSession, world_to_node_local};
use crate::inspector::{self, FillMode, color_to_slint, parse_hex_color, parse_weight};
use crate::integration;
use crate::ipc::{IpcJob, IpcService};
use crate::model::{
    self, DesignFilter, DesignRow, LibrarySnapshot, ProjectRow, ThemeMode, ThemeSeed,
};
use crate::questions::{PendingAnswer, QuestionQueue};
use crate::render_worker::{RenderOutput, RenderRequest, RenderWorker};
use crate::selection::{self, ParentOffset, ResizeCursor, ResizeHandle, SelectionHandle};
use crate::session::{
    ActiveEditor, CURSOR_DEFAULT, CURSOR_EW_RESIZE, CURSOR_GRAB, CURSOR_GRABBING,
    CURSOR_NESW_RESIZE, CURSOR_NS_RESIZE, CURSOR_NWSE_RESIZE, creation_kind_for_tool,
    node_kind_label, tool_cursor, tool_from_index, tool_hint, tool_index,
};
use crate::worker::{BackendEvent, StoreWorker};
use crate::{
    AppActions, AppState, AppWindow, ChatBlockItem, ChatMessageItem, DesignColorItem,
    DesignComponentItem, DesignFilter as UiDesignFilter, DesignFontItem, DesignItem, DocKind,
    ElicitationFieldItem, ElicitationOptionItem, FillKind as UiFillKind, I18n, IconName,
    InlineSelectionRect, LayerItem, LocaleItem, OpenTabItem, PageItem, PaletteCommandItem,
    ProjectItem, QuestionOptionItem, RulerTick, SortOption, Theme, ThemePreference,
    ThemeSeed as UiThemeSeed, VariableCollectionItem, VariableItem,
};

/// How often the UI thread polls background workers for completed work.
const EVENT_PUMP_INTERVAL: Duration = Duration::from_millis(16);
/// Minimum interval between deferred canvas refreshes while the AI agent is working.
const DEFERRED_REFRESH_INTERVAL: Duration = Duration::from_millis(66);
/// Minimum interval between streaming transcript model updates while the AI is busy.
const AI_STREAM_SYNC_INTERVAL: Duration = Duration::from_millis(33);
/// Quality scale for canvas frames rendered while dragging, panning, or zooming.
const INTERACTION_RENDER_QUALITY: f32 = 0.55;
/// Delay after the last viewport interaction before a full-quality frame is rendered.
const INTERACTION_SETTLE_INTERVAL: Duration = Duration::from_millis(160);
/// Zoom multiplier for the toolbar zoom buttons.
const ZOOM_STEP: f32 = 1.2;
/// Screen-space movement below which a press/release counts as a click, not a drag.
const DRAG_THRESHOLD_PX: f32 = 3.0;
/// Minimum world-space width/height for a shape drawn by dragging.
const MIN_SHAPE_SIZE: f32 = 2.0;
const TRANSFORM_EPSILON: f32 = 1e-4;

enum Backend {
    Worker(StoreWorker),
    Inline(Box<LibraryCore>),
}

#[derive(Debug, Clone, Copy)]
enum DragMode {
    None,
    Pan {
        last_x: f32,
        last_y: f32,
    },
    MoveSelection {
        last_world: Point,
    },
    Marquee {
        start_world: Point,
        current_world: Point,
    },
    CreateShape {
        kind: NodeKind,
        start_screen: Point,
        start_world: Point,
        current_world: Point,
    },
    Resize {
        id: NodeId,
        handle: ResizeHandle,
        start_abs: Transform,
        start_pointer_world: Point,
        current_abs: Transform,
        parent_offset: ParentOffset,
    },
    Rotate {
        id: NodeId,
        center_world: Point,
        start_pointer_world: Point,
        start_abs: Transform,
        current_abs: Transform,
        parent_offset: ParentOffset,
    },
}

#[derive(Debug, Clone, Copy)]
struct PointerState {
    mode: DragMode,
    hover_cursor: i32,
}

impl Default for PointerState {
    fn default() -> Self {
        Self {
            mode: DragMode::None,
            hover_cursor: -1,
        }
    }
}

impl PointerState {
    /// Screen-space rectangle of an active marquee or shape drag preview.
    fn preview_rect(&self, viewport: Viewport) -> Option<(f32, f32, f32, f32)> {
        let (start_world, current_world) = match self.mode {
            DragMode::Marquee {
                start_world,
                current_world,
            }
            | DragMode::CreateShape {
                start_world,
                current_world,
                ..
            } => (start_world, current_world),
            DragMode::None
            | DragMode::Pan { .. }
            | DragMode::MoveSelection { .. }
            | DragMode::Resize { .. }
            | DragMode::Rotate { .. } => {
                return None;
            }
        };
        let start = viewport.world_to_screen(start_world);
        let current = viewport.world_to_screen(current_world);
        let rect = normalize_rect(start, current);
        if rect.width < 1.0 && rect.height < 1.0 {
            return None;
        }
        Some((rect.x, rect.y, rect.width, rect.height))
    }

    fn preview_abs(&self, id: NodeId) -> Option<Transform> {
        match self.mode {
            DragMode::Resize {
                id: active,
                current_abs,
                ..
            }
            | DragMode::Rotate {
                id: active,
                current_abs,
                ..
            } if active == id => Some(current_abs),
            _ => None,
        }
    }

    fn preview_local(&self, id: NodeId) -> Option<Transform> {
        match self.mode {
            DragMode::Resize {
                id: active,
                current_abs,
                parent_offset,
                ..
            }
            | DragMode::Rotate {
                id: active,
                current_abs,
                parent_offset,
                ..
            } if active == id => Some(selection::absolute_to_local(current_abs, parent_offset)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct CompoundUndo {
    first_id: u64,
    last_id: u64,
    steps: usize,
}

struct CachedBlocks {
    text: String,
    model: Rc<VecModel<ChatBlockItem>>,
    snapshot: Vec<ChatBlockItem>,
}

#[derive(Default)]
struct AiState {
    worker: Option<AiWorker>,
    transcript: ChatTranscript,
    questions: QuestionQueue,
    status: String,
    connected: bool,
    busy: bool,
    messages_model: Option<Rc<VecModel<ChatMessageItem>>>,
    messages_snapshot: Vec<ChatMessageItem>,
    block_models: std::collections::HashMap<u64, CachedBlocks>,
    #[cfg(test)]
    answers: Vec<(QuestionId, QuestionResponse)>,
}

struct StrokeUi {
    enabled: bool,
    color_hex: SharedString,
    color: slint::Color,
    width: SharedString,
}

struct FillUi {
    kind: UiFillKind,
    solid_hex: SharedString,
    solid_color: slint::Color,
    stop1_color: SharedString,
    stop1_position: SharedString,
    stop1_swatch: slint::Color,
    stop2_color: SharedString,
    stop2_position: SharedString,
    stop2_swatch: slint::Color,
    stop3_enabled: bool,
    stop3_color: SharedString,
    stop3_position: SharedString,
    stop3_swatch: slint::Color,
    angle: SharedString,
    center_x: SharedString,
    center_y: SharedString,
    radius: SharedString,
}

struct TextUi {
    content: SharedString,
    size: SharedString,
    weight: SharedString,
    weight_int: i32,
    family: SharedString,
    align: &'static str,
    vertical_align: &'static str,
    italic: bool,
    letter_spacing: SharedString,
    line_height: SharedString,
}

struct InlineEdit {
    session: InlineTextSession,
    original_content: String,
    payload: TextPayload,
    revision: i32,
}

struct InlineEditUi {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    rotation: f32,
    text: String,
    anchor: i32,
    focus: i32,
    revision: i32,
    font_family: String,
    font_size: f32,
    font_weight: i32,
    font_italic: bool,
    color: slint::Color,
    horizontal_align: i32,
    vertical_align: i32,
    line_height_factor: f32,
    letter_spacing: f32,
    selection_rects: Vec<InlineSelectionRect>,
}

enum UiNotice {
    ExportErr(String),
}

struct SelectionUi {
    name: SharedString,
    kind_label: &'static str,
    icon: IconName,
    x: SharedString,
    y: SharedString,
    w: SharedString,
    h: SharedString,
    opacity_label: SharedString,
    opacity_edit: SharedString,
    fill: FillUi,
    stroke: StrokeUi,
    supports_radius: bool,
    corner_radius_edit: SharedString,
    rotation_edit: SharedString,
    text: Option<TextUi>,
    visible: bool,
    locked: bool,
}

struct EditorUi {
    design_id: SharedString,
    name: SharedString,
    kind: DesignKind,
    project_name: SharedString,
    layers: Vec<LayerItem>,
    pages: Vec<PageItem>,
    active_tool: i32,
    tool_hint: &'static str,
    cursor_mode: i32,
    viewport: Viewport,
    selection_overlay: Option<(f32, f32, f32, f32, f32)>,
    can_undo: bool,
    can_redo: bool,
    dirty: bool,
    zoom_label: SharedString,
    page_label: SharedString,
    selection: Option<SelectionUi>,
}

#[derive(PartialEq, Eq)]
struct EditorUiKey {
    design_id: DesignId,
    revision: u64,
    tree_version: u64,
    current_page: Option<NodeId>,
    selection: Vec<NodeId>,
    locale: Locale,
}

impl EditorUiKey {
    fn from_active(active: &ActiveEditor, locale: Locale) -> Self {
        let state = active.editor.state();
        Self {
            design_id: active.design_id,
            revision: active.editor.document().revision(),
            tree_version: active.tree_version,
            current_page: state.current_page,
            selection: state.selection.clone(),
            locale,
        }
    }
}

#[derive(Debug, Clone)]
struct OpenTab {
    id: DesignId,
    name: String,
    kind: DesignKind,
}

struct CachedLayer {
    id: NodeId,
    name: SharedString,
    depth: usize,
    kind: NodeKind,
    selected: bool,
    visible: bool,
    locked: bool,
    page: bool,
    expanded: bool,
}

struct CachedPage {
    id: NodeId,
    name: SharedString,
    active: bool,
}

struct EditorUiCache {
    key: EditorUiKey,
    layers: Vec<CachedLayer>,
    pages: Vec<CachedPage>,
}

fn layers_match(active: &ActiveEditor, cached: &[CachedLayer]) -> bool {
    let mut matches = true;
    let mut index = 0;
    active.for_each_layer(|row| {
        if !matches {
            return;
        }
        let Some(cached) = cached.get(index) else {
            matches = false;
            return;
        };
        if cached.id != row.id
            || cached.name.as_str() != row.name
            || cached.depth != row.depth
            || cached.kind != row.kind
            || cached.selected != row.selected
            || cached.visible != row.visible
            || cached.locked != row.locked
            || cached.page != row.page
            || cached.expanded != row.expanded
        {
            matches = false;
            return;
        }
        index += 1;
    });
    matches && index == cached.len()
}

fn pages_match(active: &ActiveEditor, cached: &[CachedPage]) -> bool {
    let mut matches = true;
    let mut index = 0;
    active.for_each_page(|row| {
        if !matches {
            return;
        }
        let Some(cached) = cached.get(index) else {
            matches = false;
            return;
        };
        if cached.id != row.id || cached.name.as_str() != row.name || cached.active != row.active {
            matches = false;
            return;
        }
        index += 1;
    });
    matches && index == cached.len()
}

fn build_layers(active: &ActiveEditor) -> (Vec<LayerItem>, Vec<CachedLayer>) {
    let capacity = active.editor.document().node_count();
    let mut items = Vec::with_capacity(capacity);
    let mut cached = Vec::with_capacity(capacity);
    active.for_each_layer(|row| {
        let name = SharedString::from(row.name);
        items.push(LayerItem {
            id: model::shared_display(row.id),
            name: name.clone(),
            depth: i32::try_from(row.depth).unwrap_or(i32::MAX),
            icon: kind_icon(row.kind),
            selected: row.selected,
            visible: row.visible,
            locked: row.locked,
            is_page: row.page,
            has_children: row.has_children,
            expanded: row.expanded,
            component: row.component,
            slot: row.slot,
        });
        cached.push(CachedLayer {
            id: row.id,
            name,
            depth: row.depth,
            kind: row.kind,
            selected: row.selected,
            visible: row.visible,
            locked: row.locked,
            page: row.page,
            expanded: row.expanded,
        });
    });
    (items, cached)
}

fn build_pages(active: &ActiveEditor) -> (Vec<PageItem>, Vec<CachedPage>) {
    let capacity = active.editor.document().pages().len();
    let mut items = Vec::with_capacity(capacity);
    let mut cached = Vec::with_capacity(capacity);
    active.for_each_page(|row| {
        let name = SharedString::from(row.name);
        items.push(PageItem {
            id: model::shared_display(row.id),
            name: name.clone(),
            active: row.active,
        });
        cached.push(CachedPage {
            id: row.id,
            name,
            active: row.active,
        });
    });
    (items, cached)
}

fn selection_overlay(
    active: &ActiveEditor,
    pointer: &PointerState,
) -> Option<(f32, f32, f32, f32, f32)> {
    let state = active.editor.state();
    let document = active.editor.document();
    let selected = active.editor.primary_selection()?;
    if document.page_of(selected) != state.current_page {
        return None;
    }
    let transform = pointer
        .preview_abs(selected)
        .or_else(|| document.absolute_transform(selected))?;
    let top_left = state
        .viewport
        .world_to_screen(Point::new(transform.x, transform.y));
    Some((
        top_left.x,
        top_left.y,
        transform.width * state.viewport.zoom,
        transform.height * state.viewport.zoom,
        transform.rotation,
    ))
}

fn selection_ui(node: &Node, transform: Transform, locale: Locale) -> SelectionUi {
    let fill_summary = inspector::summarize_fill(node);
    let stops = &fill_summary.stops;
    let stop1_color = inspector::stop_color(stops, 0, Color::WHITE);
    let stop2_color = inspector::stop_color(stops, 1, Color::WHITE);
    let stop3_color = inspector::stop_color(stops, 2, Color::WHITE);
    let stop1_position = inspector::stop_position(stops, 0, 0.0);
    let stop2_position = inspector::stop_position(stops, 1, 1.0);
    let stop3_position = inspector::stop_position(stops, 2, 1.0);
    let fill = FillUi {
        kind: fill_kind_to_ui(fill_summary.mode),
        solid_hex: inspector::solid_fill_color(node)
            .map_or_else(SharedString::new, inspector::color_hex_shared),
        solid_color: color_to_slint(fill_summary.swatch),
        stop1_color: inspector::color_hex_shared(stop1_color),
        stop1_position: inspector::format_number_shared(stop1_position * 100.0),
        stop1_swatch: color_to_slint(stop1_color),
        stop2_color: inspector::color_hex_shared(stop2_color),
        stop2_position: inspector::format_number_shared(stop2_position * 100.0),
        stop2_swatch: color_to_slint(stop2_color),
        stop3_enabled: stops.len() >= 3,
        stop3_color: inspector::color_hex_shared(stop3_color),
        stop3_position: inspector::format_number_shared(stop3_position * 100.0),
        stop3_swatch: color_to_slint(stop3_color),
        angle: inspector::format_number_shared(fill_summary.angle),
        center_x: inspector::format_number_shared(fill_summary.center_x_percent),
        center_y: inspector::format_number_shared(fill_summary.center_y_percent),
        radius: inspector::format_number_shared(fill_summary.radius),
    };
    let stroke_summary = inspector::summarize_stroke(node);
    let stroke = StrokeUi {
        enabled: stroke_summary.enabled,
        color_hex: SharedString::from(stroke_summary.color_hex.as_str()),
        color: color_to_slint(stroke_summary.color),
        width: inspector::format_number_shared(stroke_summary.width),
    };
    let supports_radius = matches!(
        node.kind,
        NodeKind::Rectangle
            | NodeKind::Frame
            | NodeKind::Component
            | NodeKind::ComponentSet
            | NodeKind::Instance
            | NodeKind::Section
            | NodeKind::Sticky
            | NodeKind::ShapeWithText
            | NodeKind::Slide
    );
    let text = node.kind.supports_text().then(|| {
        let default_payload = TextPayload::default();
        let payload = node.text.as_deref().unwrap_or(&default_payload);
        TextUi {
            content: SharedString::from(payload.content.as_ref()),
            size: inspector::format_number_shared(payload.font_size),
            weight: model::shared_display(payload.font_weight),
            weight_int: i32::from(payload.font_weight),
            family: SharedString::from(payload.font_family.as_str()),
            align: inspector::text_align_label(payload.align),
            vertical_align: inspector::vertical_align_label(payload.vertical_align),
            italic: payload.italic,
            letter_spacing: inspector::format_number_shared(payload.letter_spacing),
            line_height: inspector::line_height_shared(payload.line_height),
        }
    });
    SelectionUi {
        name: SharedString::from(node.name.as_str()),
        kind_label: node_kind_label(locale, node.kind),
        icon: kind_icon(node.kind),
        x: inspector::format_number_shared(transform.x),
        y: inspector::format_number_shared(transform.y),
        w: inspector::format_number_shared(transform.width),
        h: inspector::format_number_shared(transform.height),
        opacity_label: model::shared_display(format_args!(
            "{:.0}%",
            (node.opacity * 100.0).clamp(0.0, 100.0)
        )),
        opacity_edit: inspector::format_number_shared(node.opacity * 100.0),
        fill,
        stroke,
        supports_radius,
        corner_radius_edit: inspector::format_number_shared(node.corner_radius.top_left),
        rotation_edit: inspector::format_number_shared(transform.rotation),
        text,
        visible: node.visible,
        locked: node.locked,
    }
}

impl EditorUi {
    fn base_from_active(active: &ActiveEditor, pointer: &PointerState, locale: Locale) -> Self {
        let editor = &active.editor;
        let state = editor.state();
        let document = editor.document();
        let page_label = state
            .current_page
            .and_then(|page| document.get(page))
            .map_or_else(
                || SharedString::from(i18n::t(locale, "Page 1")),
                |node| SharedString::from(node.name.as_str()),
            );
        let cursor_mode = match pointer.mode {
            DragMode::Resize {
                handle, start_abs, ..
            } => resize_cursor_code(handle, start_abs.rotation),
            DragMode::Rotate { .. } | DragMode::Pan { .. } => CURSOR_GRABBING,
            DragMode::None if pointer.hover_cursor >= 0 => pointer.hover_cursor,
            _ => tool_cursor(editor.active_tool()),
        };
        Self {
            design_id: model::shared_display(active.design_id),
            name: SharedString::from(active.name.as_str()),
            kind: active.kind,
            project_name: SharedString::from(active.project_name.as_str()),
            layers: Vec::new(),
            pages: Vec::new(),
            active_tool: tool_index(editor.active_tool()),
            tool_hint: tool_hint(locale, editor.active_tool()),
            cursor_mode,
            viewport: state.viewport,
            selection_overlay: selection_overlay(active, pointer),
            can_undo: editor.can_undo(),
            can_redo: editor.can_redo(),
            dirty: active.is_dirty(),
            zoom_label: model::shared_display(format_args!(
                "{:.0}%",
                (state.viewport.zoom * 100.0).max(0.0)
            )),
            page_label,
            selection: None,
        }
    }
}

struct ControllerInner {
    window: slint::Weak<AppWindow>,
    locale: Rc<Cell<Locale>>,
    backend: RefCell<Backend>,
    status_message: RefCell<String>,
    last_snapshot: RefCell<Option<LibrarySnapshot>>,
    editor: RefCell<Option<ActiveEditor>>,
    inline_edit: RefCell<Option<InlineEdit>>,
    editor_ui_cache: RefCell<Option<EditorUiCache>>,
    canvas: RefCell<CanvasEngine>,
    render_worker: RefCell<Option<RenderWorker>>,
    render_generation: Cell<u64>,
    render_doc_cache: RefCell<Option<(DesignId, u64, Arc<Document>)>>,
    adaptive_quality: Cell<f32>,
    draft_from_load: Cell<bool>,
    canvas_size: Cell<(f32, f32)>,
    pointer: RefCell<PointerState>,
    compound_undo: RefCell<Vec<CompoundUndo>>,
    compound_redo: RefCell<Vec<CompoundUndo>>,
    shift_held: Cell<bool>,
    space_pan: Cell<bool>,
    ai: RefCell<AiState>,
    ai_workspace: PathBuf,
    last_render_error: RefCell<Option<String>>,
    open_tabs: RefCell<Vec<OpenTab>>,
    pending_close: Cell<bool>,
    pending_open_tab: RefCell<Option<DesignId>>,
    render_dirty: Cell<bool>,
    ui_sync_dirty: Cell<bool>,
    ai_sync_dirty: Cell<bool>,
    interaction_until: Cell<Option<Instant>>,
    needs_final_render: Cell<bool>,
    last_deferred_refresh: RefCell<Option<Instant>>,
    last_ai_sync: RefCell<Option<Instant>>,
    design_system_key: RefCell<Option<(DesignId, u64, Locale, String)>>,
    active_variable_collection: RefCell<Option<String>>,
    ipc: RefCell<Option<Arc<IpcService>>>,
    mcp: RefCell<Option<McpHttpServer>>,
    clipboard: RefCell<Box<dyn ClipboardBackend>>,
    tool_undo: RefCell<Vec<Editor>>,
    tool_redo: RefCell<Vec<Editor>>,
    notices_tx: mpsc::Sender<UiNotice>,
    notices_rx: RefCell<mpsc::Receiver<UiNotice>>,
}

impl ControllerInner {
    fn tr(&self, key: &'static str) -> String {
        i18n::t(self.locale.get(), key).to_owned()
    }

    fn trf(&self, key: &'static str, args: &[&str]) -> String {
        i18n::format(self.locale.get(), key, args)
    }

    fn localize_error(&self, message: String) -> String {
        let locale = self.locale.get();
        let translated = i18n::translate(locale, &message);
        if translated != message {
            return translated;
        }
        if let Some(field) = message.strip_suffix(" must be a hex color like #4F6BFF.") {
            return i18n::format(locale, "{0} must be a hex color like #4F6BFF.", &[field]);
        }
        if let Some(field) = message.strip_suffix(" must be a number.") {
            return i18n::format(locale, "{0} must be a number.", &[field]);
        }
        if let Some(field) = message.strip_suffix(" must be a finite number.") {
            return i18n::format(locale, "{0} must be a finite number.", &[field]);
        }
        if let Some(what) = message
            .strip_prefix("Unknown ")
            .and_then(|rest| rest.strip_suffix('.'))
        {
            return i18n::format(locale, "Unknown {0}.", &[what]);
        }
        message
    }

    fn dispatch(&self, command: Command) {
        let inline = matches!(&*self.backend.borrow(), Backend::Inline(_));
        if inline {
            if let Err(message) = self.dispatch_inline(command) {
                self.show_error(message);
            }
            return;
        }
        let outcome = {
            let backend = self.backend.borrow();
            match &*backend {
                Backend::Worker(worker) => {
                    worker.send(command).map_err(|error| error.user_message())
                }
                Backend::Inline(_) => Ok(()),
            }
        };
        if let Err(message) = outcome {
            self.show_error(message);
        }
    }

    fn dispatch_inline(&self, command: Command) -> Result<(), String> {
        let direct_opened = match &command {
            Command::OpenDesign(id) => Some(*id),
            _ => None,
        };
        let open_document = matches!(command, Command::OpenDocument { .. });
        let saved = match &command {
            Command::SaveDocument { design_id, .. } => Some(*design_id),
            _ => None,
        };
        let imported = matches!(command, Command::ImportDesign { .. });
        let create_open = matches!(command, Command::CreateDesign { open: true, .. });
        let applied = {
            let mut backend = self.backend.borrow_mut();
            let Backend::Inline(core) = &mut *backend else {
                return Ok(());
            };
            let is_new = direct_opened.is_some_and(|id| core.design_is_new(id).unwrap_or(false));
            let result = core.apply(command);
            (result, is_new)
        };
        match applied {
            (Ok(snapshot), is_new) => {
                let opened = direct_opened.or_else(|| {
                    (open_document || create_open)
                        .then(|| snapshot.editor.as_ref().map(|session| session.design_id))
                        .flatten()
                });
                let _ = (imported, open_document);
                self.apply_snapshot(snapshot);
                self.clear_status();
                if let Some(design_id) = opened {
                    let loaded = {
                        let mut backend = self.backend.borrow_mut();
                        let Backend::Inline(core) = &mut *backend else {
                            return Ok(());
                        };
                        core.load_document_for_editor(design_id)
                            .map_err(|error| error.user_message())
                    };
                    self.handle_document_loaded(design_id, is_new, loaded);
                }
                if let Some(design_id) = saved {
                    self.handle_document_saved(design_id);
                }
                Ok(())
            }
            (Err(error), _) => {
                let _cancelled_close = self.pending_close.replace(false);
                *self.pending_open_tab.borrow_mut() = None;
                Err(error.user_message())
            }
        }
    }

    fn pump_events(&self) {
        self.pump_ipc_jobs();
        self.pump_notices();
        while let Some(event) = {
            let backend = self.backend.borrow();
            match &*backend {
                Backend::Worker(worker) => worker.try_recv(),
                Backend::Inline(_) => None,
            }
        } {
            self.handle_event(event);
        }
        self.pump_ai_events();
        self.flush_deferred_editor_ui();
        if self.needs_final_render.get() && !self.interaction_in_progress() {
            self.interaction_until.set(None);
            self.render_canvas();
        }
        self.poll_render_outputs();
    }

    fn mark_interaction(&self) {
        self.interaction_until
            .set(Some(Instant::now() + INTERACTION_SETTLE_INTERVAL));
    }

    fn interaction_in_progress(&self) -> bool {
        self.interaction_until
            .get()
            .is_some_and(|until| Instant::now() < until)
    }

    fn flush_deferred_editor_ui(&self) {
        let sync = self.ui_sync_dirty.get();
        let render = self.render_dirty.get();
        if !sync && !render {
            return;
        }
        if self.ai.borrow().busy {
            let now = Instant::now();
            if let Some(last) = *self.last_deferred_refresh.borrow()
                && now.duration_since(last) < DEFERRED_REFRESH_INTERVAL
            {
                return;
            }
        }
        self.ui_sync_dirty.set(false);
        self.render_dirty.set(false);
        if sync {
            self.sync_editor_ui();
        }
        if render {
            let draft = self.interaction_in_progress();
            if draft {
                self.needs_final_render.set(true);
            }
            self.render_canvas_with_quality(draft);
        }
        *self.last_deferred_refresh.borrow_mut() = Some(Instant::now());
    }

    fn flush_ai_sync(&self) {
        if !self.ai_sync_dirty.get() {
            return;
        }
        if self.ai.borrow().busy {
            let now = Instant::now();
            if let Some(last) = *self.last_ai_sync.borrow()
                && now.duration_since(last) < AI_STREAM_SYNC_INTERVAL
            {
                return;
            }
        }
        self.ai_sync_dirty.set(false);
        self.sync_ai_ui();
    }

    fn pump_notices(&self) {
        let notices: Vec<UiNotice> = {
            let receiver = self.notices_rx.borrow();
            receiver.try_iter().collect()
        };
        for UiNotice::ExportErr(message) in notices {
            self.show_error(self.trf("Could not export the document: {0}", &[&message]));
        }
    }

    fn handle_event(&self, event: BackendEvent) {
        match event {
            BackendEvent::Loaded {
                snapshot,
                recovery_events,
            } => {
                self.apply_snapshot(snapshot);
                if recovery_events > 0 {
                    let key = if recovery_events == 1 {
                        "Recovered {0} unfinished save."
                    } else {
                        "Recovered {0} unfinished saves."
                    };
                    let count = recovery_events.to_string();
                    self.show_info(self.trf(key, &[&count]));
                } else {
                    self.clear_status();
                }
            }
            BackendEvent::Updated { snapshot } => {
                self.apply_snapshot(snapshot);
                self.clear_status();
            }
            BackendEvent::DocumentLoaded {
                design_id,
                is_new,
                result,
            } => {
                self.handle_document_loaded(design_id, is_new, result);
            }
            BackendEvent::DocumentSaved { design_id } => {
                self.handle_document_saved(design_id);
            }
            BackendEvent::Failed { message } => {
                let _cancelled_close = self.pending_close.replace(false);
                *self.pending_open_tab.borrow_mut() = None;
                let initial_failure = self.last_snapshot.borrow().is_none();
                if initial_failure && let Some(window) = self.window.upgrade() {
                    let state = window.global::<AppState>();
                    state.set_loading(false);
                    state.set_library_error(message.as_str().into());
                }
                self.show_error(message);
            }
        }
    }

    fn load_inline_editor(&self, design_id: DesignId) {
        let (is_new, result) = {
            let mut backend = self.backend.borrow_mut();
            let Backend::Inline(core) = &mut *backend else {
                return;
            };
            let is_new = core.design_is_new(design_id).unwrap_or(false);
            let result = core
                .load_document_for_editor(design_id)
                .map_err(|error| error.user_message());
            (is_new, result)
        };
        self.handle_document_loaded(design_id, is_new, result);
    }

    fn handle_document_loaded(
        &self,
        design_id: DesignId,
        is_new: bool,
        result: Result<Document, String>,
    ) {
        let session = {
            let snapshot = self.last_snapshot.borrow();
            match snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.editor.as_ref())
            {
                Some(session) if session.design_id == design_id => Some(session.clone()),
                _ => None,
            }
        };
        let Some(session) = session else {
            if let Err(message) = result {
                self.show_error(message);
            }
            return;
        };
        let (document, load_error) = match result {
            Ok(document) => (document, None),
            Err(message) => {
                self.show_error(message.clone());
                let fallback =
                    Document::new_named(graph_document_kind(session.kind), session.name.clone());
                (fallback, Some(message))
            }
        };
        {
            let mut tabs = self.open_tabs.borrow_mut();
            if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == session.design_id) {
                tab.name.clone_from(&session.name);
                tab.kind = session.kind;
            } else {
                tabs.push(OpenTab {
                    id: session.design_id,
                    name: session.name.clone(),
                    kind: session.kind,
                });
            }
        }
        self.adaptive_quality.set(1.0);
        self.draft_from_load.set(false);
        match ActiveEditor::new(
            session.design_id,
            session.project_id,
            session.name,
            session.kind,
            session.project_name,
            document,
            is_new,
        ) {
            Ok(mut active) => {
                active.load_error = load_error;
                *self.editor_ui_cache.borrow_mut() = None;
                *self.editor.borrow_mut() = Some(active);
                *self.inline_edit.borrow_mut() = None;
                *self.pointer.borrow_mut() = PointerState::default();
                self.compound_undo.borrow_mut().clear();
                self.compound_redo.borrow_mut().clear();
                self.tool_undo.borrow_mut().clear();
                self.tool_redo.borrow_mut().clear();
                self.shift_held.set(false);
                self.sync_tabs_ui();
                self.after_editor_change();
            }
            Err(error) => {
                self.sync_tabs_ui();
                self.show_error(editor_error(error));
            }
        }
    }

    fn sync_tabs_ui(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let active = self.editor.borrow().as_ref().map(|editor| editor.design_id);
        let tabs: Vec<OpenTabItem> = self
            .open_tabs
            .borrow()
            .iter()
            .map(|tab| OpenTabItem {
                id: model::shared_display(tab.id),
                name: tab.name.as_str().into(),
                kind: ui_doc_kind(tab.kind),
                active: active == Some(tab.id),
            })
            .collect();
        window
            .global::<AppState>()
            .set_open_tabs(ModelRc::new(VecModel::from(tabs)));
    }

    fn open_tab(&self, id: DesignId) {
        let current = self.editor.borrow().as_ref().map(|active| active.design_id);
        if current == Some(id) {
            return;
        }
        let dirty = self
            .editor
            .borrow()
            .as_ref()
            .is_some_and(ActiveEditor::is_dirty);
        if dirty {
            *self.pending_open_tab.borrow_mut() = Some(id);
            self.save_open_document();
        } else {
            self.dispatch(Command::OpenDesign(id));
        }
    }

    fn close_tab(&self, id: DesignId) {
        let is_active = self
            .editor
            .borrow()
            .as_ref()
            .is_some_and(|active| active.design_id == id);
        let next = {
            let mut tabs = self.open_tabs.borrow_mut();
            let Some(index) = tabs.iter().position(|tab| tab.id == id) else {
                return;
            };
            tabs.remove(index);
            if tabs.is_empty() {
                None
            } else {
                Some(tabs[index.min(tabs.len() - 1)].id)
            }
        };
        if !is_active {
            self.sync_tabs_ui();
            return;
        }
        if let Some(next) = next {
            let dirty = self
                .editor
                .borrow()
                .as_ref()
                .is_some_and(ActiveEditor::is_dirty);
            if dirty {
                *self.pending_open_tab.borrow_mut() = Some(next);
                self.save_open_document();
            } else {
                self.dispatch(Command::OpenDesign(next));
            }
        } else {
            self.close_editor();
        }
    }

    fn handle_document_saved(&self, design_id: DesignId) {
        let mut changed = false;
        {
            let mut editor = self.editor.borrow_mut();
            if let Some(active) = editor.as_mut()
                && active.design_id == design_id
            {
                active.mark_saved();
                changed = true;
            }
        }
        if changed {
            self.sync_editor_ui();
        }
        if let Some(next) = self.pending_open_tab.borrow_mut().take() {
            self.dispatch(Command::OpenDesign(next));
        } else if self.pending_close.replace(false) {
            self.dispatch(Command::CloseEditor);
        }
    }

    fn apply_locale(&self, locale: Locale) {
        let changed = self.locale.replace(locale) != locale;
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let i18n_global = window.global::<I18n>();
        i18n_global.set_locale(locale.code().into());
        i18n_global.set_rtl(locale.is_rtl());
        if changed || i18n_global.get_revision() == 0 {
            i18n_global.set_revision(i18n_global.get_revision().wrapping_add(1));
        }
        let state = window.global::<AppState>();
        state.set_locale(locale.code().into());
        state.set_locales(ModelRc::new(VecModel::from(locale_items(locale))));
    }

    fn apply_snapshot(&self, snapshot: LibrarySnapshot) {
        let locale_changed = self.locale.get() != snapshot.locale;
        let Some(window) = self.window.upgrade() else {
            *self.last_snapshot.borrow_mut() = Some(snapshot);
            return;
        };
        self.apply_locale(snapshot.locale);
        let locale = snapshot.locale;
        let projects: Vec<ProjectItem> = snapshot.projects.iter().map(project_item).collect();
        let targets: Vec<ProjectItem> = snapshot.move_targets.iter().map(project_item).collect();
        let designs: Vec<DesignItem> = snapshot
            .designs
            .iter()
            .map(|row| design_item(locale, row))
            .collect();
        let selected_project = snapshot
            .selected_project_id
            .map_or_else(SharedString::new, model::shared_display);
        let section_title = SharedString::from(snapshot.section_title.as_str());
        let section_subtitle = SharedString::from(snapshot.section_subtitle.as_str());
        let search_query = SharedString::from(snapshot.search.as_str());
        let search_active = !snapshot.search.trim().is_empty();
        let kind_filter = ui_filter(snapshot.kind_filter);
        let sort_option = ui_sort(snapshot.sort);
        let sort_label = SharedString::from(snapshot.sort_label);
        let theme = ui_theme(snapshot.theme);
        let theme_seed = ui_theme_seed(snapshot.theme_seed);
        if let Some(session) = snapshot.editor.as_ref() {
            let mut tabs = self.open_tabs.borrow_mut();
            if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == session.design_id) {
                tab.name.clone_from(&session.name);
                tab.kind = session.kind;
            }
        }
        let editor_fields = snapshot.editor.as_ref().map(|session| {
            (
                model::shared_display(session.design_id),
                SharedString::from(session.name.as_str()),
                ui_doc_kind(session.kind),
                SharedString::from(session.project_name.as_str()),
            )
        });
        let recent_selected = snapshot.recent_selected;
        let has_projects = snapshot.has_projects;
        let descending = snapshot.descending;
        *self.last_snapshot.borrow_mut() = Some(snapshot);

        let state = window.global::<AppState>();
        state.set_projects(ModelRc::new(VecModel::from(projects)));
        state.set_move_targets(ModelRc::new(VecModel::from(targets)));
        state.set_designs(ModelRc::new(VecModel::from(designs)));
        state.set_selected_project_id(selected_project);
        state.set_recent_selected(recent_selected);
        state.set_section_title(section_title);
        state.set_section_subtitle(section_subtitle);
        state.set_search_query(search_query);
        state.set_search_active(search_active);
        state.set_has_projects(has_projects);
        state.set_kind_filter(kind_filter);
        state.set_sort_option(sort_option);
        state.set_sort_label(sort_label);
        state.set_sort_descending(descending);
        state.set_theme_mode(theme);
        state.set_theme_seed(theme_seed);
        window.global::<Theme>().set_preference(theme);
        window.global::<Theme>().set_seed(theme_seed);
        state.set_library_error(SharedString::new());
        state.set_loading(false);

        match editor_fields {
            Some((design_id, name, kind, project_name)) => {
                state.set_editor_open(true);
                state.set_editor_design_id(design_id);
                state.set_editor_design_name(name);
                state.set_editor_kind(kind);
                state.set_editor_project_name(project_name);
            }
            None => {
                let had_editor = self.editor.borrow_mut().take().is_some();
                self.render_generation
                    .set(self.render_generation.get().wrapping_add(1));
                *self.render_doc_cache.borrow_mut() = None;
                *self.inline_edit.borrow_mut() = None;
                *self.editor_ui_cache.borrow_mut() = None;
                *self.design_system_key.borrow_mut() = None;
                *self.active_variable_collection.borrow_mut() = None;
                *self.pointer.borrow_mut() = PointerState::default();
                self.tool_undo.borrow_mut().clear();
                self.tool_redo.borrow_mut().clear();
                state.set_design_system_open(false);
                state.set_editor_open(false);
                state.set_editor_design_id(SharedString::new());
                state.set_editor_design_name(SharedString::new());
                state.set_editor_kind(DocKind::Design);
                state.set_editor_project_name(SharedString::new());
                state.set_canvas_ready(false);
                state.set_layers(ModelRc::new(VecModel::from(Vec::new())));
                state.set_layers_count(0);
                state.set_pages(ModelRc::new(VecModel::from(Vec::new())));
                state.set_has_selection(false);
                state.set_selection_overlay_active(false);
                state.set_selection_overlay_rotation(0.0);
                state.set_inline_edit_active(false);
                state.set_inline_edit_selection_rects(ModelRc::new(VecModel::from(Vec::new())));
                state.set_marquee_active(false);
                state.set_tool_hint(SharedString::new());
                if had_editor {
                    state.set_canvas_image(Image::default());
                }
            }
        }
        if locale_changed {
            if self.editor.borrow().is_some() {
                self.sync_editor_ui();
            }
            self.sync_ai_ui();
        }
        self.sync_tabs_ui();
        self.sync_command_palette(false);
    }

    fn after_editor_change(&self) {
        self.sync_editor_ui();
        let async_canvas = self.render_worker.borrow().is_some();
        let heavy = self.editor.borrow().as_ref().is_some_and(|active| {
            let document = active.editor.document();
            document.node_count() > 300 || document.images().count() > 4
        });
        if async_canvas && heavy {
            self.draft_from_load.set(true);
            self.mark_interaction();
            self.render_canvas_with_quality(true);
        } else {
            self.draft_from_load.set(false);
            self.render_canvas();
        }
    }

    fn sync_editor_ui(&self) {
        self.ui_sync_dirty.set(false);
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let pointer = *self.pointer.borrow();
        let locale = self.locale.get();
        let pointer_active = !matches!(pointer.mode, DragMode::None);
        let (mut ui, rebuild_layers, rebuild_pages, rebuild_selection) = {
            let editor = self.editor.borrow();
            let Some(active) = editor.as_ref() else {
                return;
            };
            let key = EditorUiKey::from_active(active, locale);
            let mut cache = self.editor_ui_cache.borrow_mut();
            let (rebuild_layers, rebuild_pages, rebuild_selection) = match cache.as_ref() {
                None => (true, true, true),
                Some(cached) => {
                    let same_design_page = cached.key.design_id == key.design_id
                        && cached.key.current_page == key.current_page;
                    let revision_changed = cached.key.revision != key.revision;
                    let tree_changed = cached.key.tree_version != key.tree_version;
                    let selection_changed = cached.key.selection != key.selection;
                    let layers_changed = !same_design_page
                        || selection_changed
                        || tree_changed
                        || (!pointer_active
                            && revision_changed
                            && !layers_match(active, &cached.layers));
                    let pages_changed = !same_design_page
                        || (!pointer_active
                            && revision_changed
                            && !pages_match(active, &cached.pages));
                    let selection_ui_changed = cached.key != key || pointer_active;
                    (layers_changed, pages_changed, selection_ui_changed)
                }
            };
            let mut ui = EditorUi::base_from_active(active, &pointer, locale);
            let mut new_layers = None;
            let mut new_pages = None;
            if rebuild_layers {
                let (layers, cached) = build_layers(active);
                ui.layers = layers;
                new_layers = Some(cached);
            }
            if rebuild_pages {
                let (pages, cached) = build_pages(active);
                ui.pages = pages;
                new_pages = Some(cached);
            }
            if rebuild_selection {
                ui.selection = active.editor.primary_selection().and_then(|selected| {
                    let node = active.editor.document().get(selected)?;
                    let transform = pointer.preview_local(selected).unwrap_or(node.transform);
                    Some(selection_ui(node, transform, locale))
                });
            }
            match cache.as_mut() {
                Some(cached) => {
                    if let Some(layers) = new_layers {
                        cached.layers = layers;
                    }
                    if let Some(pages) = new_pages {
                        cached.pages = pages;
                    }
                    cached.key = key;
                }
                None => {
                    *cache = Some(EditorUiCache {
                        key,
                        layers: new_layers.unwrap_or_default(),
                        pages: new_pages.unwrap_or_default(),
                    });
                }
            }
            (ui, rebuild_layers, rebuild_pages, rebuild_selection)
        };
        ui.can_undo |= !self.tool_undo.borrow().is_empty();
        ui.can_redo |= !self.tool_redo.borrow().is_empty();
        let state = window.global::<AppState>();
        let (canvas_width, canvas_height) = self.canvas_size.get();
        state.set_ruler_ticks_x(ModelRc::new(VecModel::from(build_ruler_ticks(
            ui.viewport.pan.x,
            ui.viewport.zoom,
            canvas_width,
        ))));
        state.set_ruler_ticks_y(ModelRc::new(VecModel::from(build_ruler_ticks(
            ui.viewport.pan.y,
            ui.viewport.zoom,
            canvas_height,
        ))));
        state.set_editor_open(true);
        state.set_editor_design_id(ui.design_id);
        state.set_editor_design_name(ui.name);
        state.set_editor_kind(ui_doc_kind(ui.kind));
        state.set_editor_project_name(ui.project_name);
        if rebuild_layers {
            let layer_count = ui.layers.iter().filter(|layer| !layer.is_page).count();
            state.set_layers_count(i32::try_from(layer_count).unwrap_or(i32::MAX));
            state.set_layers(ModelRc::new(VecModel::from(ui.layers)));
        }
        if rebuild_pages {
            state.set_pages(ModelRc::new(VecModel::from(ui.pages)));
        }
        state.set_active_tool(ui.active_tool);
        state.set_can_undo(ui.can_undo);
        state.set_can_redo(ui.can_redo);
        state.set_editor_dirty(ui.dirty);
        state.set_editor_zoom_label(ui.zoom_label);
        state.set_editor_page_label(ui.page_label);
        state.set_tool_hint(ui.tool_hint.into());
        state.set_canvas_cursor_mode(ui.cursor_mode);
        match ui.selection_overlay {
            Some((x, y, w, h, rotation)) => {
                state.set_selection_overlay_active(true);
                state.set_selection_overlay_x(x);
                state.set_selection_overlay_y(y);
                state.set_selection_overlay_w(w);
                state.set_selection_overlay_h(h);
                state.set_selection_overlay_rotation(rotation);
            }
            None => {
                state.set_selection_overlay_active(false);
                state.set_selection_overlay_rotation(0.0);
            }
        }
        match self.pointer.borrow().preview_rect(ui.viewport) {
            Some((x, y, w, h)) => {
                state.set_marquee_active(true);
                state.set_marquee_x(x);
                state.set_marquee_y(y);
                state.set_marquee_w(w);
                state.set_marquee_h(h);
            }
            None => state.set_marquee_active(false),
        }
        if rebuild_selection {
            match ui.selection {
                Some(selection) => {
                    state.set_has_selection(true);
                    state.set_selection_kind_label(selection.kind_label.into());
                    state.set_selection_icon(selection.icon);
                    state.set_selection_opacity_label(selection.opacity_label);
                    state.set_selection_visible(selection.visible);
                    state.set_selection_locked(selection.locked);
                    state.set_selection_name_edit(selection.name);
                    state.set_selection_x_edit(selection.x);
                    state.set_selection_y_edit(selection.y);
                    state.set_selection_w_edit(selection.w);
                    state.set_selection_h_edit(selection.h);
                    state.set_selection_opacity_edit(selection.opacity_edit);
                    state.set_selection_fill_edit(selection.fill.solid_hex);
                    state.set_selection_fill_swatch(selection.fill.solid_color);
                    state.set_selection_fill_kind(selection.fill.kind);
                    state.set_selection_gradient_stop1_color_edit(selection.fill.stop1_color);
                    state.set_selection_gradient_stop1_position_edit(selection.fill.stop1_position);
                    state.set_selection_gradient_stop1_swatch(selection.fill.stop1_swatch);
                    state.set_selection_gradient_stop2_color_edit(selection.fill.stop2_color);
                    state.set_selection_gradient_stop2_position_edit(selection.fill.stop2_position);
                    state.set_selection_gradient_stop2_swatch(selection.fill.stop2_swatch);
                    state.set_selection_gradient_stop3_enabled(selection.fill.stop3_enabled);
                    state.set_selection_gradient_stop3_color_edit(selection.fill.stop3_color);
                    state.set_selection_gradient_stop3_position_edit(selection.fill.stop3_position);
                    state.set_selection_gradient_stop3_swatch(selection.fill.stop3_swatch);
                    state.set_selection_gradient_angle_edit(selection.fill.angle);
                    state.set_selection_gradient_center_x_edit(selection.fill.center_x);
                    state.set_selection_gradient_center_y_edit(selection.fill.center_y);
                    state.set_selection_gradient_radius_edit(selection.fill.radius);
                    state.set_selection_stroke_enabled(selection.stroke.enabled);
                    state.set_selection_stroke_color_edit(selection.stroke.color_hex);
                    state.set_selection_stroke_width_edit(selection.stroke.width);
                    state.set_selection_stroke_swatch(selection.stroke.color);
                    state.set_selection_supports_radius(selection.supports_radius);
                    state.set_selection_corner_radius_edit(selection.corner_radius_edit);
                    state.set_selection_rotation_edit(selection.rotation_edit);
                    match selection.text {
                        Some(text) => {
                            state.set_selection_has_text(true);
                            state.set_selection_text_edit(text.content);
                            state.set_selection_text_size_edit(text.size);
                            state.set_selection_text_weight_edit(text.weight);
                            state.set_selection_text_weight(text.weight_int);
                            state.set_selection_text_family(text.family);
                            state.set_selection_text_align(text.align.into());
                            state.set_selection_text_vertical_align(text.vertical_align.into());
                            state.set_selection_text_italic(text.italic);
                            state.set_selection_text_letter_spacing_edit(text.letter_spacing);
                            state.set_selection_text_line_height(text.line_height);
                        }
                        None => {
                            state.set_selection_has_text(false);
                            state.set_selection_text_edit(SharedString::new());
                            state.set_selection_text_size_edit(SharedString::new());
                            state.set_selection_text_weight_edit(SharedString::new());
                            state.set_selection_text_weight(400);
                            state.set_selection_text_family(SharedString::new());
                            state.set_selection_text_align(SharedString::new());
                            state.set_selection_text_vertical_align(SharedString::new());
                            state.set_selection_text_italic(false);
                            state.set_selection_text_letter_spacing_edit(SharedString::from("0"));
                            state.set_selection_text_line_height(SharedString::new());
                        }
                    }
                }
                None => {
                    state.set_has_selection(false);
                    state.set_selection_kind_label(SharedString::new());
                    state.set_selection_icon(IconName::Square);
                    state.set_selection_opacity_label(SharedString::from("100%"));
                    state.set_selection_visible(true);
                    state.set_selection_locked(false);
                    state.set_selection_name_edit(SharedString::new());
                    state.set_selection_x_edit(SharedString::new());
                    state.set_selection_y_edit(SharedString::new());
                    state.set_selection_w_edit(SharedString::new());
                    state.set_selection_h_edit(SharedString::new());
                    state.set_selection_opacity_edit(SharedString::from("100"));
                    state.set_selection_fill_edit(SharedString::new());
                    state.set_selection_fill_swatch(slint::Color::from_argb_u8(0, 0, 0, 0));
                    state.set_selection_fill_kind(UiFillKind::Solid);
                    state.set_selection_gradient_stop1_color_edit(SharedString::new());
                    state.set_selection_gradient_stop1_position_edit(SharedString::from("0"));
                    state.set_selection_gradient_stop1_swatch(slint::Color::from_argb_u8(
                        0, 0, 0, 0,
                    ));
                    state.set_selection_gradient_stop2_color_edit(SharedString::new());
                    state.set_selection_gradient_stop2_position_edit(SharedString::from("100"));
                    state.set_selection_gradient_stop2_swatch(slint::Color::from_argb_u8(
                        0, 0, 0, 0,
                    ));
                    state.set_selection_gradient_stop3_enabled(false);
                    state.set_selection_gradient_stop3_color_edit(SharedString::new());
                    state.set_selection_gradient_stop3_position_edit(SharedString::from("100"));
                    state.set_selection_gradient_stop3_swatch(slint::Color::from_argb_u8(
                        0, 0, 0, 0,
                    ));
                    state.set_selection_gradient_angle_edit(SharedString::from("0"));
                    state.set_selection_gradient_center_x_edit(SharedString::from("50"));
                    state.set_selection_gradient_center_y_edit(SharedString::from("50"));
                    state.set_selection_gradient_radius_edit(SharedString::new());
                    state.set_selection_stroke_enabled(false);
                    state.set_selection_stroke_color_edit(SharedString::new());
                    state.set_selection_stroke_width_edit(SharedString::new());
                    state.set_selection_stroke_swatch(slint::Color::from_argb_u8(0, 0, 0, 0));
                    state.set_selection_supports_radius(true);
                    state.set_selection_corner_radius_edit(SharedString::new());
                    state.set_selection_rotation_edit(SharedString::new());
                    state.set_selection_has_text(false);
                    state.set_selection_text_edit(SharedString::new());
                    state.set_selection_text_size_edit(SharedString::new());
                    state.set_selection_text_weight_edit(SharedString::new());
                    state.set_selection_text_weight(400);
                    state.set_selection_text_family(SharedString::new());
                    state.set_selection_text_align(SharedString::new());
                    state.set_selection_text_vertical_align(SharedString::new());
                    state.set_selection_text_italic(false);
                    state.set_selection_text_letter_spacing_edit(SharedString::from("0"));
                    state.set_selection_text_line_height(SharedString::new());
                }
            }
        }
        self.push_inline_edit_ui(&state);
        if self.inline_edit.borrow().is_some() {
            state.set_selection_overlay_active(false);
            state.set_selection_overlay_rotation(0.0);
        }
        if state.get_design_system_open() && !pointer_active {
            self.sync_design_system_ui(false);
        }
        self.sync_command_palette(false);
    }

    fn sync_design_system_ui(&self, force: bool) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let state = window.global::<AppState>();
        let (colors, fonts, components, collections, variables, variable_count, active_label) = {
            let editor = self.editor.borrow();
            let Some(active) = editor.as_ref() else {
                return;
            };
            let document = active.editor.document();
            let active_id = self.active_variable_collection.borrow().clone();
            let selected_collection = active_id
                .as_deref()
                .and_then(|id| {
                    document
                        .get_variable_collection(&VariableCollectionId::new(id))
                        .map(|collection| collection.id.clone())
                })
                .or_else(|| document.variable_collections().keys().next().cloned());
            let active_key = selected_collection
                .as_ref()
                .map_or_else(String::new, ToString::to_string);
            let key = (
                active.design_id,
                document.revision(),
                self.locale.get(),
                active_key.clone(),
            );
            if !force && self.design_system_key.borrow().as_ref() == Some(&key) {
                return;
            }
            if active_id.as_deref() != Some(active_key.as_str()) {
                *self.active_variable_collection.borrow_mut() = if active_key.is_empty() {
                    None
                } else {
                    Some(active_key.clone())
                };
            }
            let mut color_map: std::collections::BTreeMap<String, (Color, usize)> =
                std::collections::BTreeMap::new();
            let mut font_map: std::collections::BTreeMap<
                String,
                (usize, std::collections::BTreeSet<u16>),
            > = std::collections::BTreeMap::new();
            let mut component_map: std::collections::BTreeMap<
                NodeId,
                (String, &'static str, usize),
            > = std::collections::BTreeMap::new();
            for node in document.nodes() {
                for paint in node
                    .fills
                    .iter()
                    .chain(node.strokes.iter().map(|s| &s.paint))
                {
                    if paint.visible
                        && let PaintKind::Solid(color) = &paint.kind
                    {
                        let hex = inspector::color_hex(*color);
                        color_map
                            .entry(hex)
                            .and_modify(|(_, count)| *count += 1)
                            .or_insert((*color, 1));
                    }
                }
                if let Some(text) = node.text.as_deref() {
                    font_map
                        .entry(text.font_family.to_string())
                        .and_modify(|(count, weights)| {
                            *count += 1;
                            weights.insert(text.font_weight);
                        })
                        .or_insert_with(|| {
                            let mut weights = std::collections::BTreeSet::new();
                            weights.insert(text.font_weight);
                            (1, weights)
                        });
                }
                match node.kind {
                    NodeKind::Component => {
                        component_map.insert(node.id, (node.name.to_string(), "Component", 0));
                    }
                    NodeKind::ComponentSet => {
                        component_map.insert(node.id, (node.name.to_string(), "Component set", 0));
                    }
                    _ => {}
                }
            }
            for node in document.nodes() {
                if node.kind == NodeKind::Instance
                    && let Some(component) = node.component_id
                {
                    if let Some(entry) = component_map.get_mut(&component) {
                        entry.2 += 1;
                    } else {
                        component_map
                            .insert(component, (String::from("Component"), "Component", 1));
                    }
                }
            }
            let mut colors: Vec<DesignColorItem> = color_map
                .into_iter()
                .map(|(hex, (color, count))| DesignColorItem {
                    hex: hex.into(),
                    swatch: inspector::color_to_slint(color),
                    usage: count.to_string().into(),
                })
                .collect();
            colors
                .sort_by(|left, right| right.usage.cmp(&left.usage).then(left.hex.cmp(&right.hex)));
            let fonts: Vec<DesignFontItem> = font_map
                .into_iter()
                .map(|(family, (count, weights))| DesignFontItem {
                    family: family.into(),
                    usage: count.to_string().into(),
                    styles: weights
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                        .into(),
                })
                .collect();
            let components: Vec<DesignComponentItem> = component_map
                .into_iter()
                .map(|(id, (name, kind_label, instances))| DesignComponentItem {
                    id: model::shared_display(id),
                    name: name.into(),
                    kind_label: kind_label.into(),
                    instances: instances.to_string().into(),
                })
                .collect();
            let variable_collections: Vec<VariableCollectionItem> = document
                .variable_collections()
                .values()
                .map(|collection| {
                    let mode = document
                        .active_variable_mode(&collection.id)
                        .unwrap_or(&collection.default_mode);
                    VariableCollectionItem {
                        id: collection.id.to_string().into(),
                        name: collection.name.as_str().into(),
                        active_mode_id: mode.to_string().into(),
                        active_mode_label: collection.mode_name(mode).unwrap_or("Default").into(),
                        variable_count: document
                            .collection_variables(&collection.id)
                            .len()
                            .to_string()
                            .into(),
                        active: selected_collection.as_ref() == Some(&collection.id),
                    }
                })
                .collect();
            let mut variables = Vec::new();
            let mut active_label = String::new();
            if let Some(collection_id) = selected_collection.as_ref()
                && let Some(collection) = document.get_variable_collection(collection_id)
            {
                active_label = collection.name.to_string();
                let mode = document
                    .active_variable_mode(&collection.id)
                    .unwrap_or(&collection.default_mode)
                    .clone();
                for variable in document.collection_variables(&collection.id) {
                    let value = variable
                        .values_by_mode
                        .get(&mode)
                        .or_else(|| variable.values_by_mode.get(&collection.default_mode));
                    let is_alias = value.is_some_and(VariableValue::is_alias);
                    let (value_text, swatch, swatch_visible) = match value {
                        Some(VariableValue::Color(color)) => (
                            inspector::color_hex(*color),
                            inspector::color_to_slint(*color),
                            true,
                        ),
                        Some(VariableValue::Float(number)) => (
                            format!("{number}"),
                            slint::Color::from_argb_u8(0, 0, 0, 0),
                            false,
                        ),
                        Some(VariableValue::String(text)) => (
                            text.to_string(),
                            slint::Color::from_argb_u8(0, 0, 0, 0),
                            false,
                        ),
                        Some(VariableValue::Boolean(flag)) => (
                            flag.to_string(),
                            slint::Color::from_argb_u8(0, 0, 0, 0),
                            false,
                        ),
                        Some(VariableValue::Alias(alias)) => (
                            format!("→ {}", alias.variable_id),
                            slint::Color::from_argb_u8(0, 0, 0, 0),
                            false,
                        ),
                        None => (String::new(), slint::Color::from_argb_u8(0, 0, 0, 0), false),
                    };
                    let type_label = match variable.variable_type {
                        VariableType::Color => "Color",
                        VariableType::Float => "Number",
                        VariableType::String => "Text",
                        VariableType::Boolean => "Boolean",
                    };
                    variables.push(VariableItem {
                        id: variable.id.to_string().into(),
                        collection_id: variable.collection_id.to_string().into(),
                        name: variable.name.as_str().into(),
                        r#type: match variable.variable_type {
                            VariableType::Color => 0,
                            VariableType::Float => 1,
                            VariableType::String => 2,
                            VariableType::Boolean => 3,
                        },
                        type_label: type_label.into(),
                        value: value_text.clone().into(),
                        active_mode_value: value_text.into(),
                        is_alias,
                        swatch,
                        swatch_visible,
                    });
                }
            }
            let variable_count = variables.len();
            *self.design_system_key.borrow_mut() = Some(key);
            (
                colors,
                fonts,
                components,
                variable_collections,
                variables,
                variable_count,
                active_label,
            )
        };
        state.set_design_colors(ModelRc::new(VecModel::from(colors)));
        state.set_design_fonts(ModelRc::new(VecModel::from(fonts)));
        state.set_design_components(ModelRc::new(VecModel::from(components)));
        state.set_variable_collections(ModelRc::new(VecModel::from(collections)));
        state.set_variables(ModelRc::new(VecModel::from(variables)));
        state.set_variables_count(i32::try_from(variable_count).unwrap_or(i32::MAX));
        state.set_variables_collection_label(active_label.into());
    }

    fn refresh_design_system_ui(&self) {
        self.sync_design_system_ui(true);
    }

    fn edit_document(&self, action: impl FnOnce(&mut Document) -> Result<(), String>) -> bool {
        let prepared = {
            let editor = self.editor.borrow();
            editor.as_ref().map(|active| {
                (
                    active.editor.document().clone(),
                    active.editor.selection().to_vec(),
                    active.editor.current_page().ok(),
                )
            })
        };
        let Some((mut document, selection, page)) = prepared else {
            self.show_error(self.tr("No document is open."));
            return false;
        };
        if let Err(message) = action(&mut document) {
            self.show_error(message);
            return false;
        }
        match self.replace_editor_document(document, selection, page, true, false) {
            Ok(()) => true,
            Err(message) => {
                self.show_error(message);
                false
            }
        }
    }

    fn push_inline_edit_ui(&self, state: &AppState) {
        let (data, stale) = {
            let inline = self.inline_edit.borrow();
            let editor = self.editor.borrow();
            match (inline.as_ref(), editor.as_ref()) {
                (Some(inline), Some(active)) => {
                    let document = active.editor.document();
                    let node_id = inline.session.node();
                    if !document.contains(node_id)
                        || document.page_of(node_id) != active.editor.state().current_page
                    {
                        (None, true)
                    } else {
                        let transform = document
                            .absolute_transform(node_id)
                            .unwrap_or(Transform::IDENTITY);
                        let viewport = active.editor.viewport();
                        let top_left =
                            viewport.world_to_screen(Point::new(transform.x, transform.y));
                        let zoom = viewport.zoom;
                        let (offset_x, offset_y) = inline.session.content_offset();
                        let selection_rects = inline
                            .session
                            .selection_rects()
                            .into_iter()
                            .map(|rect| InlineSelectionRect {
                                x: (rect.x + offset_x) * zoom,
                                y: (rect.y + offset_y) * zoom,
                                w: rect.width * zoom,
                                h: rect.height * zoom,
                            })
                            .collect();
                        let color = document
                            .get(node_id)
                            .and_then(inspector::solid_fill_color)
                            .map_or_else(
                                || slint::Color::from_rgb_u8(0x1f, 0x23, 0x28),
                                color_to_slint,
                            );
                        (
                            Some(InlineEditUi {
                                x: top_left.x,
                                y: top_left.y,
                                w: transform.width * zoom,
                                h: transform.height * zoom,
                                rotation: transform.rotation,
                                text: inline.session.text().to_owned(),
                                anchor: i32::try_from(inline.session.anchor()).unwrap_or(i32::MAX),
                                focus: i32::try_from(inline.session.focus()).unwrap_or(i32::MAX),
                                revision: inline.revision,
                                font_family: inline.payload.font_family.to_string(),
                                font_size: inline.payload.font_size * zoom,
                                font_weight: i32::from(inline.payload.font_weight),
                                font_italic: inline.payload.italic,
                                color,
                                horizontal_align: match inline.payload.align {
                                    TextAlign::Left | TextAlign::Justified => 0,
                                    TextAlign::Center => 1,
                                    TextAlign::Right => 2,
                                },
                                vertical_align: match inline.payload.vertical_align {
                                    VerticalAlign::Top => 0,
                                    VerticalAlign::Center => 1,
                                    VerticalAlign::Bottom => 2,
                                },
                                line_height_factor: inline.session.line_height_factor(),
                                letter_spacing: inline.payload.letter_spacing * zoom,
                                selection_rects,
                            }),
                            false,
                        )
                    }
                }
                _ => (None, false),
            }
        };
        if stale {
            *self.inline_edit.borrow_mut() = None;
        }
        match data {
            Some(ui) => {
                state.set_inline_edit_x(ui.x);
                state.set_inline_edit_y(ui.y);
                state.set_inline_edit_w(ui.w);
                state.set_inline_edit_h(ui.h);
                state.set_inline_edit_rotation(ui.rotation);
                state.set_inline_edit_text(ui.text.into());
                state.set_inline_edit_anchor(ui.anchor);
                state.set_inline_edit_focus(ui.focus);
                state.set_inline_edit_revision(ui.revision);
                state.set_inline_edit_font_family(ui.font_family.into());
                state.set_inline_edit_font_size(ui.font_size);
                state.set_inline_edit_font_weight(ui.font_weight);
                state.set_inline_edit_font_italic(ui.font_italic);
                state.set_inline_edit_color(ui.color);
                state.set_inline_edit_horizontal_align(ui.horizontal_align);
                state.set_inline_edit_vertical_align(ui.vertical_align);
                state.set_inline_edit_line_height_factor(ui.line_height_factor);
                state.set_inline_edit_letter_spacing(ui.letter_spacing);
                state.set_inline_edit_selection_rects(ModelRc::new(VecModel::from(
                    ui.selection_rects,
                )));
                state.set_inline_edit_active(true);
            }
            None => {
                state.set_inline_edit_active(false);
                state.set_inline_edit_text("".into());
                state.set_inline_edit_anchor(0);
                state.set_inline_edit_focus(0);
                state.set_inline_edit_selection_rects(ModelRc::new(VecModel::from(Vec::new())));
                state.set_inline_edit_rotation(0.0);
            }
        }
    }

    fn sync_command_palette(&self, reset_selection: bool) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let state = window.global::<AppState>();
        if !state.get_command_palette_open() {
            if state.get_command_palette_commands().row_count() != 0 {
                state.set_command_palette_commands(ModelRc::new(VecModel::from(Vec::new())));
            }
            if state.get_command_palette_selected() != 0 {
                state.set_command_palette_selected(0);
            }
            return;
        }
        let editor_open = state.get_editor_open();
        let has_selection = state.get_has_selection();
        let can_undo = state.get_can_undo();
        let can_redo = state.get_can_redo();
        let dark = window.global::<Theme>().get_dark();
        let query = state.get_command_palette_query();
        let commands = palette_commands(
            self.locale.get(),
            editor_open,
            has_selection,
            can_undo,
            can_redo,
            dark,
            query.as_str(),
        );
        let first_enabled = commands
            .iter()
            .position(|command| command.enabled)
            .map_or(0, |index| i32::try_from(index).unwrap_or(i32::MAX));
        let current = state.get_command_palette_selected();
        let selection_valid = usize::try_from(current)
            .ok()
            .and_then(|index| commands.get(index))
            .is_some_and(|command| command.enabled);
        let selected = if reset_selection || !selection_valid {
            first_enabled
        } else {
            current
        };
        state.set_command_palette_commands(ModelRc::new(VecModel::from(commands)));
        state.set_command_palette_selected(selected);
    }

    fn open_command_palette(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let state = window.global::<AppState>();
        state.set_command_palette_query("".into());
        state.set_command_palette_open(true);
        self.sync_command_palette(true);
    }

    fn close_command_palette(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let state = window.global::<AppState>();
        state.set_command_palette_open(false);
        state.set_command_palette_query("".into());
        state.set_command_palette_commands(ModelRc::new(VecModel::from(Vec::new())));
        state.set_command_palette_selected(0);
    }

    fn set_command_palette_query(&self, query: String) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let state = window.global::<AppState>();
        state.set_command_palette_query(query.into());
        self.sync_command_palette(true);
    }

    fn move_command_palette_selection(&self, delta: i32) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let state = window.global::<AppState>();
        if !state.get_command_palette_open() || delta == 0 {
            return;
        }
        let commands = state.get_command_palette_commands();
        let len = commands.row_count();
        if len == 0 {
            return;
        }
        let len_i32 = i32::try_from(len).unwrap_or(i32::MAX);
        let step = delta.signum();
        let mut current = state.get_command_palette_selected();
        for _ in 0..len {
            current = (current + step).rem_euclid(len_i32);
            if usize::try_from(current)
                .ok()
                .and_then(|index| commands.row_data(index))
                .is_some_and(|command| command.enabled)
            {
                state.set_command_palette_selected(current);
                return;
            }
        }
    }

    fn run_command_palette(&self, index: i32) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let state = window.global::<AppState>();
        if !state.get_command_palette_open() {
            return;
        }
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        let Some(command) = state.get_command_palette_commands().row_data(index) else {
            return;
        };
        if !command.enabled {
            return;
        }
        let id = command.id.to_string();
        self.close_command_palette();
        self.execute_palette_command(id.as_str());
    }

    fn execute_palette_command(&self, id: &str) {
        match id {
            "new-design" => self.dispatch(Command::CreateDesign {
                project_id: None,
                name: self.tr("Untitled design"),
                kind: DesignKind::Design,
                open: true,
            }),
            "new-board" => self.dispatch(Command::CreateDesign {
                project_id: None,
                name: self.tr("Untitled board"),
                kind: DesignKind::Board,
                open: true,
            }),
            "new-slides" => self.dispatch(Command::CreateDesign {
                project_id: None,
                name: self.tr("Untitled slides"),
                kind: DesignKind::Slides,
                open: true,
            }),
            "open" | "back-to-library" => self.close_editor(),
            "open-file" => self.open_file_dialog(),
            "save" => self.save_open_document(),
            "copy" => self.copy_selection(false),
            "cut" => self.copy_selection(true),
            "paste" => self.paste_clipboard(),
            "export-png" => self.export_with_dialog("png"),
            "export-svg" => self.export_with_dialog("svg"),
            "undo" => self.undo_editor(),
            "redo" => self.redo_editor(),
            "duplicate" => self.with_editor(
                |active| {
                    let _copies = active.editor.duplicate_selection()?;
                    Ok(())
                },
                true,
            ),
            "delete" => self.with_editor(
                |active| {
                    let _deleted = active.editor.delete_selection()?;
                    Ok(())
                },
                true,
            ),
            "group" => self.with_editor(
                |active| {
                    let _group = active.editor.group_selection()?;
                    Ok(())
                },
                true,
            ),
            "ungroup" => self.with_editor(
                |active| {
                    let _released = active.editor.ungroup_selection()?;
                    Ok(())
                },
                true,
            ),
            "bring-to-front" => self.with_editor(
                |active| {
                    active.editor.bring_selection_to_front()?;
                    Ok(())
                },
                true,
            ),
            "send-to-back" => self.with_editor(
                |active| {
                    active.editor.send_selection_to_back()?;
                    Ok(())
                },
                true,
            ),
            "zoom-in" => self.with_editor(
                |active| {
                    active.editor.zoom_by(ZOOM_STEP)?;
                    Ok(())
                },
                true,
            ),
            "zoom-out" => self.with_editor(
                |active| {
                    active.editor.zoom_by(1.0 / ZOOM_STEP)?;
                    Ok(())
                },
                true,
            ),
            "zoom-fit" => {
                let (width, height) = self.canvas_size.get();
                self.with_editor(
                    |active| {
                        active
                            .editor
                            .fit_to_page(Size::new(width, height), FIT_PADDING)?;
                        Ok(())
                    },
                    true,
                );
            }
            "toggle-theme" => {
                let dark = self
                    .window
                    .upgrade()
                    .is_some_and(|window| window.global::<Theme>().get_dark());
                let mode = if dark {
                    ThemePreference::Light
                } else {
                    ThemePreference::Dark
                };
                self.dispatch(Command::SetTheme(core_theme(mode)));
                if self.editor.borrow().is_some() {
                    self.render_canvas();
                }
            }
            _ => {}
        }
    }

    fn render_document_snapshot(
        &self,
        design_id: DesignId,
        document: &Document,
        hidden: Option<NodeId>,
    ) -> Arc<Document> {
        if let Some(node) = hidden {
            let mut copy = document.clone();
            let _hidden = copy.set_visible(node, false);
            return Arc::new(copy);
        }
        let revision = document.revision();
        let mut cache = self.render_doc_cache.borrow_mut();
        if let Some((id, cached_revision, snapshot)) = cache.as_ref()
            && *id == design_id
            && *cached_revision == revision
        {
            return Arc::clone(snapshot);
        }
        let snapshot = Arc::new(document.clone());
        *cache = Some((design_id, revision, Arc::clone(&snapshot)));
        snapshot
    }

    fn report_render_error(&self, error: &str) {
        let message = self.trf("Could not render the canvas: {0}", &[error]);
        let mut last = self.last_render_error.borrow_mut();
        if last.as_deref() != Some(message.as_str()) {
            *last = Some(message.clone());
            drop(last);
            self.show_error(message);
        }
    }

    fn poll_render_outputs(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let mut outputs = Vec::new();
        {
            let worker = self.render_worker.borrow();
            let Some(worker) = worker.as_ref() else {
                return;
            };
            while let Some(output) = worker.try_recv() {
                outputs.push(output);
            }
        }
        for output in outputs {
            match output {
                RenderOutput::Frame {
                    generation,
                    frame,
                    elapsed,
                } => {
                    if elapsed > Duration::from_millis(140) {
                        self.adaptive_quality.set(INTERACTION_RENDER_QUALITY);
                    } else if elapsed < Duration::from_millis(45)
                        && self.adaptive_quality.get() < 1.0
                    {
                        self.adaptive_quality.set(1.0);
                    }
                    let was_draft_load = self.draft_from_load.replace(false);
                    if generation != self.render_generation.get() {
                        continue;
                    }
                    match frame.into_slint_image() {
                        Ok(image) => {
                            let state = window.global::<AppState>();
                            state.set_canvas_image(image);
                            state.set_canvas_ready(true);
                            *self.last_render_error.borrow_mut() = None;
                        }
                        Err(error) => self.report_render_error(&error.to_string()),
                    }
                    if was_draft_load && elapsed <= Duration::from_millis(140) {
                        self.render_canvas();
                    }
                }
                RenderOutput::Error {
                    generation,
                    message,
                } => {
                    if generation == self.render_generation.get() {
                        self.report_render_error(&message);
                    }
                }
            }
        }
    }

    fn render_canvas(&self) {
        self.render_canvas_with_quality(false);
    }

    fn render_canvas_with_quality(&self, draft: bool) {
        self.render_dirty.set(false);
        if !draft {
            self.needs_final_render.set(false);
        }
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let background = if window.global::<Theme>().get_dark() {
            Color::from_rgb8(0x14, 0x12, 0x18)
        } else {
            Color::from_rgb8(0xfe, 0xf7, 0xff)
        };
        let scale = window.window().scale_factor();
        let (logical_w, logical_h) = self.canvas_size.get();
        let quality = if draft {
            INTERACTION_RENDER_QUALITY
        } else {
            self.adaptive_quality.get()
        };
        if self.render_worker.borrow().is_some() {
            let prepared = {
                let editor = self.editor.borrow();
                let Some(active) = editor.as_ref() else {
                    return;
                };
                let Ok(page) = active.editor.current_page() else {
                    return;
                };
                let hidden = self
                    .inline_edit
                    .borrow()
                    .as_ref()
                    .map(|inline| inline.session.node());
                let document = self.render_document_snapshot(
                    active.design_id,
                    active.editor.document(),
                    hidden,
                );
                (page, active.editor.viewport(), document)
            };
            let (page, viewport, document) = prepared;
            let generation = self.render_generation.get().wrapping_add(1);
            self.render_generation.set(generation);
            let worker = self.render_worker.borrow();
            if let Some(worker) = worker.as_ref() {
                worker.request(RenderRequest {
                    generation,
                    document,
                    page,
                    viewport,
                    background,
                    quality,
                    logical_size: (logical_w, logical_h),
                    pixel_scale: scale,
                });
            }
            return;
        }
        let hidden_node = self
            .inline_edit
            .borrow()
            .as_ref()
            .map(|inline| inline.session.node());
        let frame_result = {
            let editor = self.editor.borrow();
            let Some(active) = editor.as_ref() else {
                return;
            };
            let Ok(page) = active.editor.current_page() else {
                return;
            };
            let viewport = active.editor.viewport();
            let mut hidden_document;
            let document = if let Some(node) = hidden_node {
                hidden_document = active.editor.document().clone();
                let _hidden = hidden_document.set_visible(node, false);
                &hidden_document
            } else {
                active.editor.document()
            };
            let mut canvas = self.canvas.borrow_mut();
            canvas.set_viewport_size(logical_w, logical_h, scale);
            canvas.render_with_quality(document, page, viewport, background, quality)
        };
        match frame_result {
            Ok(frame) => {
                let state = window.global::<AppState>();
                state.set_canvas_image(frame.image);
                state.set_canvas_ready(true);
                *self.last_render_error.borrow_mut() = None;
            }
            Err(error) => self.report_render_error(&error.to_string()),
        }
    }

    fn with_editor(
        &self,
        action: impl FnOnce(&mut ActiveEditor) -> Result<(), EditorError>,
        render: bool,
    ) {
        self.with_editor_internal(action, Some(render));
    }

    fn with_editor_deferred(
        &self,
        action: impl FnOnce(&mut ActiveEditor) -> Result<(), EditorError>,
    ) {
        self.with_editor_internal(action, None);
    }

    fn with_editor_internal(
        &self,
        action: impl FnOnce(&mut ActiveEditor) -> Result<(), EditorError>,
        render: Option<bool>,
    ) {
        if self.inline_edit.borrow().is_some() {
            self.finish_inline_edit(true);
        }
        let outcome = {
            let mut editor = self.editor.borrow_mut();
            let Some(active) = editor.as_mut() else {
                return;
            };
            action(active).map_err(editor_error)
        };
        if let Err(message) = outcome {
            self.show_error(message);
            return;
        }
        *self.pointer.borrow_mut() = PointerState::default();
        match render {
            Some(render) => {
                self.sync_editor_ui();
                if render {
                    self.render_canvas();
                }
            }
            None => {
                self.ui_sync_dirty.set(true);
                self.render_dirty.set(true);
            }
        }
    }

    fn with_selected_node<R>(&self, action: impl FnOnce(&Node) -> R) -> Option<R> {
        let editor = self.editor.borrow();
        let active = editor.as_ref()?;
        let primary = active.editor.primary_selection()?;
        active.editor.document().get(primary).map(action)
    }

    #[cfg(test)]
    fn selected_primary_node(&self) -> Option<Node> {
        self.with_selected_node(Node::clone)
    }

    fn start_inline_edit(&self) {
        if self.inline_edit.borrow().is_some() {
            return;
        }
        let prepared = {
            let editor = self.editor.borrow();
            let Some(active) = editor.as_ref() else {
                return;
            };
            let Some(node_id) = active.editor.primary_selection() else {
                return;
            };
            let Some(node) = active.editor.document().get(node_id) else {
                return;
            };
            if !node.kind.supports_text() {
                return;
            }
            let payload = node.text.as_deref().cloned().unwrap_or_default();
            Some((
                node_id,
                payload,
                node.transform.width,
                node.transform.height,
            ))
        };
        if let Some((node_id, payload, width, height)) = prepared {
            self.open_inline_edit(node_id, payload, width, height, None);
        }
    }

    fn start_inline_edit_from_point(&self, x: f32, y: f32) {
        if self.inline_edit.borrow().is_some() {
            return;
        }
        let mut error = None;
        let prepared = {
            let mut editor = self.editor.borrow_mut();
            let Some(active) = editor.as_mut() else {
                return;
            };
            if active.editor.active_tool() != Tool::Select {
                return;
            }
            let Ok(page) = active.editor.current_page() else {
                return;
            };
            let viewport = active.editor.viewport();
            let world = viewport.screen_to_world(Point::new(x, y));
            let Some(hit) = hit_test(active.editor.document(), page, world) else {
                return;
            };
            let Some(node) = active.editor.document().get(hit) else {
                return;
            };
            if !node.kind.supports_text() {
                return;
            }
            let payload = node.text.as_deref().cloned().unwrap_or_default();
            let transform = active
                .editor
                .document()
                .absolute_transform(hit)
                .unwrap_or(node.transform);
            let local = world_to_node_local(transform, world);
            let width = node.transform.width;
            let height = node.transform.height;
            match active.editor.select_single(hit) {
                Ok(()) => Some((hit, payload, width, height, local)),
                Err(err) => {
                    error = Some(editor_error(err));
                    None
                }
            }
        };
        if let Some(message) = error {
            self.show_error(message);
            return;
        }
        if let Some((node_id, payload, width, height, local)) = prepared {
            self.open_inline_edit(node_id, payload, width, height, Some(local));
        }
    }

    fn open_inline_edit(
        &self,
        node_id: NodeId,
        payload: TextPayload,
        width: f32,
        height: f32,
        seed: Option<Point>,
    ) {
        let engine = TextEngine::new();
        match InlineTextSession::new(engine, node_id, &payload, width, height) {
            Ok(mut session) => {
                if let Some(point) = seed {
                    let _selected = session.select_word_at(point.x, point.y);
                }
                let revision = self.window.upgrade().map_or(1, |window| {
                    window
                        .global::<AppState>()
                        .get_inline_edit_revision()
                        .saturating_add(1)
                });
                *self.inline_edit.borrow_mut() = Some(InlineEdit {
                    session,
                    original_content: payload.content.to_string(),
                    payload,
                    revision,
                });
                self.sync_editor_ui();
                self.render_canvas();
            }
            Err(error) => {
                self.show_error(
                    self.trf("Could not start text editing: {0}", &[&error.to_string()]),
                );
            }
        }
    }

    fn inline_edit_changed(&self, text: &str, anchor: i32, focus: i32) {
        let outcome = {
            let mut inline = self.inline_edit.borrow_mut();
            let Some(inline) = inline.as_mut() else {
                return;
            };
            let anchor = usize::try_from(anchor).unwrap_or(0);
            let focus = usize::try_from(focus).unwrap_or(0);
            inline
                .session
                .apply_edited_text(text)
                .map_err(|error| self.trf("Could not lay out text: {0}", &[&error.to_string()]))
                .map(|_changed| {
                    let _selection = inline.session.set_selection(anchor, focus);
                })
        };
        match outcome {
            Ok(()) => self.sync_editor_ui(),
            Err(message) => self.show_error(message),
        }
    }

    fn inline_edit_selection_changed(&self, anchor: i32, focus: i32) {
        let changed = {
            let mut inline = self.inline_edit.borrow_mut();
            let Some(inline) = inline.as_mut() else {
                return;
            };
            let anchor = usize::try_from(anchor).unwrap_or(0);
            let focus = usize::try_from(focus).unwrap_or(0);
            inline.session.set_selection(anchor, focus)
        };
        if changed {
            self.sync_editor_ui();
        }
    }

    fn finish_inline_edit(&self, commit: bool) {
        let Some(inline) = self.inline_edit.borrow_mut().take() else {
            return;
        };
        let mut error = None;
        if commit && inline.session.text() != inline.original_content.as_str() {
            let content = inline.session.text().to_owned();
            let mut editor = self.editor.borrow_mut();
            if let Some(active) = editor.as_mut()
                && let Err(err) = active
                    .editor
                    .set_node_text_content(inline.session.node(), content)
            {
                error = Some(editor_error(err));
            }
        }
        if let Some(message) = error {
            self.show_error(message);
        }
        self.sync_editor_ui();
        self.render_canvas();
    }

    fn commit_inline_edit(&self) {
        self.finish_inline_edit(true);
    }

    fn cancel_inline_edit(&self) {
        self.finish_inline_edit(false);
    }

    fn save_open_document(&self) {
        if matches!(&*self.backend.borrow(), Backend::Inline(_)) {
            let Some(design_id) = self.editor.borrow().as_ref().map(|active| active.design_id)
            else {
                return;
            };
            let result = {
                let editor = self.editor.borrow();
                let Some(active) = editor.as_ref() else {
                    return;
                };
                let mut backend = self.backend.borrow_mut();
                let Backend::Inline(core) = &mut *backend else {
                    return;
                };
                core.save_document_data(design_id, active.editor.document())
                    .and_then(|_saved| core.snapshot())
                    .map_err(|error| error.user_message())
            };
            match result {
                Ok(snapshot) => {
                    self.apply_snapshot(snapshot);
                    self.clear_status();
                    self.handle_document_saved(design_id);
                }
                Err(message) => {
                    let _cancelled_close = self.pending_close.replace(false);
                    *self.pending_open_tab.borrow_mut() = None;
                    self.show_error(message);
                }
            }
            return;
        }
        let save = {
            let editor = self.editor.borrow();
            editor
                .as_ref()
                .map(|active| (active.design_id, Box::new(active.editor.document().clone())))
        };
        let Some((design_id, document)) = save else {
            return;
        };
        self.dispatch(Command::SaveDocument {
            design_id,
            document,
        });
    }

    fn close_editor(&self) {
        let dirty = {
            let editor = self.editor.borrow();
            editor.as_ref().is_some_and(ActiveEditor::is_dirty)
        };
        if dirty {
            self.pending_close.set(true);
            self.save_open_document();
        } else {
            self.dispatch(Command::CloseEditor);
        }
    }

    fn set_canvas_size(&self, width: f32, height: f32) {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return;
        }
        let next = (width.clamp(1.0, 16_384.0), height.clamp(1.0, 16_384.0));
        if self.canvas_size.replace(next) == next {
            return;
        }
        if self.editor.borrow().is_some() {
            self.render_canvas();
        }
    }

    fn canvas_pressed(&self, x: f32, y: f32, button: i32) {
        if self.inline_edit.borrow().is_some() {
            self.commit_inline_edit();
        }
        let mut error = None;
        let mut hint = None;
        {
            let mut editor = self.editor.borrow_mut();
            let Some(active) = editor.as_mut() else {
                return;
            };
            let tool = active.editor.active_tool();
            let viewport = active.editor.viewport();
            let screen = Point::new(x, y);
            if button == 1 || tool == Tool::Hand || self.space_pan.get() {
                *self.pointer.borrow_mut() = PointerState {
                    mode: DragMode::Pan {
                        last_x: x,
                        last_y: y,
                    },
                    hover_cursor: -1,
                };
                return;
            }
            if button != 0 {
                return;
            }
            if tool == Tool::Zoom {
                if let Err(err) = active.editor.zoom_by(ZOOM_STEP) {
                    error = Some(editor_error(err));
                }
                *self.pointer.borrow_mut() = PointerState::default();
            } else if let Some(kind) = creation_kind_for_tool(tool) {
                let world = viewport.screen_to_world(screen);
                *self.pointer.borrow_mut() = PointerState {
                    mode: DragMode::CreateShape {
                        kind,
                        start_screen: screen,
                        start_world: world,
                        current_world: world,
                    },
                    hover_cursor: -1,
                };
            } else if tool == Tool::Select {
                let world = viewport.screen_to_world(screen);
                if let Some(hit) = selection_handle_hit(active, screen) {
                    let parent_offset = parent_offset_for(active.editor.document(), hit.id);
                    let mode = match hit.handle {
                        SelectionHandle::Resize(handle) => DragMode::Resize {
                            id: hit.id,
                            handle,
                            start_abs: hit.absolute,
                            start_pointer_world: world,
                            current_abs: hit.absolute,
                            parent_offset,
                        },
                        SelectionHandle::Rotate => DragMode::Rotate {
                            id: hit.id,
                            center_world: Point::new(
                                hit.absolute.x + hit.absolute.width / 2.0,
                                hit.absolute.y + hit.absolute.height / 2.0,
                            ),
                            start_pointer_world: world,
                            start_abs: hit.absolute,
                            current_abs: hit.absolute,
                            parent_offset,
                        },
                    };
                    *self.pointer.borrow_mut() = PointerState {
                        mode,
                        hover_cursor: -1,
                    };
                } else {
                    let page = match active.editor.current_page() {
                        Ok(page) => Some(page),
                        Err(err) => {
                            error = Some(editor_error(err));
                            None
                        }
                    };
                    if let Some(page) = page {
                        if let Some(hit) = hit_test(active.editor.document(), page, world) {
                            if let Err(err) = active.editor.select_single(hit) {
                                error = Some(editor_error(err));
                            }
                            *self.pointer.borrow_mut() = PointerState {
                                mode: DragMode::MoveSelection { last_world: world },
                                hover_cursor: -1,
                            };
                        } else {
                            active.editor.select_none();
                            *self.pointer.borrow_mut() = PointerState {
                                mode: DragMode::Marquee {
                                    start_world: world,
                                    current_world: world,
                                },
                                hover_cursor: -1,
                            };
                        }
                    }
                }
            } else {
                hint = Some(tool_hint(self.locale.get(), tool).to_owned());
                *self.pointer.borrow_mut() = PointerState::default();
            }
        }
        if let Some(message) = error {
            self.show_error(message);
        }
        if let Some(message) = hint {
            self.show_info(message);
        }
        self.sync_editor_ui();
        self.render_canvas();
    }

    fn canvas_dragged(&self, x: f32, y: f32) {
        let mode = self.pointer.borrow().mode;
        let mut error = None;
        let mut changed = false;
        let mut deferred = false;
        match mode {
            DragMode::None => {
                let cursor = self.hover_cursor_at(x, y);
                let mut pointer = self.pointer.borrow_mut();
                if pointer.hover_cursor != cursor {
                    pointer.hover_cursor = cursor;
                    changed = true;
                }
            }
            DragMode::Pan { last_x, last_y } => {
                let dx = x - last_x;
                let dy = y - last_y;
                *self.pointer.borrow_mut() = PointerState {
                    mode: DragMode::Pan {
                        last_x: x,
                        last_y: y,
                    },
                    hover_cursor: -1,
                };
                let mut editor = self.editor.borrow_mut();
                if let Some(active) = editor.as_mut()
                    && let Err(err) = active.editor.pan_by(dx, dy)
                {
                    error = Some(editor_error(err));
                }
                changed = dx != 0.0 || dy != 0.0;
                deferred = changed;
                if changed {
                    self.mark_interaction();
                }
            }
            DragMode::MoveSelection { last_world } => {
                let mut editor = self.editor.borrow_mut();
                if let Some(active) = editor.as_mut() {
                    let world = active.editor.viewport().screen_to_world(Point::new(x, y));
                    let dx = world.x - last_world.x;
                    let dy = world.y - last_world.y;
                    if dx != 0.0 || dy != 0.0 {
                        if let Err(err) = active.editor.move_selection_by(dx, dy) {
                            error = Some(editor_error(err));
                        }
                        *self.pointer.borrow_mut() = PointerState {
                            mode: DragMode::MoveSelection { last_world: world },
                            hover_cursor: -1,
                        };
                        changed = true;
                        deferred = true;
                        self.mark_interaction();
                    }
                }
            }
            DragMode::Marquee { start_world, .. } => {
                let mut editor = self.editor.borrow_mut();
                if let Some(active) = editor.as_mut() {
                    let world = active.editor.viewport().screen_to_world(Point::new(x, y));
                    *self.pointer.borrow_mut() = PointerState {
                        mode: DragMode::Marquee {
                            start_world,
                            current_world: world,
                        },
                        hover_cursor: -1,
                    };
                    changed = true;
                }
            }
            DragMode::CreateShape {
                kind,
                start_screen,
                start_world,
                ..
            } => {
                let mut editor = self.editor.borrow_mut();
                if let Some(active) = editor.as_mut() {
                    let world = active.editor.viewport().screen_to_world(Point::new(x, y));
                    *self.pointer.borrow_mut() = PointerState {
                        mode: DragMode::CreateShape {
                            kind,
                            start_screen,
                            start_world,
                            current_world: world,
                        },
                        hover_cursor: -1,
                    };
                    changed = true;
                }
            }
            DragMode::Resize {
                id,
                handle,
                start_abs,
                start_pointer_world,
                current_abs,
                parent_offset,
            } => {
                let viewport = {
                    let editor = self.editor.borrow();
                    editor.as_ref().map(|active| active.editor.viewport())
                };
                if let Some(viewport) = viewport {
                    let world = viewport.screen_to_world(Point::new(x, y));
                    let delta = Point::new(
                        world.x - start_pointer_world.x,
                        world.y - start_pointer_world.y,
                    );
                    let next_abs = selection::resize_transform(start_abs, handle, delta);
                    if next_abs != current_abs {
                        *self.pointer.borrow_mut() = PointerState {
                            mode: DragMode::Resize {
                                id,
                                handle,
                                start_abs,
                                start_pointer_world,
                                current_abs: next_abs,
                                parent_offset,
                            },
                            hover_cursor: -1,
                        };
                        changed = true;
                    }
                }
            }
            DragMode::Rotate {
                id,
                center_world,
                start_pointer_world,
                start_abs,
                current_abs,
                parent_offset,
            } => {
                let viewport = {
                    let editor = self.editor.borrow();
                    editor.as_ref().map(|active| active.editor.viewport())
                };
                if let Some(viewport) = viewport {
                    let world = viewport.screen_to_world(Point::new(x, y));
                    let next_abs = selection::rotate_transform(
                        start_abs,
                        center_world,
                        start_pointer_world,
                        world,
                        self.shift_held.get(),
                    );
                    if next_abs != current_abs {
                        *self.pointer.borrow_mut() = PointerState {
                            mode: DragMode::Rotate {
                                id,
                                center_world,
                                start_pointer_world,
                                start_abs,
                                current_abs: next_abs,
                                parent_offset,
                            },
                            hover_cursor: -1,
                        };
                        changed = true;
                    }
                }
            }
        }
        if let Some(message) = error {
            self.show_error(message);
        }
        if deferred {
            self.ui_sync_dirty.set(true);
            self.render_dirty.set(true);
        } else if changed {
            self.sync_editor_ui();
        }
    }

    fn canvas_released(&self, x: f32, y: f32, _button: i32) {
        let mode = self.pointer.borrow().mode;
        let mut error = None;
        let mut changed = false;
        match mode {
            DragMode::None | DragMode::Pan { .. } | DragMode::MoveSelection { .. } => {}
            DragMode::Marquee { start_world, .. } => {
                let mut editor = self.editor.borrow_mut();
                if let Some(active) = editor.as_mut() {
                    let world = active.editor.viewport().screen_to_world(Point::new(x, y));
                    let rect = normalize_rect(start_world, world);
                    match active.editor.current_page() {
                        Ok(page) => {
                            let ids = hit_test_rect(active.editor.document(), page, rect);
                            if let Err(err) = active.editor.select(&ids) {
                                error = Some(editor_error(err));
                            }
                        }
                        Err(err) => error = Some(editor_error(err)),
                    }
                    changed = true;
                }
            }
            DragMode::CreateShape {
                kind,
                start_screen,
                start_world,
                ..
            } => {
                let mut editor = self.editor.borrow_mut();
                if let Some(active) = editor.as_mut() {
                    let viewport = active.editor.viewport();
                    let end_world = viewport.screen_to_world(Point::new(x, y));
                    let screen_distance =
                        (x - start_screen.x).abs().max((y - start_screen.y).abs());
                    let rect = if screen_distance < DRAG_THRESHOLD_PX {
                        let size = kind.default_size();
                        Rect::new(
                            start_world.x,
                            start_world.y,
                            size.width.max(MIN_SHAPE_SIZE),
                            size.height,
                        )
                    } else {
                        let normalized = normalize_rect(start_world, end_world);
                        let height = if kind == NodeKind::Line {
                            normalized.height.max(0.0)
                        } else {
                            normalized.height.max(MIN_SHAPE_SIZE)
                        };
                        Rect::new(
                            normalized.x,
                            normalized.y,
                            normalized.width.max(MIN_SHAPE_SIZE),
                            height,
                        )
                    };
                    match active.editor.add_shape(kind, rect) {
                        Ok(_id) => {
                            active.editor.set_tool(Tool::Select);
                            changed = true;
                        }
                        Err(err) => error = Some(editor_error(err)),
                    }
                }
            }
            DragMode::Resize {
                id,
                current_abs,
                parent_offset,
                ..
            }
            | DragMode::Rotate {
                id,
                current_abs,
                parent_offset,
                ..
            } => {
                let target = selection::absolute_to_local(current_abs, parent_offset);
                let mut editor = self.editor.borrow_mut();
                if let Some(active) = editor.as_mut() {
                    match apply_node_transform(&mut active.editor, id, target) {
                        Ok((applied, group)) => {
                            if applied {
                                changed = true;
                            }
                            if let Some(group) = group {
                                self.compound_undo.borrow_mut().push(group);
                            }
                        }
                        Err(err) => error = Some(editor_error(err)),
                    }
                }
            }
        }
        *self.pointer.borrow_mut() = PointerState::default();
        let has_editor = self.editor.borrow().is_some();
        if has_editor {
            let hover = self.hover_cursor_at(x, y);
            self.pointer.borrow_mut().hover_cursor = hover;
        }
        if let Some(message) = error {
            self.show_error(message);
        }
        let viewport_interaction =
            matches!(mode, DragMode::Pan { .. } | DragMode::MoveSelection { .. });
        let finalize = viewport_interaction && self.needs_final_render.get();
        if viewport_interaction {
            self.interaction_until.set(None);
        }
        if !matches!(mode, DragMode::None) || changed {
            self.sync_editor_ui();
        }
        if changed || finalize {
            self.render_canvas();
        }
    }

    fn canvas_hovered(&self, x: f32, y: f32, shift: bool) {
        self.shift_held.set(shift);
        if !matches!(self.pointer.borrow().mode, DragMode::None) {
            return;
        }
        let cursor = self.hover_cursor_at(x, y);
        let changed = {
            let mut pointer = self.pointer.borrow_mut();
            if pointer.hover_cursor == cursor {
                false
            } else {
                pointer.hover_cursor = cursor;
                true
            }
        };
        if changed {
            self.sync_editor_ui();
        }
    }

    fn hover_cursor_at(&self, x: f32, y: f32) -> i32 {
        let editor = self.editor.borrow();
        let Some(active) = editor.as_ref() else {
            return CURSOR_DEFAULT;
        };
        let tool = active.editor.active_tool();
        if tool != Tool::Select {
            return tool_cursor(tool);
        }
        match selection_handle_hit(active, Point::new(x, y)) {
            Some(hit) => cursor_for_selection_handle(hit.handle, hit.absolute.rotation),
            None => tool_cursor(tool),
        }
    }

    fn undo_editor(&self) {
        let outcome = {
            let mut editor = self.editor.borrow_mut();
            let Some(active) = editor.as_mut() else {
                return;
            };
            if !active.editor.can_undo() {
                if let Some(previous) = self.tool_undo.borrow_mut().pop() {
                    let current = std::mem::replace(&mut active.editor, previous);
                    self.tool_redo.borrow_mut().push(current);
                }
                Ok(())
            } else {
                let top = active.editor.history().peek_undo().map(|step| step.id);
                let group = top.and_then(|top_id| {
                    let mut groups = self.compound_undo.borrow_mut();
                    let index = groups.iter().position(|group| group.last_id == top_id)?;
                    Some(groups.remove(index))
                });
                if let Some(group) = group {
                    let mut undone = 0usize;
                    let mut result = Ok(());
                    for _ in 0..group.steps {
                        match active.editor.undo() {
                            Ok(true) => undone += 1,
                            Ok(false) => break,
                            Err(err) => {
                                result = Err(editor_error(err));
                                break;
                            }
                        }
                    }
                    if undone > 0 {
                        self.compound_redo.borrow_mut().push(CompoundUndo {
                            first_id: group.first_id,
                            last_id: group.last_id,
                            steps: undone,
                        });
                    }
                    result
                } else {
                    active.editor.undo().map(|_| ()).map_err(editor_error)
                }
            }
        };
        if let Err(message) = outcome {
            self.show_error(message);
            return;
        }
        *self.pointer.borrow_mut() = PointerState::default();
        self.sync_editor_ui();
        self.render_canvas();
    }

    fn redo_editor(&self) {
        let outcome = {
            let mut editor = self.editor.borrow_mut();
            let Some(active) = editor.as_mut() else {
                return;
            };
            if !active.editor.can_redo() {
                if let Some(next) = self.tool_redo.borrow_mut().pop() {
                    let current = std::mem::replace(&mut active.editor, next);
                    self.tool_undo.borrow_mut().push(current);
                }
                Ok(())
            } else {
                let top = active.editor.history().peek_redo().map(|step| step.id);
                let group = top.and_then(|top_id| {
                    let mut groups = self.compound_redo.borrow_mut();
                    let index = groups.iter().position(|group| group.first_id == top_id)?;
                    Some(groups.remove(index))
                });
                if let Some(group) = group {
                    let mut redone = 0usize;
                    let mut result = Ok(());
                    for _ in 0..group.steps {
                        match active.editor.redo() {
                            Ok(true) => redone += 1,
                            Ok(false) => break,
                            Err(err) => {
                                result = Err(editor_error(err));
                                break;
                            }
                        }
                    }
                    if redone > 0 {
                        self.compound_undo.borrow_mut().push(CompoundUndo {
                            first_id: group.first_id,
                            last_id: group.last_id,
                            steps: redone,
                        });
                    }
                    result
                } else {
                    active.editor.redo().map(|_| ()).map_err(editor_error)
                }
            }
        };
        if let Err(message) = outcome {
            self.show_error(message);
            return;
        }
        *self.pointer.borrow_mut() = PointerState::default();
        self.sync_editor_ui();
        self.render_canvas();
    }

    fn canvas_scrolled(
        &self,
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
        zoom_modifier: bool,
        shift_modifier: bool,
    ) {
        if !delta_x.is_finite() || !delta_y.is_finite() {
            return;
        }
        if zoom_modifier {
            if delta_y == 0.0 {
                return;
            }
            let magnitude = delta_y.abs().clamp(1.0, 160.0);
            let scale = 1.002_f32.powf(magnitude);
            let factor = if delta_y > 0.0 { 1.0 / scale } else { scale };
            let mut error = None;
            {
                let mut editor = self.editor.borrow_mut();
                let Some(active) = editor.as_mut() else {
                    return;
                };
                let viewport = active.editor.viewport();
                let screen = Point::new(x, y);
                let world = viewport.screen_to_world(screen);
                let zoom = Viewport::clamp_zoom(viewport.zoom * factor);
                let pan = Point::new(x - world.x * zoom, y - world.y * zoom);
                if let Err(err) = active.editor.set_viewport(pan, zoom) {
                    error = Some(editor_error(err));
                }
            }
            if let Some(message) = error {
                self.show_error(message);
            } else {
                self.mark_interaction();
                self.ui_sync_dirty.set(true);
                self.render_dirty.set(true);
            }
            return;
        }
        let (pan_x, pan_y) = if shift_modifier {
            (if delta_x != 0.0 { delta_x } else { delta_y }, 0.0)
        } else {
            (delta_x, delta_y)
        };
        if pan_x == 0.0 && pan_y == 0.0 {
            return;
        }
        let mut error = None;
        {
            let mut editor = self.editor.borrow_mut();
            let Some(active) = editor.as_mut() else {
                return;
            };
            if let Err(err) = active.editor.pan_by(pan_x, pan_y) {
                error = Some(editor_error(err));
            }
        }
        if let Some(message) = error {
            self.show_error(message);
        } else {
            self.mark_interaction();
            self.ui_sync_dirty.set(true);
            self.render_dirty.set(true);
        }
    }

    #[cfg(feature = "wgpu")]
    fn on_gpu_ready(
        &self,
        device: &slint::wgpu_30::wgpu::Device,
        queue: &slint::wgpu_30::wgpu::Queue,
    ) {
        if let Some(worker) = self.render_worker.borrow().as_ref() {
            worker.set_gpu(device.clone(), queue.clone());
            return;
        }
        let installed = self.canvas.borrow_mut().install_gpu(device, queue);
        if let Err(error) = installed {
            let message = error.to_string();
            self.show_info(self.trf(
                "GPU canvas unavailable, using CPU renderer: {0}",
                &[&message],
            ));
            return;
        }
        if self.editor.borrow().is_some() {
            self.render_canvas();
        }
    }

    // ----- AI assistant ----------------------------------------------------

    fn ensure_ai_worker(&self) -> bool {
        let mut ai = self.ai.borrow_mut();
        if ai.worker.is_some() {
            return true;
        }
        if let Err(error) = std::fs::create_dir_all(&self.ai_workspace) {
            let error = error.to_string();
            let message = self.trf("Could not prepare the AI workspace: {0}", &[&error]);
            drop(ai);
            self.push_ai_error(message);
            return false;
        }
        let mut config = AcpConfig::new(self.ai_workspace.clone())
            .with_enforce_asking_mode(false)
            .with_auto_allow_permissions(true);
        if let Some(server) = self.mcp.borrow().as_ref() {
            config = config
                .with_own_mcp_url(server.mcp_url())
                .with_own_mcp_token(server.token());
        }
        ai.worker = Some(AiWorker::spawn(config));
        ai.connected = false;
        ai.busy = false;
        ai.status = self.tr("Not connected");
        drop(ai);
        self.sync_ai_ui();
        true
    }

    fn ai_send(&self, text: &str) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        {
            let mut ai = self.ai.borrow_mut();
            ai.transcript.push_user(trimmed);
        }
        if !self.ensure_ai_worker() {
            return;
        }
        {
            let mut ai = self.ai.borrow_mut();
            ai.busy = true;
        }
        self.sync_ai_ui();
        let outcome = {
            let ai = self.ai.borrow();
            ai.worker.as_ref().map_or_else(
                || {
                    Err(AppError::Unavailable(
                        self.tr("The AI worker is not running."),
                    ))
                },
                |worker| worker.send(AiCommand::SendPrompt(trimmed.to_owned())),
            )
        };
        if let Err(error) = outcome {
            let mut ai = self.ai.borrow_mut();
            ai.busy = false;
            let message = self.localize_error(error.user_message());
            ai.transcript.push_error(message);
            drop(ai);
            self.sync_ai_ui();
        }
    }

    fn ai_connect(&self) {
        if !self.ensure_ai_worker() {
            return;
        }
        let outcome = {
            let ai = self.ai.borrow();
            ai.worker.as_ref().map_or_else(
                || {
                    Err(AppError::Unavailable(
                        self.tr("The AI worker is not running."),
                    ))
                },
                |worker| worker.send(AiCommand::Connect),
            )
        };
        if let Err(error) = outcome {
            self.push_ai_error(error.user_message());
        } else {
            let mut ai = self.ai.borrow_mut();
            ai.status = self.tr("Connecting…");
            drop(ai);
            self.sync_ai_ui();
        }
    }

    fn ai_stop(&self) {
        let outcome = {
            let ai = self.ai.borrow();
            ai.worker.as_ref().map_or_else(
                || {
                    Err(AppError::Unavailable(
                        self.tr("The AI worker is not running."),
                    ))
                },
                |worker| worker.send(AiCommand::Stop),
            )
        };
        if let Err(error) = outcome {
            self.push_ai_error(error.user_message());
        }
    }

    fn push_ai_error(&self, message: String) {
        self.record_ai_error(message);
        self.sync_ai_ui();
    }

    fn record_ai_error(&self, message: String) {
        let message = self.localize_error(message);
        let mut ai = self.ai.borrow_mut();
        ai.transcript.push_error(message);
        ai.transcript.finish_streaming();
        ai.busy = false;
    }

    fn pump_ai_events(&self) {
        let mut messages_dirty = false;
        let mut questions_dirty = false;
        loop {
            let event = {
                let ai = self.ai.borrow();
                ai.worker.as_ref().and_then(AiWorker::try_recv)
            };
            let Some(event) = event else {
                break;
            };
            match event {
                AiEvent::Status { status, message } => {
                    let mut ai = self.ai.borrow_mut();
                    ai.connected = status == AiStatus::Connected;
                    ai.status = message;
                    messages_dirty = true;
                }
                AiEvent::Busy(busy) => {
                    let mut ai = self.ai.borrow_mut();
                    if !busy {
                        ai.transcript.finish_streaming();
                    }
                    ai.busy = busy;
                    messages_dirty = true;
                }
                AiEvent::Acp(event) => {
                    let (messages, questions) = self.apply_acp_event(*event);
                    messages_dirty |= messages;
                    questions_dirty |= questions;
                }
                AiEvent::PromptFinished { stop_reason } => {
                    let mut ai = self.ai.borrow_mut();
                    ai.transcript.finish_streaming();
                    if stop_reason != "end_turn" {
                        ai.transcript
                            .push_info(self.trf("Turn finished: {0}", &[&stop_reason]));
                    }
                    ai.busy = false;
                    messages_dirty = true;
                }
                AiEvent::Error(message) => {
                    self.record_ai_error(message);
                    messages_dirty = true;
                }
            }
        }
        if messages_dirty {
            self.ai_sync_dirty.set(true);
        }
        self.flush_ai_sync();
        if questions_dirty {
            self.sync_question_ui();
        }
    }

    fn apply_acp_event(&self, event: AcpEvent) -> (bool, bool) {
        match event {
            AcpEvent::Update { update, .. } => {
                let mut ai = self.ai.borrow_mut();
                ai.transcript.apply_update(&update);
                (true, false)
            }
            AcpEvent::Question(request) => {
                self.ai.borrow_mut().questions.push(request);
                (false, true)
            }
            AcpEvent::QuestionResolved { question_id, .. } => {
                let _removed = self.ai.borrow_mut().questions.remove(question_id);
                (false, true)
            }
            AcpEvent::ModeViolation { mode, reverted, .. } => {
                let suffix = if reverted {
                    self.tr(" and was reverted")
                } else {
                    String::new()
                };
                let message = self.trf(
                    "Agent tried to switch to unsafe mode “{0}”{1}.",
                    &[&mode, &suffix],
                );
                let mut ai = self.ai.borrow_mut();
                ai.transcript.finish_streaming();
                ai.transcript.push_error(message);
                (true, false)
            }
            AcpEvent::Error { message } => {
                self.record_ai_error(self.trf("AI agent error: {0}", &[&message]));
                (true, false)
            }
            AcpEvent::Closed { code, unexpected } => {
                let exit = code.map_or_else(String::new, |code| {
                    let code = code.to_string();
                    self.trf(" (exit code {0})", &[&code])
                });
                let unexpected_text = if unexpected {
                    self.tr(", unexpectedly")
                } else {
                    String::new()
                };
                let message =
                    self.trf("Agent connection closed{0}{1}.", &[&exit, &unexpected_text]);
                let mut ai = self.ai.borrow_mut();
                ai.connected = false;
                ai.busy = false;
                ai.status = self.tr("Disconnected");
                ai.transcript.finish_streaming();
                ai.transcript.push_info(message);
                (true, false)
            }
            AcpEvent::SessionOpened { info } => {
                let message = self.trf("Session {0} opened.", &[&info.session_id]);
                let mut ai = self.ai.borrow_mut();
                ai.transcript.push_info(message);
                (true, false)
            }
            AcpEvent::Audit(_) => (false, false),
        }
    }

    fn sync_ai_ui(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let state = window.global::<AppState>();
        let (connected, busy, status, messages) = {
            let mut ai = self.ai.borrow_mut();
            let connected = ai.connected;
            let busy = ai.busy;
            let status = i18n::translate(self.locale.get(), &ai.status);
            let AiState {
                transcript,
                block_models,
                ..
            } = &mut *ai;
            let source = transcript.messages();
            let first_id = source.first().map_or(0, |message| message.id);
            block_models.retain(|id, _| *id >= first_id);
            let mut messages = Vec::with_capacity(source.len());
            for message in source {
                let blocks = if matches!(message.role, ChatRole::Agent | ChatRole::Thought) {
                    let cached = block_models.entry(message.id).or_insert_with(|| {
                        let items = chat_block_items(&message.text);
                        CachedBlocks {
                            text: message.text.clone(),
                            model: Rc::new(VecModel::from(items.clone())),
                            snapshot: items,
                        }
                    });
                    if cached.text != message.text {
                        let items = chat_block_items(&message.text);
                        sync_vec_model_cached(
                            &cached.model,
                            &mut cached.snapshot,
                            &items,
                            chat_block_same,
                        );
                        cached.text.clone_from(&message.text);
                    }
                    ModelRc::new(Rc::clone(&cached.model))
                } else {
                    ModelRc::new(VecModel::from(Vec::new()))
                };
                let mut item = chat_message_item(message);
                item.blocks = blocks;
                messages.push(item);
            }
            (connected, busy, status, messages)
        };
        state.set_ai_connected(connected);
        state.set_ai_busy(busy);
        state.set_ai_status(status.into());
        let (first_bind, messages_model, mut messages_prev) = {
            let mut ai = self.ai.borrow_mut();
            let first_bind = ai.messages_model.is_none();
            let messages_model = Rc::clone(
                ai.messages_model
                    .get_or_insert_with(|| Rc::new(VecModel::from(Vec::new()))),
            );
            (
                first_bind,
                messages_model,
                std::mem::take(&mut ai.messages_snapshot),
            )
        };
        sync_vec_model_cached(
            &messages_model,
            &mut messages_prev,
            &messages,
            chat_message_same,
        );
        if first_bind {
            state.set_ai_messages(ModelRc::new(messages_model));
        }
        self.ai.borrow_mut().messages_snapshot = messages_prev;
        *self.last_ai_sync.borrow_mut() = Some(Instant::now());
    }

    fn sync_question_ui(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let state = window.global::<AppState>();
        let view = { self.ai.borrow().questions.view() };
        let Some(view) = view else {
            state.set_question_open(false);
            state.set_question_id("".into());
            state.set_question_group_count(1);
            state.set_question_options(ModelRc::new(VecModel::from(Vec::new())));
            state.set_question_fields(ModelRc::new(VecModel::from(Vec::new())));
            state.set_question_field_options(ModelRc::new(VecModel::from(Vec::new())));
            state.set_question_error("".into());
            state.set_question_queue_label("".into());
            return;
        };
        let options: Vec<QuestionOptionItem> = view
            .options
            .iter()
            .map(|option| QuestionOptionItem {
                option_id: option.option_id.as_str().into(),
                label: option.label.as_str().into(),
                kind_label: option.kind.as_str().into(),
                reject: option.reject,
            })
            .collect();
        let fields: Vec<ElicitationFieldItem> = view
            .fields
            .iter()
            .map(|field| ElicitationFieldItem {
                key: field.key.as_str().into(),
                label: field.label.as_str().into(),
                description: field.description.as_str().into(),
                kind: field.kind,
                required: field.required,
                secret: field.secret,
                value: field.value.as_str().into(),
                bool_value: field.bool_value,
                placeholder: field.placeholder.as_str().into(),
                group: field.group,
            })
            .collect();
        let field_options: Vec<ElicitationOptionItem> = view
            .field_options
            .iter()
            .map(|option| ElicitationOptionItem {
                field_key: option.field_key.as_str().into(),
                value: option.value.as_str().into(),
                label: option.label.as_str().into(),
                selected: option.selected,
            })
            .collect();
        state.set_question_open(true);
        state.set_question_id(view.id.to_string().into());
        state.set_question_kind(view.kind.as_i32());
        state.set_question_group_count(view.groups.max(1));
        state.set_question_title(view.title.as_str().into());
        state.set_question_message(view.message.as_str().into());
        state.set_question_detail(view.detail.as_str().into());
        state.set_question_error(view.error.as_str().into());
        let position = view.position.to_string();
        let queued = view.queued.to_string();
        state.set_question_queue_label(
            if view.queued > 1 {
                self.trf("Question {0} of {1}", &[&position, &queued])
            } else {
                String::new()
            }
            .into(),
        );
        state.set_question_options(ModelRc::new(VecModel::from(options)));
        state.set_question_fields(ModelRc::new(VecModel::from(fields)));
        state.set_question_field_options(ModelRc::new(VecModel::from(field_options)));
    }

    fn answer_question(&self, answer: PendingAnswer) {
        let built = {
            let mut ai = self.ai.borrow_mut();
            ai.questions.build_answer(answer)
        };
        let (question_id, response) = match built {
            Ok(value) => value,
            Err(_) => {
                self.sync_question_ui();
                return;
            }
        };
        #[cfg(test)]
        {
            self.ai
                .borrow_mut()
                .answers
                .push((question_id, response.clone()));
        }
        let outcome = {
            let ai = self.ai.borrow();
            if let Some(worker) = ai.worker.as_ref() {
                worker.send(AiCommand::Answer {
                    question_id,
                    response,
                })
            } else {
                // Questions only originate from a live worker in production; for injected test
                // questions record the answer and close the dialog.
                Ok(())
            }
        };
        match outcome {
            Ok(()) => {
                let mut ai = self.ai.borrow_mut();
                let _removed = ai.questions.pop_current();
                drop(ai);
                self.sync_question_ui();
            }
            Err(error) => {
                let error_message = error.user_message();
                let message = self.trf("Could not send the answer: {0}", &[&error_message]);
                {
                    let mut ai = self.ai.borrow_mut();
                    ai.transcript.push_error(message);
                }
                self.sync_ai_ui();
            }
        }
    }

    fn pump_ipc_jobs(&self) {
        let Some(ipc) = self.ipc.borrow().clone() else {
            return;
        };
        while let Some(job) = ipc.next_job() {
            let IpcJob { request, reply } = job;
            if let IpcRequest::Export { format, path, page } = request {
                self.start_ipc_export(format, path, page, reply);
                continue;
            }
            let response = self.handle_ipc_request(request);
            if let IpcResponse::Error { message, .. } = &response {
                self.show_error(message.clone());
            }
            let _sent = reply.send(response);
        }
    }

    fn start_ipc_export(
        &self,
        format: String,
        path: Option<String>,
        page: Option<String>,
        reply: SyncSender<IpcResponse>,
    ) {
        let snapshot = {
            let editor = self.editor.borrow();
            let Some(active) = editor.as_ref() else {
                let _sent = reply.send(ipc_error(INVALID_REQUEST, "No document is open."));
                return;
            };
            (
                active.editor.document().clone(),
                active.editor.current_page().ok(),
            )
        };
        let notices = self.notices_tx.clone();
        let fallback_reply = reply.clone();
        let spawned = std::thread::Builder::new()
            .name("open-pencil-export".to_owned())
            .spawn(move || {
                let path_buf = path.map(PathBuf::from);
                let response = match export_document(
                    &snapshot.0,
                    &format,
                    path_buf.as_deref(),
                    snapshot.1,
                    page.as_deref(),
                ) {
                    Ok(output) => {
                        let text = output.path.display().to_string();
                        ipc_ok(serde_json::json!({
                            "path": text,
                            "format": output.format,
                            "bytes": output.bytes,
                        }))
                    }
                    Err(error) => {
                        let message = error.user_message();
                        let _notice = notices.send(UiNotice::ExportErr(message.clone()));
                        ipc_error(INTERNAL_ERROR, message)
                    }
                };
                let _sent = reply.send(response);
            });
        if let Err(error) = spawned {
            let message = format!("Could not start export: {error}");
            let _notice = self.notices_tx.send(UiNotice::ExportErr(message.clone()));
            let _sent = fallback_reply.send(ipc_error(INTERNAL_ERROR, message));
        }
    }

    fn handle_ipc_request(&self, request: IpcRequest) -> IpcResponse {
        match request {
            IpcRequest::Ping => IpcResponse::Pong {
                protocol_version: open_pencil_protocol::PROTOCOL_VERSION,
            },
            IpcRequest::DocumentInfo => self.ipc_document_info(),
            IpcRequest::Tree { page, depth } => self.ipc_tree(page, depth),
            IpcRequest::Selection => self.ipc_selection(),
            IpcRequest::SelectNodes { ids } => self.ipc_select_nodes(&ids),
            IpcRequest::SetTool { index } => self.ipc_set_tool(index),
            IpcRequest::ToolCall { name, arguments } => self.ipc_tool_call(&name, arguments),
            IpcRequest::Undo => {
                self.undo_editor();
                self.ipc_history_state()
            }
            IpcRequest::Redo => {
                self.redo_editor();
                self.ipc_history_state()
            }
            IpcRequest::Save => self.ipc_save(),
            IpcRequest::Export { format, path, page } => {
                self.start_ipc_export_sync(&format, path, page.as_deref())
            }
            IpcRequest::OpenDocument { path } => self.ipc_open_document(&path),
        }
    }

    fn ipc_history_state(&self) -> IpcResponse {
        let editor = self.editor.borrow();
        let Some(active) = editor.as_ref() else {
            return ipc_error(INVALID_REQUEST, "No document is open.");
        };
        ipc_ok(serde_json::json!({
            "can_undo": active.editor.can_undo() || !self.tool_undo.borrow().is_empty(),
            "can_redo": active.editor.can_redo() || !self.tool_redo.borrow().is_empty(),
        }))
    }

    fn ipc_document_info(&self) -> IpcResponse {
        let editor = self.editor.borrow();
        let Some(active) = editor.as_ref() else {
            return ipc_error(INVALID_REQUEST, "No document is open.");
        };
        let document = active.editor.document();
        let selection: Vec<String> = active
            .editor
            .selection()
            .iter()
            .map(ToString::to_string)
            .collect();
        ipc_ok(serde_json::json!({
            "design_id": active.design_id.to_string(),
            "name": document.name(),
            "kind": document_kind_name(document.kind()),
            "revision": document.revision(),
            "page_count": document.pages().len(),
            "node_count": document.node_count(),
            "current_page": active.editor.current_page().ok().map(|id| id.to_string()),
            "selection": selection,
            "can_undo": active.editor.can_undo() || !self.tool_undo.borrow().is_empty(),
            "can_redo": active.editor.can_redo() || !self.tool_redo.borrow().is_empty(),
            "dirty": active.is_dirty(),
        }))
    }

    fn ipc_tree(&self, page: Option<String>, depth: Option<usize>) -> IpcResponse {
        let prepared = {
            let editor = self.editor.borrow();
            let Some(active) = editor.as_ref() else {
                return ipc_error(INVALID_REQUEST, "No document is open.");
            };
            (
                active.editor.document().clone(),
                active.editor.current_page().ok(),
            )
        };
        let mut context = match ToolContext::from_document(prepared.0) {
            Ok(context) => context,
            Err(error) => return ipc_error(error.code(), error.to_string()),
        };
        let mut arguments = serde_json::Map::new();
        if let Some(page) = page.or_else(|| prepared.1.map(|id| id.to_string())) {
            arguments.insert("page".to_owned(), serde_json::Value::String(page));
        }
        if let Some(depth) = depth {
            arguments.insert("depth".to_owned(), serde_json::Value::from(depth));
        }
        let registry = ToolRegistry::builtin();
        match registry.execute(
            &mut context,
            "get_tree",
            serde_json::Value::Object(arguments),
        ) {
            Ok(value) => ipc_ok(value),
            Err(error) => ipc_error(error.code(), error.to_string()),
        }
    }

    fn ipc_selection(&self) -> IpcResponse {
        let editor = self.editor.borrow();
        let Some(active) = editor.as_ref() else {
            return ipc_error(INVALID_REQUEST, "No document is open.");
        };
        let ids: Vec<String> = active
            .editor
            .selection()
            .iter()
            .map(ToString::to_string)
            .collect();
        ipc_ok(serde_json::json!({
            "ids": ids,
            "current_page": active.editor.current_page().ok().map(|id| id.to_string()),
        }))
    }

    fn ipc_select_nodes(&self, ids: &[String]) -> IpcResponse {
        let outcome: Result<Vec<String>, String> = (|| {
            let mut editor = self.editor.borrow_mut();
            let Some(active) = editor.as_mut() else {
                return Err(String::from("No document is open."));
            };
            let mut parsed = Vec::with_capacity(ids.len());
            for raw in ids {
                match open_pencil_tools::parse_node_id(active.editor.document(), raw) {
                    Ok(id) if active.editor.document().is_page(id) => {
                        return Err(format!("page root {id} cannot be selected"));
                    }
                    Ok(id) => parsed.push(id),
                    Err(error) => return Err(error.to_string()),
                }
            }
            if parsed.is_empty() {
                active.editor.select_none();
            } else {
                active
                    .editor
                    .select(&parsed)
                    .map_err(|error| AppError::Editor(error).user_message())?;
            }
            Ok(active
                .editor
                .selection()
                .iter()
                .map(ToString::to_string)
                .collect())
        })();
        match outcome {
            Ok(selected) => {
                self.sync_editor_ui();
                ipc_ok(serde_json::json!({"ids": selected}))
            }
            Err(message) if message == "No document is open." => {
                ipc_error(INVALID_REQUEST, message)
            }
            Err(message) => ipc_error(INVALID_PARAMS, message),
        }
    }

    fn ipc_set_tool(&self, index: i32) -> IpcResponse {
        let Some(tool) = tool_from_index(index) else {
            return ipc_error(INVALID_PARAMS, format!("unknown tool index: {index}"));
        };
        {
            let mut editor = self.editor.borrow_mut();
            let Some(active) = editor.as_mut() else {
                return ipc_error(INVALID_REQUEST, "No document is open.");
            };
            active.editor.set_tool(tool);
        }
        self.sync_editor_ui();
        ipc_ok(serde_json::json!({
            "index": tool_index(tool),
            "name": tool.name(),
        }))
    }

    fn ipc_tool_call(&self, name: &str, arguments: serde_json::Value) -> IpcResponse {
        let prepared = {
            let editor = self.editor.borrow();
            let Some(active) = editor.as_ref() else {
                return ipc_error(INVALID_REQUEST, "No document is open.");
            };
            (
                active.editor.document().clone(),
                active.editor.current_page().ok(),
                active.editor.selection().to_vec(),
                active.editor.document().revision(),
            )
        };
        let mut context = match ToolContext::from_document(prepared.0) {
            Ok(context) => context,
            Err(error) => return ipc_error(error.code(), error.to_string()),
        };
        let registry = ToolRegistry::builtin();
        if let Some(page) = prepared.1
            && context.current_page() != Some(page)
        {
            let switch = serde_json::json!({"id": page.to_string()});
            if let Err(error) = registry.execute(&mut context, "switch_page", switch) {
                return ipc_error(error.code(), error.to_string());
            }
        }
        if context.selection() != prepared.2.as_slice() {
            let ids: Vec<String> = prepared.2.iter().map(ToString::to_string).collect();
            if let Err(error) = registry.execute(
                &mut context,
                "select_nodes",
                serde_json::json!({"ids": ids}),
            ) {
                return ipc_error(error.code(), error.to_string());
            }
        }
        let result = match registry.execute(&mut context, name, arguments) {
            Ok(value) => value,
            Err(error) => return ipc_error(error.code(), error.to_string()),
        };
        let (document, current_page, selection) = context.into_parts();
        if document.revision() != prepared.3 {
            if let Err(message) =
                self.replace_editor_document(document, selection, current_page, true, true)
            {
                return ipc_error(INTERNAL_ERROR, message);
            }
        } else {
            self.with_editor_deferred(|active| {
                if let Some(page) = current_page
                    && active.editor.current_page().ok() != Some(page)
                {
                    active.editor.switch_page(page)?;
                }
                if selection.is_empty() {
                    active.editor.select_none();
                } else {
                    active.editor.select(&selection)?;
                }
                Ok(())
            });
        }
        ipc_ok(result)
    }

    fn ipc_save(&self) -> IpcResponse {
        let (design_id, name, document) = {
            let editor = self.editor.borrow();
            let Some(active) = editor.as_ref() else {
                return ipc_error(INVALID_REQUEST, "No document is open.");
            };
            (
                active.design_id,
                active.name.clone(),
                active.editor.document().clone(),
            )
        };
        let command = Command::SaveDocument {
            design_id,
            document: Box::new(document),
        };
        let inline = matches!(&*self.backend.borrow(), Backend::Inline(_));
        let outcome = if inline {
            self.dispatch_inline(command)
        } else {
            let backend = self.backend.borrow();
            match &*backend {
                Backend::Worker(worker) => {
                    worker.send(command).map_err(|error| error.user_message())
                }
                Backend::Inline(_) => Ok(()),
            }
        };
        match outcome {
            Ok(()) => ipc_ok(serde_json::json!({
                "design_id": design_id.to_string(),
                "name": name,
                "queued": !inline,
            })),
            Err(message) => ipc_error(INTERNAL_ERROR, message),
        }
    }

    fn ipc_open_document(&self, path: &str) -> IpcResponse {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return ipc_error(INVALID_PARAMS, "path must not be empty");
        }
        let command = Command::OpenDocument {
            path: PathBuf::from(trimmed),
        };
        let inline = matches!(&*self.backend.borrow(), Backend::Inline(_));
        let outcome = if inline {
            self.dispatch_inline(command)
        } else {
            let backend = self.backend.borrow();
            match &*backend {
                Backend::Worker(worker) => {
                    worker.send(command).map_err(|error| error.user_message())
                }
                Backend::Inline(_) => Ok(()),
            }
        };
        match outcome {
            Ok(()) => ipc_ok(serde_json::json!({"path": trimmed, "queued": !inline})),
            Err(message) => ipc_error(INTERNAL_ERROR, message),
        }
    }

    fn start_ipc_export_sync(
        &self,
        format: &str,
        path: Option<String>,
        page: Option<&str>,
    ) -> IpcResponse {
        let snapshot = {
            let editor = self.editor.borrow();
            let Some(active) = editor.as_ref() else {
                return ipc_error(INVALID_REQUEST, "No document is open.");
            };
            (
                active.editor.document().clone(),
                active.editor.current_page().ok(),
            )
        };
        let path_buf = path.map(PathBuf::from);
        match export_document(&snapshot.0, format, path_buf.as_deref(), snapshot.1, page) {
            Ok(output) => {
                let text = output.path.display().to_string();
                ipc_ok(serde_json::json!({
                    "path": text,
                    "format": output.format,
                    "bytes": output.bytes,
                }))
            }
            Err(error) => ipc_error(INTERNAL_ERROR, error.user_message()),
        }
    }

    fn replace_editor_document(
        &self,
        document: Document,
        selection: Vec<NodeId>,
        current_page: Option<NodeId>,
        mark_dirty: bool,
        deferred: bool,
    ) -> Result<(), String> {
        let old_editor = {
            let mut editor = self.editor.borrow_mut();
            let Some(active) = editor.as_mut() else {
                return Err(String::from("No document is open."));
            };
            let mut state = active.editor.state().clone();
            if mark_dirty {
                state.dirty = true;
            }
            if let Some(page) = current_page.filter(|page| document.is_page(*page)) {
                state.current_page = Some(page);
            } else if !state
                .current_page
                .is_some_and(|page| document.is_page(page))
            {
                state.current_page = document.default_page();
            }
            state.selection = selection
                .into_iter()
                .filter(|id| document.contains(*id) && !document.is_page(*id))
                .collect();
            let new_editor =
                Editor::from_document_with_state(document, state).map_err(editor_error)?;
            std::mem::replace(&mut active.editor, new_editor)
        };
        {
            let mut undo = self.tool_undo.borrow_mut();
            undo.push(old_editor);
            if undo.len() > 100 {
                undo.remove(0);
            }
        }
        self.tool_redo.borrow_mut().clear();
        self.compound_undo.borrow_mut().clear();
        self.compound_redo.borrow_mut().clear();
        *self.pointer.borrow_mut() = PointerState::default();
        if deferred {
            self.ui_sync_dirty.set(true);
            self.render_dirty.set(true);
        } else {
            self.sync_editor_ui();
            self.render_canvas();
        }
        Ok(())
    }

    fn copy_selection(&self, cut: bool) {
        if self.inline_edit.borrow().is_some() {
            self.finish_inline_edit(true);
        }
        let prepared = {
            let editor = self.editor.borrow();
            let Some(active) = editor.as_ref() else {
                self.show_error(self.tr("No document is open."));
                return;
            };
            let selection = active.editor.selection().to_vec();
            if selection.is_empty() {
                self.show_error(self.tr("Select a node to copy."));
                return;
            }
            let document = active.editor.document().clone();
            let page = active.editor.current_page().ok();
            let primary = active
                .editor
                .primary_selection()
                .filter(|id| document.contains(*id) && !document.is_page(*id));
            let png = match (page, primary) {
                (Some(page), Some(node)) => render_document_png(
                    &document,
                    &RenderOptions {
                        page,
                        node: Some(node),
                        scale: 1.0,
                        background: Color::TRANSPARENT,
                        max_pixels: DEFAULT_MAX_RENDER_PIXELS,
                    },
                )
                .ok()
                .map(|rendered| rendered.png),
                _ => None,
            };
            let svg = page.and_then(|page| selection_svg(&document, page).ok());
            match build_clipboard_content(&document, &selection, png, svg) {
                Ok(content) => content,
                Err(error) => {
                    self.show_error(error.to_string());
                    return;
                }
            }
        };
        if prepared.is_empty() {
            self.show_error(self.tr("Nothing to copy."));
            return;
        }
        let written = self.clipboard.borrow_mut().write(&prepared);
        if let Err(error) = written {
            self.show_error(self.trf("Could not access the clipboard: {0}", &[&error.to_string()]));
            return;
        }
        if cut {
            self.with_editor(
                |active| {
                    let _deleted = active.editor.delete_selection()?;
                    Ok(())
                },
                true,
            );
        }
    }

    fn apply_clipboard_content(&self, content: &ClipboardContent) -> Result<(), String> {
        let (document, selection, page) = {
            let editor = self.editor.borrow();
            let Some(active) = editor.as_ref() else {
                return Err(String::from("No document is open."));
            };
            let page = active.editor.current_page().map_err(editor_error)?;
            let mut document = active.editor.document().clone();
            let outcome =
                paste_content(&mut document, page, content).map_err(|error| error.to_string())?;
            (document, outcome.ids(), Some(page))
        };
        self.replace_editor_document(document, selection, page, true, false)
    }

    fn paste_clipboard(&self) {
        if self.inline_edit.borrow().is_some() {
            self.finish_inline_edit(true);
        }
        let content = self.clipboard.borrow_mut().read();
        let content = match content {
            Ok(content) => content,
            Err(error) => {
                self.show_error(
                    self.trf("Could not access the clipboard: {0}", &[&error.to_string()]),
                );
                return;
            }
        };
        if content.is_empty() {
            self.show_error(self.tr("Clipboard is empty."));
            return;
        }
        if let Err(message) = self.apply_clipboard_content(&content) {
            self.show_error(self.trf("Could not paste from clipboard: {0}", &[&message]));
        }
    }

    fn pick_open_file(&self) -> String {
        integration::pick_open_document()
            .map_or_else(String::new, |path| path.display().to_string())
    }

    fn open_file_dialog(&self) {
        if let Some(path) = integration::pick_open_document() {
            self.dispatch(Command::OpenDocument { path });
        } else if !integration::dialogs_available() {
            self.show_error(self.tr(
                "File dialogs are unavailable in this environment. Enter a path from the home screen.",
            ));
        }
    }

    fn export_with_dialog(&self, format: &str) {
        let Some(parsed) = crate::export::ExportFormat::parse(format) else {
            self.show_error(self.tr("Unsupported export format."));
            return;
        };
        let prepared = {
            let editor = self.editor.borrow();
            let Some(active) = editor.as_ref() else {
                self.show_error(self.tr("No document is open."));
                return;
            };
            (
                active.editor.document().clone(),
                active.editor.current_page().ok(),
                active.name.clone(),
            )
        };
        let default_name = format!("{}.{}", prepared.2, parsed.extension());
        let Some(path) = integration::pick_save_document(&default_name, parsed.extension()) else {
            if !integration::dialogs_available() {
                self.show_error(self.tr("File dialogs are unavailable in this environment."));
            }
            return;
        };
        if let Err(error) =
            export_document(&prepared.0, parsed.name(), Some(&path), prepared.1, None)
        {
            self.show_error(self.trf(
                "Could not export the document: {0}",
                &[&error.user_message()],
            ));
        }
    }

    fn handle_dropped_transfer(&self, transfer: &DataTransfer) {
        let paths = integration::dropped_paths(transfer);
        if paths.is_empty() {
            if let Ok(text) = transfer.plain_text()
                && !text.trim().is_empty()
            {
                let content = ClipboardContent {
                    plain_text: Some(text.to_string()),
                    ..ClipboardContent::default()
                };
                if let Err(message) = self.apply_clipboard_content(&content) {
                    self.show_error(self.trf("Could not paste from clipboard: {0}", &[&message]));
                }
            }
            return;
        }
        for path in paths {
            let extension = path
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if extension == "png" {
                match std::fs::read(&path) {
                    Ok(bytes) => {
                        let content = ClipboardContent {
                            png: Some(bytes),
                            ..ClipboardContent::default()
                        };
                        if let Err(message) = self.apply_clipboard_content(&content) {
                            self.show_error(message);
                        }
                    }
                    Err(error) => self.show_error(self.trf(
                        "Could not open the selected file: {0}",
                        &[&error.to_string()],
                    )),
                }
                continue;
            }
            match open_pencil_io::DocumentFormat::from_path(&path) {
                Some(format) if format.is_supported() => {
                    self.dispatch(Command::OpenDocument { path });
                }
                _ => {
                    self.show_error(self.trf(
                        "Unsupported dropped file: {0}",
                        &[&path.display().to_string()],
                    ));
                }
            }
        }
    }

    fn show_error(&self, message: String) {
        let message = self.localize_error(message);
        self.set_status(message, true);
    }

    fn show_info(&self, message: String) {
        self.set_status(message, false);
    }

    /// Shows an editor validation error and resets inspector fields to the document values.
    fn reject_editor_value(&self, message: String) {
        self.show_error(message);
        self.sync_editor_ui();
    }

    fn set_status(&self, message: String, error: bool) {
        *self.status_message.borrow_mut() = message;
        if let Some(window) = self.window.upgrade() {
            let state = window.global::<AppState>();
            let message = SharedString::from(self.status_message.borrow().as_str());
            state.set_status_message(message);
            state.set_status_error(error);
        }
    }

    fn clear_status(&self) {
        if self.status_message.borrow().is_empty() {
            return;
        }
        self.status_message.borrow_mut().clear();
        if let Some(window) = self.window.upgrade() {
            let state = window.global::<AppState>();
            state.set_status_message(SharedString::new());
            state.set_status_error(false);
        }
    }
}

fn chat_message_item(message: &ChatMessage) -> ChatMessageItem {
    ChatMessageItem {
        id: message.id.to_string().into(),
        role: message.role.as_i32(),
        text: message.text.as_str().into(),
        streaming: message.streaming,
        reasoning_seconds: i32::try_from(message.reasoning_seconds.unwrap_or(0))
            .unwrap_or(i32::MAX),
        tool_state: message.tool_state.as_i32(),
        tool_title: message.tool_title.as_deref().unwrap_or("").into(),
        blocks: ModelRc::new(VecModel::from(Vec::new())),
    }
}

fn chat_block_items(text: &str) -> Vec<ChatBlockItem> {
    message_blocks(text)
        .into_iter()
        .map(|block| ChatBlockItem {
            kind: block.kind.as_i32(),
            text: block.text.into(),
            language: block.language.into(),
        })
        .collect()
}

fn chat_message_same(left: &ChatMessageItem, right: &ChatMessageItem) -> bool {
    left.id == right.id
        && left.role == right.role
        && left.text == right.text
        && left.streaming == right.streaming
        && left.reasoning_seconds == right.reasoning_seconds
        && left.tool_state == right.tool_state
        && left.tool_title == right.tool_title
}

fn chat_block_same(left: &ChatBlockItem, right: &ChatBlockItem) -> bool {
    left.kind == right.kind && left.text == right.text && left.language == right.language
}

fn sync_vec_model_cached<T: Clone + 'static>(
    model: &VecModel<T>,
    previous: &mut Vec<T>,
    items: &[T],
    same: fn(&T, &T) -> bool,
) {
    for (index, item) in items.iter().enumerate() {
        if let Some(old) = previous.get_mut(index) {
            if !same(old, item) {
                model.set_row_data(index, item.clone());
                *old = item.clone();
            }
        } else {
            model.push(item.clone());
            previous.push(item.clone());
        }
    }
    if previous.len() > items.len() {
        previous.truncate(items.len());
        for index in (items.len()..model.row_count()).rev() {
            model.remove(index);
        }
    }
}

fn parse_variable_value(kind: VariableType, raw: &str) -> Result<VariableValue, String> {
    match kind {
        VariableType::Color => inspector::parse_hex_color(raw, "Variable value")
            .map(VariableValue::Color)
            .map_err(|error| error.user_message()),
        VariableType::Float => raw
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|value| value.is_finite())
            .map(VariableValue::Float)
            .ok_or_else(|| "Variable value must be a finite number.".to_owned()),
        VariableType::String => Ok(VariableValue::String(raw.into())),
        VariableType::Boolean => match raw.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Ok(VariableValue::Boolean(true)),
            "false" | "0" | "no" | "off" => Ok(VariableValue::Boolean(false)),
            _ => Err("Variable value must be true or false.".to_owned()),
        },
    }
}

fn ipc_ok(result: serde_json::Value) -> IpcResponse {
    IpcResponse::Result { result }
}

fn ipc_error(code: i64, message: impl Into<String>) -> IpcResponse {
    IpcResponse::Error {
        code,
        message: message.into(),
    }
}

const fn document_kind_name(kind: GraphDocumentKind) -> &'static str {
    match kind {
        GraphDocumentKind::Design => "design",
        GraphDocumentKind::Board => "board",
        GraphDocumentKind::Slides => "slides",
    }
}

struct SelectionHandleHit {
    id: NodeId,
    absolute: Transform,
    handle: SelectionHandle,
}

fn selection_handle_hit(active: &ActiveEditor, screen: Point) -> Option<SelectionHandleHit> {
    let editor = &active.editor;
    if editor.active_tool() != Tool::Select {
        return None;
    }
    let id = editor.primary_selection()?;
    let state = editor.state();
    let document = editor.document();
    if document.page_of(id) != state.current_page {
        return None;
    }
    let node = document.get(id)?;
    if node.locked {
        return None;
    }
    let absolute = document.absolute_transform(id)?;
    let top_left = state
        .viewport
        .world_to_screen(Point::new(absolute.x, absolute.y));
    let rect = Rect::new(
        top_left.x,
        top_left.y,
        absolute.width * state.viewport.zoom,
        absolute.height * state.viewport.zoom,
    );
    let handle = selection::hit_test_handle(rect, absolute.rotation, screen)?;
    Some(SelectionHandleHit {
        id,
        absolute,
        handle,
    })
}

fn parent_offset_for(document: &Document, id: NodeId) -> ParentOffset {
    let Some(node) = document.get(id) else {
        return ParentOffset::default();
    };
    let Some(parent) = node.parent else {
        return ParentOffset::default();
    };
    document
        .absolute_transform(parent)
        .map_or_else(ParentOffset::default, |transform| ParentOffset {
            x: transform.x,
            y: transform.y,
            rotation: transform.rotation,
        })
}

fn resize_cursor_code(handle: ResizeHandle, rotation: f32) -> i32 {
    match selection::resize_cursor(handle, rotation) {
        ResizeCursor::Nwse => CURSOR_NWSE_RESIZE,
        ResizeCursor::Nesw => CURSOR_NESW_RESIZE,
        ResizeCursor::Ns => CURSOR_NS_RESIZE,
        ResizeCursor::Ew => CURSOR_EW_RESIZE,
    }
}

fn cursor_for_selection_handle(handle: SelectionHandle, rotation: f32) -> i32 {
    match handle {
        SelectionHandle::Rotate => CURSOR_GRAB,
        SelectionHandle::Resize(handle) => resize_cursor_code(handle, rotation),
    }
}

fn note_history_step(
    editor: &Editor,
    last_seen: &mut Option<u64>,
    first: &mut Option<u64>,
    last: &mut Option<u64>,
    steps: &mut usize,
) {
    let top = editor.history().peek_undo().map(|step| step.id);
    if top == *last_seen {
        return;
    }
    *last_seen = top;
    if let Some(id) = top {
        if first.is_none() {
            *first = Some(id);
        }
        *last = Some(id);
        *steps += 1;
    }
}

fn apply_node_transform(
    editor: &mut Editor,
    id: NodeId,
    target: Transform,
) -> Result<(bool, Option<CompoundUndo>), EditorError> {
    let current = editor
        .document()
        .get(id)
        .ok_or(EditorError::Document(DocumentError::NodeNotFound(id)))?
        .transform;
    let needs_move = (current.x - target.x).abs() > TRANSFORM_EPSILON
        || (current.y - target.y).abs() > TRANSFORM_EPSILON;
    let needs_resize = (current.width - target.width).abs() > TRANSFORM_EPSILON
        || (current.height - target.height).abs() > TRANSFORM_EPSILON;
    let rotation_delta = selection::rotation_delta_degrees(current.rotation, target.rotation);
    let needs_rotation = rotation_delta.abs() > TRANSFORM_EPSILON;
    if !needs_move && !needs_resize && !needs_rotation {
        return Ok((false, None));
    }
    let mut last_seen = editor.history().peek_undo().map(|step| step.id);
    let mut first = None;
    let mut last = None;
    let mut steps = 0usize;
    if needs_move {
        editor.move_node_to(id, target.x, target.y)?;
        note_history_step(editor, &mut last_seen, &mut first, &mut last, &mut steps);
    }
    if needs_resize {
        editor.resize_node(id, target.width, target.height)?;
        note_history_step(editor, &mut last_seen, &mut first, &mut last, &mut steps);
    }
    if needs_rotation {
        editor.set_node_rotation(id, target.rotation)?;
        note_history_step(editor, &mut last_seen, &mut first, &mut last, &mut steps);
    }
    let group = match (first, last) {
        (Some(first_id), Some(last_id)) if steps > 1 => Some(CompoundUndo {
            first_id,
            last_id,
            steps,
        }),
        _ => None,
    };
    Ok((steps > 0, group))
}

fn editor_error(error: EditorError) -> String {
    AppError::Editor(error).user_message()
}

fn project_item(row: &ProjectRow) -> ProjectItem {
    ProjectItem {
        id: model::shared_display(row.id),
        name: row.name.as_str().into(),
        count: i32::try_from(row.count).unwrap_or(i32::MAX),
        updated_label: row.updated_label.as_str().into(),
        active: row.active,
    }
}

fn locale_items(selected: Locale) -> Vec<LocaleItem> {
    ALL_LOCALES
        .iter()
        .map(|locale| LocaleItem {
            id: locale.code().into(),
            name: locale.native_name().into(),
            selected: *locale == selected,
        })
        .collect()
}

fn design_item(locale: Locale, row: &DesignRow) -> DesignItem {
    DesignItem {
        id: model::shared_display(row.id),
        name: row.name.as_str().into(),
        kind: ui_doc_kind(row.kind),
        kind_label: model::design_kind_label(locale, row.kind).into(),
        project_id: model::shared_display(row.project_id),
        project_name: row.project_name.as_str().into(),
        updated_label: row.updated_label.as_str().into(),
        size_label: row.size_label.as_str().into(),
        active: row.active,
    }
}

struct PaletteCommandDef {
    id: &'static str,
    label: &'static str,
    icon: IconName,
    shortcut: &'static str,
    destructive: bool,
    enabled: bool,
    separator_before: bool,
    keywords: &'static str,
}

fn palette_commands(
    locale: Locale,
    editor_open: bool,
    has_selection: bool,
    can_undo: bool,
    can_redo: bool,
    dark: bool,
    query: &str,
) -> Vec<PaletteCommandItem> {
    let selection_enabled = editor_open && has_selection;
    let mut defs = vec![
        PaletteCommandDef {
            id: "new-design",
            label: i18n::t(locale, "New design"),
            icon: IconName::FilePlus,
            shortcut: "Ctrl N",
            destructive: false,
            enabled: true,
            separator_before: false,
            keywords: "create file document",
        },
        PaletteCommandDef {
            id: "new-board",
            label: i18n::t(locale, "New board"),
            icon: IconName::StickyNote,
            shortcut: "",
            destructive: false,
            enabled: true,
            separator_before: false,
            keywords: "create file whiteboard jam",
        },
        PaletteCommandDef {
            id: "new-slides",
            label: i18n::t(locale, "New slides"),
            icon: IconName::Presentation,
            shortcut: "",
            destructive: false,
            enabled: true,
            separator_before: false,
            keywords: "create file deck presentation",
        },
        PaletteCommandDef {
            id: "open",
            label: i18n::t(locale, "Open"),
            icon: IconName::FolderOpen,
            shortcut: "Ctrl O",
            destructive: false,
            enabled: true,
            separator_before: false,
            keywords: "file library import",
        },
        PaletteCommandDef {
            id: "open-file",
            label: i18n::t(locale, "Open from file..."),
            icon: IconName::FolderOpen,
            shortcut: "",
            destructive: false,
            enabled: true,
            separator_before: false,
            keywords: "file dialog import design document",
        },
        PaletteCommandDef {
            id: "save",
            label: i18n::t(locale, "Save"),
            icon: IconName::FileCheck,
            shortcut: "Ctrl S",
            destructive: false,
            enabled: editor_open,
            separator_before: false,
            keywords: "file write store",
        },
        PaletteCommandDef {
            id: "export-png",
            label: i18n::t(locale, "Export PNG..."),
            icon: IconName::Download,
            shortcut: "",
            destructive: false,
            enabled: editor_open,
            separator_before: false,
            keywords: "export image png file dialog",
        },
        PaletteCommandDef {
            id: "export-svg",
            label: i18n::t(locale, "Export SVG..."),
            icon: IconName::Download,
            shortcut: "",
            destructive: false,
            enabled: editor_open,
            separator_before: false,
            keywords: "export vector svg file dialog",
        },
        PaletteCommandDef {
            id: "undo",
            label: i18n::t(locale, "Undo"),
            icon: IconName::Undo2,
            shortcut: "Ctrl Z",
            destructive: false,
            enabled: editor_open && can_undo,
            separator_before: true,
            keywords: "edit history back",
        },
        PaletteCommandDef {
            id: "redo",
            label: i18n::t(locale, "Redo"),
            icon: IconName::Redo2,
            shortcut: "Ctrl Shift Z",
            destructive: false,
            enabled: editor_open && can_redo,
            separator_before: false,
            keywords: "edit history forward",
        },
        PaletteCommandDef {
            id: "copy",
            label: i18n::t(locale, "Copy"),
            icon: IconName::Copy,
            shortcut: "Ctrl C",
            destructive: false,
            enabled: selection_enabled,
            separator_before: false,
            keywords: "clipboard selection image svg",
        },
        PaletteCommandDef {
            id: "cut",
            label: i18n::t(locale, "Cut"),
            icon: IconName::FileText,
            shortcut: "Ctrl X",
            destructive: true,
            enabled: selection_enabled,
            separator_before: false,
            keywords: "clipboard remove selection",
        },
        PaletteCommandDef {
            id: "paste",
            label: i18n::t(locale, "Paste"),
            icon: IconName::FolderInput,
            shortcut: "Ctrl V",
            destructive: false,
            enabled: editor_open,
            separator_before: false,
            keywords: "clipboard insert nodes image svg text",
        },
        PaletteCommandDef {
            id: "duplicate",
            label: i18n::t(locale, "Duplicate"),
            icon: IconName::Copy,
            shortcut: "Ctrl D",
            destructive: false,
            enabled: selection_enabled,
            separator_before: false,
            keywords: "copy clone selection",
        },
        PaletteCommandDef {
            id: "delete",
            label: i18n::t(locale, "Delete"),
            icon: IconName::Trash2,
            shortcut: "Del",
            destructive: true,
            enabled: selection_enabled,
            separator_before: false,
            keywords: "remove selection",
        },
        PaletteCommandDef {
            id: "group",
            label: i18n::t(locale, "Group"),
            icon: IconName::Group,
            shortcut: "Ctrl G",
            destructive: false,
            enabled: selection_enabled,
            separator_before: false,
            keywords: "selection arrange",
        },
        PaletteCommandDef {
            id: "ungroup",
            label: i18n::t(locale, "Ungroup"),
            icon: IconName::SquaresIntersect,
            shortcut: "Ctrl Shift G",
            destructive: false,
            enabled: selection_enabled,
            separator_before: false,
            keywords: "selection arrange",
        },
        PaletteCommandDef {
            id: "bring-to-front",
            label: i18n::t(locale, "Bring to front"),
            icon: IconName::ArrowUp,
            shortcut: "Ctrl ]",
            destructive: false,
            enabled: selection_enabled,
            separator_before: false,
            keywords: "order layer z",
        },
        PaletteCommandDef {
            id: "send-to-back",
            label: i18n::t(locale, "Send to back"),
            icon: IconName::ArrowDown,
            shortcut: "Ctrl [",
            destructive: false,
            enabled: selection_enabled,
            separator_before: false,
            keywords: "order layer z",
        },
        PaletteCommandDef {
            id: "zoom-in",
            label: i18n::t(locale, "Zoom in"),
            icon: IconName::ZoomIn,
            shortcut: "Ctrl =",
            destructive: false,
            enabled: editor_open,
            separator_before: true,
            keywords: "view scale magnify",
        },
        PaletteCommandDef {
            id: "zoom-out",
            label: i18n::t(locale, "Zoom out"),
            icon: IconName::Minus,
            shortcut: "Ctrl -",
            destructive: false,
            enabled: editor_open,
            separator_before: false,
            keywords: "view scale shrink",
        },
        PaletteCommandDef {
            id: "zoom-fit",
            label: i18n::t(locale, "Zoom to fit"),
            icon: IconName::Scaling,
            shortcut: "Shift 1",
            destructive: false,
            enabled: editor_open,
            separator_before: false,
            keywords: "view scale page canvas",
        },
        PaletteCommandDef {
            id: "toggle-theme",
            label: i18n::t(locale, "Toggle light/dark theme"),
            icon: if dark { IconName::Sun } else { IconName::Moon },
            shortcut: "",
            destructive: false,
            enabled: true,
            separator_before: true,
            keywords: "appearance color dark light mode",
        },
    ];
    if editor_open {
        defs.push(PaletteCommandDef {
            id: "back-to-library",
            label: i18n::t(locale, "Back to library"),
            icon: IconName::Home,
            shortcut: "",
            destructive: false,
            enabled: true,
            separator_before: true,
            keywords: "close design home files",
        });
    }
    let tokens: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    defs.into_iter()
        .filter(|def| {
            if tokens.is_empty() {
                return true;
            }
            let haystack = format!("{} {} {} {}", def.label, def.keywords, def.id, def.shortcut)
                .to_lowercase();
            tokens.iter().all(|token| haystack.contains(token.as_str()))
        })
        .map(|def| PaletteCommandItem {
            id: def.id.into(),
            label: def.label.into(),
            icon: def.icon,
            shortcut: def.shortcut.into(),
            destructive: def.destructive,
            enabled: def.enabled,
            separator_before: def.separator_before,
        })
        .collect()
}

fn build_ruler_ticks(pan: f32, zoom: f32, extent: f32) -> Vec<RulerTick> {
    if !pan.is_finite() || !zoom.is_finite() || zoom <= 0.0 || extent <= 0.0 {
        return Vec::new();
    }
    let (step, label_step) = if zoom >= 1.25 {
        (5.0_f32, 50.0_f32)
    } else if zoom >= 0.5 {
        (10.0_f32, 100.0_f32)
    } else if zoom >= 0.2 {
        (50.0_f32, 500.0_f32)
    } else {
        (100.0_f32, 1000.0_f32)
    };
    let start_world = (((0.0 - pan) / zoom) / step).floor() * step;
    let end_world = (((extent - pan) / zoom) / step).ceil() * step;
    let mut ticks = Vec::new();
    let mut world = start_world;
    let mut guard = 0;
    while world <= end_world && guard < 600 {
        let offset = world * zoom + pan;
        let label_world = (world / label_step).round() * label_step;
        let is_label = (world - label_world).abs() < 0.001;
        if offset >= -1.0 && offset <= extent + 1.0 {
            ticks.push(RulerTick {
                offset,
                label: if is_label {
                    format!("{}", world.round()).into()
                } else {
                    String::new().into()
                },
                major: is_label,
            });
        }
        world += step;
        guard += 1;
    }
    ticks
}

const fn kind_icon(kind: NodeKind) -> IconName {
    match kind {
        NodeKind::Canvas => IconName::Layers,
        NodeKind::Frame => IconName::Frame,
        NodeKind::Group => IconName::Group,
        NodeKind::Section => IconName::LayoutGrid,
        NodeKind::Rectangle | NodeKind::BooleanOperation => IconName::Square,
        NodeKind::Ellipse => IconName::Circle,
        NodeKind::Line => IconName::Minus,
        NodeKind::Polygon => IconName::Triangle,
        NodeKind::Star => IconName::Star,
        NodeKind::Vector => IconName::PenTool,
        NodeKind::Text => IconName::Type,
        NodeKind::Spec => IconName::FileText,
        NodeKind::ShapeWithText => IconName::Shapes,
        NodeKind::Component | NodeKind::Instance => IconName::Diamond,
        NodeKind::ComponentSet => IconName::Component,
        NodeKind::Connector => IconName::Spline,
        NodeKind::Sticky => IconName::StickyNote,
        NodeKind::Slide | NodeKind::SlideRow | NodeKind::SlideGrid => IconName::Presentation,
    }
}

fn parse_f32(value: &str, field: &str) -> Result<f32, AppError> {
    let parsed = value
        .trim()
        .parse::<f32>()
        .map_err(|_| AppError::Message(format!("{field} must be a number.")))?;
    if !parsed.is_finite() {
        return Err(AppError::Message(format!(
            "{field} must be a finite number."
        )));
    }
    Ok(parsed)
}

fn parse_stop_position(value: &str) -> Result<f32, AppError> {
    let percent = parse_f32(value, "Stop position")?;
    if !(0.0..=100.0).contains(&percent) {
        return Err(AppError::Message(
            "Gradient stop position must be between 0 and 100.".to_owned(),
        ));
    }
    Ok(percent / 100.0)
}

fn parse_text_family(value: &str) -> Result<String, AppError> {
    let family = value.trim();
    if family.is_empty() {
        return Err(AppError::Message("Font family is required.".to_owned()));
    }
    Ok(family.to_owned())
}

fn parse_text_align(value: &str) -> Result<TextAlign, AppError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "left" => Ok(TextAlign::Left),
        "center" => Ok(TextAlign::Center),
        "right" => Ok(TextAlign::Right),
        "justify" | "justified" => Ok(TextAlign::Justified),
        _ => Err(AppError::Message(
            "Text alignment must be Left, Center, Right, or Justify.".to_owned(),
        )),
    }
}

fn parse_vertical_align(value: &str) -> Result<VerticalAlign, AppError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "top" => Ok(VerticalAlign::Top),
        "center" | "middle" => Ok(VerticalAlign::Center),
        "bottom" => Ok(VerticalAlign::Bottom),
        _ => Err(AppError::Message(
            "Vertical alignment must be Top, Center, or Bottom.".to_owned(),
        )),
    }
}

fn parse_line_height(value: &str) -> Result<Option<f32>, AppError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return Ok(None);
    }
    let numeric = trimmed
        .strip_suffix("px")
        .or_else(|| trimmed.strip_suffix("PX"))
        .or_else(|| trimmed.strip_suffix("Px"))
        .or_else(|| trimmed.strip_suffix("pX"))
        .unwrap_or(trimmed)
        .trim();
    let height = parse_f32(numeric, "Line height")?;
    if height <= 0.0 {
        return Err(AppError::Message(
            "Line height must be greater than 0 or Auto.".to_owned(),
        ));
    }
    Ok(Some(height))
}

fn parse_letter_spacing(value: &str) -> Result<f32, AppError> {
    parse_f32(value, "Letter spacing")
}

fn parse_text_style(size: &str, weight: &str) -> Result<(f32, u16), AppError> {
    let font_size = parse_f32(size, "Font size")?;
    if font_size <= 0.0 {
        return Err(AppError::Message(
            "Font size must be greater than 0.".to_owned(),
        ));
    }
    let font_weight = parse_weight(weight)?;
    Ok((font_size, font_weight))
}

fn parse_node_id(value: &str) -> Option<NodeId> {
    let rest = value.strip_prefix('n')?;
    let (index, generation) = rest.split_once("(g")?;
    let generation = generation.strip_suffix(')')?;
    Some(NodeId::new(
        index.parse::<u32>().ok()?,
        generation.parse::<u32>().ok()?,
    ))
}

const fn fill_mode_from_ui(kind: UiFillKind) -> FillMode {
    match kind {
        UiFillKind::Solid => FillMode::Solid,
        UiFillKind::Linear => FillMode::Linear,
        UiFillKind::Radial => FillMode::Radial,
    }
}

const fn fill_kind_to_ui(mode: FillMode) -> UiFillKind {
    match mode {
        FillMode::Solid => UiFillKind::Solid,
        FillMode::Linear => UiFillKind::Linear,
        FillMode::Radial => UiFillKind::Radial,
    }
}

fn next_page_name(document: &Document, locale: Locale) -> String {
    let existing: Vec<&str> = document
        .pages()
        .iter()
        .filter_map(|id| document.get(*id))
        .map(|node| node.name.as_str())
        .collect();
    let mut index = document.pages().len().saturating_add(1);
    loop {
        let candidate = i18n::format(locale, "Page {0}", &[&index.to_string()]);
        if !existing.contains(&candidate.as_str()) {
            return candidate;
        }
        index = index.saturating_add(1);
    }
}

const fn ui_filter(filter: DesignFilter) -> UiDesignFilter {
    match filter {
        DesignFilter::All => UiDesignFilter::All,
        DesignFilter::Design => UiDesignFilter::Design,
        DesignFilter::Board => UiDesignFilter::Board,
        DesignFilter::Slides => UiDesignFilter::Slides,
    }
}

const fn core_filter(filter: UiDesignFilter) -> DesignFilter {
    match filter {
        UiDesignFilter::All => DesignFilter::All,
        UiDesignFilter::Design => DesignFilter::Design,
        UiDesignFilter::Board => DesignFilter::Board,
        UiDesignFilter::Slides => DesignFilter::Slides,
    }
}

const fn ui_doc_kind(kind: DesignKind) -> DocKind {
    match kind {
        DesignKind::Design => DocKind::Design,
        DesignKind::Board => DocKind::Board,
        DesignKind::Slides => DocKind::Slides,
    }
}

const fn core_doc_kind(kind: DocKind) -> DesignKind {
    match kind {
        DocKind::Design => DesignKind::Design,
        DocKind::Board => DesignKind::Board,
        DocKind::Slides => DesignKind::Slides,
    }
}

const fn ui_sort(sort: DesignSort) -> SortOption {
    match sort {
        DesignSort::Name => SortOption::Name,
        DesignSort::CreatedAt => SortOption::Created,
        DesignSort::UpdatedAt => SortOption::Updated,
        DesignSort::LastOpenedAt => SortOption::LastOpened,
    }
}

const fn core_sort(sort: SortOption) -> DesignSort {
    match sort {
        SortOption::Name => DesignSort::Name,
        SortOption::Created => DesignSort::CreatedAt,
        SortOption::Updated => DesignSort::UpdatedAt,
        SortOption::LastOpened => DesignSort::LastOpenedAt,
    }
}

const fn ui_theme(mode: ThemeMode) -> ThemePreference {
    match mode {
        ThemeMode::System => ThemePreference::System,
        ThemeMode::Light => ThemePreference::Light,
        ThemeMode::Dark => ThemePreference::Dark,
    }
}

const fn core_theme(mode: ThemePreference) -> ThemeMode {
    match mode {
        ThemePreference::System => ThemeMode::System,
        ThemePreference::Light => ThemeMode::Light,
        ThemePreference::Dark => ThemeMode::Dark,
    }
}

const fn ui_theme_seed(seed: ThemeSeed) -> UiThemeSeed {
    match seed {
        ThemeSeed::Violet => UiThemeSeed::Violet,
        ThemeSeed::Blue => UiThemeSeed::Blue,
        ThemeSeed::Green => UiThemeSeed::Green,
        ThemeSeed::Amber => UiThemeSeed::Amber,
        ThemeSeed::Rose => UiThemeSeed::Rose,
        ThemeSeed::Teal => UiThemeSeed::Teal,
    }
}

const fn core_theme_seed(seed: UiThemeSeed) -> ThemeSeed {
    match seed {
        UiThemeSeed::Violet => ThemeSeed::Violet,
        UiThemeSeed::Blue => ThemeSeed::Blue,
        UiThemeSeed::Green => ThemeSeed::Green,
        UiThemeSeed::Amber => ThemeSeed::Amber,
        UiThemeSeed::Rose => ThemeSeed::Rose,
        UiThemeSeed::Teal => ThemeSeed::Teal,
    }
}

fn parse_id<T: FromStr>(value: &str, what: &str) -> Result<T, AppError> {
    value
        .parse::<T>()
        .map_err(|_| AppError::Message(format!("Unknown {what}.")))
}

fn parse_project_id(value: &str) -> Result<ProjectId, AppError> {
    parse_id(value, "project")
}

fn parse_design_id(value: &str) -> Result<DesignId, AppError> {
    parse_id(value, "design")
}

fn fallback_workspace() -> PathBuf {
    std::env::temp_dir().join(format!(
        "open-pencil-agent-workspace-{}",
        std::process::id()
    ))
}

/// Owns the main Slint window and wires its callbacks to the library/editor/AI controllers.
pub struct AppController {
    window: AppWindow,
    inner: Rc<ControllerInner>,
    pump_timer: RefCell<Option<Timer>>,
}

impl AppController {
    /// Opens the default library in a background worker and builds the main window.
    pub fn new() -> Result<Self, slint::PlatformError> {
        let data_dir = open_pencil_store::resolve_data_dir().map_err(AppError::from);
        let workspace = match &data_dir {
            Ok(dir) => dir.join("agent-workspace"),
            Err(_) => fallback_workspace(),
        };
        let controller = Self::with_worker(data_dir, workspace)?;
        controller.ensure_ipc_from_env();
        controller.ensure_mcp_from_env();
        Ok(controller)
    }

    /// Opens an explicit data directory in a background worker (used with `OPEN_PENCIL_DATA_DIR`
    /// or by tests and embedders).
    pub fn with_data_dir(data_dir: impl Into<PathBuf>) -> Result<Self, slint::PlatformError> {
        let data_dir = data_dir.into();
        let workspace = data_dir.join("agent-workspace");
        let controller = Self::with_worker(Ok(data_dir), workspace)?;
        controller.ensure_ipc_from_env();
        controller.ensure_mcp_from_env();
        Ok(controller)
    }

    /// Builds the window over a store owned synchronously by the UI thread.
    ///
    /// Intended for headless tests and small embedders; the desktop entry point uses [`Self::new`]
    /// with the background worker.
    pub fn new_inline(data_dir: impl AsRef<Path>) -> Result<Self, slint::PlatformError> {
        let path = data_dir.as_ref();
        let (core, report) = LibraryCore::open(path)
            .map_err(|error| slint::PlatformError::Other(error.user_message()))?;
        let recovery_events = report.events.len();
        let controller = Self::from_core(core, path.join("agent-workspace"))?;
        if recovery_events > 0 {
            let key = if recovery_events == 1 {
                "Recovered {0} unfinished save."
            } else {
                "Recovered {0} unfinished saves."
            };
            let count = recovery_events.to_string();
            controller
                .inner
                .show_info(controller.inner.trf(key, &[&count]));
        }
        Ok(controller)
    }

    /// Builds the window over an already opened store (synchronous, for tests and embedders).
    pub fn from_store(store: Store) -> Result<Self, slint::PlatformError> {
        let core = LibraryCore::from_store(store)
            .map_err(|error| slint::PlatformError::Other(error.user_message()))?;
        Self::from_core(core, fallback_workspace())
    }

    fn from_core(core: LibraryCore, workspace: PathBuf) -> Result<Self, slint::PlatformError> {
        let snapshot = core
            .snapshot()
            .map_err(|error| slint::PlatformError::Other(error.user_message()))?;
        let persisted_editor = snapshot.editor.as_ref().map(|session| session.design_id);
        let controller =
            Self::with_backend(Backend::Inline(Box::new(core)), false, workspace, false)?;
        controller.inner.apply_snapshot(snapshot);
        if let Some(design_id) = persisted_editor {
            controller.inner.load_inline_editor(design_id);
        }
        Ok(controller)
    }

    fn with_worker(
        data_dir: Result<PathBuf, AppError>,
        workspace: PathBuf,
    ) -> Result<Self, slint::PlatformError> {
        let worker = StoreWorker::spawn(data_dir);
        Self::with_backend(Backend::Worker(worker), true, workspace, true)
    }

    fn with_backend(
        backend: Backend,
        loading: bool,
        workspace: PathBuf,
        async_render: bool,
    ) -> Result<Self, slint::PlatformError> {
        let window = AppWindow::new()?;
        if loading {
            window.global::<AppState>().set_loading(true);
        }
        let locale = Rc::new(Cell::new(Locale::En));
        {
            let i18n_global = window.global::<I18n>();
            let translate_locale = Rc::clone(&locale);
            i18n_global.on_translate(move |key, _revision| {
                i18n::translate(translate_locale.get(), key.as_str()).into()
            });
            let arg_locale = Rc::clone(&locale);
            i18n_global.on_translate_arg(move |key, arg, _revision| {
                i18n::translate_arg(arg_locale.get(), key.as_str(), arg.as_str()).into()
            });
        }
        let (notices_tx, notices_rx) = mpsc::channel();
        let inner = Rc::new(ControllerInner {
            window: window.as_weak(),
            locale,
            backend: RefCell::new(backend),
            status_message: RefCell::new(String::new()),
            last_snapshot: RefCell::new(None),
            editor: RefCell::new(None),
            inline_edit: RefCell::new(None),
            editor_ui_cache: RefCell::new(None),
            canvas: RefCell::new(CanvasEngine::new()),
            render_worker: RefCell::new(if async_render {
                RenderWorker::spawn().ok()
            } else {
                None
            }),
            render_generation: Cell::new(0),
            render_doc_cache: RefCell::new(None),
            adaptive_quality: Cell::new(1.0),
            draft_from_load: Cell::new(false),
            canvas_size: Cell::new((DEFAULT_CANVAS_WIDTH, DEFAULT_CANVAS_HEIGHT)),
            pointer: RefCell::new(PointerState::default()),
            compound_undo: RefCell::new(Vec::new()),
            compound_redo: RefCell::new(Vec::new()),
            shift_held: Cell::new(false),
            space_pan: Cell::new(false),
            ai: RefCell::new(AiState::default()),
            ai_workspace: workspace,
            last_render_error: RefCell::new(None),
            open_tabs: RefCell::new(Vec::new()),
            pending_close: Cell::new(false),
            pending_open_tab: RefCell::new(None),
            render_dirty: Cell::new(false),
            ui_sync_dirty: Cell::new(false),
            ai_sync_dirty: Cell::new(false),
            interaction_until: Cell::new(None),
            needs_final_render: Cell::new(false),
            last_deferred_refresh: RefCell::new(None),
            last_ai_sync: RefCell::new(None),
            design_system_key: RefCell::new(None),
            active_variable_collection: RefCell::new(None),
            ipc: RefCell::new(None),
            mcp: RefCell::new(None),
            clipboard: RefCell::new(Box::new(FallbackClipboard::new())),
            tool_undo: RefCell::new(Vec::new()),
            tool_redo: RefCell::new(Vec::new()),
            notices_tx,
            notices_rx: RefCell::new(notices_rx),
        });
        register_callbacks(&window, &inner);
        register_rendering_notifier(&window, &inner);
        Ok(Self {
            window,
            inner,
            pump_timer: RefCell::new(None),
        })
    }

    /// The Slint window owned by the controller.
    pub fn window(&self) -> &AppWindow {
        &self.window
    }

    /// Starts the IPC server with the default environment configuration unless disabled.
    fn ensure_ipc_from_env(&self) {
        if self.inner.ipc.borrow().is_some() || !crate::ipc::ipc_enabled() {
            return;
        }
        match IpcService::start_default() {
            Ok(Some(service)) => {
                *self.inner.ipc.borrow_mut() = Some(service);
            }
            Ok(None) => {}
            Err(error) => {
                self.inner.show_error(
                    self.inner
                        .trf("Could not start the IPC server: {0}", &[&error.to_string()]),
                );
            }
        }
    }

    fn ensure_mcp_from_env(&self) {
        if self.inner.mcp.borrow().is_some() {
            return;
        }
        let Some(ipc) = self.inner.ipc.borrow().clone() else {
            return;
        };
        let workspace = self.inner.ai_workspace.clone();
        if let Err(error) = std::fs::create_dir_all(&workspace) {
            self.inner.show_error(self.inner.trf(
                "Could not prepare the AI workspace: {0}",
                &[&error.to_string()],
            ));
            return;
        }
        let config = McpConfig::new().with_root(&workspace);
        let executor: ToolExecutor = Arc::new(move |name: &str, arguments: &serde_json::Value| {
            match ipc.request(IpcRequest::ToolCall {
                name: name.to_owned(),
                arguments: arguments.clone(),
            }) {
                IpcResponse::Result { result } => Ok(result),
                IpcResponse::Error { message, .. } => Err(ToolError::InvalidInput(message)),
                IpcResponse::Pong { .. } => Err(ToolError::InvalidInput(
                    "unexpected IPC response".to_owned(),
                )),
            }
        });
        match McpHttpServer::bind_with_executor(config, executor) {
            Ok(server) => *self.inner.mcp.borrow_mut() = Some(server),
            Err(error) => self.inner.show_error(
                self.inner
                    .trf("Could not start the MCP server: {0}", &[&error.to_string()]),
            ),
        }
    }

    /// Bound MCP URL of the app's own tools, when the server is running.
    #[must_use]
    pub fn mcp_url(&self) -> Option<String> {
        self.inner
            .mcp
            .borrow()
            .as_ref()
            .map(|server| server.mcp_url().to_owned())
    }

    /// Starts the IPC server with an explicit configuration (discovery, port, limits).
    pub fn start_ipc_with(
        &self,
        config: open_pencil_protocol::IpcServerConfig,
    ) -> Result<(), AppError> {
        let service = IpcService::start(config, crate::ipc::IPC_REQUEST_TIMEOUT)
            .map_err(|error| AppError::Message(error.to_string()))?;
        *self.inner.ipc.borrow_mut() = Some(service);
        Ok(())
    }

    /// Bound IPC loopback address, when the server is running.
    #[must_use]
    pub fn ipc_address(&self) -> Option<std::net::SocketAddr> {
        self.inner
            .ipc
            .borrow()
            .as_ref()
            .map(|service| service.address())
    }

    /// Discovery file written by the running IPC server, when enabled.
    #[must_use]
    pub fn ipc_discovery_path(&self) -> Option<PathBuf> {
        self.inner
            .ipc
            .borrow()
            .as_ref()
            .and_then(|service| service.discovery_path().map(Path::to_path_buf))
    }

    /// Replaces the clipboard backend (used by tests and embedders).
    pub fn set_clipboard_backend(&self, backend: Box<dyn ClipboardBackend>) {
        *self.inner.clipboard.borrow_mut() = backend;
    }

    /// Opens a local document file through the library and editor.
    pub fn open_document_path(&self, path: impl AsRef<Path>) {
        self.inner.dispatch(Command::OpenDocument {
            path: path.as_ref().to_path_buf(),
        });
    }

    /// Opens files/deep-link targets passed to a newly started instance.
    pub fn handle_startup_targets(&self, targets: &[PathBuf]) {
        for path in targets {
            self.open_document_path(path);
        }
    }

    /// The most recent snapshot pushed to the UI.
    pub fn snapshot(&self) -> Option<LibrarySnapshot> {
        self.inner.last_snapshot.borrow().clone()
    }

    /// Provides the GPU texture or CPU image rendered by `open-pencil-render` to `CanvasView`.
    pub fn set_canvas_image(&self, image: slint::Image, ready: bool) {
        let state = self.window.global::<AppState>();
        state.set_canvas_image(image);
        state.set_canvas_ready(ready);
    }

    /// Updates the logical canvas size used for rendering (also fed by `CanvasView.resized`).
    pub fn set_canvas_size(&self, width: f32, height: f32) {
        self.inner.set_canvas_size(width, height);
    }

    /// Processes pending backend and AI worker events now; the event-loop timer calls this
    /// automatically.
    pub fn poll_backend(&self) {
        self.inner.pump_events();
    }

    /// Shows the main window.
    pub fn show(&self) -> Result<(), slint::PlatformError> {
        self.start_pump();
        self.window.show()
    }

    /// Runs the Slint event loop until the window closes.
    pub fn run(&self) -> Result<(), slint::PlatformError> {
        self.ensure_ipc_from_env();
        self.start_pump();
        self.window.run()
    }

    fn start_pump(&self) {
        if self.pump_timer.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(&self.inner);
        let timer = Timer::default();
        timer.start(TimerMode::Repeated, EVENT_PUMP_INTERVAL, move || {
            if let Some(inner) = weak.upgrade() {
                inner.pump_events();
            }
        });
        *self.pump_timer.borrow_mut() = Some(timer);
    }

    #[cfg(test)]
    pub(crate) fn enqueue_question(&self, request: QuestionRequest) {
        self.inner.ai.borrow_mut().questions.push(request);
        self.inner.sync_question_ui();
    }

    #[cfg(test)]
    pub(crate) fn question_answers(&self) -> Vec<(QuestionId, QuestionResponse)> {
        self.inner.ai.borrow().answers.clone()
    }

    #[cfg(test)]
    pub(crate) fn active_editor_dirty(&self) -> bool {
        self.inner
            .editor
            .borrow()
            .as_ref()
            .is_some_and(ActiveEditor::is_dirty)
    }

    #[cfg(test)]
    pub(crate) fn active_selected_node(&self) -> Option<Node> {
        self.inner.selected_primary_node()
    }

    #[cfg(test)]
    pub(crate) fn active_document(&self) -> Option<Document> {
        self.inner
            .editor
            .borrow()
            .as_ref()
            .map(|active| active.editor.document().clone())
    }
}

impl Drop for AppController {
    fn drop(&mut self) {
        if let Some(service) = self.inner.ipc.borrow().as_ref() {
            service.shutdown();
        }
    }
}

fn register_rendering_notifier(window: &AppWindow, inner: &Rc<ControllerInner>) {
    #[cfg(feature = "wgpu")]
    {
        let weak = Rc::downgrade(inner);
        let _result = window.window().set_rendering_notifier(move |state, api| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            match (state, api) {
                (
                    slint::RenderingState::RenderingSetup,
                    slint::GraphicsAPI::WGPU30 { device, queue, .. },
                ) => {
                    inner.on_gpu_ready(device, queue);
                }
                (slint::RenderingState::RenderingTeardown, _) => {
                    if let Some(worker) = inner.render_worker.borrow().as_ref() {
                        worker.clear_gpu();
                    } else {
                        inner.canvas.borrow_mut().clear_gpu();
                    }
                }
                _ => {}
            }
        });
    }
    #[cfg(not(feature = "wgpu"))]
    {
        let _ = (window, inner);
    }
}

fn register_callbacks(window: &AppWindow, inner: &Rc<ControllerInner>) {
    let actions = window.global::<AppActions>();

    // ----- Library callbacks -----
    {
        let weak = Rc::downgrade(inner);
        actions.on_create_project(move |name| {
            if let Some(inner) = weak.upgrade() {
                inner.dispatch(Command::CreateProject {
                    name: name.to_string(),
                });
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_rename_project(move |id, name| {
            if let Some(inner) = weak.upgrade() {
                match parse_project_id(&id) {
                    Ok(id) => inner.dispatch(Command::RenameProject {
                        id,
                        name: name.to_string(),
                    }),
                    Err(error) => inner.show_error(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_delete_project(move |id| {
            if let Some(inner) = weak.upgrade() {
                match parse_project_id(&id) {
                    Ok(id) => inner.dispatch(Command::DeleteProject(id)),
                    Err(error) => inner.show_error(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_select_section(move |section| {
            if let Some(inner) = weak.upgrade() {
                if section.is_empty() {
                    inner.dispatch(Command::SelectSection(None));
                } else {
                    match parse_project_id(&section) {
                        Ok(id) => inner.dispatch(Command::SelectSection(Some(id))),
                        Err(error) => inner.show_error(error.user_message()),
                    }
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_search_changed(move |query| {
            if let Some(inner) = weak.upgrade() {
                inner.dispatch(Command::SearchChanged(query.to_string()));
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_kind_filter_changed(move |filter| {
            if let Some(inner) = weak.upgrade() {
                inner.dispatch(Command::KindFilterChanged(core_filter(filter)));
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_sort_changed(move |sort| {
            if let Some(inner) = weak.upgrade() {
                inner.dispatch(Command::SortChanged(core_sort(sort)));
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_toggle_sort_direction(move || {
            if let Some(inner) = weak.upgrade() {
                inner.dispatch(Command::ToggleSortDirection);
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_theme_mode_changed(move |mode| {
            if let Some(inner) = weak.upgrade() {
                inner.dispatch(Command::SetTheme(core_theme(mode)));
                if inner.editor.borrow().is_some() {
                    inner.render_canvas();
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_theme_seed_changed(move |seed| {
            if let Some(inner) = weak.upgrade() {
                inner.dispatch(Command::SetThemeSeed(core_theme_seed(seed)));
                if inner.editor.borrow().is_some() {
                    inner.render_canvas();
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_locale_changed(move |code| {
            if let Some(inner) = weak.upgrade()
                && let Some(locale) = Locale::parse(code.as_str())
            {
                inner.dispatch(Command::SetLocale(locale));
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_create_design(move |name, kind| {
            if let Some(inner) = weak.upgrade() {
                inner.dispatch(Command::CreateDesign {
                    project_id: None,
                    name: name.to_string(),
                    kind: core_doc_kind(kind),
                    open: false,
                });
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_new_design_tab(move || {
            if let Some(inner) = weak.upgrade() {
                inner.dispatch(Command::CreateDesign {
                    project_id: None,
                    name: inner.tr("Untitled design"),
                    kind: DesignKind::Design,
                    open: true,
                });
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_open_design(move |id| {
            if let Some(inner) = weak.upgrade() {
                match parse_design_id(&id) {
                    Ok(id) => inner.dispatch(Command::OpenDesign(id)),
                    Err(error) => inner.show_error(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_close_editor(move || {
            if let Some(inner) = weak.upgrade() {
                inner.close_editor();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_open_tab(move |id| {
            if let Some(inner) = weak.upgrade() {
                match parse_design_id(&id) {
                    Ok(id) => inner.open_tab(id),
                    Err(error) => inner.show_error(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_close_tab(move |id| {
            if let Some(inner) = weak.upgrade() {
                match parse_design_id(&id) {
                    Ok(id) => inner.close_tab(id),
                    Err(error) => inner.show_error(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_rename_design(move |id, name| {
            if let Some(inner) = weak.upgrade() {
                match parse_design_id(&id) {
                    Ok(id) => inner.dispatch(Command::RenameDesign {
                        id,
                        name: name.to_string(),
                    }),
                    Err(error) => inner.show_error(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_delete_design(move |id| {
            if let Some(inner) = weak.upgrade() {
                match parse_design_id(&id) {
                    Ok(id) => inner.dispatch(Command::DeleteDesign(id)),
                    Err(error) => inner.show_error(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_move_design(move |id, target| {
            if let Some(inner) = weak.upgrade() {
                match (parse_design_id(&id), parse_project_id(&target)) {
                    (Ok(id), Ok(target_project_id)) => inner.dispatch(Command::MoveDesign {
                        id,
                        target_project_id,
                    }),
                    (Err(error), _) | (_, Err(error)) => inner.show_error(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_dismiss_status(move || {
            if let Some(inner) = weak.upgrade() {
                inner.clear_status();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_import_design(move |path| {
            if let Some(inner) = weak.upgrade() {
                let trimmed = path.trim();
                if trimmed.is_empty() {
                    inner.show_error(inner.tr(
                        "Enter the path of a design file (.fig, .jam, .deck, .pen, .sketch, .svg, .psd, .psb).",
                    ));
                } else {
                    inner.dispatch(Command::ImportDesign {
                        path: PathBuf::from(trimmed),
                    });
                }
            }
        });
    }

    // ----- Canvas callbacks -----
    {
        let weak = Rc::downgrade(inner);
        actions.on_canvas_resized(move |width, height| {
            if let Some(inner) = weak.upgrade() {
                inner.set_canvas_size(width, height);
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_canvas_pressed(move |x, y, button| {
            if let Some(inner) = weak.upgrade() {
                inner.canvas_pressed(x, y, button);
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_canvas_double_clicked(move |x, y| {
            if let Some(inner) = weak.upgrade() {
                inner.start_inline_edit_from_point(x, y);
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_canvas_dragged(move |x, y| {
            if let Some(inner) = weak.upgrade() {
                inner.canvas_dragged(x, y);
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_canvas_released(move |x, y, button| {
            if let Some(inner) = weak.upgrade() {
                inner.canvas_released(x, y, button);
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_canvas_scrolled(move |x, y, delta_x, delta_y, zoom, shift| {
            if let Some(inner) = weak.upgrade() {
                inner.canvas_scrolled(x, y, delta_x, delta_y, zoom, shift);
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_space_pan(move |active| {
            if let Some(inner) = weak.upgrade() {
                inner.space_pan.set(active);
                if !active && matches!(inner.pointer.borrow().mode, DragMode::Pan { .. }) {
                    *inner.pointer.borrow_mut() = PointerState::default();
                }
                inner.sync_editor_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_canvas_hovered(move |x, y, shift| {
            if let Some(inner) = weak.upgrade() {
                inner.canvas_hovered(x, y, shift);
            }
        });
    }

    // ----- Editor commands -----
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_tool(move |index| {
            if let Some(inner) = weak.upgrade() {
                let Some(tool) = tool_from_index(index) else {
                    return;
                };
                inner.with_editor(
                    |active| {
                        active.editor.set_tool(tool);
                        Ok(())
                    },
                    false,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_undo(move || {
            if let Some(inner) = weak.upgrade() {
                inner.undo_editor();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_redo(move || {
            if let Some(inner) = weak.upgrade() {
                inner.redo_editor();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_save_document(move || {
            if let Some(inner) = weak.upgrade() {
                inner.save_open_document();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_copy_selection(move || {
            if let Some(inner) = weak.upgrade() {
                inner.copy_selection(false);
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_cut_selection(move || {
            if let Some(inner) = weak.upgrade() {
                inner.copy_selection(true);
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_paste_clipboard(move || {
            if let Some(inner) = weak.upgrade() {
                inner.paste_clipboard();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_pick_open_file(move || {
            let Some(inner) = weak.upgrade() else {
                return "".into();
            };
            inner.pick_open_file().into()
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_open_document_path(move |path| {
            if let Some(inner) = weak.upgrade() {
                let trimmed = path.trim();
                if trimmed.is_empty() {
                    inner.show_error(inner.tr(
                        "Enter the path of a design file (.fig, .jam, .deck, .pen, .sketch, .svg, .psd, .psb).",
                    ));
                } else {
                    inner.dispatch(Command::OpenDocument {
                        path: PathBuf::from(trimmed),
                    });
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_export_png(move || {
            if let Some(inner) = weak.upgrade() {
                inner.export_with_dialog("png");
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_files_dropped(move |data| {
            if let Some(inner) = weak.upgrade() {
                inner.handle_dropped_transfer(&data);
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_duplicate_selection(move || {
            if let Some(inner) = weak.upgrade() {
                inner.with_editor(
                    |active| {
                        let _copies = active.editor.duplicate_selection()?;
                        Ok(())
                    },
                    true,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_delete_selection(move || {
            if let Some(inner) = weak.upgrade() {
                inner.with_editor(
                    |active| {
                        let _deleted = active.editor.delete_selection()?;
                        Ok(())
                    },
                    true,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_select_all_nodes(move || {
            if let Some(inner) = weak.upgrade() {
                inner.with_editor(
                    |active| {
                        active.editor.select_all()?;
                        Ok(())
                    },
                    false,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_select_none(move || {
            if let Some(inner) = weak.upgrade() {
                inner.with_editor(
                    |active| {
                        active.editor.select_none();
                        Ok(())
                    },
                    false,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_zoom_in(move || {
            if let Some(inner) = weak.upgrade() {
                inner.with_editor(
                    |active| {
                        active.editor.zoom_by(ZOOM_STEP)?;
                        Ok(())
                    },
                    true,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_zoom_out(move || {
            if let Some(inner) = weak.upgrade() {
                inner.with_editor(
                    |active| {
                        active.editor.zoom_by(1.0 / ZOOM_STEP)?;
                        Ok(())
                    },
                    true,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_zoom_preset(move |percent| {
            if let Some(inner) = weak.upgrade() {
                let zoom = (percent as f32 / 100.0).clamp(0.05, 64.0);
                inner.with_editor(
                    |active| {
                        active.editor.set_zoom(zoom)?;
                        Ok(())
                    },
                    true,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_fit_view(move || {
            if let Some(inner) = weak.upgrade() {
                let (width, height) = inner.canvas_size.get();
                inner.with_editor(
                    |active| {
                        active
                            .editor
                            .fit_to_page(Size::new(width, height), FIT_PADDING)?;
                        Ok(())
                    },
                    true,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_select_layer(move |id| {
            if let Some(inner) = weak.upgrade() {
                let Some(node_id) = parse_node_id(&id) else {
                    inner.show_error("Unknown layer.".to_owned());
                    return;
                };
                inner.with_editor(
                    |active| {
                        active.editor.select_single(node_id)?;
                        Ok(())
                    },
                    false,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_toggle_layer_visible(move |id| {
            if let Some(inner) = weak.upgrade() {
                let Some(node_id) = parse_node_id(&id) else {
                    inner.show_error("Unknown layer.".to_owned());
                    return;
                };
                inner.with_editor(
                    |active| {
                        if active.editor.document().is_page(node_id) {
                            return Ok(());
                        }
                        let visible = active
                            .editor
                            .document()
                            .get(node_id)
                            .is_none_or(|node| node.visible);
                        active.editor.set_node_visible(node_id, !visible)
                    },
                    true,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_toggle_layer_locked(move |id| {
            if let Some(inner) = weak.upgrade() {
                let Some(node_id) = parse_node_id(&id) else {
                    inner.show_error("Unknown layer.".to_owned());
                    return;
                };
                inner.with_editor(
                    |active| {
                        if active.editor.document().is_page(node_id) {
                            return Ok(());
                        }
                        let locked = active
                            .editor
                            .document()
                            .get(node_id)
                            .is_some_and(|node| node.locked);
                        active.editor.set_node_locked(node_id, !locked)
                    },
                    false,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_toggle_layer_expanded(move |id| {
            if let Some(inner) = weak.upgrade() {
                let Some(node_id) = parse_node_id(&id) else {
                    inner.show_error("Unknown layer.".to_owned());
                    return;
                };
                if let Some(active) = inner.editor.borrow_mut().as_mut() {
                    active.toggle_layer_expanded(node_id);
                }
                inner.sync_editor_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_rename_selected(move |name| {
            if let Some(inner) = weak.upgrade() {
                inner.with_editor(
                    |active| {
                        active.editor.rename_selected(name.to_string())?;
                        Ok(())
                    },
                    false,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_position(move |x, y| {
            if let Some(inner) = weak.upgrade() {
                let parsed = (parse_f32(x.as_str(), "X"), parse_f32(y.as_str(), "Y"));
                match parsed {
                    (Ok(x), Ok(y)) => inner.with_editor(
                        |active| {
                            active.editor.move_selection_to(x, y)?;
                            Ok(())
                        },
                        true,
                    ),
                    (Err(error), _) | (_, Err(error)) => inner.show_error(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_size(move |w, h| {
            if let Some(inner) = weak.upgrade() {
                let parsed = (parse_f32(w.as_str(), "W"), parse_f32(h.as_str(), "H"));
                match parsed {
                    (Ok(w), Ok(h)) => inner.with_editor(
                        |active| {
                            active.editor.resize_selection(w, h)?;
                            Ok(())
                        },
                        true,
                    ),
                    (Err(error), _) | (_, Err(error)) => inner.show_error(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_toggle_selected_visible(move || {
            if let Some(inner) = weak.upgrade() {
                inner.with_editor(
                    |active| {
                        let Some(primary) = active.editor.primary_selection() else {
                            return Ok(());
                        };
                        let visible = active
                            .editor
                            .document()
                            .get(primary)
                            .is_none_or(|node| node.visible);
                        active.editor.set_selection_visible(!visible)
                    },
                    true,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_toggle_selected_locked(move || {
            if let Some(inner) = weak.upgrade() {
                inner.with_editor(
                    |active| {
                        let Some(primary) = active.editor.primary_selection() else {
                            return Ok(());
                        };
                        let locked = active
                            .editor
                            .document()
                            .get(primary)
                            .is_some_and(|node| node.locked);
                        active.editor.set_selection_locked(!locked)
                    },
                    false,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_group_selection(move || {
            if let Some(inner) = weak.upgrade() {
                inner.with_editor(
                    |active| {
                        let _group = active.editor.group_selection()?;
                        Ok(())
                    },
                    true,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_ungroup_selection(move || {
            if let Some(inner) = weak.upgrade() {
                inner.with_editor(
                    |active| {
                        let _released = active.editor.ungroup_selection()?;
                        Ok(())
                    },
                    true,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_bring_selection_front(move || {
            if let Some(inner) = weak.upgrade() {
                inner.with_editor(
                    |active| {
                        active.editor.bring_selection_to_front()?;
                        Ok(())
                    },
                    true,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_send_selection_back(move || {
            if let Some(inner) = weak.upgrade() {
                inner.with_editor(
                    |active| {
                        active.editor.send_selection_to_back()?;
                        Ok(())
                    },
                    true,
                );
            }
        });
    }

    // ----- Inspector property, page, and layer callbacks -----
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_opacity(move |value| {
            if let Some(inner) = weak.upgrade() {
                match parse_f32(value.as_str(), "Opacity") {
                    Ok(percent) if (0.0..=100.0).contains(&percent) => {
                        inner.with_editor(
                            |active| active.editor.set_selection_opacity(percent / 100.0),
                            true,
                        );
                    }
                    Ok(_) => {
                        inner.reject_editor_value("Opacity must be between 0 and 100.".to_owned());
                    }
                    Err(error) => inner.reject_editor_value(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_fill(move |hex| {
            if let Some(inner) = weak.upgrade() {
                match parse_hex_color(hex.as_str(), "Fill") {
                    Ok(color) => {
                        inner.with_editor(|active| active.editor.set_selection_fill(color), true);
                    }
                    Err(error) => inner.reject_editor_value(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_fill_kind(move |kind| {
            if let Some(inner) = weak.upgrade() {
                let action = inner.with_selected_node(|node| {
                    let mode = fill_mode_from_ui(kind);
                    if inspector::fill_mode(node) == mode {
                        return None;
                    }
                    Some(inspector::convert_fill_mode(node, mode))
                });
                if let Some(Some(paint)) = action {
                    inner.with_editor(|active| active.editor.set_selection_fills(&[paint]), true);
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_gradient_stop(move |index, color_hex_value, position| {
            if let Some(inner) = weak.upgrade() {
                let parsed_color = parse_hex_color(color_hex_value.as_str(), "Gradient stop");
                let parsed_position = parse_stop_position(position.as_str());
                let (color, position) = match (parsed_color, parsed_position) {
                    (Ok(color), Ok(position)) => (color, position),
                    (Err(error), _) | (_, Err(error)) => {
                        inner.reject_editor_value(error.user_message());
                        return;
                    }
                };
                let Ok(index) = usize::try_from(index) else {
                    inner.reject_editor_value("Gradient stop index is invalid.".to_owned());
                    return;
                };
                let Some(result) = inner.with_selected_node(|node| {
                    inspector::update_gradient_stop(node, index, color, position)
                }) else {
                    return;
                };
                match result {
                    Ok(paint) => {
                        inner.with_editor(
                            |active| active.editor.set_selection_fills(&[paint]),
                            true,
                        );
                    }
                    Err(error) => inner.reject_editor_value(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_gradient_stop_enabled(move |index, enabled| {
            if let Some(inner) = weak.upgrade() {
                let Ok(index) = usize::try_from(index) else {
                    inner.reject_editor_value("Gradient stop index is invalid.".to_owned());
                    return;
                };
                let Some(result) = inner.with_selected_node(|node| {
                    inspector::set_gradient_stop_enabled(node, index, enabled)
                }) else {
                    return;
                };
                match result {
                    Ok(paint) => {
                        inner.with_editor(
                            |active| active.editor.set_selection_fills(&[paint]),
                            true,
                        );
                    }
                    Err(error) => inner.reject_editor_value(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_gradient_angle(move |value| {
            if let Some(inner) = weak.upgrade() {
                match parse_f32(value.as_str(), "Gradient angle") {
                    Ok(degrees) => {
                        let Some(result) = inner.with_selected_node(|node| {
                            inspector::update_linear_angle(node, degrees)
                        }) else {
                            return;
                        };
                        match result {
                            Ok(paint) => {
                                inner.with_editor(
                                    |active| active.editor.set_selection_fills(&[paint]),
                                    true,
                                );
                            }
                            Err(error) => inner.reject_editor_value(error.user_message()),
                        }
                    }
                    Err(error) => inner.reject_editor_value(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_gradient_center(move |x, y| {
            if let Some(inner) = weak.upgrade() {
                let parsed = (
                    parse_f32(x.as_str(), "Gradient center X"),
                    parse_f32(y.as_str(), "Gradient center Y"),
                );
                let (x, y) = match parsed {
                    (Ok(x), Ok(y)) => (x, y),
                    (Err(error), _) | (_, Err(error)) => {
                        inner.reject_editor_value(error.user_message());
                        return;
                    }
                };
                let Some(result) =
                    inner.with_selected_node(|node| inspector::update_radial_center(node, x, y))
                else {
                    return;
                };
                match result {
                    Ok(paint) => {
                        inner.with_editor(
                            |active| active.editor.set_selection_fills(&[paint]),
                            true,
                        );
                    }
                    Err(error) => inner.reject_editor_value(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_gradient_radius(move |value| {
            if let Some(inner) = weak.upgrade() {
                match parse_f32(value.as_str(), "Gradient radius") {
                    Ok(radius) => {
                        let Some(result) = inner.with_selected_node(|node| {
                            inspector::update_radial_radius(node, radius)
                        }) else {
                            return;
                        };
                        match result {
                            Ok(paint) => {
                                inner.with_editor(
                                    |active| active.editor.set_selection_fills(&[paint]),
                                    true,
                                );
                            }
                            Err(error) => inner.reject_editor_value(error.user_message()),
                        }
                    }
                    Err(error) => inner.reject_editor_value(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_stroke_enabled(move |enabled| {
            if let Some(inner) = weak.upgrade() {
                let Some(strokes) =
                    inner.with_selected_node(|node| inspector::set_stroke_enabled(node, enabled))
                else {
                    return;
                };
                inner.with_editor(|active| active.editor.set_selection_strokes(&strokes), true);
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_stroke_color(move |hex| {
            if let Some(inner) = weak.upgrade() {
                match parse_hex_color(hex.as_str(), "Stroke") {
                    Ok(color) => {
                        let Some(stroke) = inner.with_selected_node(|node| {
                            let summary = inspector::summarize_stroke(node);
                            inspector::updated_stroke(
                                inspector::primary_stroke(node),
                                color,
                                summary.width,
                            )
                        }) else {
                            return;
                        };
                        inner.with_editor(
                            |active| active.editor.set_selection_strokes(&[stroke]),
                            true,
                        );
                    }
                    Err(error) => inner.reject_editor_value(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_stroke_width(move |value| {
            if let Some(inner) = weak.upgrade() {
                match parse_f32(value.as_str(), "Stroke width") {
                    Ok(weight) if weight >= 0.0 => {
                        let Some(stroke) = inner.with_selected_node(|node| {
                            let summary = inspector::summarize_stroke(node);
                            inspector::updated_stroke(
                                inspector::primary_stroke(node),
                                summary.color,
                                weight,
                            )
                        }) else {
                            return;
                        };
                        inner.with_editor(
                            |active| active.editor.set_selection_strokes(&[stroke]),
                            true,
                        );
                    }
                    Ok(_) => {
                        inner.reject_editor_value("Stroke width must be 0 or more.".to_owned());
                    }
                    Err(error) => inner.reject_editor_value(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_corner_radius(move |value| {
            if let Some(inner) = weak.upgrade() {
                match parse_f32(value.as_str(), "Corner radius") {
                    Ok(radius) if radius >= 0.0 => {
                        inner.with_editor(
                            |active| active.editor.set_selection_corner_radius(radius),
                            true,
                        );
                    }
                    Ok(_) => {
                        inner.reject_editor_value("Corner radius must be 0 or more.".to_owned());
                    }
                    Err(error) => inner.reject_editor_value(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_rotation(move |value| {
            if let Some(inner) = weak.upgrade() {
                match parse_f32(value.as_str(), "Rotation") {
                    Ok(degrees) => {
                        inner.with_editor(
                            |active| active.editor.set_selection_rotation(degrees),
                            true,
                        );
                    }
                    Err(error) => inner.reject_editor_value(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_text(move |text| {
            if let Some(inner) = weak.upgrade() {
                inner.with_editor(
                    |active| active.editor.set_selection_text_content(text.to_string()),
                    true,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_text_style(move |size, weight| {
            if let Some(inner) = weak.upgrade() {
                match parse_text_style(size.as_str(), weight.as_str()) {
                    Ok((font_size, font_weight)) => {
                        inner.with_editor(
                            |active| {
                                active
                                    .editor
                                    .set_selection_text_style(font_size, font_weight)
                            },
                            true,
                        );
                    }
                    Err(error) => inner.reject_editor_value(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_text_family(move |family| {
            if let Some(inner) = weak.upgrade() {
                match parse_text_family(family.as_str()) {
                    Ok(family) => {
                        inner.with_editor(
                            |active| active.editor.set_selection_text_family(family),
                            true,
                        );
                    }
                    Err(error) => inner.reject_editor_value(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_text_italic(move |italic| {
            if let Some(inner) = weak.upgrade() {
                inner.with_editor(
                    |active| active.editor.set_selection_text_italic(italic),
                    true,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_text_align(move |align| {
            if let Some(inner) = weak.upgrade() {
                match parse_text_align(align.as_str()) {
                    Ok(align) => {
                        inner.with_editor(
                            |active| active.editor.set_selection_text_align(align),
                            true,
                        );
                    }
                    Err(error) => inner.reject_editor_value(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_text_vertical_align(move |align| {
            if let Some(inner) = weak.upgrade() {
                match parse_vertical_align(align.as_str()) {
                    Ok(align) => {
                        inner.with_editor(
                            |active| active.editor.set_selection_text_vertical_align(align),
                            true,
                        );
                    }
                    Err(error) => inner.reject_editor_value(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_text_line_height(move |value| {
            if let Some(inner) = weak.upgrade() {
                match parse_line_height(value.as_str()) {
                    Ok(line_height) => {
                        inner.with_editor(
                            |active| active.editor.set_selection_text_line_height(line_height),
                            true,
                        );
                    }
                    Err(error) => inner.reject_editor_value(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_selected_text_letter_spacing(move |value| {
            if let Some(inner) = weak.upgrade() {
                match parse_letter_spacing(value.as_str()) {
                    Ok(spacing) => {
                        inner.with_editor(
                            |active| active.editor.set_selection_text_letter_spacing(spacing),
                            true,
                        );
                    }
                    Err(error) => inner.reject_editor_value(error.user_message()),
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_start_inline_edit(move || {
            if let Some(inner) = weak.upgrade() {
                inner.start_inline_edit();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_inline_edit_changed(move |text, anchor, focus| {
            if let Some(inner) = weak.upgrade() {
                inner.inline_edit_changed(text.as_str(), anchor, focus);
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_inline_edit_selection_changed(move |anchor, focus| {
            if let Some(inner) = weak.upgrade() {
                inner.inline_edit_selection_changed(anchor, focus);
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_inline_edit_commit(move || {
            if let Some(inner) = weak.upgrade() {
                inner.commit_inline_edit();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_inline_edit_cancel(move || {
            if let Some(inner) = weak.upgrade() {
                inner.cancel_inline_edit();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_switch_page(move |id| {
            if let Some(inner) = weak.upgrade() {
                let Some(page) = parse_node_id(id.as_str()) else {
                    inner.show_error("Unknown page.".to_owned());
                    return;
                };
                inner.with_editor(|active| active.editor.switch_page(page), true);
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_add_page(move || {
            if let Some(inner) = weak.upgrade() {
                let locale = inner.locale.get();
                inner.with_editor(
                    |active| {
                        let name = next_page_name(active.editor.document(), locale);
                        let _page = active.editor.create_page(name)?;
                        Ok(())
                    },
                    true,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_delete_page(move |id| {
            if let Some(inner) = weak.upgrade() {
                let Some(page) = parse_node_id(id.as_str()) else {
                    inner.show_error("Unknown page.".to_owned());
                    return;
                };
                let is_last_page = inner
                    .editor
                    .borrow()
                    .as_ref()
                    .is_some_and(|active| active.editor.page_ids().len() <= 1);
                if is_last_page {
                    inner.show_error("A document needs at least one page.".to_owned());
                    return;
                }
                inner.with_editor(
                    |active| {
                        let _deleted = active.editor.delete_page(page)?;
                        Ok(())
                    },
                    true,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_rename_page(move |id, name| {
            if let Some(inner) = weak.upgrade() {
                let Some(page) = parse_node_id(id.as_str()) else {
                    inner.show_error("Unknown page.".to_owned());
                    return;
                };
                let trimmed = name.trim();
                if trimmed.is_empty() {
                    inner.show_error("Page name is required.".to_owned());
                    return;
                }
                inner.with_editor(|active| active.editor.rename_page(page, trimmed), true);
            }
        });
    }

    // ----- Design system callbacks -----
    {
        let weak = Rc::downgrade(inner);
        actions.on_create_component_from_selection(move || {
            if let Some(inner) = weak.upgrade() {
                inner.with_editor(
                    |active| {
                        let _component = active.editor.create_component_from_selection()?;
                        Ok(())
                    },
                    true,
                );
                inner.refresh_design_system_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_insert_component_instance(move |id| {
            if let Some(inner) = weak.upgrade() {
                let Some(component) = parse_node_id(&id) else {
                    inner.show_error("Unknown component.".to_owned());
                    return;
                };
                let (width, height) = inner.canvas_size.get();
                inner.with_editor(
                    |active| {
                        let position = active
                            .editor
                            .viewport()
                            .screen_to_world(Point::new(width / 2.0, height / 2.0));
                        let _instance = active
                            .editor
                            .create_instance_on_current_page(component, position)?;
                        Ok(())
                    },
                    true,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_select_variable_collection(move |id| {
            if let Some(inner) = weak.upgrade() {
                *inner.active_variable_collection.borrow_mut() =
                    (!id.is_empty()).then(|| id.to_string());
                inner.refresh_design_system_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_create_variable_collection(move |name| {
            if let Some(inner) = weak.upgrade() {
                let trimmed = name.trim().to_owned();
                if trimmed.is_empty() {
                    inner.show_error(inner.tr("Variable collection name is required."));
                    return;
                }
                let mut created = None;
                let ok = inner.edit_document(|document| {
                    let (id, _changes) = document
                        .create_variable_collection(trimmed)
                        .map_err(|error| error.to_string())?;
                    created = Some(id.to_string());
                    Ok(())
                });
                if ok && let Some(id) = created {
                    *inner.active_variable_collection.borrow_mut() = Some(id);
                    inner.refresh_design_system_ui();
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_delete_variable_collection(move || {
            if let Some(inner) = weak.upgrade() {
                let Some(id) = inner.active_variable_collection.borrow().clone() else {
                    return;
                };
                let ok = inner.edit_document(|document| {
                    document
                        .delete_variable_collection(&VariableCollectionId::new(id))
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                });
                if ok {
                    *inner.active_variable_collection.borrow_mut() = None;
                    inner.refresh_design_system_ui();
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_create_variable(move |name, vtype| {
            if let Some(inner) = weak.upgrade() {
                let trimmed = name.trim().to_owned();
                if trimmed.is_empty() {
                    inner.show_error(inner.tr("Variable name is required."));
                    return;
                }
                let kind = match vtype {
                    0 => VariableType::Color,
                    1 => VariableType::Float,
                    2 => VariableType::String,
                    _ => VariableType::Boolean,
                };
                let active = inner.active_variable_collection.borrow().clone();
                let mut chosen = None;
                let ok = inner.edit_document(|document| {
                    let collection = active
                        .as_deref()
                        .and_then(|id| {
                            let id = VariableCollectionId::new(id);
                            document
                                .get_variable_collection(&id)
                                .map(|collection| collection.id.clone())
                        })
                        .or_else(|| document.variable_collections().keys().next().cloned());
                    let collection = match collection {
                        Some(collection) => collection,
                        None => {
                            document
                                .create_variable_collection("Design tokens")
                                .map_err(|error| error.to_string())?
                                .0
                        }
                    };
                    chosen = Some(collection.to_string());
                    document
                        .create_variable(&collection, trimmed, kind)
                        .map_err(|error| error.to_string())?;
                    Ok(())
                });
                if ok {
                    if let Some(id) = chosen {
                        *inner.active_variable_collection.borrow_mut() = Some(id);
                    }
                    inner.refresh_design_system_ui();
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_design_system_open(move |open| {
            if let Some(inner) = weak.upgrade()
                && let Some(window) = inner.window.upgrade()
            {
                let state = window.global::<AppState>();
                state.set_design_system_open(open);
                if open {
                    inner.refresh_design_system_ui();
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_apply_variable(move |id| {
            if let Some(inner) = weak.upgrade() {
                let variable_id = VariableId::new(id.as_str());
                let selection = {
                    let editor = inner.editor.borrow();
                    editor
                        .as_ref()
                        .and_then(|active| active.editor.primary_selection())
                };
                let Some(node) = selection else {
                    inner.show_error(inner.tr("Select a layer to bind the variable."));
                    return;
                };
                let variable_type = {
                    let editor = inner.editor.borrow();
                    editor
                        .as_ref()
                        .and_then(|active| active.editor.document().get_variable(&variable_id))
                        .map(|variable| variable.variable_type)
                };
                let key = match variable_type {
                    Some(VariableType::Color) => "fills.0.color",
                    Some(VariableType::Float) => "opacity",
                    Some(VariableType::Boolean) => "visible",
                    Some(VariableType::String) | None => {
                        inner.show_error(
                            inner
                                .tr("Only color, number, and boolean variables can be bound to a layer.")
                                .to_owned(),
                        );
                        return;
                    }
                };
                inner.with_editor(
                    |active| active.editor.bind_variable(node, key, &variable_id),
                    true,
                );
                inner.refresh_design_system_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_delete_variable(move |id| {
            if let Some(inner) = weak.upgrade() {
                let id = VariableId::new(id.as_str());
                if inner.edit_document(|document| {
                    document
                        .delete_variable(&id)
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                }) {
                    inner.refresh_design_system_ui();
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_set_variable_value(move |id, value| {
            if let Some(inner) = weak.upgrade() {
                let variable_id = VariableId::new(id.as_str());
                let raw = value.to_string();
                if inner.edit_document(|document| {
                    let variable = document
                        .get_variable(&variable_id)
                        .cloned()
                        .ok_or_else(|| "Unknown variable.".to_owned())?;
                    let collection = document
                        .get_variable_collection(&variable.collection_id)
                        .cloned()
                        .ok_or_else(|| "Unknown variable collection.".to_owned())?;
                    let mode = document
                        .active_variable_mode(&variable.collection_id)
                        .unwrap_or(&collection.default_mode)
                        .clone();
                    let parsed = parse_variable_value(variable.variable_type, raw.as_str())?;
                    document
                        .set_variable_value(&variable_id, &mode, parsed)
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                }) {
                    inner.refresh_design_system_ui();
                }
            }
        });
    }

    // ----- Command palette callbacks -----
    {
        let weak = Rc::downgrade(inner);
        actions.on_command_palette_open(move || {
            if let Some(inner) = weak.upgrade() {
                inner.open_command_palette();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_command_palette_close(move || {
            if let Some(inner) = weak.upgrade() {
                inner.close_command_palette();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_command_palette_query_changed(move |query| {
            if let Some(inner) = weak.upgrade() {
                inner.set_command_palette_query(query.to_string());
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_command_palette_move(move |delta| {
            if let Some(inner) = weak.upgrade() {
                inner.move_command_palette_selection(delta);
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_command_palette_run(move |index| {
            if let Some(inner) = weak.upgrade() {
                inner.run_command_palette(index);
            }
        });
    }

    // ----- AI assistant callbacks -----
    {
        let weak = Rc::downgrade(inner);
        actions.on_ai_send(move |text| {
            if let Some(inner) = weak.upgrade() {
                inner.ai_send(text.as_str());
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_ai_stop(move || {
            if let Some(inner) = weak.upgrade() {
                inner.ai_stop();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_ai_connect(move || {
            if let Some(inner) = weak.upgrade() {
                inner.ai_connect();
            }
        });
    }

    // ----- ACP question dialog callbacks -----
    {
        let weak = Rc::downgrade(inner);
        actions.on_question_answer_permission(move |option_id| {
            if let Some(inner) = weak.upgrade() {
                inner.answer_question(PendingAnswer::Permission(option_id.to_string()));
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_question_answer_accept(move || {
            if let Some(inner) = weak.upgrade() {
                inner.answer_question(PendingAnswer::Accept);
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_question_answer_decline(move || {
            if let Some(inner) = weak.upgrade() {
                inner.answer_question(PendingAnswer::Decline);
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_question_answer_cancel(move || {
            if let Some(inner) = weak.upgrade() {
                inner.answer_question(PendingAnswer::Cancel);
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_question_elicit_text(move |key, value| {
            if let Some(inner) = weak.upgrade() {
                {
                    let mut ai = inner.ai.borrow_mut();
                    ai.questions.set_field_text(key.as_str(), value.as_str());
                }
                inner.sync_question_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_question_elicit_bool(move |key, value| {
            if let Some(inner) = weak.upgrade() {
                {
                    let mut ai = inner.ai.borrow_mut();
                    ai.questions.set_field_bool(key.as_str(), value);
                }
                inner.sync_question_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_question_elicit_option(move |field_key, value| {
            if let Some(inner) = weak.upgrade() {
                {
                    let mut ai = inner.ai.borrow_mut();
                    ai.questions
                        .choose_field_option(field_key.as_str(), value.as_str());
                }
                inner.sync_question_ui();
            }
        });
    }
}
