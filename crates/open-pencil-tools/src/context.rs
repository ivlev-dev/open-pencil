//! Tool execution context, document ownership, path policy, and undo history.

use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use open_pencil_editor::Editor;
use open_pencil_graph::{Document, DocumentKind, NodeId, Transaction};
use open_pencil_io::{DocumentFormat, IoLimits, IoRegistry};
use serde_json::Value;

use crate::{PathPolicy, ToolError};

/// Default maximum byte length of a search query.
pub const DEFAULT_MAX_QUERY_BYTES: usize = 256;
/// Default maximum byte length of a node or document name.
pub const DEFAULT_MAX_NAME_BYTES: usize = 512;
/// Default maximum byte length of text content accepted from a client.
pub const DEFAULT_MAX_TEXT_BYTES: usize = 1_000_000;
/// Default maximum depth for tree traversal.
pub const DEFAULT_MAX_TREE_DEPTH: usize = 256;
/// Default maximum number of nodes visited by a tree tool.
pub const DEFAULT_MAX_TREE_NODES: usize = 20_000;
/// Default maximum number of results returned by a search tool.
pub const DEFAULT_MAX_FIND_RESULTS: usize = 1_000;
/// Default maximum number of undo snapshots retained by a tool context.
pub const DEFAULT_MAX_HISTORY: usize = 100;
/// Default maximum rendered pixel count for the render tool.
pub const DEFAULT_MAX_RENDER_PIXELS: u64 = 16_000_000;
/// Default wall-clock budget for one tool execution.
pub const DEFAULT_MAX_EXECUTION_MS: u64 = 30_000;
/// Default operation budget for one tool execution.
pub const DEFAULT_MAX_OPERATIONS: u64 = 1_000_000;
/// Default maximum number of cached idempotent results.
pub const DEFAULT_MAX_IDEMPOTENT_ENTRIES: usize = 256;
/// Default maximum serialized byte size of one cached idempotent result.
pub const DEFAULT_MAX_IDEMPOTENT_RESULT_BYTES: usize = 256 * 1024;

/// Limits applied to tool arguments and results.
#[derive(Debug, Clone)]
pub struct ToolLimits {
    /// Maximum byte length of a search query.
    pub max_query_bytes: usize,
    /// Maximum byte length of a node or document name.
    pub max_name_bytes: usize,
    /// Maximum byte length of text content.
    pub max_text_bytes: usize,
    /// Maximum tree depth traversed by read tools.
    pub max_tree_depth: usize,
    /// Maximum nodes visited by a tree tool.
    pub max_tree_nodes: usize,
    /// Maximum matches returned by a search tool.
    pub max_find_results: usize,
    /// Maximum undo snapshots kept by the context.
    pub max_history: usize,
    /// Maximum pixel count rendered by the PNG tool.
    pub max_render_pixels: u64,
    /// Maximum wall-clock time of one tool execution in milliseconds.
    pub max_execution_ms: u64,
    /// Maximum number of budgeted operations in one tool execution.
    pub max_operations: u64,
    /// Maximum number of cached idempotent results.
    pub max_idempotent_entries: usize,
    /// Maximum serialized byte size of one cached idempotent result.
    pub max_idempotent_result_bytes: usize,
    /// Limits applied when reading and writing document archives.
    pub io_limits: IoLimits,
}

impl Default for ToolLimits {
    fn default() -> Self {
        Self {
            max_query_bytes: DEFAULT_MAX_QUERY_BYTES,
            max_name_bytes: DEFAULT_MAX_NAME_BYTES,
            max_text_bytes: DEFAULT_MAX_TEXT_BYTES,
            max_tree_depth: DEFAULT_MAX_TREE_DEPTH,
            max_tree_nodes: DEFAULT_MAX_TREE_NODES,
            max_find_results: DEFAULT_MAX_FIND_RESULTS,
            max_history: DEFAULT_MAX_HISTORY,
            max_render_pixels: DEFAULT_MAX_RENDER_PIXELS,
            max_execution_ms: DEFAULT_MAX_EXECUTION_MS,
            max_operations: DEFAULT_MAX_OPERATIONS,
            max_idempotent_entries: DEFAULT_MAX_IDEMPOTENT_ENTRIES,
            max_idempotent_result_bytes: DEFAULT_MAX_IDEMPOTENT_RESULT_BYTES,
            io_limits: IoLimits::default(),
        }
    }
}

