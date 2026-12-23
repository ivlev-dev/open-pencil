//! Structured node queries and JSON snapshot helpers.

use open_pencil_graph::{Document, DocumentError, Node, NodeId, NodeKind};
use serde::{Deserialize, Serialize};

use crate::{ApiError, OpenPencilApi};

/// Filter applied by [`OpenPencilApi::query_nodes`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NodeQuery {
    /// Required node kind.
    pub kind: Option<NodeKind>,
    /// Required substring of the node name.
    pub name_contains: Option<String>,
    /// Required containing page.
    pub page: Option<NodeId>,
    /// Required direct parent.
    pub parent: Option<NodeId>,
    /// Required visibility.
    pub visible: Option<bool>,
    /// Required lock state.
    pub locked: Option<bool>,
    /// Whether page roots are included in results.
    pub include_pages: bool,
}

impl NodeQuery {
    /// Creates an empty query that excludes page roots.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn validate(&self, document: &Document) -> Result<(), DocumentError> {
        if let Some(page) = self.page
            && !document.is_page(page)
        {
            return Err(DocumentError::NotAPageRoot(page));
        }
        if let Some(parent) = self.parent
            && !document.contains(parent)
        {
            return Err(DocumentError::NodeNotFound(parent));
        }
        Ok(())
    }

    fn matches(&self, document: &Document, node: &Node) -> bool {
        if !self.include_pages && node.is_page() {
            return false;
        }
        if self.kind.is_some_and(|kind| node.kind != kind) {
            return false;
        }
        if let Some(name) = &self.name_contains
            && !node.name.contains(name.as_str())
        {
            return false;
        }
        if let Some(page) = self.page
            && document.page_of(node.id) != Some(page)
        {
            return false;
        }
        if let Some(parent) = self.parent
            && node.parent != Some(parent)
        {
            return false;
        }
        if self.visible.is_some_and(|visible| node.visible != visible) {
            return false;
        }
        if self.locked.is_some_and(|locked| node.locked != locked) {
            return false;
        }
        true
    }
}

impl OpenPencilApi {
    /// Returns live nodes matching a structured filter.
    pub fn query_nodes(&self, query: &NodeQuery) -> Result<Vec<&Node>, ApiError> {
        let document = self.document();
        query.validate(document)?;
        Ok(document
            .nodes()
            .filter(|node| query.matches(document, node))
            .collect())
    }

    /// Returns identifiers of live nodes matching a structured filter.
    pub fn query_node_ids(&self, query: &NodeQuery) -> Result<Vec<NodeId>, ApiError> {
        Ok(self
            .query_nodes(query)?
            .into_iter()
            .map(|node| node.id)
            .collect())
    }

    /// Serializes query results to JSON.
    pub fn query_json(&self, query: &NodeQuery) -> Result<serde_json::Value, ApiError> {
        Ok(serde_json::to_value(self.query_nodes(query)?)?)
    }

    /// Serializes one node to JSON.
    pub fn node_json(&self, id: NodeId) -> Result<serde_json::Value, ApiError> {
        let node = self
            .document()
            .get(id)
            .ok_or(DocumentError::NodeNotFound(id))?;
        Ok(serde_json::to_value(node)?)
    }
}
