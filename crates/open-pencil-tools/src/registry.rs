//! Tool metadata, registry, schema generation, and execution.

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::{ToolContext, ToolError};

/// Whether a tool may modify document or editor state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolAccess {
    /// The tool only reads state.
    ReadOnly,
    /// The tool can modify document or editor state.
    Mutating,
}

impl ToolAccess {
    /// Short label for CLI output.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::Mutating => "mutating",
        }
    }
}

/// Filesystem access a tool needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileAccess {
    /// No filesystem access.
    None,
    /// Reads files allowed by the path policy.
    Read,
    /// Writes files allowed by the path policy.
    Write,
}

impl FileAccess {
    /// Short label for CLI output.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

/// Functional group of a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolCategory {
    /// Version, server, and tool-list information.
    Meta,
    /// Document and page queries.
    Document,
    /// Node queries and searches.
    Node,
    /// Selection state.
    Selection,
    /// Auto layout.
    Layout,
    /// Raster rendering and PNG export.
    Render,
    /// Document archive import and export.
    File,
    /// Editing history.
    Edit,
}

impl ToolCategory {
    /// Short label for CLI output.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Meta => "meta",
            Self::Document => "document",
            Self::Node => "node",
            Self::Selection => "selection",
            Self::Layout => "layout",
            Self::Render => "render",
            Self::File => "file",
            Self::Edit => "edit",
        }
    }
}

/// Security and capability policy of a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolPolicy {
    /// Whether the tool mutates editor state or documents.
    pub access: ToolAccess,
    /// Filesystem access required by the tool.
    pub file_access: FileAccess,
    /// Whether the tool may access the network. Built-in tools never do.
    pub network: bool,
}

impl ToolPolicy {
    /// Creates a policy for a read-only tool without filesystem or network access.
    #[must_use]
    pub const fn read_only() -> Self {
        Self {
            access: ToolAccess::ReadOnly,
            file_access: FileAccess::None,
            network: false,
        }
    }

    /// Creates a policy for a mutating tool without filesystem or network access.
    #[must_use]
    pub const fn mutating() -> Self {
        Self {
            access: ToolAccess::Mutating,
            file_access: FileAccess::None,
            network: false,
        }
    }

    /// Sets filesystem access.
    #[must_use]
    pub const fn with_file_access(mut self, file_access: FileAccess) -> Self {
        self.file_access = file_access;
        self
    }

    /// Whether the tool is read-only.
    #[must_use]
    pub const fn is_read_only(self) -> bool {
        matches!(self.access, ToolAccess::ReadOnly)
    }
}

/// JSON-schema description of one registered tool.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolInfo {
    /// Unique tool name.
    pub name: &'static str,
    /// Description shown to clients.
    pub description: &'static str,
    /// Functional category.
    pub category: ToolCategory,
    /// Security and capability policy.
    pub policy: ToolPolicy,
    /// JSON Schema for the arguments object.
    pub input_schema: Value,
    /// JSON Schema for the result object.
    pub output_schema: Value,
}

/// Handler function executed for one tool call.
pub type ToolHandler = fn(&mut ToolContext, &Value) -> Result<Value, ToolError>;

/// One registered tool.
#[derive(Clone)]
pub struct ToolDef {
    /// Tool metadata.
    pub info: ToolInfo,
    /// Execution handler.
    pub handler: ToolHandler,
}

/// Ordered registry of built-in tools.
#[derive(Clone)]
pub struct ToolRegistry {
    defs: Vec<ToolDef>,
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::builtin()
    }
}

impl ToolRegistry {
    /// Creates a registry with all built-in headless tools.
    #[must_use]
    pub fn builtin() -> Self {
        let mut registry = Self::empty();
        crate::tools::register_all(&mut registry);
        registry
    }

    /// Creates an empty registry.
    #[must_use]
    pub const fn empty() -> Self {
        Self { defs: Vec::new() }
    }