const NO_DEADLINE: u64 = u64::MAX;

struct BudgetState {
    origin: Instant,
    deadline_nanos: AtomicU64,
    operations: AtomicU64,
    max_operations: AtomicU64,
}

#[derive(Clone)]
pub(crate) struct BudgetHandle {
    state: Arc<BudgetState>,
}

impl BudgetState {
    fn new(max_operations: u64) -> Self {
        Self {
            origin: Instant::now(),
            deadline_nanos: AtomicU64::new(NO_DEADLINE),
            operations: AtomicU64::new(0),
            max_operations: AtomicU64::new(max_operations),
        }
    }

    fn elapsed_nanos(&self) -> u64 {
        u64::try_from(self.origin.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }

    fn deadline(&self) -> Option<Instant> {
        let nanos = self.deadline_nanos.load(Ordering::Relaxed);
        if nanos == NO_DEADLINE {
            None
        } else {
            self.origin.checked_add(Duration::from_nanos(nanos))
        }
    }

    fn remaining(&self) -> Option<Duration> {
        let nanos = self.deadline_nanos.load(Ordering::Relaxed);
        if nanos == NO_DEADLINE {
            None
        } else {
            Some(Duration::from_nanos(
                nanos.saturating_sub(self.elapsed_nanos()),
            ))
        }
    }

    fn check_deadline(&self) -> Result<(), ToolError> {
        let nanos = self.deadline_nanos.load(Ordering::Relaxed);
        if nanos != NO_DEADLINE && self.elapsed_nanos() >= nanos {
            return Err(ToolError::Timeout(
                "tool execution exceeded its time budget".to_owned(),
            ));
        }
        Ok(())
    }

    fn check_operations(&self, operations: u64) -> Result<(), ToolError> {
        let max = self.max_operations.load(Ordering::Relaxed);
        if max == 0 || operations > max {
            return Err(ToolError::BudgetExceeded(format!(
                "tool execution exceeded the {max}-operation budget"
            )));
        }
        Ok(())
    }

    fn check(&self) -> Result<(), ToolError> {
        self.check_deadline()?;
        self.check_operations(self.operations.load(Ordering::Relaxed))
    }

    fn charge(&self, count: u64) -> Result<(), ToolError> {
        self.check_deadline()?;
        let previous = self.operations.fetch_add(count, Ordering::Relaxed);
        let next = previous.saturating_add(count);
        self.check_deadline()?;
        self.check_operations(next)
    }
}

impl BudgetHandle {
    fn begin(&self, timeout: Duration, max_operations: u64) {
        self.state
            .max_operations
            .store(max_operations, Ordering::Relaxed);
        self.state.operations.store(0, Ordering::Relaxed);
        let offset = u128::from(self.state.elapsed_nanos());
        let extra = timeout.as_nanos();
        let nanos = offset
            .saturating_add(extra)
            .min(u128::from(NO_DEADLINE - 1));
        self.state.deadline_nanos.store(
            u64::try_from(nanos).unwrap_or(NO_DEADLINE - 1),
            Ordering::Relaxed,
        );
    }

    fn end(&self) {
        self.state
            .deadline_nanos
            .store(NO_DEADLINE, Ordering::Relaxed);
        self.state.operations.store(0, Ordering::Relaxed);
    }

    pub(crate) fn check(&self) -> Result<(), ToolError> {
        self.state.check()
    }

