//! Undoable editor commands for variable collections, modes, variables, and bindings.

use open_pencil_graph::{
    ModeId, NodeId, VariableCollectionId, VariableId, VariableType, VariableValue,
};
use smol_str::SmolStr;

use crate::{Editor, EditorError};

impl Editor {
    /// Creates a variable collection with a default mode.
    pub fn create_variable_collection(
        &mut self,
        name: impl Into<SmolStr>,
    ) -> Result<VariableCollectionId, EditorError> {
        let name = name.into();
        self.with_tx("Create variable collection", None, |tx| {
            let id = tx.create_variable_collection(name)?;
            Ok((id, None))
        })
    }

    /// Renames a variable collection.
    pub fn rename_variable_collection(
        &mut self,
        collection: &VariableCollectionId,
        name: impl Into<SmolStr>,
    ) -> Result<(), EditorError> {
        let name = name.into();
        self.with_tx("Rename variable collection", None, |tx| {
            tx.rename_variable_collection(collection, name)?;
            Ok(((), None))
        })
    }

    /// Deletes a variable collection and its variables.
    pub fn delete_variable_collection(
        &mut self,
        collection: &VariableCollectionId,
    ) -> Result<(), EditorError> {
        self.with_tx("Delete variable collection", None, |tx| {
            tx.delete_variable_collection(collection)?;
            Ok(((), None))
        })
    }

    /// Adds a mode to a variable collection.
    pub fn add_variable_mode(
        &mut self,
        collection: &VariableCollectionId,
        name: impl Into<SmolStr>,
    ) -> Result<ModeId, EditorError> {
        let name = name.into();
        self.with_tx("Add variable mode", None, |tx| {
            let mode = tx.add_variable_mode(collection, name)?;
            Ok((mode, None))
        })
    }

    /// Renames a variable collection mode.
    pub fn rename_variable_mode(
        &mut self,
        collection: &VariableCollectionId,
        mode: &ModeId,
        name: impl Into<SmolStr>,
    ) -> Result<(), EditorError> {
        let name = name.into();
        self.with_tx("Rename variable mode", None, |tx| {
            tx.rename_variable_mode(collection, mode, name)?;
            Ok(((), None))
        })
    }

    /// Removes a non-default variable collection mode.
    pub fn remove_variable_mode(
        &mut self,
        collection: &VariableCollectionId,
        mode: &ModeId,
    ) -> Result<(), EditorError> {
        self.with_tx("Remove variable mode", None, |tx| {
            tx.remove_variable_mode(collection, mode)?;
            Ok(((), None))
        })
    }

    /// Sets the default mode of a collection.
    pub fn set_default_variable_mode(
        &mut self,
        collection: &VariableCollectionId,
        mode: &ModeId,
    ) -> Result<(), EditorError> {
        self.with_tx("Set default variable mode", None, |tx| {
            tx.set_default_variable_mode(collection, mode)?;
            Ok(((), None))
        })
    }

    /// Creates a variable in a collection.
    pub fn create_variable(
        &mut self,
        collection: &VariableCollectionId,
        name: impl Into<SmolStr>,
        variable_type: VariableType,
    ) -> Result<VariableId, EditorError> {
        let name = name.into();
        self.with_tx("Create variable", None, |tx| {
            let id = tx.create_variable(collection, name, variable_type)?;
            Ok((id, None))
        })
    }

    /// Deletes a variable and removes its bindings.
    pub fn delete_variable(&mut self, variable: &VariableId) -> Result<(), EditorError> {
        self.with_tx("Delete variable", None, |tx| {
            tx.delete_variable(variable)?;
            Ok(((), None))
        })
    }

    /// Renames a variable.
    pub fn rename_variable(
        &mut self,
        variable: &VariableId,
        name: impl Into<SmolStr>,
    ) -> Result<(), EditorError> {
        let name = name.into();
        self.with_tx("Rename variable", None, |tx| {
            tx.rename_variable(variable, name)?;
            Ok(((), None))
        })
    }

    /// Sets a variable value for one mode.
    pub fn set_variable_value(
        &mut self,
        variable: &VariableId,
        mode: &ModeId,
        value: VariableValue,
    ) -> Result<(), EditorError> {
        self.with_tx("Set variable value", None, |tx| {
            tx.set_variable_value(variable, mode, value)?;
            Ok(((), None))
        })
    }

    /// Sets a variable value in one mode to an alias.
    pub fn set_variable_alias(
        &mut self,
        variable: &VariableId,
        mode: &ModeId,
        target: &VariableId,
    ) -> Result<(), EditorError> {
        self.with_tx("Alias variable", None, |tx| {
            tx.set_variable_alias(variable, mode, target)?;
            Ok(((), None))
        })
    }

    /// Sets a variable description.
    pub fn set_variable_description(
        &mut self,
        variable: &VariableId,
        description: impl Into<SmolStr>,
    ) -> Result<(), EditorError> {
        let description = description.into();
        self.with_tx("Set variable description", None, |tx| {
            tx.set_variable_description(variable, description)?;
            Ok(((), None))
        })
    }

    /// Binds a node property key to a variable.
    pub fn bind_variable(
        &mut self,
        node: NodeId,
        key: impl Into<SmolStr>,
        variable: &VariableId,
    ) -> Result<(), EditorError> {
        let key = key.into();
        self.with_tx("Bind variable", None, |tx| {
            tx.bind_variable(node, key, variable)?;
            Ok(((), None))
        })
    }

    /// Removes a variable binding from a node property key.
    pub fn unbind_variable(&mut self, node: NodeId, key: &str) -> Result<(), EditorError> {
        let key = SmolStr::new(key);
        self.with_tx("Unbind variable", None, |tx| {
            tx.unbind_variable(node, &key)?;
            Ok(((), None))
        })
    }

    /// Selects a collection mode for resolving bindings on one node.
    pub fn set_node_variable_mode(
        &mut self,
        node: NodeId,
        collection: &VariableCollectionId,
        mode: Option<&ModeId>,
    ) -> Result<(), EditorError> {
        self.with_tx("Set node variable mode", None, |tx| {
            tx.set_node_variable_mode(node, collection, mode)?;
            Ok(((), None))
        })
    }

    /// Sets or clears the document-level active mode for a collection.
    pub fn set_active_variable_mode(
        &mut self,
        collection: &VariableCollectionId,
        mode: Option<&ModeId>,
    ) -> Result<(), EditorError> {
        self.with_tx("Set active variable mode", None, |tx| {
            tx.set_active_variable_mode(collection, mode)?;
            Ok(((), None))
        })
    }
}
