//! Implementation of the `analyze` command.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;

use open_pencil_graph::{Color, Document, Effect, LayoutMode, Node, NodeId, NodeKind, PaintKind};
use open_pencil_tools::format_color;
use serde::Serialize;

use crate::cli::{AnalyzeArgs, AnalyzeWhat};
use crate::commands::{
    node_kind_name, print_json, read_document_input_strict, resolve_page_filter, scope_node_ids,
};
use crate::error::CliError;

const MIN_CLUSTER_SIZE: f32 = 30.0;
const MIN_CLUSTER_COUNT: usize = 2;
const MAX_CLUSTER_EXAMPLES: usize = 3;

#[derive(Debug, Clone, Serialize)]
struct ColorCount {
    hex: String,
    count: usize,
}

#[derive(Debug, Clone, Serialize)]
struct ColorCluster {
    suggested_hex: String,
    colors: Vec<String>,
    total_count: usize,
}

#[derive(Debug, Serialize)]
struct ColorAnalysis {
    total_nodes: usize,
    unique_colors: usize,
    colors: Vec<ColorCount>,
    clusters: Vec<ColorCluster>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct TypographyStyle {
    family: String,
    size: f32,
    weight: u16,
    line_height: Option<f32>,
    letter_spacing: f32,
    count: usize,
}

#[derive(Debug, Clone, Serialize)]
struct CountEntry<T> {
    value: T,
    count: usize,
}

#[derive(Debug, Serialize)]
struct TypographyAnalysis {
    total_text_nodes: usize,
    unique_styles: usize,
    styles: Vec<TypographyStyle>,
    families: Vec<CountEntry<String>>,
    sizes: Vec<CountEntry<f32>>,
    weights: Vec<CountEntry<u16>>,
}

#[derive(Debug, Clone, Serialize)]
struct SpacingValue {
    value: f32,
    count: usize,
    on_grid: bool,
}

#[derive(Debug, Serialize)]
struct SpacingAnalysis {
    grid_size: f32,
    gaps: Vec<SpacingValue>,
    paddings: Vec<SpacingValue>,
    off_grid_gaps: Vec<f32>,
    off_grid_paddings: Vec<f32>,
}

#[derive(Debug, Clone, Serialize)]
struct ClusterExample {
    id: String,
    name: String,
}

#[derive(Debug, Clone, Serialize)]
struct ClusterEntry {
    signature: String,
    count: usize,
    avg_width: f32,
    avg_height: f32,
    width_range: f32,
    height_range: f32,
    confidence: f32,
    examples: Vec<ClusterExample>,
}

#[derive(Debug, Serialize)]
struct ClusterAnalysis {
    total_nodes: usize,
    clusters: Vec<ClusterEntry>,
}

#[derive(Debug, Clone, Serialize)]
struct OverlapNode {
    id: String,
    name: String,
    kind: &'static str,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

#[derive(Debug, Clone, Serialize)]
struct Intersection {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    area: f32,
}

#[derive(Debug, Clone, Serialize)]
struct OverlapItem {
    parent_id: String,
    parent_name: String,
    node_a: OverlapNode,
    node_b: OverlapNode,
    area: f32,
    ratio: f32,
    intersection: Intersection,
}

#[derive(Debug, Serialize)]
struct OverlapAnalysis {
    analyzed_nodes: usize,
    overlap_count: usize,
    overlaps: Vec<OverlapItem>,
}

#[derive(Debug, Serialize)]
struct AnalyzePayload {
    document: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    page: Option<String>,
    node_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    colors: Option<ColorAnalysis>,
    #[serde(skip_serializing_if = "Option::is_none")]
    typography: Option<TypographyAnalysis>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spacing: Option<SpacingAnalysis>,
    #[serde(skip_serializing_if = "Option::is_none")]
    clusters: Option<ClusterAnalysis>,
    #[serde(skip_serializing_if = "Option::is_none")]
    overlaps: Option<OverlapAnalysis>,
}

fn apply_limit<T>(mut values: Vec<T>, limit: Option<usize>) -> Vec<T> {
    if let Some(limit) = limit
        && values.len() > limit
    {
        values.truncate(limit);
    }
    values
}

fn option_f32_cmp(left: Option<f32>, right: Option<f32>) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(left), Some(right)) => left.total_cmp(&right),
    }
}