    pub(crate) fn charge(&self, count: u64) -> Result<(), ToolError> {
        self.state.charge(count)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct IdempotentResult {
    pub(crate) tool: String,
    pub(crate) arguments: String,
    pub(crate) result: Value,
}

struct IdempotentCacheEntry {
    key: String,
    entry: IdempotentResult,
    bytes: usize,
}

struct IdempotencyCache {
    entries: Vec<IdempotentCacheEntry>,
    total_bytes: usize,
    max_entries: usize,
    max_bytes: usize,
}

impl IdempotencyCache {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: Vec::new(),
            total_bytes: 0,
            max_entries,
            max_bytes,
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }

    fn get(&mut self, key: &str) -> Option<IdempotentResult> {
        let index = self.entries.iter().position(|entry| entry.key == key)?;
        let entry = self.entries.remove(index);
        let result = entry.entry.clone();
        self.entries.push(entry);
        Some(result)
    }

    fn put(&mut self, key: String, entry: IdempotentResult) -> bool {
        if self.max_entries == 0 || self.max_bytes == 0 {
            return false;
        }
        let bytes = serde_json::to_vec(&entry.result)
            .map(|bytes| bytes.len())
            .unwrap_or(self.max_bytes.saturating_add(1));
        if bytes > self.max_bytes {
            return false;
        }
        if let Some(index) = self.entries.iter().position(|existing| existing.key == key) {
            let old = self.entries.remove(index);
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
        while !self.entries.is_empty()
            && (self.entries.len() >= self.max_entries
                || self.total_bytes.saturating_add(bytes) > self.max_bytes)
        {
            let oldest = self.entries.remove(0);
            self.total_bytes = self.total_bytes.saturating_sub(oldest.bytes);
        }
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries
            .push(IdempotentCacheEntry { key, entry, bytes });
        true
    }

    fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Captured document and editor state used for snapshot-based undo and redo.
#[derive(Debug, Clone)]
pub struct ContextSnapshot {
    document: Document,
    selection: Vec<NodeId>,
    current_page: Option<NodeId>,
}

/// Result of an undo or redo request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryOutcome {
    /// Whether a history step was applied.
    pub changed: bool,
    /// Label of the applied step.
    pub label: Option<String>,
    /// Whether another undo step is available.
    pub can_undo: bool,
    /// Whether a redo step is available.
    pub can_redo: bool,
}

struct HistoryEntry {
    label: String,
    snapshot: ContextSnapshot,
}

#[derive(Default)]
struct ToolHistory {
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
    limit: usize,
}

impl ToolHistory {
    fn new(limit: usize) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            limit,
        }
    }

    fn record(&mut self, label: &str, snapshot: ContextSnapshot) {
        self.undo.push(HistoryEntry {
            label: label.to_owned(),
            snapshot,
        });
        if self.limit == 0 {
            self.undo.clear();
        } else if self.undo.len() > self.limit {
            let excess = self.undo.len() - self.limit;
            self.undo.drain(..excess);
        }
        self.redo.clear();
    }

    fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    const fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    const fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|entry| entry.label.as_str())
    }

    fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|entry| entry.label.as_str())
    }
}

/// Mutable execution context shared by every tool handler.
pub struct ToolContext {
    editor: Editor,
    history: ToolHistory,
    path_policy: PathPolicy,
    limits: ToolLimits,
    budget: BudgetHandle,
    idempotency: IdempotencyCache,
}

impl ToolContext {
    /// Creates an empty document context with explicit path access.
    #[must_use]
    pub fn new(kind: DocumentKind) -> Self {
        let limits = ToolLimits::default();
        Self {
            editor: Editor::new(kind),
            history: ToolHistory::new(limits.max_history),
            path_policy: PathPolicy::explicit(),
            budget: BudgetHandle {
                state: Arc::new(BudgetState::new(limits.max_operations)),
            },
            idempotency: IdempotencyCache::new(
                limits.max_idempotent_entries,
                limits.max_idempotent_result_bytes,
            ),
            limits,
        }
    }

