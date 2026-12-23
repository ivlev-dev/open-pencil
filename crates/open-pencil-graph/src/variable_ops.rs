//! Transaction and document operations for variable collections, variables, and bindings.

use std::collections::{BTreeMap, BTreeSet};

use smol_str::SmolStr;

use crate::{
    Change, ChangeSet, Document, DocumentError, ModeId, NodeField, NodeId, Transaction, Variable,
    VariableAlias, VariableCollection, VariableCollectionId, VariableId, VariableMode,
    VariableType, VariableValue, binding_key_type,
};

fn next_token(counter: &mut u64, prefix: &str) -> SmolStr {
    let value = *counter;
    *counter = counter.saturating_add(1);
    SmolStr::new(format!("{prefix}{value}"))
}

fn non_empty_name(name: impl Into<SmolStr>, field: &'static str) -> Result<SmolStr, DocumentError> {
    let name = name.into();
    if name.trim().is_empty() {
        return Err(DocumentError::InvalidValue {
            field,
            reason: "name must not be empty".to_owned(),
        });
    }
    Ok(name)
}

impl Transaction<'_> {
    /// Creates a variable collection with a single default mode.
    pub fn create_variable_collection(
        &mut self,
        name: impl Into<SmolStr>,
    ) -> Result<VariableCollectionId, DocumentError> {
        let name = non_empty_name(name, "name")?;
        let id = VariableCollectionId::new(next_token(&mut self.doc.next_collection_id, "c"));
        let mode_id = ModeId::new(next_token(&mut self.doc.next_mode_id, "m"));
        let collection = VariableCollection {
            id: id.clone(),
            name,
            modes: vec![VariableMode {
                id: mode_id.clone(),
                name: SmolStr::new("Default"),
            }],
            default_mode: mode_id,
            remote: false,
            hidden: false,
        };
        self.doc
            .variable_collections
            .insert(id.clone(), collection.clone());
        self.changes.push(Change::VariableCollectionCreated {
            collection: Box::new(collection),
        });
        Ok(id)
    }

    /// Renames a variable collection.
    pub fn rename_variable_collection(
        &mut self,
        id: &VariableCollectionId,
        name: impl Into<SmolStr>,
    ) -> Result<(), DocumentError> {
        let name = non_empty_name(name, "name")?;
        let before = self
            .doc
            .variable_collections
            .get(id)
            .cloned()
            .ok_or_else(|| DocumentError::VariableCollectionNotFound(id.clone()))?;
        if before.name == name {
            return Ok(());
        }
        let mut after = before.clone();
        after.name = name;
        self.doc
            .variable_collections
            .insert(id.clone(), after.clone());
        self.changes.push(Change::VariableCollectionUpdated {
            before: Box::new(before),
            after: Box::new(after),
        });
        Ok(())
    }

    /// Deletes a variable collection together with all of its variables and bindings.
    pub fn delete_variable_collection(
        &mut self,
        id: &VariableCollectionId,
    ) -> Result<(), DocumentError> {
        if !self.doc.variable_collections.contains_key(id) {
            return Err(DocumentError::VariableCollectionNotFound(id.clone()));
        }
        let removed_variable_ids: Vec<VariableId> = self
            .doc
            .variables
            .values()
            .filter(|variable| variable.collection_id == *id)
            .map(|variable| variable.id.clone())
            .collect();
        let removed_ids: BTreeSet<VariableId> = removed_variable_ids.iter().cloned().collect();
        let mut removed_variables = Vec::with_capacity(removed_variable_ids.len());
        for variable_id in &removed_variable_ids {
            if let Some(variable) = self.doc.variables.remove(variable_id) {
                removed_variables.push(variable);
            }
        }
        for variable_id in &removed_ids {
            self.remove_variable_bindings(variable_id)?;
        }
        let mut nodes_with_modes = Vec::new();
        for node in self.doc.nodes() {
            if node.variable_modes.contains_key(id) {
                nodes_with_modes.push(node.id);
            }
        }
        for node_id in nodes_with_modes {
            let before = self
                .doc
                .get(node_id)
                .map(|node| node.variable_modes.clone())
                .unwrap_or_default();
            let after = {
                let node = self.doc.node_mut(node_id)?;
                node.variable_modes.remove(id);
                node.variable_modes.clone()
            };
            self.record_raw_field(
                node_id,
                NodeField::VariableModes(before),
                NodeField::VariableModes(after),
            )?;
        }
        if self.doc.active_modes.contains_key(id) {
            let before = self.doc.active_modes.clone();
            self.doc.active_modes.remove(id);
            let after = self.doc.active_modes.clone();
            self.changes
                .push(Change::ActiveModesChanged { before, after });
        }
        let collection = self
            .doc
            .variable_collections
            .remove(id)
            .ok_or_else(|| DocumentError::VariableCollectionNotFound(id.clone()))?;
        self.changes.push(Change::VariableCollectionDeleted {
            collection: Box::new(collection),
            variables: removed_variables,
        });
        Ok(())
    }

    /// Adds a mode to a variable collection.
    pub fn add_variable_mode(
        &mut self,
        id: &VariableCollectionId,
        name: impl Into<SmolStr>,
    ) -> Result<ModeId, DocumentError> {
        let name = non_empty_name(name, "name")?;
        let before = self
            .doc
            .variable_collections
            .get(id)
            .cloned()
            .ok_or_else(|| DocumentError::VariableCollectionNotFound(id.clone()))?;
        let mode_id = ModeId::new(next_token(&mut self.doc.next_mode_id, "m"));
        let mut after = before.clone();
        after.modes.push(VariableMode {
            id: mode_id.clone(),
            name,
        });
        self.doc
            .variable_collections
            .insert(id.clone(), after.clone());
        self.changes.push(Change::VariableCollectionUpdated {
            before: Box::new(before),
            after: Box::new(after),
        });
        Ok(mode_id)
    }

    /// Renames a mode of a variable collection.
    pub fn rename_variable_mode(
        &mut self,
        id: &VariableCollectionId,
        mode: &ModeId,
        name: impl Into<SmolStr>,
    ) -> Result<(), DocumentError> {
        let name = non_empty_name(name, "name")?;
        let before = self
            .doc
            .variable_collections
            .get(id)
            .cloned()
            .ok_or_else(|| DocumentError::VariableCollectionNotFound(id.clone()))?;
        if !before.contains_mode(mode) {
            return Err(DocumentError::VariableModeNotFound {
                collection: id.clone(),
                mode: mode.clone(),
            });
        }
        let mut after = before.clone();
        if let Some(entry) = after.modes.iter_mut().find(|entry| entry.id == *mode) {
            if entry.name == name {
                return Ok(());
            }
            entry.name = name;
        }
        self.doc
            .variable_collections
            .insert(id.clone(), after.clone());
        self.changes.push(Change::VariableCollectionUpdated {
            before: Box::new(before),
            after: Box::new(after),
        });
        Ok(())
    }

    /// Removes a non-default mode and values stored for it.
    pub fn remove_variable_mode(
        &mut self,
        id: &VariableCollectionId,
        mode: &ModeId,
    ) -> Result<(), DocumentError> {
        let before = self
            .doc
            .variable_collections
            .get(id)
            .cloned()
            .ok_or_else(|| DocumentError::VariableCollectionNotFound(id.clone()))?;
        if !before.contains_mode(mode) {
            return Err(DocumentError::VariableModeNotFound {
                collection: id.clone(),
                mode: mode.clone(),
            });
        }
        if before.default_mode == *mode {
            return Err(DocumentError::InvalidValue {
                field: "mode",
                reason: "cannot remove the default mode".to_owned(),
            });
        }
        let mut after = before.clone();
        after.modes.retain(|entry| entry.id != *mode);
        self.doc
            .variable_collections
            .insert(id.clone(), after.clone());
        self.changes.push(Change::VariableCollectionUpdated {
            before: Box::new(before),
            after: Box::new(after),
        });
        let variable_ids: Vec<VariableId> = self
            .doc
            .variables
            .values()
            .filter(|variable| {
                variable.collection_id == *id && variable.values_by_mode.contains_key(mode)
            })
            .map(|variable| variable.id.clone())
            .collect();
        for variable_id in variable_ids {
            let Some(before) = self.doc.variables.get(&variable_id).cloned() else {
                continue;
            };
            let mut after = before.clone();
            after.values_by_mode.remove(mode);
            self.doc.variables.insert(variable_id, after.clone());
            self.changes.push(Change::VariableUpdated {
                before: Box::new(before),
                after: Box::new(after),
            });
        }
        let mut nodes_with_mode = Vec::new();
        for node in self.doc.nodes() {
            if node.variable_modes.get(id) == Some(mode) {
                nodes_with_mode.push(node.id);
            }
        }
        for node_id in nodes_with_mode {
            let before = self
                .doc
                .get(node_id)
                .ok_or(DocumentError::NodeNotFound(node_id))?
                .variable_modes
                .clone();
            let mut after = before.clone();
            after.remove(id);
            self.doc.node_mut(node_id)?.variable_modes = after.clone();
            self.record_raw_field(
                node_id,
                NodeField::VariableModes(before),
                NodeField::VariableModes(after),
            )?;
        }
        if self.doc.active_modes.get(id) == Some(mode) {
            let before = self.doc.active_modes.clone();
            let mut after = before.clone();
            after.remove(id);
            self.doc.active_modes = after.clone();
            self.changes
                .push(Change::ActiveModesChanged { before, after });
        }
        Ok(())
    }

    /// Sets the default mode of a collection.
    pub fn set_default_variable_mode(
        &mut self,
        id: &VariableCollectionId,
        mode: &ModeId,
    ) -> Result<(), DocumentError> {
        let before = self
            .doc
            .variable_collections
            .get(id)
            .cloned()
            .ok_or_else(|| DocumentError::VariableCollectionNotFound(id.clone()))?;
        if !before.contains_mode(mode) {
            return Err(DocumentError::VariableModeNotFound {
                collection: id.clone(),
                mode: mode.clone(),
            });
        }
        if before.default_mode == *mode {
            return Ok(());
        }
        let mut after = before.clone();
        after.default_mode = mode.clone();
        self.doc
            .variable_collections
            .insert(id.clone(), after.clone());
        self.changes.push(Change::VariableCollectionUpdated {
            before: Box::new(before),
            after: Box::new(after),
        });
        Ok(())
    }

    /// Creates a variable in a collection with a default value in the default mode.
    pub fn create_variable(
        &mut self,
        collection_id: &VariableCollectionId,
        name: impl Into<SmolStr>,
        variable_type: VariableType,
    ) -> Result<VariableId, DocumentError> {
        let name = non_empty_name(name, "name")?;
        let default_mode = self
            .doc
            .variable_collections
            .get(collection_id)
            .ok_or_else(|| DocumentError::VariableCollectionNotFound(collection_id.clone()))?
            .default_mode
            .clone();
        let id = VariableId::new(next_token(&mut self.doc.next_variable_id, "v"));
        let mut values_by_mode = BTreeMap::new();
        values_by_mode.insert(default_mode, variable_type.default_value());
        let variable = Variable {
            id: id.clone(),
            collection_id: collection_id.clone(),
            name,
            variable_type,
            values_by_mode,
            description: SmolStr::default(),
            hidden: false,
            remote: false,
        };
        self.doc.variables.insert(id.clone(), variable.clone());
        self.changes.push(Change::VariableCreated {
            variable: Box::new(variable),
        });
        Ok(id)
    }

    /// Deletes a variable and removes it from all node bindings.
    pub fn delete_variable(&mut self, id: &VariableId) -> Result<(), DocumentError> {
        let variable = self
            .doc
            .variables
            .remove(id)
            .ok_or_else(|| DocumentError::VariableNotFound(id.clone()))?;
        self.remove_variable_bindings(id)?;
        self.changes.push(Change::VariableDeleted {
            variable: Box::new(variable),
        });
        Ok(())
    }

    /// Renames a variable.
    pub fn rename_variable(
        &mut self,
        id: &VariableId,
        name: impl Into<SmolStr>,
    ) -> Result<(), DocumentError> {
        let name = non_empty_name(name, "name")?;
        let before = self
            .doc
            .variables
            .get(id)
            .cloned()
            .ok_or_else(|| DocumentError::VariableNotFound(id.clone()))?;
        if before.name == name {
            return Ok(());
        }
        let after = {
            let variable = self
                .doc
                .variables
                .get_mut(id)
                .ok_or_else(|| DocumentError::VariableNotFound(id.clone()))?;
            variable.name = name;
            variable.clone()
        };
        self.changes.push(Change::VariableUpdated {
            before: Box::new(before),
            after: Box::new(after),
        });
        Ok(())
    }

    /// Sets a variable's description.
    pub fn set_variable_description(
        &mut self,
        id: &VariableId,
        description: impl Into<SmolStr>,
    ) -> Result<(), DocumentError> {
        let description = description.into();
        let before = self
            .doc
            .variables
            .get(id)
            .cloned()
            .ok_or_else(|| DocumentError::VariableNotFound(id.clone()))?;
        if before.description == description {
            return Ok(());
        }
        let after = {
            let variable = self
                .doc
                .variables
                .get_mut(id)
                .ok_or_else(|| DocumentError::VariableNotFound(id.clone()))?;
            variable.description = description;
            variable.clone()
        };
        self.changes.push(Change::VariableUpdated {
            before: Box::new(before),
            after: Box::new(after),
        });
        Ok(())
    }

    /// Sets a variable value for one mode.
    pub fn set_variable_value(
        &mut self,
        id: &VariableId,
        mode: &ModeId,
        value: VariableValue,
    ) -> Result<(), DocumentError> {
        let before = self
            .doc
            .variables
            .get(id)
            .cloned()
            .ok_or_else(|| DocumentError::VariableNotFound(id.clone()))?;
        let collection = self
            .doc
            .variable_collections
            .get(&before.collection_id)
            .ok_or_else(|| {
                DocumentError::VariableCollectionNotFound(before.collection_id.clone())
            })?;
        if !collection.contains_mode(mode) {
            return Err(DocumentError::VariableModeNotFound {
                collection: collection.id.clone(),
                mode: mode.clone(),
            });
        }
        if !value.matches_type(before.variable_type) {
            return Err(DocumentError::InvalidValue {
                field: "variable_value",
                reason: format!(
                    "value does not match variable type {:?}",
                    before.variable_type
                ),
            });
        }
        if let VariableValue::Alias(alias) = &value {
            self.validate_alias_target(id, &before, alias)?;
        }
        if before.values_by_mode.get(mode) == Some(&value) {
            return Ok(());
        }
        let after = {
            let variable = self
                .doc
                .variables
                .get_mut(id)
                .ok_or_else(|| DocumentError::VariableNotFound(id.clone()))?;
            variable.values_by_mode.insert(mode.clone(), value);
            variable.clone()
        };
        self.changes.push(Change::VariableUpdated {
            before: Box::new(before),
            after: Box::new(after),
        });
        Ok(())
    }

    /// Sets a variable value in one mode to an alias of another variable.
    pub fn set_variable_alias(
        &mut self,
        id: &VariableId,
        mode: &ModeId,
        target: &VariableId,
    ) -> Result<(), DocumentError> {
        self.set_variable_value(
            id,
            mode,
            VariableValue::Alias(VariableAlias {
                variable_id: target.clone(),
            }),
        )
    }

    /// Binds a node property key to a variable.
    pub fn bind_variable(
        &mut self,
        node: NodeId,
        key: impl Into<SmolStr>,
        variable: &VariableId,
    ) -> Result<(), DocumentError> {
        let key = key.into();
        if key.is_empty() {
            return Err(DocumentError::InvalidValue {
                field: "key",
                reason: "binding key must not be empty".to_owned(),
            });
        }
        let target = self
            .doc
            .variables
            .get(variable)
            .ok_or_else(|| DocumentError::VariableNotFound(variable.clone()))?;
        if let Some(expected) = binding_key_type(&key)
            && target.variable_type != expected
        {
            return Err(DocumentError::InvalidValue {
                field: "key",
                reason: format!(
                    "binding key {key} requires a {expected:?} variable, got {:?}",
                    target.variable_type
                ),
            });
        }
        let before = self.node(node)?.bound_variables.clone();
        if before.get(&key) == Some(variable) {
            return Ok(());
        }
        let after = {
            let target = self.doc.node_mut(node)?;
            target.bound_variables.insert(key, variable.clone());
            target.bound_variables.clone()
        };
        self.record_field(
            node,
            NodeField::BoundVariables(before),
            NodeField::BoundVariables(after),
        )
    }

    /// Removes a variable binding from a node property key.
    pub fn unbind_variable(&mut self, node: NodeId, key: &str) -> Result<(), DocumentError> {
        let before = self.node(node)?.bound_variables.clone();
        if !before.contains_key(key) {
            return Ok(());
        }
        let after = {
            let target = self.doc.node_mut(node)?;
            target.bound_variables.remove(key);
            target.bound_variables.clone()
        };
        self.record_field(
            node,
            NodeField::BoundVariables(before),
            NodeField::BoundVariables(after),
        )
    }

    /// Replaces all variable bindings on a node.
    pub fn set_bound_variables(
        &mut self,
        node: NodeId,
        variables: BTreeMap<SmolStr, VariableId>,
    ) -> Result<(), DocumentError> {
        for (key, variable_id) in &variables {
            if !self.doc.variables.contains_key(variable_id) {
                return Err(DocumentError::VariableNotFound(variable_id.clone()));
            }
            let variable = self
                .doc
                .variables
                .get(variable_id)
                .ok_or_else(|| DocumentError::VariableNotFound(variable_id.clone()))?;
            if let Some(expected) = binding_key_type(key)
                && variable.variable_type != expected
            {
                return Err(DocumentError::InvalidValue {
                    field: "key",
                    reason: format!(
                        "binding key {key} requires a {expected:?} variable, got {:?}",
                        variable.variable_type
                    ),
                });
            }
        }
        let before = self.node(node)?.bound_variables.clone();
        if before == variables {
            return Ok(());
        }
        let after = {
            let target = self.doc.node_mut(node)?;
            target.bound_variables = variables;
            target.bound_variables.clone()
        };
        self.record_field(
            node,
            NodeField::BoundVariables(before),
            NodeField::BoundVariables(after),
        )
    }

    /// Selects a collection mode for resolving bindings on a node.
    pub fn set_node_variable_mode(
        &mut self,
        node: NodeId,
        collection: &VariableCollectionId,
        mode: Option<&ModeId>,
    ) -> Result<(), DocumentError> {
        let collection_entry = self
            .doc
            .variable_collections
            .get(collection)
            .ok_or_else(|| DocumentError::VariableCollectionNotFound(collection.clone()))?;
        if let Some(mode) = mode
            && !collection_entry.contains_mode(mode)
        {
            return Err(DocumentError::VariableModeNotFound {
                collection: collection.clone(),
                mode: mode.clone(),
            });
        }
        let before = self.node(node)?.variable_modes.clone();
        let after = {
            let target = self.doc.node_mut(node)?;
            match mode {
                Some(mode) => {
                    target
                        .variable_modes
                        .insert(collection.clone(), mode.clone());
                }
                None => {
                    target.variable_modes.remove(collection);
                }
            }
            target.variable_modes.clone()
        };
        if before == after {
            return Ok(());
        }
        self.record_field(
            node,
            NodeField::VariableModes(before),
            NodeField::VariableModes(after),
        )
    }

    /// Sets the document-level active mode for a collection, or clears it.
    pub fn set_active_variable_mode(
        &mut self,
        collection: &VariableCollectionId,
        mode: Option<&ModeId>,
    ) -> Result<(), DocumentError> {
        let collection_entry = self
            .doc
            .variable_collections
            .get(collection)
            .ok_or_else(|| DocumentError::VariableCollectionNotFound(collection.clone()))?;
        if let Some(mode) = mode
            && !collection_entry.contains_mode(mode)
        {
            return Err(DocumentError::VariableModeNotFound {
                collection: collection.clone(),
                mode: mode.clone(),
            });
        }
        let before = self.doc.active_modes.clone();
        match mode {
            Some(mode) => {
                self.doc
                    .active_modes
                    .insert(collection.clone(), mode.clone());
            }
            None => {
                self.doc.active_modes.remove(collection);
            }
        }
        let after = self.doc.active_modes.clone();
        if before == after {
            return Ok(());
        }
        self.changes
            .push(Change::ActiveModesChanged { before, after });
        Ok(())
    }

    fn validate_alias_target(
        &self,
        id: &VariableId,
        variable: &Variable,
        alias: &VariableAlias,
    ) -> Result<(), DocumentError> {
        if alias.variable_id == *id {
            return Err(DocumentError::VariableAliasCycle {
                variable: id.clone(),
            });
        }
        let target = self
            .doc
            .variables
            .get(&alias.variable_id)
            .ok_or_else(|| DocumentError::VariableNotFound(alias.variable_id.clone()))?;
        if target.variable_type != variable.variable_type {
            return Err(DocumentError::InvalidValue {
                field: "variable_value",
                reason: format!(
                    "alias target {} has type {:?}, expected {:?}",
                    target.id, target.variable_type, variable.variable_type
                ),
            });
        }
        if self.alias_reaches(&alias.variable_id, id, &mut BTreeSet::new()) {
            return Err(DocumentError::VariableAliasCycle {
                variable: id.clone(),
            });
        }
        Ok(())
    }

    fn alias_reaches(
        &self,
        from: &VariableId,
        target: &VariableId,
        visited: &mut BTreeSet<VariableId>,
    ) -> bool {
        if !visited.insert(from.clone()) {
            return false;
        }
        let Some(variable) = self.doc.variables.get(from) else {
            return false;
        };
        for value in variable.values_by_mode.values() {
            if let VariableValue::Alias(alias) = value {
                if alias.variable_id == *target {
                    return true;
                }
                if self.alias_reaches(&alias.variable_id, target, visited) {
                    return true;
                }
            }
        }
        false
    }

    fn remove_variable_bindings(&mut self, variable: &VariableId) -> Result<(), DocumentError> {
        let mut affected = Vec::new();
        for node in self.doc.nodes() {
            if node.bound_variables.values().any(|bound| bound == variable) {
                affected.push(node.id);
            }
        }
        for node_id in affected {
            let before = self
                .doc
                .get(node_id)
                .ok_or(DocumentError::NodeNotFound(node_id))?
                .bound_variables
                .clone();
            let after = {
                let node = self.doc.node_mut(node_id)?;
                node.bound_variables.retain(|_, bound| bound != variable);
                node.bound_variables.clone()
            };
            self.record_raw_field(
                node_id,
                NodeField::BoundVariables(before),
                NodeField::BoundVariables(after),
            )?;
        }
        Ok(())
    }
}

