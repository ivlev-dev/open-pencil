//! Palette, typography, spacing, cluster, and overlap analysis tools.

use std::collections::{BTreeMap, HashMap};

use open_pencil_graph::{Color, Document, Effect, NodeId, PaintKind, Rect};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::context::BudgetHandle;
use crate::registry::{ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args};
use crate::values::{format_color, format_node_id, parse_node_id, resolve_page_arg};
use crate::{ToolContext, ToolError};

fn invalid(message: impl Into<String>) -> ToolError {
    ToolError::InvalidInput(message.into())
}

fn bounds_json(rect: Rect) -> Value {
    json!({
        "x": rect.x,
        "y": rect.y,
        "width": rect.width,
        "height": rect.height,
    })
}

fn node_bounds(document: &Document, id: NodeId) -> Option<Rect> {
    let transform = document.absolute_transform(id)?;
    let rect = transform.bounds();
    if rect.x.is_finite() && rect.y.is_finite() && rect.width.is_finite() && rect.height.is_finite()
    {
        Some(rect)
    } else {
        None
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnalyzeColorsArgs {
    pub page: Option<String>,
    pub limit: Option<usize>,
    pub include_similar: Option<bool>,
    pub threshold: Option<f32>,
}

struct ColorUsage {
    color: Color,
    count: usize,
    variable_name: Option<String>,
}

#[must_use]
pub fn analyze_colors_tool() -> ToolDef {
    ToolDef {
        info: make_info::<AnalyzeColorsArgs>(
            "analyze_colors",
            "Analyze solid fill, stroke, and shadow color usage across a page with optional similar-color clusters.",
            ToolCategory::Analyze,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "total_nodes": {"type": "integer"},
                    "unique_colors": {"type": "integer"},
                    "variable_colors": {"type": "integer"},
                    "count": {"type": "integer"},
                    "truncated": {"type": "boolean"},
                    "colors": {"type": "array", "items": {"type": "object"}},
                    "similar_clusters": {"type": "array", "items": {"type": "object"}}
                }),
                &[
                    "total_nodes",
                    "unique_colors",
                    "variable_colors",
                    "count",
                    "truncated",
                    "colors",
                    "similar_clusters",
                ],
            ),
        ),
        handler: analyze_colors,
    }
}

fn analyze_colors(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: AnalyzeColorsArgs = parse_args("analyze_colors", arguments)?;
    let threshold = args.threshold.unwrap_or(15.0);
    if !threshold.is_finite() || !(0.0..=255.0).contains(&threshold) {
        return Err(invalid("threshold must be finite and within 0..=255"));
    }
    let max_results = context.limits().max_find_results.max(1);
    let limit = args.limit.unwrap_or(50).clamp(1, max_results);
    let budget = context.budget();
    let document = context.document();
    let page = resolve_page_arg(document, context.current_page(), args.page.as_deref())?;
    let mut usages: HashMap<String, ColorUsage> = HashMap::new();
    let mut total_nodes = 0usize;
    for id in document.subtree_preorder(page) {
        budget.charge(1)?;
        if document.is_page(id) {
            continue;
        }
        let Some(node) = document.get(id) else {
            continue;
        };
        total_nodes += 1;
        let mut track = |key: String, color: Color| {
            let hex = format_color(color);
            let variable_name = node
                .bound_variables
                .get(key.as_str())
                .and_then(|variable| document.get_variable(variable))
                .map(|variable| variable.name.to_string());
            let entry = usages.entry(hex).or_insert_with(|| ColorUsage {
                color,
                count: 0,
                variable_name: None,
            });
            entry.count += 1;
            if entry.variable_name.is_none() && variable_name.is_some() {
                entry.variable_name = variable_name;
            }
        };
        for (index, paint) in node.fills.iter().enumerate() {
            if paint.visible
                && let PaintKind::Solid(color) = &paint.kind
            {
                track(format!("fills.{index}.color"), *color);
            }
        }
        for (index, stroke) in node.strokes.iter().enumerate() {
            if stroke.visible
                && stroke.paint.visible
                && let PaintKind::Solid(color) = &stroke.paint.kind
            {
                track(format!("strokes.{index}.color"), *color);
            }
        }
        for (index, effect) in node.effects.iter().enumerate() {
            let color = match effect {
                Effect::DropShadow(shadow) | Effect::InnerShadow(shadow) if shadow.visible => {
                    shadow.color
                }
                _ => continue,
            };
            track(format!("effects.{index}.color"), color);
        }
    }
    let unique_colors = usages.len();
    let variable_colors = usages
        .values()
        .filter(|usage| usage.variable_name.is_some())
        .count();
    let mut entries: Vec<(String, ColorUsage)> = usages.into_iter().collect();
    entries.sort_by(|a, b| b.1.count.cmp(&a.1.count).then_with(|| a.0.cmp(&b.0)));
    let truncated = entries.len() > limit;
    let colors: Vec<Value> = entries
        .iter()
        .take(limit)
        .map(|(hex, usage)| {
            json!({
                "hex": hex,
                "count": usage.count,
                "variable_name": usage.variable_name,
            })
        })
        .collect();
    let similar_clusters = if args.include_similar == Some(true) {
        build_similar_clusters(&entries, threshold, &budget)?
    } else {
        Vec::new()
    };
    Ok(json!({
        "total_nodes": total_nodes,
        "unique_colors": unique_colors,
        "variable_colors": variable_colors,
        "count": colors.len(),
        "truncated": truncated,
        "colors": colors,
        "similar_clusters": similar_clusters,
    }))
}

