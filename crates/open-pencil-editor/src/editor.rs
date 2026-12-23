//! The editor facade over the document graph.

use std::collections::HashSet;

use open_pencil_graph::{
    ChangeSet, DEFAULT_HISTORY_LIMIT, Document, DocumentError, DocumentKind, History, NodeId,
    Point, Rect, Size, Transaction,
};
use smol_str::SmolStr;

use crate::{
    DEFAULT_ZOOM, EditorEvent, EditorState, error::EditorError, state::SelectionContext,
    state::Tool, state::Viewport, vector::PenState,
};

type Listener = Box<dyn Fn(&EditorEvent)>;

/// High-level editor owning a document, editor state, and data-only undo history.
///
/// The editor is owned by a single UI thread. It does not require `Sync`, and all mutations go
/// through its command methods so that history, version counters, and events stay consistent.
pub struct Editor {
    pub(crate) document: Document,
    pub(crate) state: EditorState,
    history: History<SelectionContext>,
    pub(crate) pen: PenState,
    listeners: Vec<(usize, Listener)>,
    next_listener_id: usize,
}

impl Editor {
    /// Creates an editor with a new empty document of the given kind.
    #[must_use]
    pub fn new(kind: DocumentKind) -> Self {
        let document = Document::new(kind);
        let current_page = document.default_page();
        let state = EditorState::new(current_page, document.revision());
        Self {
            document,
            state,
            history: History::with_limit(DEFAULT_HISTORY_LIMIT),
            pen: PenState::default(),
            listeners: Vec::new(),
            next_listener_id: 1,
        }
    }

    /// Wraps an existing validated document in a fresh editor.
    pub fn with_document(document: Document) -> Result<Self, EditorError> {
        document.validate()?;
        let current_page = document.default_page().ok_or(EditorError::NoCurrentPage)?;
        let state = EditorState::new(Some(current_page), document.revision());
        Ok(Self {
            document,
            state,
            history: History::with_limit(DEFAULT_HISTORY_LIMIT),
            pen: PenState::default(),
            listeners: Vec::new(),
            next_listener_id: 1,
        })
    }

    pub fn from_validated_document(document: Document) -> Self {
        let current_page = document.default_page();
        let state = EditorState::new(current_page, document.revision());
        Self {
            document,
            state,
            history: History::with_limit(DEFAULT_HISTORY_LIMIT),
            pen: PenState::default(),
            listeners: Vec::new(),
            next_listener_id: 1,
        }
    }

    /// Returns the underlying document for reading.
    #[must_use]
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Returns the editor state.
    #[must_use]
    pub fn state(&self) -> &EditorState {
        &self.state
    }

    /// Returns the undo history.
    #[must_use]
    pub fn history(&self) -> &History<SelectionContext> {
        &self.history
    }

    /// Consumes the editor and returns its document.
    #[must_use]
    pub fn into_document(self) -> Document {
        self.document
    }

    /// Returns the current page root.
    pub fn current_page(&self) -> Result<NodeId, EditorError> {
        self.state.current_page.ok_or(EditorError::NoCurrentPage)
    }

    /// Returns the current selection slice.
    #[must_use]
    pub fn selection(&self) -> &[NodeId] {
        &self.state.selection
    }

    /// Returns the most recently selected node.
    #[must_use]
    pub fn primary_selection(&self) -> Option<NodeId> {
        self.state.selection.last().copied()
    }

    /// Returns the current tool.
    #[must_use]
    pub const fn active_tool(&self) -> Tool {
        self.state.active_tool
    }

    /// Returns the current viewport.
    #[must_use]
    pub const fn viewport(&self) -> Viewport {
        self.state.viewport
    }

    /// Whether there is an undo step.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// Whether there is a redo step.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Label of the next undo step.
    #[must_use]
    pub fn undo_label(&self) -> Option<&str> {
        self.history.peek_undo().map(|step| step.label.as_str())
    }

    /// Label of the next redo step.
    #[must_use]
    pub fn redo_label(&self) -> Option<&str> {
        self.history.peek_redo().map(|step| step.label.as_str())
    }

    /// Changes the undo history step limit.
    pub fn set_history_limit(&mut self, limit: usize) {
        self.history.set_limit(limit);
    }