fn color_distance(left: Color, right: Color) -> f32 {
    let red = (left.r - right.r) * 255.0;
    let green = (left.g - right.g) * 255.0;
    let blue = (left.b - right.b) * 255.0;
    (red * red + green * green + blue * blue).sqrt()
}

fn track_color(colors: &mut BTreeMap<String, (Color, usize)>, color: Color) {
    if !color.is_finite() {
        return;
    }
    let hex = format_color(color);
    colors
        .entry(hex)
        .and_modify(|(_, count)| *count = count.saturating_add(1))
        .or_insert((color, 1));
}

fn build_colors(
    document: &Document,
    ids: &[NodeId],
    threshold: f32,
    limit: Option<usize>,
) -> ColorAnalysis {
    let mut colors: BTreeMap<String, (Color, usize)> = BTreeMap::new();
    for id in ids {
        let Some(node) = document.get(*id) else {
            continue;
        };
        for paint in node.fills.iter().filter(|paint| paint.visible) {
            if let PaintKind::Solid(color) = &paint.kind {
                track_color(&mut colors, *color);
            }
        }
        for stroke in node
            .strokes
            .iter()
            .filter(|stroke| stroke.visible && stroke.paint.visible)
        {
            if let PaintKind::Solid(color) = &stroke.paint.kind {
                track_color(&mut colors, *color);
            }
        }
        for effect in &node.effects {
            match effect {
                Effect::DropShadow(shadow) | Effect::InnerShadow(shadow) if shadow.visible => {
                    track_color(&mut colors, shadow.color);
                }
                Effect::DropShadow(_)
                | Effect::InnerShadow(_)
                | Effect::LayerBlur(_)
                | Effect::BackgroundBlur(_)
                | Effect::ProgressiveBlur(_)
                | Effect::Glass(_)
                | Effect::Noise(_)
                | Effect::Dither(_) => {}
            }
        }
    }

    let unique_colors = colors.len();
    let mut entries: Vec<(String, Color, usize)> = colors
        .into_iter()
        .map(|(hex, (color, count))| (hex, color, count))
        .collect();
    entries.sort_by(|left, right| right.2.cmp(&left.2).then_with(|| left.0.cmp(&right.0)));

    let mut used = BTreeSet::new();
    let mut clusters = Vec::new();
    for (index, (hex, color, _)) in entries.iter().enumerate() {
        if used.contains(hex) {
            continue;
        }
        used.insert(hex.clone());
        let mut members = vec![(hex.clone(), *color, entries[index].2)];
        for (other_hex, other_color, other_count) in entries.iter().skip(index + 1) {
            if used.contains(other_hex) {
                continue;
            }
            if color_distance(*color, *other_color) <= threshold {
                used.insert(other_hex.clone());
                members.push((other_hex.clone(), *other_color, *other_count));
            }
        }
        if members.len() > 1 {
            let total_count = members
                .iter()
                .fold(0usize, |total, (_, _, count)| total.saturating_add(*count));
            clusters.push(ColorCluster {
                suggested_hex: members[0].0.clone(),
                colors: members.into_iter().map(|(member, _, _)| member).collect(),
                total_count,
            });
        }
    }
    clusters.sort_by(|left, right| {
        right
            .total_count
            .cmp(&left.total_count)
            .then_with(|| right.colors.len().cmp(&left.colors.len()))
            .then_with(|| left.suggested_hex.cmp(&right.suggested_hex))
    });

    let color_list: Vec<ColorCount> = entries
        .into_iter()
        .map(|(hex, _, count)| ColorCount { hex, count })
        .collect();

    ColorAnalysis {
        total_nodes: ids.len(),
        unique_colors,
        colors: apply_limit(color_list, limit),
        clusters: apply_limit(clusters, limit),
    }
}