fn color_distance(a: Color, b: Color) -> f64 {
    let dr = f64::from(a.r - b.r);
    let dg = f64::from(a.g - b.g);
    let db = f64::from(a.b - b.b);
    (dr * dr + dg * dg + db * db).sqrt() * 255.0
}

fn build_similar_clusters(
    entries: &[(String, ColorUsage)],
    threshold: f32,
    budget: &BudgetHandle,
) -> Result<Vec<Value>, ToolError> {
    let mut used = vec![false; entries.len()];
    let mut clusters = Vec::new();
    for index in 0..entries.len() {
        budget.charge(1)?;
        if used[index] {
            continue;
        }
        used[index] = true;
        let mut members = vec![index];
        for candidate in (index + 1)..entries.len() {
            budget.charge(1)?;
            if used[candidate] {
                continue;
            }
            if color_distance(entries[index].1.color, entries[candidate].1.color)
                <= f64::from(threshold)
            {
                used[candidate] = true;
                members.push(candidate);
            }
        }
        if members.len() > 1 {
            let total: usize = members.iter().map(|member| entries[*member].1.count).sum();
            clusters.push((
                total,
                json!({
                    "colors": members.iter().map(|member| entries[*member].0.clone()).collect::<Vec<_>>(),
                    "total_count": total,
                    "suggested_hex": entries[index].0,
                }),
            ));
        }
    }
    clusters.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    clusters.truncate(100);
    Ok(clusters.into_iter().map(|(_, value)| value).collect())
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnalyzeTypographyArgs {
    pub page: Option<String>,
    pub limit: Option<usize>,
}

#[must_use]
pub fn analyze_typography_tool() -> ToolDef {
    ToolDef {
        info: make_info::<AnalyzeTypographyArgs>(
            "analyze_typography",
            "Analyze font families and text styles used across a page.",
            ToolCategory::Analyze,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "text_node_count": {"type": "integer"},
                    "total_characters": {"type": "integer"},
                    "count": {"type": "integer"},
                    "truncated": {"type": "boolean"},
                    "styles": {"type": "array", "items": {"type": "object"}},
                    "families": {"type": "array", "items": {"type": "object"}}
                }),
                &[
                    "text_node_count",
                    "total_characters",
                    "count",
                    "truncated",
                    "styles",
                    "families",
                ],
            ),
        ),
        handler: analyze_typography,
    }
}

struct TypeStyleUsage {
    font_family: String,
    font_size: f32,
    font_weight: u16,
    italic: bool,
    line_height: Option<f32>,
    letter_spacing: f32,
    align: open_pencil_graph::TextAlign,
    wrap: open_pencil_graph::TextWrap,
    node_count: usize,
    characters: usize,
    samples: Vec<NodeId>,
}