    /// Wraps an existing document in a tool context.
    pub fn from_document(document: Document) -> Result<Self, ToolError> {
        let editor = Editor::with_document(document)?;
        let limits = ToolLimits::default();
        Ok(Self {
            editor,
            history: ToolHistory::new(limits.max_history),
            path_policy: PathPolicy::explicit(),
            budget: BudgetHandle {
                state: Arc::new(BudgetState::new(limits.max_operations)),
            },
            idempotency: IdempotencyCache::new(
                limits.max_idempotent_entries,
                limits.max_idempotent_result_bytes,
            ),
            limits,
        })
    }

    /// Replaces the path policy.
    #[must_use]
    pub fn with_path_policy(mut self, policy: PathPolicy) -> Self {
        self.path_policy = policy;
        self
    }

    /// Replaces the tool limits.
    #[must_use]
    pub fn with_limits(mut self, limits: ToolLimits) -> Self {
        self.history.limit = limits.max_history;
        self.budget
            .state
            .max_operations
            .store(limits.max_operations, Ordering::Relaxed);
        self.idempotency = IdempotencyCache::new(
            limits.max_idempotent_entries,
            limits.max_idempotent_result_bytes,
        );
        self.limits = limits;
        self
    }

    pub(crate) fn begin_execution(&mut self, timeout: Option<Duration>) {
        let limit = Duration::from_millis(self.limits.max_execution_ms);
        let effective = timeout.map_or(limit, |timeout| timeout.min(limit));
        self.budget.begin(effective, self.limits.max_operations);
    }

    pub(crate) fn end_execution(&mut self) {
        self.budget.end();
    }

    pub(crate) fn budget(&self) -> BudgetHandle {
        self.budget.clone()
    }