fn collect_typography(
    document: &Document,
    ids: &[NodeId],
    limit: Option<usize>,
) -> TypographyAnalysis {
    let mut styles: BTreeMap<String, TypographyStyle> = BTreeMap::new();
    let mut families: BTreeMap<String, usize> = BTreeMap::new();
    let mut sizes: BTreeMap<u32, (f32, usize)> = BTreeMap::new();
    let mut weights: BTreeMap<u16, usize> = BTreeMap::new();
    let mut total_text_nodes = 0usize;

    for id in ids {
        let Some(node) = document.get(*id) else {
            continue;
        };
        if node.kind != NodeKind::Text {
            continue;
        }
        let Some(text) = node.text.as_deref() else {
            continue;
        };
        if !text.font_size.is_finite() || !text.letter_spacing.is_finite() {
            continue;
        }
        if text.line_height.is_some_and(|value| !value.is_finite()) {
            continue;
        }
        total_text_nodes = total_text_nodes.saturating_add(1);
        let family = text.font_family.to_string();
        *families.entry(family.clone()).or_insert(0) += 1;
        sizes
            .entry(text.font_size.to_bits())
            .and_modify(|(_, count)| *count = count.saturating_add(1))
            .or_insert((text.font_size, 1));
        *weights.entry(text.font_weight).or_insert(0) += 1;

        let key = format!(
            "{}\u{1f}{}\u{1f}{}\u{1f}{:?}\u{1f}{}",
            family,
            text.font_size.to_bits(),
            text.font_weight,
            text.line_height.map(f32::to_bits),
            text.letter_spacing.to_bits()
        );
        styles
            .entry(key)
            .and_modify(|style| style.count = style.count.saturating_add(1))
            .or_insert(TypographyStyle {
                family: family.clone(),
                size: text.font_size,
                weight: text.font_weight,
                line_height: text.line_height,
                letter_spacing: text.letter_spacing,
                count: 1,
            });
    }

    let unique_styles = styles.len();
    let mut style_list: Vec<TypographyStyle> = styles.into_values().collect();
    style_list.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then_with(|| left.family.cmp(&right.family))
            .then_with(|| left.size.total_cmp(&right.size))
            .then_with(|| left.weight.cmp(&right.weight))
            .then_with(|| option_f32_cmp(left.line_height, right.line_height))
            .then_with(|| left.letter_spacing.total_cmp(&right.letter_spacing))
    });

    let mut family_list: Vec<CountEntry<String>> = families
        .into_iter()
        .map(|(value, count)| CountEntry { value, count })
        .collect();
    family_list.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then_with(|| left.value.cmp(&right.value))
    });

    let mut size_list: Vec<CountEntry<f32>> = sizes
        .into_values()
        .map(|(value, count)| CountEntry { value, count })
        .collect();
    size_list.sort_by(|left, right| left.value.total_cmp(&right.value));

    let mut weight_list: Vec<CountEntry<u16>> = weights
        .into_iter()
        .map(|(value, count)| CountEntry { value, count })
        .collect();
    weight_list.sort_by_key(|entry| entry.value);

    TypographyAnalysis {
        total_text_nodes,
        unique_styles,
        styles: apply_limit(style_list, limit),
        families: apply_limit(family_list, limit),
        sizes: apply_limit(size_list, limit),
        weights: apply_limit(weight_list, limit),
    }
}

fn count_spacing(map: &mut BTreeMap<u32, (f32, usize)>, value: f32) {
    if !value.is_finite() || value <= 0.0 {
        return;
    }
    map.entry(value.to_bits())
        .and_modify(|(_, count)| *count = count.saturating_add(1))
        .or_insert((value, 1));
}

fn is_on_grid(value: f32, grid: f32) -> bool {
    let remainder = value.rem_euclid(grid);
    remainder <= f32::EPSILON || (grid - remainder) <= f32::EPSILON
}