impl Document {
    /// Normalizes generated identifier counters after restoring a snapshot.
    pub(crate) fn normalize_variable_counters(&mut self) {
        fn max_suffix<'a>(keys: impl Iterator<Item = &'a str>) -> u64 {
            keys.filter_map(|key| key.get(1..).and_then(|rest| rest.parse::<u64>().ok()))
                .map(|value| value.saturating_add(1))
                .max()
                .unwrap_or(1)
        }
        self.next_collection_id = self.next_collection_id.max(max_suffix(
            self.variable_collections
                .keys()
                .map(VariableCollectionId::as_str),
        ));
        self.next_variable_id = self
            .next_variable_id
            .max(max_suffix(self.variables.keys().map(VariableId::as_str)));
        self.next_mode_id = self.next_mode_id.max(max_suffix(
            self.variable_collections
                .values()
                .flat_map(|collection| collection.modes.iter())
                .map(|mode| mode.id.as_str()),
        ));
        if self.next_collection_id == 0 {
            self.next_collection_id = 1;
        }
        if self.next_variable_id == 0 {
            self.next_variable_id = 1;
        }
        if self.next_mode_id == 0 {
            self.next_mode_id = 1;
        }
    }

    /// Creates a variable collection and commits the transaction.
    pub fn create_variable_collection(
        &mut self,
        name: impl Into<SmolStr>,
    ) -> Result<(VariableCollectionId, ChangeSet), DocumentError> {
        let mut tx = self.transaction();
        let id = tx.create_variable_collection(name)?;
        let changes = tx.commit()?;
        Ok((id, changes))
    }

    /// Renames a variable collection and commits the transaction.
    pub fn rename_variable_collection(
        &mut self,
        id: &VariableCollectionId,
        name: impl Into<SmolStr>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.rename_variable_collection(id, name)?;
        tx.commit()
    }

    /// Deletes a variable collection and commits the transaction.
    pub fn delete_variable_collection(
        &mut self,
        id: &VariableCollectionId,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.delete_variable_collection(id)?;
        tx.commit()
    }

    /// Adds a mode to a collection and commits the transaction.
    pub fn add_variable_mode(
        &mut self,
        id: &VariableCollectionId,
        name: impl Into<SmolStr>,
    ) -> Result<(ModeId, ChangeSet), DocumentError> {
        let mut tx = self.transaction();
        let mode = tx.add_variable_mode(id, name)?;
        let changes = tx.commit()?;
        Ok((mode, changes))
    }

    /// Renames a collection mode and commits the transaction.
    pub fn rename_variable_mode(
        &mut self,
        id: &VariableCollectionId,
        mode: &ModeId,
        name: impl Into<SmolStr>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.rename_variable_mode(id, mode, name)?;
        tx.commit()
    }

    /// Removes a non-default collection mode and commits the transaction.
    pub fn remove_variable_mode(
        &mut self,
        id: &VariableCollectionId,
        mode: &ModeId,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.remove_variable_mode(id, mode)?;
        tx.commit()
    }

    /// Sets a collection's default mode and commits the transaction.
    pub fn set_default_variable_mode(
        &mut self,
        id: &VariableCollectionId,
        mode: &ModeId,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_default_variable_mode(id, mode)?;
        tx.commit()
    }

    /// Creates a variable and commits the transaction.
    pub fn create_variable(
        &mut self,
        collection_id: &VariableCollectionId,
        name: impl Into<SmolStr>,
        variable_type: VariableType,
    ) -> Result<(VariableId, ChangeSet), DocumentError> {
        let mut tx = self.transaction();
        let id = tx.create_variable(collection_id, name, variable_type)?;
        let changes = tx.commit()?;
        Ok((id, changes))
    }

    /// Deletes a variable and commits the transaction.
    pub fn delete_variable(&mut self, id: &VariableId) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.delete_variable(id)?;
        tx.commit()
    }

    /// Renames a variable and commits the transaction.
    pub fn rename_variable(
        &mut self,
        id: &VariableId,
        name: impl Into<SmolStr>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.rename_variable(id, name)?;
        tx.commit()
    }

    /// Sets a variable description and commits the transaction.
    pub fn set_variable_description(
        &mut self,
        id: &VariableId,
        description: impl Into<SmolStr>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_variable_description(id, description)?;
        tx.commit()
    }

    /// Converts one node into a component and commits the transaction.
    pub fn mark_as_component(&mut self, id: NodeId) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.mark_as_component(id)?;
        tx.commit()
    }

    /// Sets a variable value for one mode and commits the transaction.
    pub fn set_variable_value(
        &mut self,
        id: &VariableId,
        mode: &ModeId,
        value: VariableValue,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_variable_value(id, mode, value)?;
        tx.commit()
    }

    /// Sets a variable value to an alias and commits the transaction.
    pub fn set_variable_alias(
        &mut self,
        id: &VariableId,
        mode: &ModeId,
        target: &VariableId,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_variable_alias(id, mode, target)?;
        tx.commit()
    }

    /// Binds a node property to a variable and commits the transaction.
    pub fn bind_variable(
        &mut self,
        node: NodeId,
        key: impl Into<SmolStr>,
        variable: &VariableId,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.bind_variable(node, key, variable)?;
        tx.commit()
    }

    /// Removes a node property binding and commits the transaction.
    pub fn unbind_variable(&mut self, node: NodeId, key: &str) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.unbind_variable(node, key)?;
        tx.commit()
    }

    /// Sets a node's mode for a collection and commits the transaction.
    pub fn set_node_variable_mode(
        &mut self,
        node: NodeId,
        collection: &VariableCollectionId,
        mode: Option<&ModeId>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_node_variable_mode(node, collection, mode)?;
        tx.commit()
    }

    /// Sets the document-level active mode for a collection and commits the transaction.
    pub fn set_active_variable_mode(
        &mut self,
        collection: &VariableCollectionId,
        mode: Option<&ModeId>,
    ) -> Result<ChangeSet, DocumentError> {
        let mut tx = self.transaction();
        tx.set_active_variable_mode(collection, mode)?;
        tx.commit()
    }
}
