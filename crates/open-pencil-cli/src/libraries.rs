//! Implementation of the `libraries` command.

use std::collections::BTreeSet;
use std::io::Write;

use open_pencil_graph::{DataValue, Document, Node, NodeId, NodeKind};
use serde::Serialize;

use crate::cli::LibrariesArgs;
use crate::commands::{print_json, read_document_input_strict};
use crate::error::CliError;

const PLUGIN_KEY_SEPARATOR: char = '\u{001f}';

#[derive(Debug, Serialize)]
struct ComponentEntry {
    id: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    component_set: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    component_set_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_id: Option<String>,
}

#[derive(Debug, Serialize)]
struct ComponentSetEntry {
    id: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_id: Option<String>,
}

#[derive(Debug, Serialize)]
struct InstanceEntry {
    id: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    component_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    component_set: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    component_set_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    external: bool,
}

#[derive(Debug, Serialize)]
struct PublishedComponents {
    components: Vec<ComponentEntry>,
    component_sets: Vec<ComponentSetEntry>,
    instances: Vec<InstanceEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
struct LibraryUse {
    node_id: String,
    node_name: String,
    source: &'static str,
    path: String,
    value: String,
}

#[derive(Debug, Serialize)]
struct LibrariesPayload {
    file: String,
    document: String,
    publishes: PublishedComponents,
    uses: Vec<LibraryUse>,
    limitations: Vec<String>,
}

fn is_library_key(key: &str) -> bool {
    key.to_ascii_lowercase().contains("library")
}

fn is_key_field(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "key" | "componentkey" | "component_key" | "librarykey" | "library_key"
    )
}

fn display_plugin_key(key: &str) -> String {
    match key.split_once(PLUGIN_KEY_SEPARATOR) {
        Some((plugin, entry)) if !plugin.is_empty() => format!("{plugin}.{entry}"),
        Some((_, entry)) => entry.to_owned(),
        None => key.to_owned(),
    }
}

fn find_key_in_value(value: &DataValue) -> Option<String> {
    match value {
        DataValue::Object(map) => {
            for (key, nested) in map {
                if is_key_field(key)
                    && let DataValue::String(text) = nested
                    && !text.is_empty()
                {
                    return Some(text.to_string());
                }
            }
            map.values().find_map(find_key_in_value)
        }
        DataValue::Array(items) => items.iter().find_map(find_key_in_value),
        DataValue::Null | DataValue::Bool(_) | DataValue::Number(_) | DataValue::String(_) => None,
    }
}

fn node_key(node: &Node) -> Option<String> {
    if let Some(source) = node.source.as_deref()
        && let Some(raw) = source.raw.as_deref()
        && let Some(key) = find_key_in_value(raw)
    {
        return Some(key);
    }
    for (key, value) in &node.plugin_data {
        let tail = key
            .split_once(PLUGIN_KEY_SEPARATOR)
            .map_or(key.as_str(), |(_, entry)| entry);
        if is_key_field(tail)
            && let DataValue::String(text) = value
            && !text.is_empty()
        {
            return Some(text.to_string());
        }
    }
    None
}

fn insert_use(
    node: &Node,
    source: &'static str,
    path: &str,
    value: &str,
    uses: &mut BTreeSet<LibraryUse>,
) {
    uses.insert(LibraryUse {
        node_id: node.id.to_string(),
        node_name: node.name.to_string(),
        source,
        path: path.to_owned(),
        value: value.to_owned(),
    });
}

fn collect_library_leaf(
    node: &Node,
    source: &'static str,
    path: &str,
    value: &DataValue,
    uses: &mut BTreeSet<LibraryUse>,
) {
    match value {
        DataValue::String(text) if !text.is_empty() => {
            insert_use(node, source, path, text, uses);
        }
        DataValue::Bool(flag) => {
            insert_use(
                node,
                source,
                path,
                if *flag { "true" } else { "false" },
                uses,
            );
        }
        DataValue::Number(number) => {
            insert_use(node, source, path, &number.to_string(), uses);
        }
        DataValue::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                let child_path = format!("{path}[{index}]");
                collect_library_leaf(node, source, &child_path, item, uses);
            }
        }
        DataValue::Object(map) => {
            for (key, nested) in map {
                let child_path = format!("{path}.{key}");
                collect_library_leaf(node, source, &child_path, nested, uses);
            }
        }
        DataValue::Null | DataValue::String(_) => {}
    }
}