fn spacing_list(map: BTreeMap<u32, (f32, usize)>, grid: f32) -> (Vec<SpacingValue>, Vec<f32>) {
    let mut values: Vec<(f32, usize)> = map.into_values().collect();
    values.sort_by(|left, right| {
        right
            .1
            .cmp(&left.1)
            .then_with(|| left.0.total_cmp(&right.0))
    });
    let mut off_grid: Vec<f32> = values
        .iter()
        .filter(|(value, _)| !is_on_grid(*value, grid))
        .map(|(value, _)| *value)
        .collect();
    off_grid.sort_by(f32::total_cmp);
    let entries = values
        .into_iter()
        .map(|(value, count)| SpacingValue {
            value,
            count,
            on_grid: is_on_grid(value, grid),
        })
        .collect();
    (entries, off_grid)
}

fn build_spacing(document: &Document, ids: &[NodeId], grid: f32) -> SpacingAnalysis {
    let mut gaps: BTreeMap<u32, (f32, usize)> = BTreeMap::new();
    let mut paddings: BTreeMap<u32, (f32, usize)> = BTreeMap::new();
    for id in ids {
        let Some(node) = document.get(*id) else {
            continue;
        };
        if node.layout.mode == LayoutMode::None {
            continue;
        }
        count_spacing(&mut gaps, node.layout.gap);
        count_spacing(&mut gaps, node.layout.row_gap);
        count_spacing(&mut gaps, node.layout.column_gap);
        count_spacing(&mut paddings, node.layout.padding.top);
        count_spacing(&mut paddings, node.layout.padding.right);
        count_spacing(&mut paddings, node.layout.padding.bottom);
        count_spacing(&mut paddings, node.layout.padding.left);
    }
    let (gap_entries, off_grid_gaps) = spacing_list(gaps, grid);
    let (padding_entries, off_grid_paddings) = spacing_list(paddings, grid);
    SpacingAnalysis {
        grid_size: grid,
        gaps: gap_entries,
        paddings: padding_entries,
        off_grid_gaps,
        off_grid_paddings,
    }
}

fn round_to_ten(value: f32) -> f32 {
    (value / 10.0).round() * 10.0
}

struct ClusterNode {
    id: NodeId,
    name: String,
    width: f32,
    height: f32,
    child_count: usize,
}

fn cluster_confidence(nodes: &[ClusterNode]) -> f32 {
    if nodes.len() < 2 {
        return 100.0;
    }
    let base = &nodes[0];
    let mut score = 0.0f32;
    for node in nodes.iter().skip(1) {
        let size_diff = (node.width - base.width).abs() + (node.height - base.height).abs();
        let child_diff = node.child_count.abs_diff(base.child_count);
        if size_diff <= 4.0 && child_diff == 0 {
            score += 1.0;
        } else if size_diff <= 10.0 && child_diff <= 1 {
            score += 0.8;
        } else if size_diff <= 20.0 && child_diff <= 2 {
            score += 0.6;
        } else {
            score += 0.4;
        }
    }
    let divisor = f32::from(u16::try_from(nodes.len().saturating_sub(1)).unwrap_or(u16::MAX));
    ((score / divisor) * 100.0).round()
}