    /// Clears undo and redo history.
    pub fn clear_history(&mut self) {
        self.history.clear();
    }

    /// Subscribes to editor events synchronously.
    pub fn subscribe(&mut self, listener: impl Fn(&EditorEvent) + 'static) -> usize {
        let id = self.next_listener_id;
        self.next_listener_id = self.next_listener_id.saturating_add(1);
        self.listeners.push((id, Box::new(listener)));
        id
    }

    /// Removes a listener by identifier.
    pub fn unsubscribe(&mut self, id: usize) -> bool {
        if let Some(position) = self
            .listeners
            .iter()
            .position(|(listener, _)| *listener == id)
        {
            drop(self.listeners.swap_remove(position));
            true
        } else {
            false
        }
    }

    /// Number of active listeners.
    #[must_use]
    pub fn listener_count(&self) -> usize {
        self.listeners.len()
    }

    /// Marks the document clean, for example after saving.
    pub fn mark_clean(&mut self) {
        if !self.state.dirty {
            return;
        }
        self.state.dirty = false;
        self.state.version = self.state.version.saturating_add(1);
        let event = EditorEvent::DirtyChanged { dirty: false };
        self.emit(&[event]);
    }

    // ----- selection -------------------------------------------------------

    /// Replaces the selection with validated node identifiers.
    pub fn select(&mut self, ids: &[NodeId]) -> Result<(), EditorError> {
        for id in ids {
            if !self.document.contains(*id) {
                return Err(DocumentError::NodeNotFound(*id).into());
            }
            if self.document.is_page(*id) {
                return Err(EditorError::InvalidOperation(format!(
                    "page root {id} cannot be selected"
                )));
            }
        }
        let sanitized = self.sanitize_selection(ids.iter().copied());
        self.apply_selection(sanitized, true);
        Ok(())
    }

    /// Selects a single node.
    pub fn select_single(&mut self, id: NodeId) -> Result<(), EditorError> {
        self.select(&[id])
    }

    /// Clears the selection.
    pub fn select_none(&mut self) {
        self.apply_selection(Vec::new(), false);
    }

    /// Selects all top-level nodes on the current page.
    pub fn select_all(&mut self) -> Result<(), EditorError> {
        let page = self.current_page()?;
        let sanitized = match self.document.children(page) {
            Some(children) => self.sanitize_selection(children.iter().copied()),
            None => Vec::new(),
        };
        self.apply_selection(sanitized, false);
        Ok(())
    }

    /// Replaces the selection with the direct children of the selected containers.
    pub fn select_children(&mut self) {
        let mut next = Vec::new();
        for id in &self.state.selection {
            if let Some(children) = self.document.children(*id) {
                next.extend_from_slice(children);
            }
        }
        let sanitized = self.sanitize_selection(next);
        self.apply_selection(sanitized, true);
    }

    /// Replaces the selection with the parents of the selected nodes, excluding page roots.
    pub fn select_parent(&mut self) {
        let mut next = Vec::new();
        for id in &self.state.selection {
            if let Some(parent) = self.document.parent(*id)
                && !self.document.is_page(parent)
            {
                next.push(parent);
            }
        }
        let sanitized = self.sanitize_selection(next);
        self.apply_selection(sanitized, true);
    }

    /// Replaces the selection with all siblings of the selected nodes.
    pub fn select_siblings(&mut self) {
        let mut next = Vec::new();
        for id in &self.state.selection {
            if let Some(parent) = self.document.parent(*id)
                && let Some(children) = self.document.children(parent)
            {
                next.extend_from_slice(children);
            }
        }
        let sanitized = self.sanitize_selection(next);
        self.apply_selection(sanitized, true);
    }

    // ----- tool and viewport ----------------------------------------------

    /// Selects the active tool.
    pub fn set_tool(&mut self, tool: Tool) {
        if self.state.active_tool == tool {
            return;
        }
        self.state.active_tool = tool;
        self.state.version = self.state.version.saturating_add(1);
        let event = EditorEvent::ToolChanged { tool };
        self.emit(&[event]);
    }