fn analyze_typography(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: AnalyzeTypographyArgs = parse_args("analyze_typography", arguments)?;
    let max_results = context.limits().max_find_results.max(1);
    let limit = args.limit.unwrap_or(50).clamp(1, max_results);
    let budget = context.budget();
    let document = context.document();
    let page = resolve_page_arg(document, context.current_page(), args.page.as_deref())?;
    let mut styles: BTreeMap<(String, u32, u16, bool), TypeStyleUsage> = BTreeMap::new();
    let mut families: BTreeMap<String, usize> = BTreeMap::new();
    let mut text_node_count = 0usize;
    let mut total_characters = 0usize;
    for id in document.subtree_preorder(page) {
        budget.charge(1)?;
        let Some(node) = document.get(id) else {
            continue;
        };
        if !node.kind.supports_text() {
            continue;
        }
        let Some(payload) = node.text.as_deref() else {
            continue;
        };
        text_node_count += 1;
        let characters = payload.content.chars().count();
        total_characters += characters;
        let family = payload.font_family.to_string();
        *families.entry(family.clone()).or_insert(0) += 1;
        let key = (
            family.clone(),
            payload.font_size.to_bits(),
            payload.font_weight,
            payload.italic,
        );
        let entry = styles.entry(key).or_insert_with(|| TypeStyleUsage {
            font_family: family,
            font_size: payload.font_size,
            font_weight: payload.font_weight,
            italic: payload.italic,
            line_height: payload.line_height,
            letter_spacing: payload.letter_spacing,
            align: payload.align,
            wrap: payload.wrap,
            node_count: 0,
            characters: 0,
            samples: Vec::new(),
        });
        entry.node_count += 1;
        entry.characters += characters;
        if entry.samples.len() < 5 {
            entry.samples.push(id);
        }
    }
    let mut style_list: Vec<TypeStyleUsage> = styles.into_values().collect();
    style_list.sort_by(|a, b| {
        b.node_count
            .cmp(&a.node_count)
            .then_with(|| a.font_family.cmp(&b.font_family))
    });
    let truncated = style_list.len() > limit;
    let style_values: Vec<Value> = style_list
        .iter()
        .take(limit)
        .map(|style| {
            json!({
                "font_family": style.font_family,
                "font_size": style.font_size,
                "font_weight": style.font_weight,
                "italic": style.italic,
                "line_height": style.line_height,
                "letter_spacing": style.letter_spacing,
                "align": style.align,
                "wrap": style.wrap,
                "node_count": style.node_count,
                "character_count": style.characters,
                "sample_node_ids": style.samples.iter().copied().map(format_node_id).collect::<Vec<_>>(),
            })
        })
        .collect();
    let mut family_list: Vec<(String, usize)> = families.into_iter().collect();
    family_list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let family_values: Vec<Value> = family_list
        .into_iter()
        .map(|(family, count)| json!({"family": family, "node_count": count}))
        .collect();
    Ok(json!({
        "text_node_count": text_node_count,
        "total_characters": total_characters,
        "count": style_values.len(),
        "truncated": truncated,
        "styles": style_values,
        "families": family_values,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnalyzeSpacingArgs {
    pub page: Option<String>,
    pub limit: Option<usize>,
}

#[must_use]
pub fn analyze_spacing_tool() -> ToolDef {
    ToolDef {
        info: make_info::<AnalyzeSpacingArgs>(
            "analyze_spacing",
            "Analyze gaps between visible sibling nodes to find the most common spacing values.",
            ToolCategory::Analyze,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "total_gaps": {"type": "integer"},
                    "unique_gaps": {"type": "integer"},
                    "min_gap": {"type": ["number", "null"]},
                    "max_gap": {"type": ["number", "null"]},
                    "count": {"type": "integer"},
                    "truncated": {"type": "boolean"},
                    "common_gaps": {"type": "array", "items": {"type": "object"}},
                    "samples": {"type": "array", "items": {"type": "object"}}
                }),
                &[
                    "total_gaps",
                    "unique_gaps",
                    "min_gap",
                    "max_gap",
                    "count",
                    "truncated",
                    "common_gaps",
                    "samples",
                ],
            ),
        ),
        handler: analyze_spacing,
    }
}

fn analyze_spacing(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: AnalyzeSpacingArgs = parse_args("analyze_spacing", arguments)?;
    let max_results = context.limits().max_find_results.max(1);
    let limit = args.limit.unwrap_or(50).clamp(1, max_results);
    let budget = context.budget();
    let document = context.document();
    let page = resolve_page_arg(document, context.current_page(), args.page.as_deref())?;
    let max_nodes = context.limits().max_tree_nodes;
    let mut visited = 0usize;
    let mut counts: BTreeMap<i64, usize> = BTreeMap::new();
    let mut total_gaps = 0usize;
    let mut samples = Vec::new();
    let mut min_gap: Option<f32> = None;
    let mut max_gap: Option<f32> = None;
    for parent_id in document.subtree_preorder(page) {
        budget.charge(1)?;
        visited += 1;
        if visited > max_nodes {
            return Err(ToolError::LimitExceeded(format!(
                "spacing scan exceeds the {max_nodes}-node limit"
            )));
        }
        let Some(parent) = document.get(parent_id) else {
            continue;
        };
        if parent.children.len() < 2 {
            continue;
        }
        let mut items: Vec<(NodeId, Rect)> = parent
            .children
            .iter()
            .filter_map(|child| {
                let node = document.get(*child)?;
                if !node.visible {
                    return None;
                }
                let rect = node_bounds(document, *child)?;
                if rect.width <= 0.0 && rect.height <= 0.0 {
                    return None;
                }
                Some((*child, rect))
            })
            .collect();
        items.sort_by(|a, b| {
            a.1.y
                .partial_cmp(&b.1.y)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    a.1.x
                        .partial_cmp(&b.1.x)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
        for pair in items.windows(2) {
            budget.charge(1)?;
            let (a_id, a) = pair[0];
            let (b_id, b) = pair[1];
            let horizontal_overlap = a.x < b.right() && b.x < a.right();
            let vertical_overlap = a.y < b.bottom() && b.y < a.bottom();
            let (axis, gap) = if horizontal_overlap {
                let gap = b.y - a.bottom();
                if gap < 0.0 {
                    continue;
                }
                ("vertical", gap)
            } else if vertical_overlap {
                let gap = b.x - a.right();
                if gap < 0.0 {
                    continue;
                }
                ("horizontal", gap)
            } else {
                continue;
            };
            let rounded = (f64::from(gap) * 100.0).round();
            #[expect(
                clippy::cast_possible_truncation,
                reason = "rounded spacing fits comfortably in i64 for finite bounds"
            )]
            let key = rounded as i64;
            *counts.entry(key).or_insert(0) += 1;
            total_gaps += 1;
            min_gap = Some(min_gap.map_or(gap, |current| current.min(gap)));
            max_gap = Some(max_gap.map_or(gap, |current| current.max(gap)));
            if samples.len() < 50 {
                samples.push(json!({
                    "parent_id": format_node_id(parent_id),
                    "a": format_node_id(a_id),
                    "b": format_node_id(b_id),
                    "axis": axis,
                    "gap": gap,
                }));
            }
        }
    }
    let unique_gaps = counts.len();
    let mut entries: Vec<(i64, usize)> = counts.into_iter().collect();
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let truncated = entries.len() > limit;
    let common_gaps: Vec<Value> = entries
        .iter()
        .take(limit)
        .map(|(key, count)| {
            #[expect(
                clippy::cast_precision_loss,
                reason = "rounded spacing values are exact in f32"
            )]
            let value = *key as f32 / 100.0;
            json!({"value": value, "count": count})
        })
        .collect();
    Ok(json!({
        "total_gaps": total_gaps,
        "unique_gaps": unique_gaps,
        "min_gap": min_gap,
        "max_gap": max_gap,
        "count": common_gaps.len(),
        "truncated": truncated,
        "common_gaps": common_gaps,
        "samples": samples,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnalyzeClustersArgs {
    pub page: Option<String>,
    pub distance: Option<f32>,
    pub limit: Option<usize>,
}

const MAX_CLUSTER_NODES: usize = 2_000;

#[must_use]
pub fn analyze_clusters_tool() -> ToolDef {
    ToolDef {
        info: make_info::<AnalyzeClustersArgs>(
            "analyze_clusters",
            "Group top-level page nodes into spatial clusters by proximity.",
            ToolCategory::Analyze,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "node_count": {"type": "integer"},
                    "total_clusters": {"type": "integer"},
                    "count": {"type": "integer"},
                    "truncated": {"type": "boolean"},
                    "clusters": {"type": "array", "items": {"type": "object"}}
                }),
                &[
                    "node_count",
                    "total_clusters",
                    "count",
                    "truncated",
                    "clusters",
                ],
            ),
        ),
        handler: analyze_clusters,
    }
}

