//! Variable collections, modes, variables, values, bindings, and resolution.

use std::collections::BTreeMap;

use open_pencil_graph::{
    DocumentError, ModeId, NodeId, ResolvedNodeState, Variable, VariableCollection,
    VariableCollectionId, VariableId, VariableMode, VariableType, VariableValue,
};

use crate::{ApiError, OpenPencilApi};

impl OpenPencilApi {
    /// Returns all variable collections in identifier order.
    #[must_use]
    pub fn variable_collections(&self) -> Vec<&VariableCollection> {
        self.document().variable_collections().values().collect()
    }

    /// Returns one variable collection.
    pub fn variable_collection(
        &self,
        collection: &VariableCollectionId,
    ) -> Result<&VariableCollection, ApiError> {
        self.document()
            .get_variable_collection(collection)
            .ok_or_else(|| DocumentError::VariableCollectionNotFound(collection.clone()).into())
    }

    /// Returns the modes of a variable collection.
    pub fn modes(&self, collection: &VariableCollectionId) -> Result<&[VariableMode], ApiError> {
        Ok(self.variable_collection(collection)?.modes.as_slice())
    }

    /// Creates a variable collection with a default mode.
    pub fn create_variable_collection(
        &mut self,
        name: impl Into<String>,
    ) -> Result<VariableCollectionId, ApiError> {
        Ok(self.editor.create_variable_collection(name.into())?)
    }

    /// Renames a variable collection.
    pub fn rename_variable_collection(
        &mut self,
        collection: &VariableCollectionId,
        name: impl Into<String>,
    ) -> Result<(), ApiError> {
        Ok(self
            .editor
            .rename_variable_collection(collection, name.into())?)
    }

    /// Deletes a variable collection and its variables.
    pub fn delete_variable_collection(
        &mut self,
        collection: &VariableCollectionId,
    ) -> Result<(), ApiError> {
        Ok(self.editor.delete_variable_collection(collection)?)
    }

    /// Adds a mode to a variable collection.
    pub fn add_variable_mode(
        &mut self,
        collection: &VariableCollectionId,
        name: impl Into<String>,
    ) -> Result<ModeId, ApiError> {
        Ok(self.editor.add_variable_mode(collection, name.into())?)
    }

    /// Renames a variable collection mode.
    pub fn rename_variable_mode(
        &mut self,
        collection: &VariableCollectionId,
        mode: &ModeId,
        name: impl Into<String>,
    ) -> Result<(), ApiError> {
        Ok(self
            .editor
            .rename_variable_mode(collection, mode, name.into())?)
    }

    /// Removes a non-default variable collection mode.
    pub fn remove_variable_mode(
        &mut self,
        collection: &VariableCollectionId,
        mode: &ModeId,
    ) -> Result<(), ApiError> {
        Ok(self.editor.remove_variable_mode(collection, mode)?)
    }

    /// Sets the default mode of a collection.
    pub fn set_default_variable_mode(
        &mut self,
        collection: &VariableCollectionId,
        mode: &ModeId,
    ) -> Result<(), ApiError> {
        Ok(self.editor.set_default_variable_mode(collection, mode)?)
    }

    /// Returns all variables in identifier order.
    #[must_use]
    pub fn variables(&self) -> Vec<&Variable> {
        self.document().variables().values().collect()
    }

    /// Returns the variables belonging to a collection.
    pub fn collection_variables(
        &self,
        collection: &VariableCollectionId,
    ) -> Result<Vec<&Variable>, ApiError> {
        self.variable_collection(collection)?;
        Ok(self.document().collection_variables(collection))
    }

    /// Returns one variable.
    pub fn variable(&self, variable: &VariableId) -> Result<&Variable, ApiError> {
        self.document()
            .get_variable(variable)
            .ok_or_else(|| DocumentError::VariableNotFound(variable.clone()).into())
    }