    /// Sets viewport pan and zoom.
    pub fn set_viewport(&mut self, pan: Point, zoom: f32) -> Result<(), EditorError> {
        if !pan.is_finite() || !zoom.is_finite() || zoom <= 0.0 {
            return Err(EditorError::InvalidValue {
                field: "viewport",
                reason: "pan must be finite and zoom must be finite and positive".to_owned(),
            });
        }
        let viewport = Viewport::new(pan, zoom);
        self.apply_viewport(viewport);
        Ok(())
    }

    /// Moves the viewport by a screen-space delta.
    pub fn pan_by(&mut self, dx: f32, dy: f32) -> Result<(), EditorError> {
        if !dx.is_finite() || !dy.is_finite() {
            return Err(EditorError::InvalidValue {
                field: "pan",
                reason: "pan delta must be finite".to_owned(),
            });
        }
        let pan = Point::new(
            self.state.viewport.pan.x + dx,
            self.state.viewport.pan.y + dy,
        );
        if !pan.is_finite() {
            return Err(EditorError::InvalidValue {
                field: "pan",
                reason: "resulting pan must be finite".to_owned(),
            });
        }
        self.apply_viewport(Viewport::new(pan, self.state.viewport.zoom));
        Ok(())
    }

    /// Sets the viewport pan.
    pub fn set_pan(&mut self, pan: Point) -> Result<(), EditorError> {
        self.set_viewport(pan, self.state.viewport.zoom)
    }

    /// Sets the absolute zoom level.
    pub fn set_zoom(&mut self, zoom: f32) -> Result<(), EditorError> {
        if !zoom.is_finite() || zoom <= 0.0 {
            return Err(EditorError::InvalidValue {
                field: "zoom",
                reason: "zoom must be finite and positive".to_owned(),
            });
        }
        self.apply_viewport(Viewport::new(self.state.viewport.pan, zoom));
        Ok(())
    }

    /// Multiplies the current zoom factor.
    pub fn zoom_by(&mut self, factor: f32) -> Result<(), EditorError> {
        if !factor.is_finite() || factor <= 0.0 {
            return Err(EditorError::InvalidValue {
                field: "zoom",
                reason: "zoom factor must be finite and positive".to_owned(),
            });
        }
        let zoom = Viewport::clamp_zoom(self.state.viewport.zoom * factor);
        self.apply_viewport(Viewport::new(self.state.viewport.pan, zoom));
        Ok(())
    }

    /// Fits the selection, or the page when nothing is selected, into the viewport.
    pub fn fit(&mut self, viewport_size: Size, padding: f32) -> Result<(), EditorError> {
        Self::validate_fit_args(viewport_size, padding)?;
        let ids = if self.state.selection.is_empty() {
            let page = self.current_page()?;
            self.document
                .children(page)
                .map(<[NodeId]>::to_vec)
                .unwrap_or_default()
        } else {
            self.state.selection.clone()
        };
        self.fit_ids(&ids, viewport_size, padding)
    }

    /// Fits the current selection into the viewport.
    pub fn fit_to_selection(
        &mut self,
        viewport_size: Size,
        padding: f32,
    ) -> Result<(), EditorError> {
        Self::validate_fit_args(viewport_size, padding)?;
        let ids = self.sanitize_selection(self.state.selection.iter().copied());
        if ids.is_empty() {
            return Err(EditorError::EmptySelection);
        }
        self.fit_ids(&ids, viewport_size, padding)
    }

    /// Fits the current page content into the viewport.
    pub fn fit_to_page(&mut self, viewport_size: Size, padding: f32) -> Result<(), EditorError> {
        Self::validate_fit_args(viewport_size, padding)?;
        let page = self.current_page()?;
        let ids = self
            .document
            .children(page)
            .map(<[NodeId]>::to_vec)
            .unwrap_or_default();
        self.fit_ids(&ids, viewport_size, padding)
    }

    // ----- undo and redo ---------------------------------------------------

    /// Undoes the latest history step and restores selection and page context.
    pub fn undo(&mut self) -> Result<bool, EditorError> {
        if !self.history.can_undo() {
            return Ok(false);
        }
        let before = self.context();
        let Some(context) = self.history.undo(&mut self.document)? else {
            return Ok(false);
        };
        self.restore_context(context);
        self.notify(&before, true);
        Ok(true)
    }

