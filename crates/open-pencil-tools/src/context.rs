//! Tool execution context, document ownership, path policy, and undo history.

use std::io::Read;

use open_pencil_editor::Editor;
use open_pencil_graph::{Document, DocumentKind, NodeId, Transaction};
use open_pencil_io::{DocumentFormat, IoLimits, IoRegistry};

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
            io_limits: IoLimits::default(),
        }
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
        self.limits = limits;
        self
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
        self.editor = build_editor_checked(
            snapshot.document,
            snapshot.current_page,
            &snapshot.selection,
        )
        .map_err(|(error, _)| error)?;
        self.history.clear();
        Ok(())
    }

    /// Replaces the document with a newly read document and clears history.
    pub fn replace_document(&mut self, document: Document) -> Result<(), ToolError> {
        self.editor = Editor::with_document(document)?;
        self.history.clear();
        Ok(())
    }

    /// Reads and replaces the document from a path allowed by the path policy.
    pub fn open_document_path(&mut self, raw_path: &str) -> Result<std::path::PathBuf, ToolError> {
        let resolved = self.path_policy.resolve_read(raw_path)?;
        let file = std::fs::File::open(&resolved)
            .map_err(|error| ToolError::io_from("open document", &error))?;
        let bytes =
            read_bounded_bytes(file, self.limits.io_limits.max_input_bytes, "read document")?;
        let registry = IoRegistry::with_limits(self.limits.io_limits.clone());
        let document = registry.read_document(&bytes)?;
        self.replace_document(document)?;
        Ok(resolved)
    }

    /// Undoes the latest snapshot step.
    pub fn undo(&mut self) -> HistoryOutcome {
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
        let before = self.snapshot();
        let placeholder = Editor::new(before.document.kind());
        let editor = std::mem::replace(&mut self.editor, placeholder);
        let current_page = before.current_page;
        let mut document = editor.into_document();
        let result = (|| -> Result<T, ToolError> {
            let mut transaction = document.transaction();
            let value = action(&mut transaction)?;
            transaction.commit()?;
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