fn collect_library_data(
    node: &Node,
    source: &'static str,
    path: &str,
    value: &DataValue,
    uses: &mut BTreeSet<LibraryUse>,
) {
    match value {
        DataValue::Object(map) => {
            for (key, nested) in map {
                let child_path = format!("{path}.{key}");
                if is_library_key(key) {
                    collect_library_leaf(node, source, &child_path, nested, uses);
                } else if matches!(nested, DataValue::Object(_) | DataValue::Array(_)) {
                    collect_library_data(node, source, &child_path, nested, uses);
                }
            }
        }
        DataValue::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                let child_path = format!("{path}[{index}]");
                collect_library_data(node, source, &child_path, item, uses);
            }
        }
        DataValue::Null | DataValue::Bool(_) | DataValue::Number(_) | DataValue::String(_) => {}
    }
}

fn collect_uses(document: &Document) -> Vec<LibraryUse> {
    let mut uses = BTreeSet::new();
    for node in document.nodes() {
        if document.is_page(node.id) {
            continue;
        }
        for (key, value) in &node.plugin_data {
            if is_library_key(key) {
                let path = format!("plugin_data.{}", display_plugin_key(key));
                collect_library_leaf(node, "plugin_data", &path, value, &mut uses);
            }
        }
        if let Some(source) = node.source.as_deref()
            && let Some(raw) = source.raw.as_deref()
        {
            collect_library_data(node, "source_raw", "source.raw", raw, &mut uses);
        }
        if node.kind == NodeKind::Instance {
            let resolved = node
                .component_id
                .and_then(|id| document.get(id))
                .is_some_and(|component| component.kind == NodeKind::Component);
            if !resolved {
                let value = node
                    .component_id
                    .map_or_else(|| String::from("unresolved"), |id| id.to_string());
                insert_use(node, "instance", "component_id", &value, &mut uses);
            }
        }
    }
    uses.into_iter().collect()
}

fn component_set_fields(
    document: &Document,
    node: &Node,
    set_id: Option<NodeId>,
) -> (Option<String>, Option<String>) {
    let resolved = set_id.or(node.component_set_id).filter(|id| {
        document
            .get(*id)
            .is_some_and(|set| set.kind == NodeKind::ComponentSet)
    });
    match resolved {
        Some(id) => {
            let name = document.get(id).map(|set| set.name.to_string());
            (Some(id.to_string()), name)
        }
        None => (None, None),
    }
}

fn build_publishes(document: &Document) -> PublishedComponents {
    let mut components = Vec::new();
    let mut component_sets = Vec::new();
    let mut instances = Vec::new();
    for node in document.nodes() {
        if document.is_page(node.id) {
            continue;
        }
        let source_id = node
            .source
            .as_deref()
            .and_then(|source| source.external_id.as_deref())
            .map(str::to_owned);
        match node.kind {
            NodeKind::Component => {
                let (component_set, component_set_name) =
                    component_set_fields(document, node, None);
                components.push(ComponentEntry {
                    id: node.id.to_string(),
                    name: node.name.to_string(),
                    component_set,
                    component_set_name,
                    key: node_key(node),
                    source_id,
                });
            }
            NodeKind::ComponentSet => {
                component_sets.push(ComponentSetEntry {
                    id: node.id.to_string(),
                    name: node.name.to_string(),
                    key: node_key(node),
                    source_id,
                });
            }
            NodeKind::Instance => {
                let target = node
                    .component_id
                    .and_then(|id| document.get(id))
                    .filter(|component| component.kind == NodeKind::Component);
                let (component_set, component_set_name) = component_set_fields(
                    document,
                    node,
                    target.and_then(|component| component.component_set_id),
                );
                let key = target.and_then(node_key).or_else(|| node_key(node));
                instances.push(InstanceEntry {
                    id: node.id.to_string(),
                    name: node.name.to_string(),
                    component_id: target.map(|component| component.id.to_string()),
                    component_set,
                    component_set_name,
                    key,
                    external: target.is_none(),
                });
            }
            _ => {}
        }
    }
    components.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.id.cmp(&right.id))
    });
    component_sets.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.id.cmp(&right.id))
    });
    instances.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.id.cmp(&right.id))
    });
    PublishedComponents {
        components,
        component_sets,
        instances,
    }
}