    /// Redoes the next history step and restores selection and page context.
    pub fn redo(&mut self) -> Result<bool, EditorError> {
        if !self.history.can_redo() {
            return Ok(false);
        }
        let before = self.context();
        let Some(context) = self.history.redo(&mut self.document)? else {
            return Ok(false);
        };
        self.restore_context(context);
        self.notify(&before, true);
        Ok(true)
    }

    // ----- internal helpers ------------------------------------------------

    pub(crate) fn from_parts(document: Document, state: EditorState) -> Self {
        Self {
            document,
            state,
            history: History::with_limit(DEFAULT_HISTORY_LIMIT),
            pen: PenState::default(),
            listeners: Vec::new(),
            next_listener_id: 1,
        }
    }

    pub(crate) fn context(&self) -> SelectionContext {
        SelectionContext {
            selection: self.state.selection.clone(),
            current_page: self.state.current_page,
        }
    }

    pub(crate) fn sanitize_selection(&self, ids: impl IntoIterator<Item = NodeId>) -> Vec<NodeId> {
        let mut result = Vec::new();
        let mut seen = HashSet::new();
        for id in ids {
            if self.document.contains(id) && !self.document.is_page(id) && seen.insert(id) {
                result.push(id);
            }
        }
        result
    }

    /// Returns selected nodes that are live, non-page, and not descendants of another selected node.
    pub(crate) fn top_level_ids(&self, ids: &[NodeId]) -> Vec<NodeId> {
        let mut live = Vec::with_capacity(ids.len());
        let mut live_set = HashSet::with_capacity(ids.len());
        for id in ids {
            if self.document.contains(*id) && !self.document.is_page(*id) && live_set.insert(*id) {
                live.push(*id);
            }
        }
        let limit = self.document.node_count();
        let mut result = Vec::with_capacity(live.len());
        for id in &live {
            let mut covered = false;
            let mut current = self.document.parent(*id);
            let mut steps = 0;
            while let Some(parent) = current {
                if live_set.contains(&parent) {
                    covered = true;
                    break;
                }
                if steps >= limit {
                    break;
                }
                steps += 1;
                current = self.document.parent(parent);
            }
            if !covered {
                result.push(*id);
            }
        }
        result
    }

    pub(crate) fn restore_context(&mut self, context: SelectionContext) {
        self.state.selection = self.sanitize_selection(context.selection);
        if let Some(page) = context
            .current_page
            .filter(|page| self.document.is_page(*page))
        {
            self.state.current_page = Some(page);
        } else if !self
            .state
            .current_page
            .is_some_and(|page| self.document.is_page(page))
        {
            self.state.current_page = self.document.default_page();
        }
    }

    pub(crate) fn apply_selection(&mut self, selection: Vec<NodeId>, update_page: bool) {
        let previous_page = self.state.current_page;
        let selection_changed = self.state.selection != selection;
        self.state.selection = selection;
        if update_page
            && let Some(page) = self
                .state
                .selection
                .first()
                .and_then(|id| self.document.page_of(*id))
        {
            self.state.current_page = Some(page);
        }
        let page_changed = previous_page != self.state.current_page;
        if !selection_changed && !page_changed {
            return;
        }
        self.state.document_version = self.document.revision();
        self.state.version = self.state.version.saturating_add(1);
        let mut events = Vec::with_capacity(2);
        if selection_changed {
            events.push(EditorEvent::SelectionChanged {
                selection: self.state.selection.clone(),
            });
        }
        if page_changed && let Some(page) = self.state.current_page {
            events.push(EditorEvent::PageChanged { page });
        }
        self.emit(&events);
    }

    pub(crate) fn notify(&mut self, before: &SelectionContext, doc_changed: bool) {
        self.state.document_version = self.document.revision();
        if doc_changed {
            self.state.dirty = true;
        }
        self.state.version = self.state.version.saturating_add(1);
        let mut events = Vec::new();
        if doc_changed {
            events.push(EditorEvent::DocumentChanged {
                revision: self.document.revision(),
                dirty: self.state.dirty,
            });
        }
        if before.selection != self.state.selection {
            events.push(EditorEvent::SelectionChanged {
                selection: self.state.selection.clone(),
            });
        }
        if before.current_page != self.state.current_page
            && let Some(page) = self.state.current_page
        {
            events.push(EditorEvent::PageChanged { page });
        }
        self.emit(&events);
    }