fn find(parent: &mut [usize], index: usize) -> usize {
    let mut current = index;
    while parent[current] != current {
        parent[current] = parent[parent[current]];
        current = parent[current];
    }
    current
}

fn rect_distance(a: Rect, b: Rect) -> f32 {
    let dx = (a.x - b.right()).max(b.x - a.right()).max(0.0);
    let dy = (a.y - b.bottom()).max(b.y - a.bottom()).max(0.0);
    (dx * dx + dy * dy).sqrt()
}

fn analyze_clusters(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: AnalyzeClustersArgs = parse_args("analyze_clusters", arguments)?;
    let distance = args.distance.unwrap_or(40.0);
    if !distance.is_finite() || distance < 0.0 {
        return Err(invalid("distance must be finite and non-negative"));
    }
    let max_results = context.limits().max_find_results.max(1);
    let limit = args.limit.unwrap_or(50).clamp(1, max_results);
    let budget = context.budget();
    let document = context.document();
    let page = resolve_page_arg(document, context.current_page(), args.page.as_deref())?;
    let children: Vec<NodeId> = document
        .children(page)
        .map(<[NodeId]>::to_vec)
        .unwrap_or_default();
    let mut items: Vec<(NodeId, Rect)> = Vec::new();
    for child in children {
        budget.charge(1)?;
        if items.len() >= MAX_CLUSTER_NODES {
            return Err(ToolError::LimitExceeded(format!(
                "cluster analysis exceeds the {MAX_CLUSTER_NODES}-node limit"
            )));
        }
        let Some(node) = document.get(child) else {
            continue;
        };
        if !node.visible {
            continue;
        }
        if let Some(rect) = node_bounds(document, child) {
            items.push((child, rect));
        }
    }
    let node_count = items.len();
    let mut parents: Vec<usize> = (0..node_count).collect();
    for i in 0..node_count {
        budget.charge(1)?;
        for j in (i + 1)..node_count {
            budget.charge(1)?;
            if rect_distance(items[i].1, items[j].1) <= distance {
                let a = find(&mut parents, i);
                let b = find(&mut parents, j);
                if a != b {
                    parents[b] = a;
                }
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for index in 0..node_count {
        budget.charge(1)?;
        let root = find(&mut parents, index);
        groups.entry(root).or_default().push(index);
    }
    let total_clusters = groups.len();
    let mut clusters: Vec<(usize, Value)> = groups
        .into_values()
        .map(|members| {
            let mut union: Option<Rect> = None;
            for member in &members {
                let rect = items[*member].1;
                union = Some(match union {
                    Some(existing) => existing.union(rect),
                    None => rect,
                });
            }
            let bounds = union.unwrap_or_default();
            (
                members.len(),
                json!({
                    "ids": members.iter().map(|member| format_node_id(items[*member].0)).collect::<Vec<_>>(),
                    "node_count": members.len(),
                    "bounds": bounds_json(bounds),
                }),
            )
        })
        .collect();
    clusters.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    let truncated = clusters.len() > limit;
    let values: Vec<Value> = clusters
        .into_iter()
        .take(limit)
        .map(|(_, value)| value)
        .collect();
    Ok(json!({
        "node_count": node_count,
        "total_clusters": total_clusters,
        "count": values.len(),
        "truncated": truncated,
        "clusters": values,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnalyzeOverlapsArgs {
    pub page: Option<String>,
    pub ids: Option<Vec<String>>,
    pub min_overlap: Option<f32>,
    pub limit: Option<usize>,
}

const MAX_OVERLAP_NODES: usize = 1_500;

#[must_use]
pub fn analyze_overlaps_tool() -> ToolDef {
    ToolDef {
        info: make_info::<AnalyzeOverlapsArgs>(
            "analyze_overlaps",
            "Find overlapping bounds between unrelated visible nodes on a page or among given node ids.",
            ToolCategory::Analyze,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "node_count": {"type": "integer"},
                    "total": {"type": "integer"},
                    "count": {"type": "integer"},
                    "truncated": {"type": "boolean"},
                    "overlaps": {"type": "array", "items": {"type": "object"}}
                }),
                &["node_count", "total", "count", "truncated", "overlaps"],
            ),
        ),
        handler: analyze_overlaps,
    }
}

fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right = a.right().min(b.right());
    let bottom = a.bottom().min(b.bottom());
    let width = right - x;
    let height = bottom - y;
    if width > 0.0 && height > 0.0 {
        Some(Rect::new(x, y, width, height))
    } else {
        None
    }
}

fn analyze_overlaps(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: AnalyzeOverlapsArgs = parse_args("analyze_overlaps", arguments)?;
    let min_overlap = args.min_overlap.unwrap_or(0.0);
    if !min_overlap.is_finite() || min_overlap < 0.0 {
        return Err(invalid("min_overlap must be finite and non-negative"));
    }
    let max_results = context.limits().max_find_results.max(1);
    let limit = args.limit.unwrap_or(100).clamp(1, max_results);
    let budget = context.budget();
    let document = context.document();
    let candidates: Vec<NodeId> = if let Some(raw_ids) = &args.ids {
        if raw_ids.len() > MAX_OVERLAP_NODES {
            return Err(ToolError::LimitExceeded(format!(
                "overlap analysis exceeds the {MAX_OVERLAP_NODES}-node limit"
            )));
        }
        raw_ids
            .iter()
            .map(|raw| parse_node_id(document, raw))
            .collect::<Result<Vec<_>, _>>()?
    } else {
        let page = resolve_page_arg(document, context.current_page(), args.page.as_deref())?;
        let max_nodes = context.limits().max_tree_nodes;
        let mut list = Vec::new();
        for id in document.subtree_preorder(page) {
            budget.charge(1)?;
            if document.is_page(id) {
                continue;
            }
            if list.len() >= MAX_OVERLAP_NODES {
                return Err(ToolError::LimitExceeded(format!(
                    "overlap analysis exceeds the {MAX_OVERLAP_NODES}-node limit (tree limit {max_nodes})"
                )));
            }
            list.push(id);
        }
        list
    };
    let mut items: Vec<(NodeId, Rect)> = Vec::new();
    for id in candidates {
        budget.charge(1)?;
        if items.iter().any(|(existing, _)| *existing == id) || document.is_page(id) {
            continue;
        }
        let Some(node) = document.get(id) else {
            continue;
        };
        if !node.visible {
            continue;
        }
        if let Some(rect) = node_bounds(document, id) {
            if rect.width <= 0.0 || rect.height <= 0.0 {
                continue;
            }
            items.push((id, rect));
        }
    }
    let mut overlaps: Vec<(f32, Value)> = Vec::new();
    for i in 0..items.len() {
        budget.charge(1)?;
        for j in (i + 1)..items.len() {
            budget.charge(1)?;
            let (a_id, a_rect) = items[i];
            let (b_id, b_rect) = items[j];
            if document.is_ancestor(a_id, b_id) || document.is_ancestor(b_id, a_id) {
                continue;
            }
            let Some(hit) = intersect(a_rect, b_rect) else {
                continue;
            };
            if hit.width < min_overlap || hit.height < min_overlap {
                continue;
            }
            let Some(a_node) = document.get(a_id) else {
                continue;
            };
            let Some(b_node) = document.get(b_id) else {
                continue;
            };
            let area = hit.width * hit.height;
            overlaps.push((
                area,
                json!({
                    "a": {"id": format_node_id(a_id), "name": a_node.name.as_str(), "kind": a_node.kind, "bounds": bounds_json(a_rect)},
                    "b": {"id": format_node_id(b_id), "name": b_node.name.as_str(), "kind": b_node.kind, "bounds": bounds_json(b_rect)},
                    "intersection": bounds_json(hit),
                    "area": area,
                }),
            ));
        }
    }
    overlaps.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let total = overlaps.len();
    let truncated = total > limit;
    let values: Vec<Value> = overlaps
        .into_iter()
        .take(limit)
        .map(|(_, value)| value)
        .collect();
    Ok(json!({
        "node_count": items.len(),
        "total": total,
        "count": values.len(),
        "truncated": truncated,
        "overlaps": values,
    }))
}
