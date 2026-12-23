//! Design lint and safe auto-fix tools.

use std::collections::{BTreeMap, HashMap};

use open_pencil_graph::{
    Document, DocumentError, NodeId, NodeKind, Paint, PaintKind, VariableId, VariableType,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::context::BudgetHandle;
use crate::registry::{ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args};
use crate::values::{format_color, format_node_id, parse_node_id, resolve_page_arg};
use crate::{ToolContext, ToolError};

const MAX_LINT_ACTIONS: usize = 5_000;
const MAX_LINT_ROOTS: usize = 1_000;

fn invalid(message: impl Into<String>) -> ToolError {
    ToolError::InvalidInput(message.into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LintRuleArg {
    EmptyName,
    DuplicateName,
    ZeroSize,
    EmptyText,
    TinyText,
    MissingFill,
    TransparentFill,
    UnboundColor,
}

impl LintRuleArg {
    const fn as_str(self) -> &'static str {
        match self {
            Self::EmptyName => "empty_name",
            Self::DuplicateName => "duplicate_name",
            Self::ZeroSize => "zero_size",
            Self::EmptyText => "empty_text",
            Self::TinyText => "tiny_text",
            Self::MissingFill => "missing_fill",
            Self::TransparentFill => "transparent_fill",
            Self::UnboundColor => "unbound_color",
        }
    }
}

#[derive(Debug, Clone)]
enum LintFix {
    Rename,
    RemoveTransparentFills,
    BindVariable {
        key: String,
        variable_id: VariableId,
    },
}

#[derive(Debug, Clone)]
struct LintIssue {
    rule: LintRuleArg,
    severity: &'static str,
    node_id: NodeId,
    node_name: String,
    message: String,
    fixable: bool,
    fix: Option<LintFix>,
}

fn severity_rank(severity: &str) -> u8 {
    match severity {
        "error" => 0,
        "warning" => 1,
        _ => 2,
    }
}

fn fill_is_transparent(paint: &Paint) -> bool {
    !paint.visible
        || paint.opacity <= 0.0
        || matches!(&paint.kind, PaintKind::Solid(color) if color.a <= 0.0)
}

fn resolve_roots(
    context: &ToolContext,
    ids: Option<&Vec<String>>,
) -> Result<Vec<NodeId>, ToolError> {
    match ids {
        Some(raw) => {
            if raw.is_empty() {
                return Err(invalid("ids cannot be empty"));
            }
            if raw.len() > MAX_LINT_ROOTS {
                return Err(ToolError::LimitExceeded(format!(
                    "lint roots exceed the {MAX_LINT_ROOTS}-node limit"
                )));
            }
            raw.iter()
                .map(|raw| parse_node_id(context.document(), raw))
                .collect()
        }
        None => Ok(vec![resolve_page_arg(
            context.document(),
            context.current_page(),
            None,
        )?]),
    }
}

fn collect_scope(
    document: &Document,
    roots: &[NodeId],
    max_nodes: usize,
    budget: &BudgetHandle,
) -> Result<Vec<NodeId>, ToolError> {
    let mut seen = Vec::new();
    for root in roots {
        budget.charge(1)?;
        if !document.contains(*root) {
            return Err(ToolError::NodeNotFound(root.to_string()));
        }
        for id in document.subtree_preorder(*root) {
            budget.charge(1)?;
            if document.is_page(id) || seen.contains(&id) {
                continue;
            }
            if seen.len() >= max_nodes {
                return Err(ToolError::LimitExceeded(format!(
                    "lint scope exceeds the {max_nodes}-node limit"
                )));
            }
            seen.push(id);
        }
    }
    Ok(seen)
}

fn color_variables(document: &Document) -> BTreeMap<String, VariableId> {
    let mut map = BTreeMap::new();
    for variable in document.variables().values() {
        if variable.variable_type != VariableType::Color {
            continue;
        }
        if let Ok(open_pencil_graph::VariableValue::Color(color)) =
            document.resolve_variable_active(variable.id.clone())
        {
            map.entry(format_color(color))
                .or_insert_with(|| variable.id.clone());
        }
    }
    map
}

fn run_lint(
    document: &Document,
    roots: &[NodeId],
    rules: Option<&[LintRuleArg]>,
    max_nodes: usize,
    budget: &BudgetHandle,
) -> Result<Vec<LintIssue>, ToolError> {
    let enabled = |rule: LintRuleArg| rules.is_none_or(|rules| rules.contains(&rule));
    let scope = collect_scope(document, roots, max_nodes, budget)?;
    let scope_set = |id: NodeId| scope.contains(&id);
    let mut issues = Vec::new();
    let color_map = if enabled(LintRuleArg::UnboundColor) {
        color_variables(document)
    } else {
        BTreeMap::new()
    };
    let mut duplicate_groups: HashMap<NodeId, BTreeMap<String, Vec<NodeId>>> = HashMap::new();
    for id in &scope {
        budget.charge(1)?;
        let Some(node) = document.get(*id) else {
            continue;
        };
        if enabled(LintRuleArg::EmptyName) && node.name.trim().is_empty() {
            issues.push(LintIssue {
                rule: LintRuleArg::EmptyName,
                severity: "error",
                node_id: *id,
                node_name: node.name.to_string(),
                message: "node name is empty".to_owned(),
                fixable: true,
                fix: Some(LintFix::Rename),
            });
        }
        if enabled(LintRuleArg::DuplicateName)
            && let Some(parent) = node.parent
        {
            duplicate_groups
                .entry(parent)
                .or_default()
                .entry(node.name.to_string())
                .or_default()
                .push(*id);
        }
        if enabled(LintRuleArg::ZeroSize)
            && node.visible
            && (node.transform.width <= 0.0
                || (!matches!(node.kind, NodeKind::Line | NodeKind::Connector)
                    && node.transform.height <= 0.0))
        {
            issues.push(LintIssue {
                rule: LintRuleArg::ZeroSize,
                severity: "warning",
                node_id: *id,
                node_name: node.name.to_string(),
                message: format!(
                    "visible node has zero or negative size ({} x {})",
                    node.transform.width, node.transform.height
                ),
                fixable: false,
                fix: None,
            });
        }
        if node.kind.supports_text()
            && let Some(payload) = node.text.as_deref()
        {
            if enabled(LintRuleArg::EmptyText) && payload.content.trim().is_empty() {
                issues.push(LintIssue {
                    rule: LintRuleArg::EmptyText,
                    severity: "info",
                    node_id: *id,
                    node_name: node.name.to_string(),
                    message: "text layer has empty content".to_owned(),
                    fixable: false,
                    fix: None,
                });
            }
            if enabled(LintRuleArg::TinyText) && payload.font_size < 10.0 {
                issues.push(LintIssue {
                    rule: LintRuleArg::TinyText,
                    severity: "warning",
                    node_id: *id,
                    node_name: node.name.to_string(),
                    message: format!("text size {} is below the 10px minimum", payload.font_size),
                    fixable: false,
                    fix: None,
                });
            }
        }
        if enabled(LintRuleArg::MissingFill)
            && node.visible
            && matches!(
                node.kind,
                NodeKind::Rectangle
                    | NodeKind::Ellipse
                    | NodeKind::Polygon
                    | NodeKind::Star
                    | NodeKind::Vector
            )
            && node.fills.is_empty()
            && node.strokes.is_empty()
        {
            issues.push(LintIssue {
                rule: LintRuleArg::MissingFill,
                severity: "info",
                node_id: *id,
                node_name: node.name.to_string(),
                message: "shape has neither fills nor strokes".to_owned(),
                fixable: false,
                fix: None,
            });
        }
        if enabled(LintRuleArg::TransparentFill) && node.fills.iter().any(fill_is_transparent) {
            issues.push(LintIssue {
                rule: LintRuleArg::TransparentFill,
                severity: "warning",
                node_id: *id,
                node_name: node.name.to_string(),
                message: "node has hidden or fully transparent fills".to_owned(),
                fixable: true,
                fix: Some(LintFix::RemoveTransparentFills),
            });
        }
        if enabled(LintRuleArg::UnboundColor) {
            for (index, paint) in node.fills.iter().enumerate() {
                if !paint.visible {
                    continue;
                }
                let PaintKind::Solid(color) = &paint.kind else {
                    continue;
                };
                let key = format!("fills.{index}.color");
                if node.bound_variables.contains_key(key.as_str()) {
                    continue;
                }
                let hex = format_color(*color);
                if let Some(variable_id) = color_map.get(&hex) {
                    issues.push(LintIssue {
                        rule: LintRuleArg::UnboundColor,
                        severity: "info",
                        node_id: *id,
                        node_name: node.name.to_string(),
                        message: format!(
                            "fill {index} color {hex} matches variable {} but is not bound",
                            variable_id.as_str()
                        ),
                        fixable: true,
                        fix: Some(LintFix::BindVariable {
                            key,
                            variable_id: variable_id.clone(),
                        }),
                    });
                }
            }
        }
    }
    if enabled(LintRuleArg::DuplicateName) {
        for groups in duplicate_groups.values() {
            for (name, ids) in groups {
                budget.charge(1)?;
                if ids.len() < 2 {
                    continue;
                }
                for id in ids.iter().skip(1) {
                    budget.charge(1)?;
                    if !scope_set(*id) {
                        continue;
                    }
                    let node_name = document
                        .get(*id)
                        .map_or_else(String::new, |node| node.name.to_string());
                    issues.push(LintIssue {
                        rule: LintRuleArg::DuplicateName,
                        severity: "warning",
                        node_id: *id,
                        node_name,
                        message: format!("name duplicates sibling name \"{name}\""),
                        fixable: true,
                        fix: Some(LintFix::Rename),
                    });
                }
            }
        }
    }
    Ok(issues)
}

fn issue_json(issue: &LintIssue) -> Value {
    json!({
        "rule": issue.rule.as_str(),
        "severity": issue.severity,
        "node_id": format_node_id(issue.node_id),
        "node_name": issue.node_name,
        "message": issue.message,
        "fixable": issue.fixable,
    })
}

fn summarize(
    document: &Document,
    roots: &[NodeId],
    rules: Option<&[LintRuleArg]>,
    max_nodes: usize,
    budget: &BudgetHandle,
) -> Result<Value, ToolError> {
    let issues = run_lint(document, roots, rules, max_nodes, budget)?;
    let errors = issues
        .iter()
        .filter(|issue| issue.severity == "error")
        .count();
    let warnings = issues
        .iter()
        .filter(|issue| issue.severity == "warning")
        .count();
    let info = issues
        .iter()
        .filter(|issue| issue.severity == "info")
        .count();
    let fixable = issues.iter().filter(|issue| issue.fixable).count();
    Ok(json!({
        "errors": errors,
        "warnings": warnings,
        "info": info,
        "total": issues.len(),
        "fixable": fixable,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LintArgs {
    pub ids: Option<Vec<String>>,
    pub rules: Option<Vec<LintRuleArg>>,
    pub limit: Option<usize>,
}

#[must_use]
pub fn lint_tool() -> ToolDef {
    ToolDef {
        info: make_info::<LintArgs>(
            "lint",
            "Check the design for naming, sizing, text, paint, and color-binding issues.",
            ToolCategory::Analyze,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "errors": {"type": "integer"},
                    "warnings": {"type": "integer"},
                    "info": {"type": "integer"},
                    "total": {"type": "integer"},
                    "fixable": {"type": "integer"},
                    "count": {"type": "integer"},
                    "truncated": {"type": "boolean"},
                    "issues": {"type": "array", "items": {"type": "object"}}
                }),
                &[
                    "errors",
                    "warnings",
                    "info",
                    "total",
                    "fixable",
                    "count",
                    "truncated",
                    "issues",
                ],
            ),
        ),
        handler: lint,
    }
}

fn lint(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: LintArgs = parse_args("lint", arguments)?;
    let roots = resolve_roots(context, args.ids.as_ref())?;
    let max_nodes = context.limits().max_tree_nodes;
    let max_results = context.limits().max_find_results.max(1);
    let limit = args.limit.unwrap_or(100).clamp(1, max_results);
    let budget = context.budget();
    let mut issues = run_lint(
        context.document(),
        &roots,
        args.rules.as_deref(),
        max_nodes,
        &budget,
    )?;
    issues.sort_by(|a, b| {
        severity_rank(a.severity)
            .cmp(&severity_rank(b.severity))
            .then_with(|| format_node_id(a.node_id).cmp(&format_node_id(b.node_id)))
            .then_with(|| a.rule.as_str().cmp(b.rule.as_str()))
    });
    let errors = issues
        .iter()
        .filter(|issue| issue.severity == "error")
        .count();
    let warnings = issues
        .iter()
        .filter(|issue| issue.severity == "warning")
        .count();
    let info = issues
        .iter()
        .filter(|issue| issue.severity == "info")
        .count();
    let fixable = issues.iter().filter(|issue| issue.fixable).count();
    let total = issues.len();
    let truncated = total > limit;
    let values: Vec<Value> = issues.iter().take(limit).map(issue_json).collect();
    Ok(json!({
        "errors": errors,
        "warnings": warnings,
        "info": info,
        "total": total,
        "fixable": fixable,
        "count": values.len(),
        "truncated": truncated,
        "issues": values,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LintFixArgs {
    pub ids: Option<Vec<String>>,
    pub rules: Option<Vec<LintRuleArg>>,
    pub dry_run: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum LintAction {
    Rename {
        node_id: String,
        from: String,
        to: String,
    },
    RemoveTransparentFills {
        node_id: String,
    },
    BindVariable {
        node_id: String,
        key: String,
        variable_id: String,
    },
}

impl LintAction {
    fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| json!({}))
    }
}

fn unique_sibling_name(document: &Document, id: NodeId, base: &str) -> String {
    let siblings: Vec<String> = document
        .parent(id)
        .and_then(|parent| document.children(parent))
        .map(|children| {
            children
                .iter()
                .filter(|sibling| **sibling != id)
                .filter_map(|sibling| document.get(*sibling))
                .map(|node| node.name.to_string())
                .collect()
        })
        .unwrap_or_default();
    let base = if base.trim().is_empty() {
        document
            .get(id)
            .map_or("Node", |node| node.kind.default_name())
    } else {
        base
    };
    if !siblings.iter().any(|name| name == base) {
        return base.to_owned();
    }
    for suffix in 2..=10_000 {
        let candidate = format!("{base} {suffix}");
        if !siblings.contains(&candidate) {
            return candidate;
        }
    }
    format!("{base} copy")
}

fn apply_action_on_document(
    working: &mut Document,
    id: NodeId,
    fix: &LintFix,
) -> Result<Option<LintAction>, DocumentError> {
    match fix {
        LintFix::Rename => {
            let Some(node) = working.get(id) else {
                return Ok(None);
            };
            let from = node.name.to_string();
            let base = if from.trim().is_empty() {
                node.kind.default_name().to_owned()
            } else {
                from.clone()
            };
            let to = unique_sibling_name(working, id, &base);
            if to == from {
                return Ok(None);
            }
            let _: open_pencil_graph::ChangeSet = working.rename(id, to.as_str())?;
            Ok(Some(LintAction::Rename {
                node_id: format_node_id(id),
                from,
                to,
            }))
        }
        LintFix::RemoveTransparentFills => {
            let Some(node) = working.get(id) else {
                return Ok(None);
            };
            let fills: Vec<Paint> = node
                .fills
                .iter()
                .filter(|paint| !fill_is_transparent(paint))
                .cloned()
                .collect();
            let _: open_pencil_graph::ChangeSet = working.set_fills(id, fills)?;
            Ok(Some(LintAction::RemoveTransparentFills {
                node_id: format_node_id(id),
            }))
        }
        LintFix::BindVariable { key, variable_id } => {
            if working.get_variable(variable_id).is_none() {
                return Ok(None);
            }
            let _: open_pencil_graph::ChangeSet =
                working.bind_variable(id, key.as_str(), variable_id)?;
            Ok(Some(LintAction::BindVariable {
                node_id: format_node_id(id),
                key: key.clone(),
                variable_id: variable_id.as_str().to_owned(),
            }))
        }
    }
}

#[must_use]
pub fn lint_fix_tool() -> ToolDef {
    ToolDef {
        info: make_info::<LintFixArgs>(
            "lint_fix",
            "Apply safe lint fixes such as renaming unnamed or duplicate nodes, removing transparent fills, and binding matching color variables.",
            ToolCategory::Analyze,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "applied": {"type": "integer"},
                    "would_fix": {"type": "integer"},
                    "dry_run": {"type": "boolean"},
                    "actions": {"type": "array", "items": {"type": "object"}},
                    "remaining": {"type": "object"}
                }),
                &["applied", "would_fix", "dry_run", "actions", "remaining"],
            ),
        ),
        handler: lint_fix,
    }
}

fn lint_fix(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: LintFixArgs = parse_args("lint_fix", arguments)?;
    let roots = resolve_roots(context, args.ids.as_ref())?;
    let max_nodes = context.limits().max_tree_nodes;
    let dry_run = args.dry_run == Some(true);
    let budget = context.budget();
    let mut working = context.document().clone();
    let mut actions: Vec<(NodeId, LintAction)> = Vec::new();
    for _ in 0..MAX_LINT_ACTIONS {
        budget.charge(1)?;
        let issues = run_lint(&working, &roots, args.rules.as_deref(), max_nodes, &budget)?;
        let Some(issue) = issues
            .into_iter()
            .find(|issue| issue.fixable && issue.fix.is_some())
        else {
            break;
        };
        let Some(fix) = issue.fix else {
            break;
        };
        let Some(action) = apply_action_on_document(&mut working, issue.node_id, &fix)? else {
            break;
        };
        actions.push((issue.node_id, action));
    }
    let remaining_summary = summarize(&working, &roots, args.rules.as_deref(), max_nodes, &budget)?;
    let action_values: Vec<Value> = actions.iter().map(|(_, action)| action.to_json()).collect();
    if dry_run {
        return Ok(json!({
            "applied": 0,
            "would_fix": actions.len(),
            "dry_run": true,
            "actions": action_values,
            "remaining": remaining_summary,
        }));
    }
    if !actions.is_empty() {
        context.transact("Lint fix", |tx| {
            for (id, action) in &actions {
                budget.charge(1)?;
                match action {
                    LintAction::Rename { to, .. } => {
                        tx.rename(*id, to.as_str())?;
                    }
                    LintAction::RemoveTransparentFills { .. } => {
                        let fills: Vec<Paint> = tx
                            .document()
                            .get(*id)
                            .map(|node| {
                                node.fills
                                    .iter()
                                    .filter(|paint| !fill_is_transparent(paint))
                                    .cloned()
                                    .collect()
                            })
                            .unwrap_or_default();
                        tx.set_fills(*id, fills)?;
                    }
                    LintAction::BindVariable {
                        key, variable_id, ..
                    } => {
                        let variable = VariableId::new(variable_id.as_str());
                        tx.bind_variable(*id, key.as_str(), &variable)?;
                    }
                }
            }
            Ok(())
        })?;
    }
    let remaining = summarize(
        context.document(),
        &roots,
        args.rules.as_deref(),
        max_nodes,
        &budget,
    )?;
    Ok(json!({
        "applied": actions.len(),
        "would_fix": actions.len(),
        "dry_run": false,
        "actions": action_values,
        "remaining": remaining,
    }))
}