    pub(crate) fn finish_edit(
        &mut self,
        before: &SelectionContext,
        changes: ChangeSet,
        label: &str,
        coalesce_key: Option<SmolStr>,
    ) -> bool {
        let doc_changed = !changes.is_empty();
        if doc_changed {
            let after = self.context();
            self.history
                .record(label, changes, coalesce_key, before.clone(), after);
        }
        self.notify(before, doc_changed);
        doc_changed
    }

    pub(crate) fn with_tx<T>(
        &mut self,
        label: &str,
        coalesce_key: Option<SmolStr>,
        action: impl FnOnce(&mut Transaction<'_>) -> Result<(T, Option<Vec<NodeId>>), EditorError>,
    ) -> Result<T, EditorError> {
        let before = self.context();
        let mut tx = self.document.transaction();
        let (output, new_selection) = action(&mut tx)?;
        let changes = tx.commit()?;
        if let Some(selection) = new_selection {
            let sanitized = self.sanitize_selection(selection);
            if let Some(page) = sanitized.first().and_then(|id| self.document.page_of(*id)) {
                self.state.current_page = Some(page);
            }
            self.state.selection = sanitized;
        }
        self.finish_edit(&before, changes, label, coalesce_key);
        Ok(output)
    }

    fn apply_viewport(&mut self, viewport: Viewport) {
        if self.state.viewport == viewport {
            return;
        }
        self.state.viewport = viewport;
        self.state.version = self.state.version.saturating_add(1);
        let event = EditorEvent::ViewportChanged {
            pan: viewport.pan,
            zoom: viewport.zoom,
        };
        self.emit(&[event]);
    }

    fn emit(&self, events: &[EditorEvent]) {
        if events.is_empty() {
            return;
        }
        for (_, listener) in &self.listeners {
            for event in events {
                listener(event);
            }
        }
    }

    fn validate_fit_args(viewport_size: Size, padding: f32) -> Result<(), EditorError> {
        if !viewport_size.width.is_finite()
            || !viewport_size.height.is_finite()
            || viewport_size.width <= 0.0
            || viewport_size.height <= 0.0
        {
            return Err(EditorError::InvalidValue {
                field: "viewport_size",
                reason: "viewport size must be finite and positive".to_owned(),
            });
        }
        if !padding.is_finite() || padding < 0.0 {
            return Err(EditorError::InvalidValue {
                field: "padding",
                reason: "padding must be finite and non-negative".to_owned(),
            });
        }
        Ok(())
    }

    fn bounds_for_ids(&self, ids: &[NodeId]) -> Option<Rect> {
        let mut bounds: Option<Rect> = None;
        for id in ids {
            let transform = self.document.absolute_transform(*id)?;
            let rect = transform.bounds();
            bounds = Some(match bounds {
                Some(existing) => existing.union(rect),
                None => rect,
            });
        }
        bounds
    }

    fn fit_ids(
        &mut self,
        ids: &[NodeId],
        viewport_size: Size,
        padding: f32,
    ) -> Result<(), EditorError> {
        let Some(bounds) = self.bounds_for_ids(ids) else {
            self.apply_viewport(Viewport::new(Point::ZERO, DEFAULT_ZOOM));
            return Ok(());
        };
        let available_width = (viewport_size.width - 2.0 * padding).max(1.0);
        let available_height = (viewport_size.height - 2.0 * padding).max(1.0);
        let width = bounds.width.max(1.0);
        let height = bounds.height.max(1.0);
        let zoom = Viewport::clamp_zoom((available_width / width).min(available_height / height));
        let pan = Point::new(
            (viewport_size.width - bounds.width * zoom) / 2.0 - bounds.x * zoom,
            (viewport_size.height - bounds.height * zoom) / 2.0 - bounds.y * zoom,
        );
        self.apply_viewport(Viewport::new(pan, zoom));
        Ok(())
    }
}