    /// Registers a tool, returning `false` when its name is already present.
    pub fn register(&mut self, def: ToolDef) -> bool {
        if self
            .defs
            .iter()
            .any(|existing| existing.info.name == def.info.name)
        {
            return false;
        }
        self.defs.push(def);
        true
    }

    /// Looks up a tool by name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&ToolDef> {
        self.defs.iter().find(|def| def.info.name == name)
    }

    /// Returns all registered tools in registration order.
    #[must_use]
    pub fn tools(&self) -> &[ToolDef] {
        &self.defs
    }

    /// Returns the metadata of all registered tools.
    #[must_use]
    pub fn definitions(&self) -> Vec<ToolInfo> {
        self.defs.iter().map(|def| def.info.clone()).collect()
    }

    /// Returns all registered tool names.
    #[must_use]
    pub fn names(&self) -> Vec<&'static str> {
        self.defs.iter().map(|def| def.info.name).collect()
    }

    /// Number of registered tools.
    #[must_use]
    pub fn len(&self) -> usize {
        self.defs.len()
    }

    /// Whether the registry contains no tools.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    /// Validates and executes a tool call.
    pub fn execute(
        &self,
        context: &mut ToolContext,
        name: &str,
        arguments: Value,
    ) -> Result<Value, ToolError> {
        let def = self
            .get(name)
            .ok_or_else(|| ToolError::UnknownTool(name.to_owned()))?;
        let arguments = match arguments {
            Value::Null => Value::Object(Map::new()),
            Value::Object(map) => Value::Object(map),
            _ => {
                return Err(ToolError::InvalidArguments {
                    tool: name.to_owned(),
                    message: "arguments must be an object".to_owned(),
                });
            }
        };
        (def.handler)(context, &arguments)
    }
}

/// Parses typed arguments from a JSON object, rejecting unknown fields.
pub(crate) fn parse_args<T: DeserializeOwned>(
    tool: &str,
    arguments: &Value,
) -> Result<T, ToolError> {
    let result = if arguments.is_null() {
        let empty = Value::Object(Map::new());
        T::deserialize(&empty)
    } else {
        T::deserialize(arguments)
    };
    result.map_err(|error| ToolError::InvalidArguments {
        tool: tool.to_owned(),
        message: error.to_string(),
    })
}

/// Generates a strict JSON Schema for a typed argument struct.
pub(crate) fn schema_for<T: JsonSchema>() -> Value {
    let schema = schemars::schema_for!(T);
    let mut value =
        serde_json::to_value(schema).unwrap_or_else(|_| serde_json::json!({"type": "object"}));
    if let Some(object) = value.as_object_mut() {
        object.remove("$schema");
        if object.get("type").and_then(Value::as_str) == Some("object") {
            object.insert("additionalProperties".to_owned(), Value::Bool(false));
            if !object.contains_key("properties") {
                object.insert(
                    "properties".to_owned(),
                    Value::Object(serde_json::Map::new()),
                );
            }
        }
    }
    value
}

/// Builds tool metadata with a generated input schema.
pub(crate) fn make_info<Args: JsonSchema>(
    name: &'static str,
    description: &'static str,
    category: ToolCategory,
    policy: ToolPolicy,
    output_schema: Value,
) -> ToolInfo {
    ToolInfo {
        name,
        description,
        category,
        policy,
        input_schema: schema_for::<Args>(),
        output_schema,
    }
}

/// Builds a JSON schema object with `additionalProperties: false`.
pub(crate) fn output_object(properties: Value, required: &[&str]) -> Value {
    let mut object = Map::new();
    object.insert("type".to_owned(), Value::String("object".to_owned()));
    object.insert("properties".to_owned(), properties);
    object.insert(
        "required".to_owned(),
        Value::Array(
            required
                .iter()
                .map(|name| Value::String((*name).to_owned()))
                .collect(),
        ),
    );
    object.insert("additionalProperties".to_owned(), Value::Bool(false));
    Value::Object(object)
}

impl PartialEq for ToolDef {
    fn eq(&self, other: &Self) -> bool {
        self.info == other.info
    }
}