    /// Returns the active execution deadline, when one is set.
    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        self.budget.state.deadline()
    }

    /// Returns the remaining wall-clock budget, when one is set.
    #[must_use]
    pub fn remaining_budget(&self) -> Option<Duration> {
        self.budget.state.remaining()
    }

    /// Checks the active wall-clock and operation budgets.
    pub fn check_budget(&self) -> Result<(), ToolError> {
        self.budget.check()
    }

    /// Charges one operation against the active execution budget.
    pub fn charge_operation(&self) -> Result<(), ToolError> {
        self.budget.charge(1)
    }

    /// Charges several operations against the active execution budget.
    pub fn charge_operations(&self, count: u64) -> Result<(), ToolError> {
        self.budget.charge(count)
    }

    pub(crate) fn idempotent_get(&mut self, key: &str) -> Option<IdempotentResult> {
        self.idempotency.get(key)
    }

    pub(crate) fn idempotent_store(&mut self, key: String, entry: IdempotentResult) -> bool {
        self.idempotency.put(key, entry)
    }

    /// Number of cached idempotent results.
    #[must_use]
    pub fn idempotency_cache_len(&self) -> usize {
        self.idempotency.len()
    }

    /// Clears all cached idempotent results.
    pub fn clear_idempotency_cache(&mut self) {
        self.idempotency.clear();
    }

    /// Returns the path policy.
    #[must_use]
    pub fn path_policy(&self) -> &PathPolicy {
        &self.path_policy
    }

    /// Returns the configured limits.
    #[must_use]
    pub fn limits(&self) -> &ToolLimits {
        &self.limits
    }

    /// Returns the editor for read access.
    #[must_use]
    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    /// Returns the document for read access.
    #[must_use]
    pub fn document(&self) -> &Document {
        self.editor.document()
    }

    /// Returns the current selection.
    #[must_use]
    pub fn selection(&self) -> &[NodeId] {
        self.editor.selection()
    }

    /// Returns the current page root.
    #[must_use]
    pub fn current_page(&self) -> Option<NodeId> {
        self.editor.current_page().ok()
    }

    /// Consumes the context and returns its document, current page, and selection.
    #[must_use]
    pub fn into_parts(self) -> (Document, Option<NodeId>, Vec<NodeId>) {
        let page = self.editor.current_page().ok();
        let selection = self.editor.selection().to_vec();
        (self.editor.into_document(), page, selection)
    }

    /// Whether snapshot undo is available.
    #[must_use]
    pub const fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// Whether snapshot redo is available.
    #[must_use]
    pub const fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Label of the next undo step.
    #[must_use]
    pub fn undo_label(&self) -> Option<&str> {
        self.history.undo_label()
    }

    /// Label of the next redo step.
    #[must_use]
    pub fn redo_label(&self) -> Option<&str> {
        self.history.redo_label()
    }

    /// Captures a restorable snapshot of the current state.
    #[must_use]
    pub fn snapshot(&self) -> ContextSnapshot {
        ContextSnapshot {
            document: self.editor.document().clone(),
            selection: self.editor.selection().to_vec(),
            current_page: self.editor.current_page().ok(),
        }
    }

    /// Restores document, page, and selection from a snapshot and clears history.
    pub fn restore_snapshot(&mut self, snapshot: ContextSnapshot) -> Result<(), ToolError> {
        self.check_budget()?;
        self.editor = build_editor_checked(
            snapshot.document,
            snapshot.current_page,
            &snapshot.selection,
        )
        .map_err(|(error, _)| error)?;
        self.history.clear();
        self.idempotency.clear();
        Ok(())
    }

    /// Replaces the document with a newly read document and clears history.
    pub fn replace_document(&mut self, document: Document) -> Result<(), ToolError> {
        self.check_budget()?;
        self.editor = Editor::with_document(document)?;
        self.history.clear();
        self.idempotency.clear();
        Ok(())
    }

    /// Reads and replaces the document from a path allowed by the path policy.
    pub fn open_document_path(&mut self, raw_path: &str) -> Result<std::path::PathBuf, ToolError> {
        self.check_budget()?;
        let resolved = self.path_policy.resolve_read(raw_path)?;
        self.check_budget()?;
        let file = std::fs::File::open(&resolved)
            .map_err(|error| ToolError::io_from("open document", &error))?;
        let bytes =
            read_bounded_bytes(file, self.limits.io_limits.max_input_bytes, "read document")?;
        self.check_budget()?;
        let registry = IoRegistry::with_limits(self.limits.io_limits.clone());
        let document = registry.read_document(&bytes)?;
        self.check_budget()?;
        self.replace_document(document)?;
        self.check_budget()?;
        Ok(resolved)
    }

    pub(crate) fn history_len(&self) -> usize {
        self.history.undo.len()
    }

    pub(crate) fn rollback_to_snapshot(
        &mut self,
        snapshot: ContextSnapshot,
        undo_len: usize,
    ) -> Result<(), ToolError> {
        self.editor = build_editor_checked(
            snapshot.document,
            snapshot.current_page,
            &snapshot.selection,
        )
        .map_err(|(error, _)| error)?;
        self.history.undo.truncate(undo_len);
        self.history.redo.clear();
        Ok(())
    }

    /// Undoes the latest snapshot step.
    pub fn undo(&mut self) -> HistoryOutcome {
        self.idempotency.clear();
        let Some(entry) = self.history.undo.pop() else {
            return HistoryOutcome {
                changed: false,
                label: None,
                can_undo: self.can_undo(),
                can_redo: self.can_redo(),
            };
        };
        let current = self.snapshot();
        let HistoryEntry { label, snapshot } = entry;
        let ContextSnapshot {
            document,
            selection,
            current_page,
        } = snapshot;
        match build_editor_checked(document, current_page, &selection) {
            Ok(editor) => {
                self.editor = editor;
                self.history.redo.push(HistoryEntry {
                    label: label.clone(),
                    snapshot: current,
                });
                HistoryOutcome {
                    changed: true,
                    label: Some(label),
                    can_undo: self.can_undo(),
                    can_redo: self.can_redo(),
                }
            }
            Err((_error, document)) => {
                self.history.undo.push(HistoryEntry {
                    label,
                    snapshot: ContextSnapshot {
                        document: *document,
                        selection,
                        current_page,
                    },
                });
                HistoryOutcome {
                    changed: false,
                    label: None,
                    can_undo: self.can_undo(),
                    can_redo: self.can_redo(),
                }
            }
        }
    }

    /// Redoes the most recently undone snapshot step.
    pub fn redo(&mut self) -> HistoryOutcome {
        self.idempotency.clear();
        let Some(entry) = self.history.redo.pop() else {
            return HistoryOutcome {
                changed: false,
                label: None,
                can_undo: self.can_undo(),
                can_redo: self.can_redo(),
            };
        };
        let current = self.snapshot();
        let HistoryEntry { label, snapshot } = entry;
        let ContextSnapshot {
            document,
            selection,
            current_page,
        } = snapshot;
        match build_editor_checked(document, current_page, &selection) {
            Ok(editor) => {
                self.editor = editor;
                self.history.undo.push(HistoryEntry {
                    label: label.clone(),
                    snapshot: current,
                });
                HistoryOutcome {
                    changed: true,
                    label: Some(label),
                    can_undo: self.can_undo(),
                    can_redo: self.can_redo(),
                }
            }
            Err((_error, document)) => {
                self.history.redo.push(HistoryEntry {
                    label,
                    snapshot: ContextSnapshot {
                        document: *document,
                        selection,
                        current_page,
                    },
                });
                HistoryOutcome {
                    changed: false,
                    label: None,
                    can_undo: self.can_undo(),
                    can_redo: self.can_redo(),
                }
            }
        }
    }

    /// Applies document mutations in one transaction and records a snapshot undo step.
    pub(crate) fn transact<T>(
        &mut self,
        label: &str,
        action: impl FnOnce(&mut Transaction<'_>) -> Result<T, ToolError>,
    ) -> Result<T, ToolError> {
        self.check_budget()?;
        let before = self.snapshot();
        let placeholder = Editor::new(before.document.kind());
        let editor = std::mem::replace(&mut self.editor, placeholder);
        let current_page = before.current_page;
        let mut document = editor.into_document();
        let result = (|| -> Result<T, ToolError> {
            let mut transaction = document.transaction();
            let value = action(&mut transaction)?;
            self.check_budget()?;
            transaction.commit()?;
            self.check_budget()?;
            Ok(value)
        })();
        match result {
            Ok(value) => {
                self.editor = build_editor_checked(document, current_page, &before.selection)
                    .map_err(|(error, _)| error)?;
                self.history.record(label, before);
                Ok(value)
            }
            Err(error) => {
                if let Ok(editor) =
                    build_editor_checked(before.document, before.current_page, &before.selection)
                {
                    self.editor = editor;
                }
                Err(error)
            }
        }
    }

    /// Runs an editor-state command that does not touch document history.
    pub(crate) fn apply_editor_state<T>(
        &mut self,
        action: impl FnOnce(&mut Editor) -> Result<T, open_pencil_editor::EditorError>,
    ) -> Result<T, ToolError> {
        self.check_budget()?;
        let before = self.snapshot();
        match action(&mut self.editor) {
            Ok(value) => match self.check_budget() {
                Ok(()) => Ok(value),
                Err(error) => {
                    let _ = self.restore_editor(before);
                    Err(error)
                }
            },
            Err(error) => Err(error.into()),
        }
    }

    /// Runs an editor command and records a snapshot undo step.
    pub(crate) fn apply_editor<T>(
        &mut self,
        label: &str,
        action: impl FnOnce(&mut Editor) -> Result<T, open_pencil_editor::EditorError>,
    ) -> Result<T, ToolError> {
        self.check_budget()?;
        let before = self.snapshot();
        match action(&mut self.editor) {
            Ok(value) => match self.check_budget() {
                Ok(()) => {
                    self.history.record(label, before);
                    Ok(value)
                }
                Err(error) => {
                    let _ = self.restore_editor(before);
                    Err(error)
                }
            },
            Err(error) => {
                let _ = self.restore_editor(before);
                Err(error.into())
            }
        }
    }

    fn restore_editor(&mut self, snapshot: ContextSnapshot) -> Result<(), ToolError> {
        self.editor = build_editor_checked(
            snapshot.document,
            snapshot.current_page,
            &snapshot.selection,
        )
        .map_err(|(error, _)| error)?;
        Ok(())
    }

    /// Replaces the current selection.
    pub(crate) fn select_nodes(&mut self, ids: &[NodeId]) -> Result<(), ToolError> {
        if ids.is_empty() {
            self.editor.select_none();
        } else {
            self.editor.select(ids)?;
        }
        Ok(())
    }

    /// Selects a single node.
    pub(crate) fn select_one(&mut self, id: NodeId) -> Result<(), ToolError> {
        self.editor.select_single(id)?;
        Ok(())
    }
}