fn build_clusters(document: &Document, ids: &[NodeId], limit: Option<usize>) -> ClusterAnalysis {
    let mut groups: BTreeMap<String, Vec<ClusterNode>> = BTreeMap::new();
    for id in ids {
        let Some(node) = document.get(*id) else {
            continue;
        };
        if node.kind == NodeKind::Instance {
            continue;
        }
        let width = node.transform.width;
        let height = node.transform.height;
        if !width.is_finite()
            || !height.is_finite()
            || width < MIN_CLUSTER_SIZE
            || height < MIN_CLUSTER_SIZE
        {
            continue;
        }
        let mut child_types: BTreeMap<&'static str, usize> = BTreeMap::new();
        for child_id in &node.children {
            if let Some(child) = document.get(*child_id) {
                *child_types.entry(node_kind_name(child.kind)).or_insert(0) += 1;
            }
        }
        let child_signature = child_types
            .into_iter()
            .map(|(kind, count)| format!("{kind}:{count}"))
            .collect::<Vec<_>>()
            .join(",");
        let signature = format!(
            "{}:{}x{}|{}",
            node_kind_name(node.kind),
            round_to_ten(width),
            round_to_ten(height),
            child_signature
        );
        groups.entry(signature).or_default().push(ClusterNode {
            id: node.id,
            name: node.name.to_string(),
            width,
            height,
            child_count: node.children.len(),
        });
    }

    let mut clusters = Vec::new();
    for (signature, nodes) in groups {
        if nodes.len() < MIN_CLUSTER_COUNT {
            continue;
        }
        let count = nodes.len();
        let divisor = f32::from(u16::try_from(count).unwrap_or(u16::MAX));
        let avg_width = nodes.iter().map(|node| node.width).sum::<f32>() / divisor;
        let avg_height = nodes.iter().map(|node| node.height).sum::<f32>() / divisor;
        let min_width = nodes
            .iter()
            .map(|node| node.width)
            .fold(f32::INFINITY, f32::min);
        let max_width = nodes
            .iter()
            .map(|node| node.width)
            .fold(f32::NEG_INFINITY, f32::max);
        let min_height = nodes
            .iter()
            .map(|node| node.height)
            .fold(f32::INFINITY, f32::min);
        let max_height = nodes
            .iter()
            .map(|node| node.height)
            .fold(f32::NEG_INFINITY, f32::max);
        let confidence = cluster_confidence(&nodes);
        let examples = nodes
            .iter()
            .take(MAX_CLUSTER_EXAMPLES)
            .map(|node| ClusterExample {
                id: node.id.to_string(),
                name: node.name.clone(),
            })
            .collect();
        clusters.push(ClusterEntry {
            signature,
            count,
            avg_width: avg_width.round(),
            avg_height: avg_height.round(),
            width_range: (max_width - min_width).round(),
            height_range: (max_height - min_height).round(),
            confidence,
            examples,
        });
    }
    clusters.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then_with(|| left.signature.cmp(&right.signature))
    });
    ClusterAnalysis {
        total_nodes: ids.len(),
        clusters: apply_limit(clusters, limit),
    }
}

struct NodeBounds {
    node: OverlapNode,
    area: f32,
}

fn node_bounds(node: &Node) -> Option<NodeBounds> {
    if !node.visible {
        return None;
    }
    let transform = node.transform;
    if !transform.x.is_finite()
        || !transform.y.is_finite()
        || !transform.width.is_finite()
        || !transform.height.is_finite()
        || transform.width <= 0.0
        || transform.height <= 0.0
    {
        return None;
    }
    Some(NodeBounds {
        node: OverlapNode {
            id: node.id.to_string(),
            name: node.name.to_string(),
            kind: node_kind_name(node.kind),
            x: transform.x,
            y: transform.y,
            width: transform.width,
            height: transform.height,
        },
        area: transform.width * transform.height,
    })
}

fn overlap_pair(parent: &Node, left: &NodeBounds, right: &NodeBounds) -> Option<OverlapItem> {
    let left_right = left.node.x + left.node.width;
    let left_bottom = left.node.y + left.node.height;
    let right_right = right.node.x + right.node.width;
    let right_bottom = right.node.y + right.node.height;
    let x = left.node.x.max(right.node.x);
    let y = left.node.y.max(right.node.y);
    let width = left_right.min(right_right) - x;
    let height = left_bottom.min(right_bottom) - y;
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let area = width * height;
    let smaller = left.area.min(right.area);
    if smaller <= 0.0 {
        return None;
    }
    Some(OverlapItem {
        parent_id: parent.id.to_string(),
        parent_name: parent.name.to_string(),
        node_a: left.node.clone(),
        node_b: right.node.clone(),
        area,
        ratio: area / smaller,
        intersection: Intersection {
            x,
            y,
            width,
            height,
            area,
        },
    })
}

