//! Implementation of the `lint` command.

use std::collections::{HashMap, HashSet};
use std::io::Write;

use open_pencil_graph::{Document, Node, NodeId, NodeKind};
use serde::Serialize;

use crate::cli::LintArgs;
use crate::commands::{
    node_kind_name, print_json, read_document_input_strict, resolve_page_filter, scope_node_ids,
};
use crate::error::CliError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Severity {
    Error,
    Warning,
}

impl Severity {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

#[derive(Debug, Serialize)]
struct LintIssue {
    code: &'static str,
    severity: Severity,
    node_id: String,
    path: String,
    message: String,
}

#[derive(Debug, Serialize)]
struct LintPayload {
    document: String,
    issues: Vec<LintIssue>,
    issue_count: usize,
    total: usize,
    truncated: bool,
}

fn node_path(document: &Document, id: NodeId) -> String {
    let mut parts = Vec::new();
    let mut current = Some(id);
    let mut steps = 0usize;
    let limit = document.node_count().saturating_add(1);
    while let Some(node_id) = current {
        let Some(node) = document.get(node_id) else {
            break;
        };
        let label = if node.name.trim().is_empty() {
            format!("(unnamed {})", node_kind_name(node.kind))
        } else {
            node.name.to_string()
        };
        parts.push(label);
        if document.is_page(node_id) {
            break;
        }
        current = node.parent;
        steps = steps.saturating_add(1);
        if steps > limit {
            break;
        }
    }
    parts.reverse();
    parts.join("/")
}

fn mark_duplicate_siblings(document: &Document, parent: NodeId, duplicates: &mut HashSet<NodeId>) {
    let Some(node) = document.get(parent) else {
        return;
    };
    mark_duplicate_group(document, &node.children, duplicates);
}

fn mark_duplicate_group(document: &Document, ids: &[NodeId], duplicates: &mut HashSet<NodeId>) {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for id in ids {
        let Some(node) = document.get(*id) else {
            continue;
        };
        if !node.name.trim().is_empty() {
            *counts.entry(node.name.as_str()).or_insert(0) += 1;
        }
    }
    for id in ids {
        let Some(node) = document.get(*id) else {
            continue;
        };
        if counts.get(node.name.as_str()).copied().unwrap_or(0) > 1 {
            duplicates.insert(*id);
        }
    }
}

fn duplicate_sibling_ids(
    document: &Document,
    scope: &[NodeId],
    page: Option<NodeId>,
) -> HashSet<NodeId> {
    let mut duplicates = HashSet::new();
    if page.is_none() {
        mark_duplicate_group(document, document.pages(), &mut duplicates);
    }
    for id in scope {
        mark_duplicate_siblings(document, *id, &mut duplicates);
    }
    duplicates
}

fn push_issue(
    issues: &mut Vec<LintIssue>,
    document: &Document,
    node: &Node,
    code: &'static str,
    severity: Severity,
    message: String,
) {
    issues.push(LintIssue {
        code,
        severity,
        node_id: node.id.to_string(),
        path: node_path(document, node.id),
        message,
    });
}

fn check_node(
    document: &Document,
    node: &Node,
    duplicates: &HashSet<NodeId>,
    issues: &mut Vec<LintIssue>,
) {
    if document.is_page(node.id) {
        return;
    }
    if node.name.trim().is_empty() {
        push_issue(
            issues,
            document,
            node,
            "empty_name",
            Severity::Warning,
            String::from("layer name is empty"),
        );
    }
    if node.kind.supports_text() {
        let empty_text = node
            .text
            .as_deref()
            .is_none_or(|text| text.content.trim().is_empty());
        if empty_text {
            push_issue(
                issues,
                document,
                node,
                "empty_text",
                Severity::Warning,
                String::from("text layer has empty content"),
            );
        }
        if let Some(text) = node.text.as_deref()
            && (!text.font_size.is_finite() || text.font_size <= 0.0)
        {
            push_issue(
                issues,
                document,
                node,
                "zero_font_size",
                Severity::Error,
                format!("text layer has invalid font size {}", text.font_size),
            );
        }
    }
    let width = node.transform.width;
    let height = node.transform.height;
    if !width.is_finite() || !height.is_finite() || width < 0.0 || height < 0.0 {
        push_issue(
            issues,
            document,
            node,
            "invalid_size",
            Severity::Error,
            format!("layer has invalid size {width}x{height}"),
        );
    } else {
        let zero_size = match node.kind {
            NodeKind::Line | NodeKind::Connector => width == 0.0 && height == 0.0,
            _ => width == 0.0 || height == 0.0,
        };
        if zero_size {
            push_issue(
                issues,
                document,
                node,
                "zero_size",
                Severity::Warning,
                format!("layer has zero size {width}x{height}"),
            );
        }
    }
    if duplicates.contains(&node.id) {
        push_issue(
            issues,
            document,
            node,
            "duplicate_name",
            Severity::Warning,
            format!("duplicate sibling layer name '{}'", node.name),
        );
    }
}

fn build_payload(document: &Document, page: Option<NodeId>) -> LintPayload {
    let scope = scope_node_ids(document, page);
    let duplicates = duplicate_sibling_ids(document, &scope, page);
    let mut issues = Vec::new();
    for id in &scope {
        if let Some(node) = document.get(*id) {
            check_node(document, node, &duplicates, &mut issues);
        }
    }
    let total = issues.len();
    LintPayload {
        document: document.name().to_owned(),
        issues,
        issue_count: total,
        total,
        truncated: false,
    }
}

/// Runs `lint`.
pub fn lint(args: &LintArgs) -> Result<(), CliError> {
    let document = read_document_input_strict(&args.input)?;
    let page = resolve_page_filter(&document, args.page.as_deref())?;
    let mut payload = build_payload(&document, page);
    if let Some(limit) = args.limit {
        if payload.issues.len() > limit {
            payload.issues.truncate(limit);
            payload.truncated = true;
        }
        payload.issue_count = payload.issues.len();
    }
    if args.json {
        return print_json(&payload);
    }
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    if payload.issues.is_empty() {
        return writeln!(out, "No issues found.")
            .map_err(|error| CliError::io("write stdout", &error));
    }
    for issue in &payload.issues {
        writeln!(
            out,
            "{}\t{}\t{}\t{}\t{}",
            issue.severity.as_str(),
            issue.code,
            issue.node_id,
            issue.path,
            issue.message
        )
        .map_err(|error| CliError::io("write stdout", &error))?;
    }
    Ok(())
}