fn limitations(uses: &[LibraryUse]) -> Vec<String> {
    if uses.is_empty() {
        vec![String::from(
            "No external library references found in node plugin_data, source.raw, or unresolved instances; .fig enabledLibraries bindings are not represented in the Rust document graph yet.",
        )]
    } else {
        vec![String::from(
            "External library references are derived from node plugin_data keys containing \"library\", source.raw library fields, and unresolved instances; full .fig enabledLibraries bindings are not represented in the Rust document graph yet.",
        )]
    }
}

/// Runs `libraries`.
pub fn libraries(args: &LibrariesArgs) -> Result<(), CliError> {
    let document = read_document_input_strict(&args.input)?;
    let publishes = build_publishes(&document);
    let uses = collect_uses(&document);
    let payload = LibrariesPayload {
        file: args.input.clone(),
        document: document.name().to_owned(),
        publishes,
        limitations: limitations(&uses),
        uses,
    };
    if args.json {
        return print_json(&payload);
    }
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    writeln!(out, "File: {}", payload.file)
        .map_err(|error| CliError::io("write stdout", &error))?;
    writeln!(out, "Document: {}", payload.document)
        .map_err(|error| CliError::io("write stdout", &error))?;
    writeln!(out, "Publishes:").map_err(|error| CliError::io("write stdout", &error))?;
    writeln!(out, "  components: {}", payload.publishes.components.len())
        .map_err(|error| CliError::io("write stdout", &error))?;
    for component in &payload.publishes.components {
        let mut line = format!("    {} [{}]", component.name, component.id);
        if let Some(set_name) = &component.component_set_name {
            line.push_str(&format!(" set={set_name}"));
        } else if let Some(set_id) = &component.component_set {
            line.push_str(&format!(" set={set_id}"));
        }
        if let Some(key) = &component.key {
            line.push_str(&format!(" key={key}"));
        }
        writeln!(out, "{line}").map_err(|error| CliError::io("write stdout", &error))?;
    }
    writeln!(
        out,
        "  component_sets: {}",
        payload.publishes.component_sets.len()
    )
    .map_err(|error| CliError::io("write stdout", &error))?;
    for set in &payload.publishes.component_sets {
        let mut line = format!("    {} [{}]", set.name, set.id);
        if let Some(key) = &set.key {
            line.push_str(&format!(" key={key}"));
        }
        writeln!(out, "{line}").map_err(|error| CliError::io("write stdout", &error))?;
    }
    writeln!(out, "  instances: {}", payload.publishes.instances.len())
        .map_err(|error| CliError::io("write stdout", &error))?;
    for instance in &payload.publishes.instances {
        let mut line = format!("    {} [{}]", instance.name, instance.id);
        if instance.external {
            line.push_str(" external");
        } else if let Some(component_id) = &instance.component_id {
            line.push_str(&format!(" component={component_id}"));
        }
        if let Some(key) = &instance.key {
            line.push_str(&format!(" key={key}"));
        }
        writeln!(out, "{line}").map_err(|error| CliError::io("write stdout", &error))?;
    }
    writeln!(out, "Uses:").map_err(|error| CliError::io("write stdout", &error))?;
    if payload.uses.is_empty() {
        writeln!(out, "  (none)").map_err(|error| CliError::io("write stdout", &error))?;
    } else {
        for library_use in &payload.uses {
            writeln!(
                out,
                "  {} [{}] {} = {}",
                library_use.node_name, library_use.node_id, library_use.path, library_use.value
            )
            .map_err(|error| CliError::io("write stdout", &error))?;
        }
    }
    writeln!(out, "Limitations:").map_err(|error| CliError::io("write stdout", &error))?;
    for limitation in &payload.limitations {
        writeln!(out, "  {limitation}").map_err(|error| CliError::io("write stdout", &error))?;
    }
    Ok(())
}