fn build_overlaps(document: &Document, scope: &[NodeId], limit: Option<usize>) -> OverlapAnalysis {
    let mut analyzed = BTreeSet::new();
    let mut overlaps = Vec::new();
    for id in scope {
        let Some(parent) = document.get(*id) else {
            continue;
        };
        let bounds: Vec<Option<NodeBounds>> = parent
            .children
            .iter()
            .map(|child_id| {
                let node = document.get(*child_id)?;
                let found = node_bounds(node);
                if found.is_some() {
                    analyzed.insert(*child_id);
                }
                found
            })
            .collect();
        for (left_index, left_slot) in bounds.iter().enumerate() {
            let Some(left) = left_slot.as_ref() else {
                continue;
            };
            for right in bounds.iter().skip(left_index + 1).flatten() {
                if let Some(item) = overlap_pair(parent, left, right) {
                    overlaps.push(item);
                }
            }
        }
    }
    overlaps.sort_by(|left, right| {
        right
            .area
            .total_cmp(&left.area)
            .then_with(|| right.ratio.total_cmp(&left.ratio))
            .then_with(|| left.node_a.id.cmp(&right.node_a.id))
            .then_with(|| left.node_b.id.cmp(&right.node_b.id))
    });
    let overlaps = apply_limit(overlaps, limit);
    OverlapAnalysis {
        analyzed_nodes: analyzed.len(),
        overlap_count: overlaps.len(),
        overlaps,
    }
}

fn format_line_height(line_height: Option<f32>) -> String {
    line_height.map_or_else(|| String::from("auto"), |value| value.to_string())
}

fn write_text(payload: &AnalyzePayload) -> Result<(), CliError> {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    writeln!(out, "Document: {}", payload.document)
        .map_err(|error| CliError::io("write stdout", &error))?;
    if let Some(page) = &payload.page {
        writeln!(out, "Page: {page}").map_err(|error| CliError::io("write stdout", &error))?;
    }
    writeln!(out, "Nodes: {}", payload.node_count)
        .map_err(|error| CliError::io("write stdout", &error))?;

    if let Some(colors) = &payload.colors {
        writeln!(
            out,
            "Colors: {} unique across {} nodes",
            colors.unique_colors, colors.total_nodes
        )
        .map_err(|error| CliError::io("write stdout", &error))?;
        if colors.colors.is_empty() {
            writeln!(out, "  (none)").map_err(|error| CliError::io("write stdout", &error))?;
        } else {
            for entry in &colors.colors {
                writeln!(out, "  {} x{}", entry.hex, entry.count)
                    .map_err(|error| CliError::io("write stdout", &error))?;
            }
        }
        for cluster in &colors.clusters {
            writeln!(
                out,
                "  similar: {} (total {} -> suggest {})",
                cluster.colors.join(", "),
                cluster.total_count,
                cluster.suggested_hex
            )
            .map_err(|error| CliError::io("write stdout", &error))?;
        }
    }

    if let Some(typography) = &payload.typography {
        writeln!(
            out,
            "Typography: {} styles across {} text nodes",
            typography.unique_styles, typography.total_text_nodes
        )
        .map_err(|error| CliError::io("write stdout", &error))?;
        if typography.styles.is_empty() {
            writeln!(out, "  (none)").map_err(|error| CliError::io("write stdout", &error))?;
        } else {
            for style in &typography.styles {
                writeln!(
                    out,
                    "  {} {} {} line-height={} letter-spacing={} x{}",
                    style.family,
                    style.size,
                    style.weight,
                    format_line_height(style.line_height),
                    style.letter_spacing,
                    style.count
                )
                .map_err(|error| CliError::io("write stdout", &error))?;
            }
        }
        for family in &typography.families {
            writeln!(out, "  family {} x{}", family.value, family.count)
                .map_err(|error| CliError::io("write stdout", &error))?;
        }
        for size in &typography.sizes {
            writeln!(out, "  size {} x{}", size.value, size.count)
                .map_err(|error| CliError::io("write stdout", &error))?;
        }
        for weight in &typography.weights {
            writeln!(out, "  weight {} x{}", weight.value, weight.count)
                .map_err(|error| CliError::io("write stdout", &error))?;
        }
    }

    if let Some(spacing) = &payload.spacing {
        writeln!(out, "Spacing (grid {}):", spacing.grid_size)
            .map_err(|error| CliError::io("write stdout", &error))?;
        writeln!(out, "  gaps:").map_err(|error| CliError::io("write stdout", &error))?;
        if spacing.gaps.is_empty() {
            writeln!(out, "    (none)").map_err(|error| CliError::io("write stdout", &error))?;
        } else {
            for gap in &spacing.gaps {
                let suffix = if gap.on_grid { "" } else { " off-grid" };
                writeln!(out, "    {} x{}{}", gap.value, gap.count, suffix)
                    .map_err(|error| CliError::io("write stdout", &error))?;
            }
        }
        writeln!(out, "  paddings:").map_err(|error| CliError::io("write stdout", &error))?;
        if spacing.paddings.is_empty() {
            writeln!(out, "    (none)").map_err(|error| CliError::io("write stdout", &error))?;
        } else {
            for padding in &spacing.paddings {
                let suffix = if padding.on_grid { "" } else { " off-grid" };
                writeln!(out, "    {} x{}{}", padding.value, padding.count, suffix)
                    .map_err(|error| CliError::io("write stdout", &error))?;
            }
        }
    }

    if let Some(clusters) = &payload.clusters {
        writeln!(out, "Clusters: {}", clusters.clusters.len())
            .map_err(|error| CliError::io("write stdout", &error))?;
        if clusters.clusters.is_empty() {
            writeln!(out, "  (none)").map_err(|error| CliError::io("write stdout", &error))?;
        } else {
            for cluster in &clusters.clusters {
                writeln!(
                    out,
                    "  {} x{} {}x{} confidence={}",
                    cluster.signature,
                    cluster.count,
                    cluster.avg_width,
                    cluster.avg_height,
                    cluster.confidence
                )
                .map_err(|error| CliError::io("write stdout", &error))?;
            }
        }
    }

    if let Some(overlaps) = &payload.overlaps {
        writeln!(
            out,
            "Overlaps: {} across {} analyzed nodes",
            overlaps.overlap_count, overlaps.analyzed_nodes
        )
        .map_err(|error| CliError::io("write stdout", &error))?;
        if overlaps.overlaps.is_empty() {
            writeln!(out, "  (none)").map_err(|error| CliError::io("write stdout", &error))?;
        } else {
            for overlap in &overlaps.overlaps {
                writeln!(
                    out,
                    "  {} [{}] / {} [{}] area={} ratio={}",
                    overlap.node_a.name,
                    overlap.node_a.id,
                    overlap.node_b.name,
                    overlap.node_b.id,
                    overlap.area,
                    overlap.ratio
                )
                .map_err(|error| CliError::io("write stdout", &error))?;
            }
        }
    }
    Ok(())
}