fn build_editor_checked(
    document: Document,
    current_page: Option<NodeId>,
    selection: &[NodeId],
) -> Result<Editor, (ToolError, Box<Document>)> {
    let mut editor = Editor::from_validated_document(document);
    let default_page = editor.current_page().ok();
    if let Some(page) = current_page
        && editor.document().is_page(page)
        && default_page != Some(page)
        && let Some(child) = editor
            .document()
            .children(page)
            .and_then(|children| children.first())
            .copied()
    {
        if let Err(error) = editor.select_single(child) {
            return Err((error.into(), Box::new(editor.into_document())));
        }
        editor.select_none();
    }
    let valid: Vec<NodeId> = selection
        .iter()
        .copied()
        .filter(|id| editor.document().contains(*id) && !editor.document().is_page(*id))
        .collect();
    if !valid.is_empty()
        && let Err(error) = editor.select(&valid)
    {
        return Err((error.into(), Box::new(editor.into_document())));
    }
    Ok(editor)
}

/// Reads a bounded byte buffer from a reader for file tools.
pub(crate) fn read_bounded_bytes(
    mut reader: impl Read,
    limit: u64,
    operation: &'static str,
) -> Result<Vec<u8>, ToolError> {
    let read_limit = limit.saturating_add(1);
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(read_limit)
        .read_to_end(&mut bytes)
        .map_err(|error| ToolError::io_from(operation, &error))?;
    let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if len > limit {
        return Err(ToolError::LimitExceeded(format!(
            "input is over the {limit}-byte limit"
        )));
    }
    Ok(bytes)
}

/// Resolves a document format from an explicit name or a path extension.
pub(crate) fn resolve_supported_format(
    explicit: Option<&str>,
    path: &str,
) -> Result<DocumentFormat, ToolError> {
    let format = match explicit {
        Some(name) => match name.trim().to_ascii_lowercase().as_str() {
            "fig" => DocumentFormat::Fig,
            "jam" => DocumentFormat::Jam,
            "deck" => DocumentFormat::Deck,
            "svg" => DocumentFormat::Svg,
            "html" => DocumentFormat::Html,
            "jsx" => DocumentFormat::Jsx,
            "psd" | "psb" => DocumentFormat::Psd,
            other => {
                return Err(ToolError::InvalidInput(format!(
                    "unsupported document format: {other}"
                )));
            }
        },
        None => DocumentFormat::from_path(path).ok_or_else(|| {
            ToolError::InvalidInput(format!(
                "cannot determine document format from path: {path}"
            ))
        })?,
    };
    if !format.is_supported() {
        return Err(ToolError::InvalidInput(format!(
            "unsupported document format: {format}"
        )));
    }
    Ok(format)
}
