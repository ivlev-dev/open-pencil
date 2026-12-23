//! Slint binding layer: owns the main window, translates `AppActions` callbacks into library,
//! editor, canvas, and ACP actions, and pushes view models into `AppState`.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::str::FromStr;
use std::time::Duration;

use open_pencil_acp::{AcpConfig, AcpEvent};
#[cfg(test)]
use open_pencil_acp::{QuestionId, QuestionRequest, QuestionResponse};
use open_pencil_editor::{EditorError, Tool, Viewport};
use open_pencil_graph::{Color, Document, Node, NodeId, NodeKind, Point, Rect, Size, TextPayload};
use open_pencil_store::{DesignId, DesignKind, DesignSort, ProjectId, Store};
use slint::{ComponentHandle, Image, ModelRc, SharedString, Timer, TimerMode, VecModel};

use crate::ai::{AiCommand, AiEvent, AiStatus, AiWorker, ChatTranscript};
use crate::canvas::{
    CanvasEngine, DEFAULT_CANVAS_HEIGHT, DEFAULT_CANVAS_WIDTH, FIT_PADDING, hit_test,
    hit_test_rect, normalize_rect,
};
use crate::core::{Command, LibraryCore, graph_document_kind};
use crate::error::AppError;
use crate::inspector::{self, FillMode, color_to_slint, parse_hex_color, parse_weight};
use crate::model::{self, DesignFilter, DesignRow, LibrarySnapshot, ProjectRow, ThemeMode};
use crate::questions::{PendingAnswer, QuestionQueue};
use crate::session::{
    ActiveEditor, creation_kind_for_tool, node_kind_label, tool_cursor, tool_from_index, tool_hint,
    tool_index,
};
use crate::worker::{BackendEvent, StoreWorker};
use crate::{
    AppActions, AppState, AppWindow, ChatMessageItem, DesignFilter as UiDesignFilter, DesignItem,
    DocKind, ElicitationFieldItem, ElicitationOptionItem, FillKind as UiFillKind, IconName,
    LayerItem, PageItem, ProjectItem, QuestionOptionItem, SortOption, Theme, ThemePreference,
};

/// How often the UI thread polls background workers for completed work.
const EVENT_PUMP_INTERVAL: Duration = Duration::from_millis(16);
/// Zoom multiplier for the toolbar zoom buttons.
const ZOOM_STEP: f32 = 1.2;
/// Screen-space movement below which a press/release counts as a click, not a drag.
const DRAG_THRESHOLD_PX: f32 = 3.0;
/// Minimum world-space width/height for a shape drawn by dragging.
const MIN_SHAPE_SIZE: f32 = 2.0;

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
}

#[derive(Debug, Clone, Copy)]
struct PointerState {
    mode: DragMode,
}