/// Runs `analyze`.
pub fn analyze(args: &AnalyzeArgs) -> Result<(), CliError> {
    if !args.grid.is_finite() || args.grid <= 0.0 {
        return Err(CliError::Usage(format!(
            "--grid must be a positive finite number, got {}",
            args.grid
        )));
    }
    if !args.threshold.is_finite() || args.threshold < 0.0 {
        return Err(CliError::Usage(format!(
            "--threshold must be a non-negative finite number, got {}",
            args.threshold
        )));
    }
    let document = read_document_input_strict(&args.input)?;
    let page = resolve_page_filter(&document, args.page.as_deref())?;
    let scope = scope_node_ids(&document, page);
    let ids: Vec<NodeId> = scope
        .iter()
        .copied()
        .filter(|id| !document.is_page(*id))
        .collect();
    let want = |section: AnalyzeWhat| args.what == AnalyzeWhat::All || args.what == section;
    let colors = want(AnalyzeWhat::Colors)
        .then(|| build_colors(&document, &ids, args.threshold, args.limit));
    let typography =
        want(AnalyzeWhat::Typography).then(|| collect_typography(&document, &ids, args.limit));
    let spacing = want(AnalyzeWhat::Spacing).then(|| build_spacing(&document, &ids, args.grid));
    let clusters = want(AnalyzeWhat::Clusters).then(|| build_clusters(&document, &ids, args.limit));
    let overlaps =
        want(AnalyzeWhat::Overlaps).then(|| build_overlaps(&document, &scope, args.limit));
    let payload = AnalyzePayload {
        document: document.name().to_owned(),
        page: page.map(|id| id.to_string()),
        node_count: ids.len(),
        colors,
        typography,
        spacing,
        clusters,
        overlaps,
    };
    if args.json {
        return print_json(&payload);
    }
    write_text(&payload)
}
