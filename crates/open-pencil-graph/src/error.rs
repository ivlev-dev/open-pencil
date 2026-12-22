//! Error types for the document model.

use thiserror::Error;

use crate::{NodeId, NodeKind};

/// Errors returned by document and transaction operations.
///
/// `GraphError` is an alias kept for callers that refer to the graph layer by name.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum DocumentError {
    /// A node or page identifier does not point at a live node.
    #[error("node {0} does not exist")]
    NodeNotFound(NodeId),
    /// The target node cannot contain children.
    #[error("node {node} of kind {kind:?} cannot contain children")]
    NotAContainer {
        /// The node that was asked to receive a child.
        node: NodeId,
        /// The kind of that node.
        kind: NodeKind,
    },
    /// A page canvas may only exist at document root.
    #[error("cannot place a page canvas inside another node")]
    CannotNestPage,
    /// A page root cannot be moved under another node.
    #[error("node {0} is a page root and cannot be reparented")]
    CannotReparentPage(NodeId),
    /// A page root must be deleted through the dedicated page operation.
    #[error("node {0} is a page root; delete it with delete_page")]
    CannotDeletePageWithSubtree(NodeId),
    /// The identifier is not a page root.
    #[error("node {0} is not a page root")]
    NotAPageRoot(NodeId),
    /// The document must always keep at least one page.
    #[error("cannot delete the last page")]
    CannotDeleteLastPage,
    /// A root node was created with a non-canvas kind.
    #[error("a node of kind {0:?} cannot be created at document root")]
    InvalidRootKind(NodeKind),
    /// Reparenting would introduce a cycle.
    #[error("cannot move node {node} under its descendant {new_parent}")]
    CycleDetected {
        /// The node being moved.
        node: NodeId,
        /// The requested new parent.
        new_parent: NodeId,
    },
    /// An insertion index is out of range.
    #[error("child index {index} is out of range for parent {parent} with {len} children")]
    InvalidChildIndex {
        /// The parent whose child list was addressed.
        parent: NodeId,
        /// The requested index.
        index: usize,
        /// The current length of the child list.
        len: usize,
    },
    /// A property value failed validation.
    #[error("invalid value for {field}: {reason}")]
    InvalidValue {
        /// The property name.
        field: &'static str,
        /// The reason the value is rejected.
        reason: String,
    },
    /// A property is not supported by the node kind.
    #[error("node {node} of kind {kind:?} does not support {operation}")]
    UnsupportedForKind {
        /// The node the operation targeted.
        node: NodeId,
        /// The kind of that node.
        kind: NodeKind,
        /// The operation that was attempted.
        operation: &'static str,
    },
    /// A snapshot is structurally invalid.
    #[error("invalid snapshot: {reason}")]
    InvalidSnapshot {
        /// Why the snapshot was rejected.
        reason: String,
    },
    /// Applying or reverting a change did not match the current document state.
    #[error("change mismatch on node {node}: {reason}")]
    ChangeMismatch {
        /// The node involved in the failed change.
        node: NodeId,
        /// What did not match.
        reason: String,
    },
    /// A node with the same identifier is already live.
    #[error("node {0} already exists")]
    DuplicateNode(NodeId),
    /// Serialization or deserialization failed.
    #[error("{format} serialization failed: {message}")]
    Serialization {
        /// The format name.
        format: &'static str,
        /// The underlying error message.
        message: String,
    },
    /// The document failed its invariant check.
    #[error("document invariant violated: {reason}")]
    Invariant {
        /// The violated invariant.
        reason: String,
    },
    /// A transaction was used after it was committed or rolled back.
    #[error("transaction is already closed")]
    TransactionClosed,
    /// An atomic change set failed and its partial rollback also failed.
    #[error("atomic update failed: {0}")]
    AtomicUpdateFailed(String),
}

/// Alias for [`DocumentError`] used by the graph layer.
pub type GraphError = DocumentError;