impl Default for PointerState {
    fn default() -> Self {
        Self {
            mode: DragMode::None,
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
            DragMode::None | DragMode::Pan { .. } | DragMode::MoveSelection { .. } => {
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
}

#[derive(Default)]
struct AiState {
    worker: Option<AiWorker>,
    transcript: ChatTranscript,
    questions: QuestionQueue,
    status: String,
    connected: bool,
    busy: bool,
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
    line_height: SharedString,
}

struct SelectionUi {
    name: SharedString,
    kind_label: &'static str,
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
    current_page: Option<NodeId>,
    selection: Vec<NodeId>,
}

impl EditorUiKey {
    fn from_active(active: &ActiveEditor) -> Self {
        let state = active.editor.state();
        Self {
            design_id: active.design_id,
            revision: active.editor.document().revision(),
            current_page: state.current_page,
            selection: state.selection.clone(),
        }
    }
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

fn selection_overlay(active: &ActiveEditor) -> Option<(f32, f32, f32, f32, f32)> {
    let state = active.editor.state();
    let document = active.editor.document();
    let selected = active.editor.primary_selection()?;
    if document.page_of(selected) != state.current_page {
        return None;
    }
    let transform = document.absolute_transform(selected)?;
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

fn selection_ui(node: &Node) -> SelectionUi {
    let transform = node.transform;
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
            line_height: inspector::line_height_shared(payload.line_height),
        }
    });
    SelectionUi {
        name: SharedString::from(node.name.as_str()),
        kind_label: node_kind_label(node.kind),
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
    fn base_from_active(active: &ActiveEditor) -> Self {
        let editor = &active.editor;
        let state = editor.state();
        let document = editor.document();
        let page_label = state
            .current_page
            .and_then(|page| document.get(page))
            .map_or_else(
                || SharedString::from("Page 1"),
                |node| SharedString::from(node.name.as_str()),
            );
        Self {
            design_id: model::shared_display(active.design_id),
            name: SharedString::from(active.name.as_str()),
            kind: active.kind,
            project_name: SharedString::from(active.project_name.as_str()),
            layers: Vec::new(),
            pages: Vec::new(),
            active_tool: tool_index(editor.active_tool()),
            tool_hint: tool_hint(editor.active_tool()),
            cursor_mode: tool_cursor(editor.active_tool()),
            viewport: state.viewport,
            selection_overlay: selection_overlay(active),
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
    backend: RefCell<Backend>,
    status_message: RefCell<String>,
    last_snapshot: RefCell<Option<LibrarySnapshot>>,
    editor: RefCell<Option<ActiveEditor>>,
    editor_ui_cache: RefCell<Option<EditorUiCache>>,
    canvas: RefCell<CanvasEngine>,
    canvas_size: Cell<(f32, f32)>,
    pointer: RefCell<PointerState>,
    ai: RefCell<AiState>,
    ai_workspace: PathBuf,
    last_render_error: RefCell<Option<String>>,
    pending_close: Cell<bool>,
}

impl ControllerInner {
    fn dispatch(&self, command: Command) {
        let inline = matches!(&*self.backend.borrow(), Backend::Inline(_));
        if inline {
            self.dispatch_inline(command);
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

    fn dispatch_inline(&self, command: Command) {
        let opened = match &command {
            Command::OpenDesign(id) => Some(*id),
            _ => None,
        };
        let saved = match &command {
            Command::SaveDocument { design_id, .. } => Some(*design_id),
            _ => None,
        };
        let imported = matches!(command, Command::ImportDesign { .. });
        let applied = {
            let mut backend = self.backend.borrow_mut();
            let Backend::Inline(core) = &mut *backend else {
                return;
            };
            let is_new = opened.is_some_and(|id| core.design_is_new(id).unwrap_or(false));
            let result = core.apply(command);
            (result, is_new)
        };
        match applied {
            (Ok(snapshot), is_new) => {
                self.apply_snapshot(snapshot);
                if imported {
                    self.show_info("Design imported.".to_owned());
                } else {
                    self.clear_status();
                }
                if let Some(design_id) = opened {
                    let loaded = {
                        let mut backend = self.backend.borrow_mut();
                        let Backend::Inline(core) = &mut *backend else {
                            return;
                        };
                        core.load_document_for_editor(design_id)
                            .map_err(|error| error.user_message())
                    };
                    self.handle_document_loaded(design_id, is_new, loaded);
                }
                if let Some(design_id) = saved {
                    self.handle_document_saved(design_id);
                }
            }
            (Err(error), _) => {
                let _cancelled_close = self.pending_close.replace(false);
                self.show_error(error.user_message());
            }
        }
    }

    fn pump_events(&self) {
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
    }

    fn handle_event(&self, event: BackendEvent) {
        match event {
            BackendEvent::Loaded {
                snapshot,
                recovery_events,
            } => {
                self.apply_snapshot(snapshot);
                if recovery_events > 0 {
                    let noun = if recovery_events == 1 {
                        "save"
                    } else {
                        "saves"
                    };
                    self.show_info(format!("Recovered {recovery_events} unfinished {noun}."));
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
                *self.pointer.borrow_mut() = PointerState::default();
                self.after_editor_change();
            }
            Err(error) => self.show_error(editor_error(error)),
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
            if self.pending_close.replace(false) {
                self.dispatch(Command::CloseEditor);
            }
        }
    }

    fn apply_snapshot(&self, snapshot: LibrarySnapshot) {
        let Some(window) = self.window.upgrade() else {
            *self.last_snapshot.borrow_mut() = Some(snapshot);
            return;
        };
        let projects: Vec<ProjectItem> = snapshot.projects.iter().map(project_item).collect();
        let targets: Vec<ProjectItem> = snapshot.move_targets.iter().map(project_item).collect();
        let designs: Vec<DesignItem> = snapshot.designs.iter().map(design_item).collect();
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
        window.global::<Theme>().set_preference(theme);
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
                *self.editor_ui_cache.borrow_mut() = None;
                *self.pointer.borrow_mut() = PointerState::default();
                state.set_editor_open(false);
                state.set_editor_design_id(SharedString::new());
                state.set_editor_design_name(SharedString::new());
                state.set_editor_kind(DocKind::Design);
                state.set_editor_project_name(SharedString::new());
                state.set_canvas_ready(false);
                state.set_layers(ModelRc::new(VecModel::from(Vec::new())));
                state.set_pages(ModelRc::new(VecModel::from(Vec::new())));
                state.set_has_selection(false);
                state.set_selection_overlay_active(false);
                state.set_selection_overlay_rotation(0.0);
                state.set_marquee_active(false);
                state.set_tool_hint(SharedString::new());
                if had_editor {
                    state.set_canvas_image(Image::default());
                }
            }
        }
    }

    fn after_editor_change(&self) {
        self.sync_editor_ui();
        self.render_canvas();
    }

    fn sync_editor_ui(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let (ui, rebuild_layers, rebuild_pages, rebuild_selection) = {
            let editor = self.editor.borrow();
            let Some(active) = editor.as_ref() else {
                return;
            };
            let key = EditorUiKey::from_active(active);
            let mut cache = self.editor_ui_cache.borrow_mut();
            let (rebuild_layers, rebuild_pages, rebuild_selection) = match cache.as_ref() {
                None => (true, true, true),
                Some(cached) => {
                    let same_design_page = cached.key.design_id == key.design_id
                        && cached.key.current_page == key.current_page;
                    let revision_changed = cached.key.revision != key.revision;
                    let selection_changed = cached.key.selection != key.selection;
                    let layers_changed = !same_design_page
                        || selection_changed
                        || (revision_changed && !layers_match(active, &cached.layers));
                    let pages_changed = !same_design_page
                        || (revision_changed && !pages_match(active, &cached.pages));
                    let selection_ui_changed = cached.key != key;
                    (layers_changed, pages_changed, selection_ui_changed)
                }
            };
            let mut ui = EditorUi::base_from_active(active);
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
                ui.selection = active
                    .editor
                    .primary_selection()
                    .and_then(|selected| active.editor.document().get(selected))
                    .map(selection_ui);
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
        let state = window.global::<AppState>();
        state.set_editor_open(true);
        state.set_editor_design_id(ui.design_id);
        state.set_editor_design_name(ui.name);
        state.set_editor_kind(ui_doc_kind(ui.kind));
        state.set_editor_project_name(ui.project_name);
        if rebuild_layers {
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
        if !rebuild_selection {
            return;
        }
        match ui.selection {
            Some(selection) => {
                state.set_has_selection(true);
                state.set_selection_kind_label(selection.kind_label.into());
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
                        state.set_selection_text_line_height(SharedString::new());
                    }
                }
            }
            None => {
                state.set_has_selection(false);
                state.set_selection_kind_label(SharedString::new());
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
                state.set_selection_gradient_stop1_swatch(slint::Color::from_argb_u8(0, 0, 0, 0));
                state.set_selection_gradient_stop2_color_edit(SharedString::new());
                state.set_selection_gradient_stop2_position_edit(SharedString::from("100"));
                state.set_selection_gradient_stop2_swatch(slint::Color::from_argb_u8(0, 0, 0, 0));
                state.set_selection_gradient_stop3_enabled(false);
                state.set_selection_gradient_stop3_color_edit(SharedString::new());
                state.set_selection_gradient_stop3_position_edit(SharedString::from("100"));
                state.set_selection_gradient_stop3_swatch(slint::Color::from_argb_u8(0, 0, 0, 0));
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
                state.set_selection_text_line_height(SharedString::new());
            }
        }
    }

    fn render_canvas(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let background = if window.global::<Theme>().get_dark() {
            Color::from_rgb8(0x0b, 0x0f, 0x0e)
        } else {
            Color::from_rgb8(0xe3, 0xe8, 0xe6)
        };
        let scale = window.window().scale_factor();
        let (logical_w, logical_h) = self.canvas_size.get();
        let frame_result = {
            let editor = self.editor.borrow();
            let Some(active) = editor.as_ref() else {
                return;
            };
            let Ok(page) = active.editor.current_page() else {
                return;
            };
            let viewport = active.editor.viewport();
            let mut canvas = self.canvas.borrow_mut();
            canvas.set_viewport_size(logical_w, logical_h, scale);
            canvas.render(active.editor.document(), page, viewport, background)
        };
        match frame_result {
            Ok(frame) => {
                let state = window.global::<AppState>();
                state.set_canvas_image(frame.image);
                state.set_canvas_ready(true);
                *self.last_render_error.borrow_mut() = None;
            }
            Err(error) => {
                let message = format!("Could not render the canvas: {error}");
                let mut last = self.last_render_error.borrow_mut();
                if last.as_deref() != Some(message.as_str()) {
                    *last = Some(message.clone());
                    drop(last);
                    self.show_error(message);
                }
            }
        }
    }

    fn with_editor(
        &self,
        action: impl FnOnce(&mut ActiveEditor) -> Result<(), EditorError>,
        render: bool,
    ) {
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
        self.sync_editor_ui();
        if render {
            self.render_canvas();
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
            if button == 1 || tool == Tool::Hand {
                *self.pointer.borrow_mut() = PointerState {
                    mode: DragMode::Pan {
                        last_x: x,
                        last_y: y,
                    },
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
                };
            } else if tool == Tool::Select {
                let world = viewport.screen_to_world(screen);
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
                        };
                    } else {
                        active.editor.select_none();
                        *self.pointer.borrow_mut() = PointerState {
                            mode: DragMode::Marquee {
                                start_world: world,
                                current_world: world,
                            },
                        };
                    }
                }
            } else {
                hint = Some(tool_hint(tool).to_owned());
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
        let mut render = false;
        match mode {
            DragMode::None => {}
            DragMode::Pan { last_x, last_y } => {
                let dx = x - last_x;
                let dy = y - last_y;
                *self.pointer.borrow_mut() = PointerState {
                    mode: DragMode::Pan {
                        last_x: x,
                        last_y: y,
                    },
                };
                let mut editor = self.editor.borrow_mut();
                if let Some(active) = editor.as_mut()
                    && let Err(err) = active.editor.pan_by(dx, dy)
                {
                    error = Some(editor_error(err));
                }
                changed = dx != 0.0 || dy != 0.0;
                render = changed;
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
                        };
                        changed = true;
                        render = true;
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
                    };
                    changed = true;
                }
            }
        }
        if let Some(message) = error {
            self.show_error(message);
        }
        if changed {
            self.sync_editor_ui();
            if render {
                self.render_canvas();
            }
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
        }
        *self.pointer.borrow_mut() = PointerState::default();
        if let Some(message) = error {
            self.show_error(message);
        }
        if !matches!(mode, DragMode::None) || changed {
            self.sync_editor_ui();
        }
        if changed {
            self.render_canvas();
        }
    }

    fn canvas_scrolled(&self, x: f32, y: f32, _delta_x: f32, delta_y: f32) {
        if delta_y == 0.0 {
            return;
        }
        let factor = if delta_y < 0.0 { 1.1 } else { 1.0 / 1.1 };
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
            self.sync_editor_ui();
            self.render_canvas();
        }
    }

    #[cfg(feature = "wgpu")]
    fn on_gpu_ready(
        &self,
        device: &slint::wgpu_30::wgpu::Device,
        queue: &slint::wgpu_30::wgpu::Queue,
    ) {
        let installed = self.canvas.borrow_mut().install_gpu(device, queue);
        if let Err(error) = installed {
            self.show_info(format!(
                "GPU canvas unavailable, using CPU renderer: {error}"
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
            let message = format!("Could not prepare the AI workspace: {error}");
            drop(ai);
            self.push_ai_error(message);
            return false;
        }
        let config = AcpConfig::new(self.ai_workspace.clone());
        ai.worker = Some(AiWorker::spawn(config));
        ai.connected = false;
        ai.busy = false;
        ai.status = "Not connected".to_owned();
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
                        "The AI worker is not running.".to_owned(),
                    ))
                },
                |worker| worker.send(AiCommand::SendPrompt(trimmed.to_owned())),
            )
        };
        if let Err(error) = outcome {
            let mut ai = self.ai.borrow_mut();
            ai.busy = false;
            ai.transcript.push_error(error.user_message());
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
                        "The AI worker is not running.".to_owned(),
                    ))
                },
                |worker| worker.send(AiCommand::Connect),
            )
        };
        if let Err(error) = outcome {
            self.push_ai_error(error.user_message());
        } else {
            let mut ai = self.ai.borrow_mut();
            ai.status = "Connecting…".to_owned();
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
                        "The AI worker is not running.".to_owned(),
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
        let mut ai = self.ai.borrow_mut();
        ai.transcript.push_error(message);
        ai.busy = false;
        drop(ai);
        self.sync_ai_ui();
    }

    fn pump_ai_events(&self) {
        loop {
            let event = {
                let ai = self.ai.borrow();
                ai.worker.as_ref().and_then(AiWorker::try_recv)
            };
            let Some(event) = event else {
                break;
            };
            self.handle_ai_event(event);
        }
    }

    fn handle_ai_event(&self, event: AiEvent) {
        match event {
            AiEvent::Status { status, message } => {
                {
                    let mut ai = self.ai.borrow_mut();
                    ai.connected = status == AiStatus::Connected;
                    ai.status = message;
                }
                self.sync_ai_ui();
            }
            AiEvent::Busy(busy) => {
                {
                    let mut ai = self.ai.borrow_mut();
                    ai.busy = busy;
                }
                self.sync_ai_ui();
            }
            AiEvent::Acp(event) => self.handle_acp_event(*event),
            AiEvent::PromptFinished { stop_reason } => {
                if stop_reason != "end_turn" {
                    let mut ai = self.ai.borrow_mut();
                    ai.transcript
                        .push_info(format!("Turn finished: {stop_reason}"));
                    ai.busy = false;
                } else {
                    self.ai.borrow_mut().busy = false;
                }
                self.sync_ai_ui();
            }
            AiEvent::Error(message) => self.push_ai_error(message),
        }
    }

    fn handle_acp_event(&self, event: AcpEvent) {
        match event {
            AcpEvent::Update { update, .. } => {
                {
                    let mut ai = self.ai.borrow_mut();
                    ai.transcript.apply_update(&update);
                }
                self.sync_ai_ui();
            }
            AcpEvent::Question(request) => {
                {
                    let mut ai = self.ai.borrow_mut();
                    ai.questions.push(request);
                }
                self.sync_question_ui();
            }
            AcpEvent::QuestionResolved { question_id, .. } => {
                {
                    let mut ai = self.ai.borrow_mut();
                    let _removed = ai.questions.remove(question_id);
                }
                self.sync_question_ui();
            }
            AcpEvent::ModeViolation { mode, reverted, .. } => {
                {
                    let mut ai = self.ai.borrow_mut();
                    ai.transcript.push_error(format!(
                        "Agent tried to switch to unsafe mode “{mode}”{}.",
                        if reverted { " and was reverted" } else { "" }
                    ));
                }
                self.sync_ai_ui();
            }
            AcpEvent::Error { message } => {
                self.push_ai_error(format!("AI agent error: {message}"));
            }
            AcpEvent::Closed { code, unexpected } => {
                {
                    let mut ai = self.ai.borrow_mut();
                    ai.connected = false;
                    ai.busy = false;
                    ai.status = "Disconnected".to_owned();
                    ai.transcript.push_info(format!(
                        "Agent connection closed{}{}.",
                        code.map_or_else(String::new, |code| format!(" (exit code {code})")),
                        if unexpected { ", unexpectedly" } else { "" }
                    ));
                }
                self.sync_ai_ui();
            }
            AcpEvent::SessionOpened { info } => {
                {
                    let mut ai = self.ai.borrow_mut();
                    ai.transcript
                        .push_info(format!("Session {} opened.", info.session_id));
                }
                self.sync_ai_ui();
            }
            AcpEvent::Audit(_) => {}
        }
    }

    fn sync_ai_ui(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let state = window.global::<AppState>();
        let (connected, busy, status, messages) = {
            let ai = self.ai.borrow();
            let messages = ai
                .transcript
                .messages()
                .iter()
                .map(|message| ChatMessageItem {
                    role: message.role.as_i32(),
                    text: message.text.as_str().into(),
                })
                .collect::<Vec<_>>();
            (ai.connected, ai.busy, ai.status.clone(), messages)
        };
        state.set_ai_connected(connected);
        state.set_ai_busy(busy);
        state.set_ai_status(status.into());
        state.set_ai_messages(ModelRc::new(VecModel::from(messages)));
    }

    fn sync_question_ui(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let state = window.global::<AppState>();
        let view = { self.ai.borrow().questions.view() };
        let Some(view) = view else {
            state.set_question_open(false);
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
        state.set_question_kind(view.kind.as_i32());
        state.set_question_title(view.title.as_str().into());
        state.set_question_message(view.message.as_str().into());
        state.set_question_detail(view.detail.as_str().into());
        state.set_question_error(view.error.as_str().into());
        state.set_question_queue_label(
            format!("Question {} of {}", view.position, view.queued).into(),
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
                let message = format!("Could not send the answer: {}", error.user_message());
                {
                    let mut ai = self.ai.borrow_mut();
                    ai.transcript.push_error(message);
                }
                self.sync_ai_ui();
            }
        }
    }

    fn show_error(&self, message: String) {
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

fn design_item(row: &DesignRow) -> DesignItem {
    DesignItem {
        id: model::shared_display(row.id),
        name: row.name.as_str().into(),
        kind: ui_doc_kind(row.kind),
        kind_label: model::design_kind_label(row.kind).into(),
        project_id: model::shared_display(row.project_id),
        project_name: row.project_name.as_str().into(),
        updated_label: row.updated_label.as_str().into(),
        size_label: row.size_label.as_str().into(),
        active: row.active,
    }
}

const fn kind_icon(kind: NodeKind) -> IconName {
    match kind {
        NodeKind::Canvas => IconName::Layers,
        NodeKind::Frame => IconName::Frame,
        NodeKind::Group => IconName::Layers,
        NodeKind::Section => IconName::Layers,
        NodeKind::Rectangle
        | NodeKind::Ellipse
        | NodeKind::Line
        | NodeKind::Polygon
        | NodeKind::Star
        | NodeKind::BooleanOperation => IconName::Square,
        NodeKind::Vector => IconName::PenTool,
        NodeKind::Text | NodeKind::Spec | NodeKind::ShapeWithText => IconName::Type,
        NodeKind::Component | NodeKind::ComponentSet | NodeKind::Instance => IconName::Blocks,
        NodeKind::Connector => IconName::Share,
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

fn next_page_name(document: &Document) -> String {
    let existing: Vec<&str> = document
        .pages()
        .iter()
        .filter_map(|id| document.get(*id))
        .map(|node| node.name.as_str())
        .collect();
    let mut index = document.pages().len().saturating_add(1);
    loop {
        let candidate = format!("Page {index}");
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
        Self::with_worker(data_dir, workspace)
    }

    /// Opens an explicit data directory in a background worker (used with `OPEN_PENCIL_DATA_DIR`
    /// or by tests and embedders).
    pub fn with_data_dir(data_dir: impl Into<PathBuf>) -> Result<Self, slint::PlatformError> {
        let data_dir = data_dir.into();
        let workspace = data_dir.join("agent-workspace");
        Self::with_worker(Ok(data_dir), workspace)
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
            let noun = if recovery_events == 1 {
                "save"
            } else {
                "saves"
            };
            controller
                .inner
                .show_info(format!("Recovered {recovery_events} unfinished {noun}."));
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
        let controller = Self::with_backend(Backend::Inline(Box::new(core)), false, workspace)?;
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
        Self::with_backend(Backend::Worker(worker), true, workspace)
    }

    fn with_backend(
        backend: Backend,
        loading: bool,
        workspace: PathBuf,
    ) -> Result<Self, slint::PlatformError> {
        let window = AppWindow::new()?;
        if loading {
            window.global::<AppState>().set_loading(true);
        }
        let inner = Rc::new(ControllerInner {
            window: window.as_weak(),
            backend: RefCell::new(backend),
            status_message: RefCell::new(String::new()),
            last_snapshot: RefCell::new(None),
            editor: RefCell::new(None),
            editor_ui_cache: RefCell::new(None),
            canvas: RefCell::new(CanvasEngine::new()),
            canvas_size: Cell::new((DEFAULT_CANVAS_WIDTH, DEFAULT_CANVAS_HEIGHT)),
            pointer: RefCell::new(PointerState::default()),
            ai: RefCell::new(AiState::default()),
            ai_workspace: workspace,
            last_render_error: RefCell::new(None),
            pending_close: Cell::new(false),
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
                    inner.canvas.borrow_mut().clear_gpu();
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
        actions.on_create_design(move |name, kind| {
            if let Some(inner) = weak.upgrade() {
                inner.dispatch(Command::CreateDesign {
                    project_id: None,
                    name: name.to_string(),
                    kind: core_doc_kind(kind),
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
                    inner.show_error(
                        "Enter the path of a .fig, .jam, .deck, .svg, or .psd file to import."
                            .to_owned(),
                    );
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
        actions.on_canvas_scrolled(move |x, y, delta_x, delta_y| {
            if let Some(inner) = weak.upgrade() {
                inner.canvas_scrolled(x, y, delta_x, delta_y);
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
                inner.with_editor(
                    |active| {
                        let _changed = active.editor.undo()?;
                        Ok(())
                    },
                    true,
                );
            }
        });
    }
    {
        let weak = Rc::downgrade(inner);
        actions.on_redo(move || {
            if let Some(inner) = weak.upgrade() {
                inner.with_editor(
                    |active| {
                        let _changed = active.editor.redo()?;
                        Ok(())
                    },
                    true,
                );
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
                inner.with_editor(
                    |active| {
                        let name = next_page_name(active.editor.document());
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
