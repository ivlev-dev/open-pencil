//! Data-only undo and redo history.
//!
//! Steps store serialized [`ChangeSet`] deltas and optional caller context (for example the
//! editor selection), never closures.

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

use crate::{ChangeSet, Document, DocumentError};

/// Default maximum number of undo steps retained.
pub const DEFAULT_HISTORY_LIMIT: usize = 200;

/// One undoable step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryStep<C = ()> {
    /// Monotonic step identifier.
    pub id: u64,
    /// Human-readable label for UI menus.
    pub label: SmolStr,
    /// Optional key used to coalesce consecutive edits.
    pub coalesce_key: Option<SmolStr>,
    /// Changes applied by this step.
    pub changes: ChangeSet,
    /// Caller context captured before the step was applied.
    pub context_before: C,
    /// Caller context captured after the step was applied.
    pub context_after: C,
}

/// A bounded undo/redo history over a [`Document`], generic over caller context.
///
/// The context is restored by the caller from the value returned by [`History::undo`] and
/// [`History::redo`]; this keeps the history free of editor-specific state while still letting
/// the editor restore selection and current page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct History<C = ()> {
    undo_stack: Vec<HistoryStep<C>>,
    redo_stack: Vec<HistoryStep<C>>,
    limit: usize,
    next_id: u64,
}

/// Alias for [`History`] matching the undo-stack terminology.
pub type UndoStack<C = ()> = History<C>;

impl<C> Default for History<C> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C> History<C> {
    /// Creates an empty history with the default limit of 200 steps.
    #[must_use]
    pub fn new() -> Self {
        Self::with_limit(DEFAULT_HISTORY_LIMIT)
    }

    /// Creates an empty history with a custom step limit.
    #[must_use]
    pub fn with_limit(limit: usize) -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            limit,
            next_id: 1,
        }
    }

    /// Returns the configured step limit.
    #[must_use]
    pub const fn limit(&self) -> usize {
        self.limit
    }

    /// Changes the step limit and trims the oldest undo steps when needed.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
        if self.undo_stack.len() > self.limit {
            let excess = self.undo_stack.len() - self.limit;
            self.undo_stack.drain(..excess);
        }
    }

    /// Number of undo steps.
    #[must_use]
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    /// Number of redo steps.
    #[must_use]
    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    /// Total number of stored steps.
    #[must_use]
    pub fn len(&self) -> usize {
        self.undo_stack.len() + self.redo_stack.len()
    }

    /// Whether no steps are stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.undo_stack.is_empty() && self.redo_stack.is_empty()
    }

    /// Whether an undo step is available.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Whether a redo step is available.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Returns the next undo step without modifying the history.
    #[must_use]
    pub fn peek_undo(&self) -> Option<&HistoryStep<C>> {
        self.undo_stack.last()
    }

    /// Returns the next redo step without modifying the history.
    #[must_use]
    pub fn peek_redo(&self) -> Option<&HistoryStep<C>> {
        self.redo_stack.last()
    }
}

impl<C: Clone> History<C> {
    /// Records a new step.
    ///
    /// Returns `true` when the step was stored or merged, `false` when `changes` was empty.
    /// When `coalesce_key` matches the previous undo step and no redo branch was pending, the
    /// changes are appended and the context after is updated.
    pub fn record(
        &mut self,
        label: impl Into<SmolStr>,
        changes: ChangeSet,
        coalesce_key: Option<SmolStr>,
        context_before: C,
        context_after: C,
    ) -> bool {
        if changes.is_empty() {
            return false;
        }
        let had_redo = !self.redo_stack.is_empty();
        self.redo_stack.clear();
        if !had_redo
            && let (Some(key), Some(top)) = (coalesce_key.as_ref(), self.undo_stack.last_mut())
            && top.coalesce_key.as_ref() == Some(key)
        {
            top.changes.extend(changes);
            top.context_after = context_after;
            top.label = label.into();
            return true;
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.undo_stack.push(HistoryStep {
            id,
            label: label.into(),
            coalesce_key,
            changes,
            context_before,
            context_after,
        });
        self.trim_undo();
        true
    }

    /// Reverts the latest step on the document and returns its `context_before`.
    ///
    /// Returns `Ok(None)` when there is nothing to undo. A failed document revert leaves the
    /// history unchanged.
    pub fn undo(&mut self, doc: &mut Document) -> Result<Option<C>, DocumentError> {
        let Some(step) = self.undo_stack.pop() else {
            return Ok(None);
        };
        if let Err(error) = doc.revert(&step.changes) {
            self.undo_stack.push(step);
            return Err(error);
        }
        let context = step.context_before.clone();
        self.redo_stack.push(step);
        Ok(Some(context))
    }

    /// Reapplies the next redo step and returns its `context_after`.
    ///
    /// Returns `Ok(None)` when there is nothing to redo. A failed document apply leaves the
    /// history unchanged.
    pub fn redo(&mut self, doc: &mut Document) -> Result<Option<C>, DocumentError> {
        let Some(step) = self.redo_stack.pop() else {
            return Ok(None);
        };
        if let Err(error) = doc.apply(&step.changes) {
            self.redo_stack.push(step);
            return Err(error);
        }
        let context = step.context_after.clone();
        self.undo_stack.push(step);
        Ok(Some(context))
    }

    /// Clears both undo and redo stacks.
    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    fn trim_undo(&mut self) {
        if self.undo_stack.len() > self.limit {
            let excess = self.undo_stack.len() - self.limit;
            self.undo_stack.drain(..excess);
        }
    }
}