    /// Creates a variable in a collection.
    pub fn create_variable(
        &mut self,
        collection: &VariableCollectionId,
        name: impl Into<String>,
        variable_type: VariableType,
    ) -> Result<VariableId, ApiError> {
        Ok(self
            .editor
            .create_variable(collection, name.into(), variable_type)?)
    }

    /// Deletes a variable and removes its bindings.
    pub fn delete_variable(&mut self, variable: &VariableId) -> Result<(), ApiError> {
        Ok(self.editor.delete_variable(variable)?)
    }

    /// Renames a variable.
    pub fn rename_variable(
        &mut self,
        variable: &VariableId,
        name: impl Into<String>,
    ) -> Result<(), ApiError> {
        Ok(self.editor.rename_variable(variable, name.into())?)
    }

    /// Sets a variable description.
    pub fn set_variable_description(
        &mut self,
        variable: &VariableId,
        description: impl Into<String>,
    ) -> Result<(), ApiError> {
        Ok(self
            .editor
            .set_variable_description(variable, description.into())?)
    }

    /// Sets a variable value for one mode.
    pub fn set_variable_value(
        &mut self,
        variable: &VariableId,
        mode: &ModeId,
        value: VariableValue,
    ) -> Result<(), ApiError> {
        Ok(self.editor.set_variable_value(variable, mode, value)?)
    }

    /// Sets a variable value in one mode to an alias.
    pub fn set_variable_alias(
        &mut self,
        variable: &VariableId,
        mode: &ModeId,
        target: &VariableId,
    ) -> Result<(), ApiError> {
        Ok(self.editor.set_variable_alias(variable, mode, target)?)
    }

    /// Returns all per-mode values of a variable.
    pub fn variable_values(
        &self,
        variable: &VariableId,
    ) -> Result<&BTreeMap<ModeId, VariableValue>, ApiError> {
        Ok(&self.variable(variable)?.values_by_mode)
    }

    /// Resolves a variable value in an explicit or default mode.
    pub fn variable_value(
        &self,
        variable: &VariableId,
        mode: Option<&ModeId>,
    ) -> Result<VariableValue, ApiError> {
        Ok(self.document().resolve_variable(variable.clone(), mode)?)
    }

    /// Resolves a variable value in the active or default mode.
    pub fn variable_value_active(&self, variable: &VariableId) -> Result<VariableValue, ApiError> {
        Ok(self.document().resolve_variable_active(variable.clone())?)
    }

    /// Resolves all common appearance fields of a node with variable bindings applied.
    pub fn resolved_node(&self, node: NodeId) -> Result<ResolvedNodeState, ApiError> {
        Ok(self.document().resolve_node(node)?)
    }

    /// Binds a node property key to a variable.
    pub fn bind_variable(
        &mut self,
        node: NodeId,
        key: impl Into<String>,
        variable: &VariableId,
    ) -> Result<(), ApiError> {
        Ok(self.editor.bind_variable(node, key.into(), variable)?)
    }

    /// Removes a variable binding from a node property key.
    pub fn unbind_variable(&mut self, node: NodeId, key: &str) -> Result<(), ApiError> {
        Ok(self.editor.unbind_variable(node, key)?)
    }

    /// Selects a collection mode for resolving bindings on one node.
    pub fn set_node_variable_mode(
        &mut self,
        node: NodeId,
        collection: &VariableCollectionId,
        mode: Option<&ModeId>,
    ) -> Result<(), ApiError> {
        Ok(self.editor.set_node_variable_mode(node, collection, mode)?)
    }

    /// Sets or clears the document-level active mode for a collection.
    pub fn set_active_variable_mode(
        &mut self,
        collection: &VariableCollectionId,
        mode: Option<&ModeId>,
    ) -> Result<(), ApiError> {
        Ok(self.editor.set_active_variable_mode(collection, mode)?)
    }

    /// Returns the active document-level mode for a collection.
    pub fn active_variable_mode(
        &self,
        collection: &VariableCollectionId,
    ) -> Result<Option<&ModeId>, ApiError> {
        self.variable_collection(collection)?;
        Ok(self.document().active_variable_mode(collection))
    }
}
