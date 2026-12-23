//! Implementation of the `variables` command.

use std::collections::BTreeMap;
use std::io::Write;

use open_pencil_graph::{Document, Variable, VariableCollection, VariableType, VariableValue};
use open_pencil_tools::format_color;
use serde::Serialize;

use crate::cli::VariablesArgs;
use crate::commands::{print_json, read_document_input_strict};
use crate::error::CliError;

#[derive(Debug, Serialize)]
struct ModeEntry {
    id: String,
    name: String,
}

#[derive(Debug, Serialize)]
struct CollectionEntry {
    id: String,
    name: String,
    default_mode: String,
    modes: Vec<ModeEntry>,
    remote: bool,
    hidden: bool,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ValueEntry {
    Color { value: String },
    Float { value: f32 },
    String { value: String },
    Boolean { value: bool },
    Alias { variable_id: String },
}

#[derive(Debug, Serialize)]
struct VariableEntry {
    id: String,
    collection_id: String,
    name: String,
    #[serde(rename = "type")]
    variable_type: &'static str,
    description: String,
    hidden: bool,
    remote: bool,
    values_by_mode: BTreeMap<String, ValueEntry>,
}

#[derive(Debug, Serialize)]
struct VariablesPayload {
    collections: Vec<CollectionEntry>,
    variables: Vec<VariableEntry>,
    active_modes: BTreeMap<String, String>,
}

fn variable_type_name(variable_type: VariableType) -> &'static str {
    match variable_type {
        VariableType::Color => "color",
        VariableType::Float => "float",
        VariableType::String => "string",
        VariableType::Boolean => "boolean",
    }
}

fn value_entry(value: &VariableValue) -> ValueEntry {
    match value {
        VariableValue::Color(color) => ValueEntry::Color {
            value: format_color(*color),
        },
        VariableValue::Float(number) => ValueEntry::Float { value: *number },
        VariableValue::String(text) => ValueEntry::String {
            value: text.to_string(),
        },
        VariableValue::Boolean(flag) => ValueEntry::Boolean { value: *flag },
        VariableValue::Alias(alias) => ValueEntry::Alias {
            variable_id: alias.variable_id.as_str().to_owned(),
        },
    }
}

fn collection_entry(collection: &VariableCollection) -> CollectionEntry {
    CollectionEntry {
        id: collection.id.as_str().to_owned(),
        name: collection.name.to_string(),
        default_mode: collection.default_mode.as_str().to_owned(),
        modes: collection
            .modes
            .iter()
            .map(|mode| ModeEntry {
                id: mode.id.as_str().to_owned(),
                name: mode.name.to_string(),
            })
            .collect(),
        remote: collection.remote,
        hidden: collection.hidden,
    }
}

fn variable_entry(variable: &Variable) -> VariableEntry {
    VariableEntry {
        id: variable.id.as_str().to_owned(),
        collection_id: variable.collection_id.as_str().to_owned(),
        name: variable.name.to_string(),
        variable_type: variable_type_name(variable.variable_type),
        description: variable.description.to_string(),
        hidden: variable.hidden,
        remote: variable.remote,
        values_by_mode: variable
            .values_by_mode
            .iter()
            .map(|(mode, value)| (mode.as_str().to_owned(), value_entry(value)))
            .collect(),
    }
}

fn format_value(value: &ValueEntry) -> String {
    match value {
        ValueEntry::Color { value } => format!("color {value}"),
        ValueEntry::Float { value } => format!("float {value}"),
        ValueEntry::String { value } => format!("string {value:?}"),
        ValueEntry::Boolean { value } => format!("boolean {value}"),
        ValueEntry::Alias { variable_id } => format!("alias -> {variable_id}"),
    }
}

fn build_payload(document: &Document) -> VariablesPayload {
    VariablesPayload {
        collections: document
            .variable_collections()
            .values()
            .map(collection_entry)
            .collect(),
        variables: document.variables().values().map(variable_entry).collect(),
        active_modes: document
            .active_variable_modes()
            .iter()
            .map(|(collection, mode)| (collection.as_str().to_owned(), mode.as_str().to_owned()))
            .collect(),
    }
}

/// Runs `variables`.
pub fn variables(args: &VariablesArgs) -> Result<(), CliError> {
    let document = read_document_input_strict(&args.input)?;
    let payload = build_payload(&document);
    if args.json {
        return print_json(&payload);
    }
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    writeln!(out, "Collections:").map_err(|error| CliError::io("write stdout", &error))?;
    if payload.collections.is_empty() {
        writeln!(out, "  (none)").map_err(|error| CliError::io("write stdout", &error))?;
    } else {
        for collection in &payload.collections {
            let modes = collection
                .modes
                .iter()
                .map(|mode| format!("{}={}", mode.id, mode.name))
                .collect::<Vec<_>>()
                .join(",");
            writeln!(
                out,
                "  {}\t{}\tdefault={}\tmodes={}",
                collection.id, collection.name, collection.default_mode, modes
            )
            .map_err(|error| CliError::io("write stdout", &error))?;
        }
    }
    writeln!(out, "Variables:").map_err(|error| CliError::io("write stdout", &error))?;
    if payload.variables.is_empty() {
        writeln!(out, "  (none)").map_err(|error| CliError::io("write stdout", &error))?;
    } else {
        for variable in &payload.variables {
            writeln!(
                out,
                "  {}\t{}\t{}\t{}\t{}",
                variable.id,
                variable.collection_id,
                variable.variable_type,
                variable.name,
                variable.description
            )
            .map_err(|error| CliError::io("write stdout", &error))?;
            for (mode, value) in &variable.values_by_mode {
                writeln!(out, "    {mode}: {}", format_value(value))
                    .map_err(|error| CliError::io("write stdout", &error))?;
            }
        }
    }
    writeln!(out, "Active modes:").map_err(|error| CliError::io("write stdout", &error))?;
    if payload.active_modes.is_empty() {
        writeln!(out, "  (none)").map_err(|error| CliError::io("write stdout", &error))?;
    } else {
        for (collection, mode) in &payload.active_modes {
            writeln!(out, "  {collection}: {mode}")
                .map_err(|error| CliError::io("write stdout", &error))?;
        }
    }
    Ok(())
}
