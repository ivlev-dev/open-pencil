//! Implementation of the `tokens` command.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::io::Write;

use open_pencil_graph::{
    CornerRadii, Document, LayoutMode, Node, NodeId, Paint, PaintKind, Stroke,
};
use open_pencil_tools::format_color;
use serde::Serialize;

use crate::cli::TokensArgs;
use crate::commands::{
    print_json, read_document_input_strict, resolve_page_filter, scope_node_ids,
};
use crate::error::CliError;

#[derive(Debug, Clone, PartialEq, Serialize)]
struct TypographyToken {
    font_family: String,
    font_size: f32,
    font_weight: u16,
    line_height: Option<f32>,
    letter_spacing: f32,
}

#[derive(Debug, Serialize)]
struct SpacingTokens {
    gap: Vec<f32>,
    padding: Vec<f32>,
}

#[derive(Debug, Serialize)]
struct TokensPayload {
    document: String,
    colors: Vec<String>,
    typography: Vec<TypographyToken>,
    radii: Vec<f32>,
    spacing: SpacingTokens,
}

fn sorted_unique(mut values: Vec<f32>) -> Vec<f32> {
    values.retain(|value| value.is_finite());
    for value in &mut values {
        if *value == 0.0 {
            *value = 0.0;
        }
    }
    values.sort_by(f32::total_cmp);
    values.dedup_by(|left, right| *left == *right);
    values
}

fn collect_paint_colors(paint: &Paint, colors: &mut BTreeSet<String>) {
    match &paint.kind {
        PaintKind::Solid(color) => {
            colors.insert(format_color(*color));
        }
        PaintKind::LinearGradient { stops, .. } | PaintKind::RadialGradient { stops, .. } => {
            for stop in stops {
                colors.insert(format_color(stop.color));
            }
        }
        PaintKind::Image(_) | PaintKind::MeshGradient(_) | PaintKind::Shader(_) => {}
    }
}

fn option_f32_cmp(left: Option<f32>, right: Option<f32>) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(left), Some(right)) => left.total_cmp(&right),
    }
}

fn resolved_paints(document: &Document, node: &Node) -> (Vec<Paint>, Vec<Stroke>, CornerRadii) {
    match document.resolve_node(node.id) {
        Ok(state) => (state.fills, state.strokes, state.corner_radius),
        Err(_) => (node.fills.clone(), node.strokes.clone(), node.corner_radius),
    }
}

fn collect_node_tokens(
    document: &Document,
    node: &Node,
    colors: &mut BTreeSet<String>,
    typography: &mut Vec<TypographyToken>,
    radii: &mut Vec<f32>,
    gaps: &mut Vec<f32>,
    paddings: &mut Vec<f32>,
) {
    let (fills, strokes, corner_radius) = resolved_paints(document, node);
    for paint in &fills {
        collect_paint_colors(paint, colors);
    }
    for stroke in &strokes {
        collect_paint_colors(&stroke.paint, colors);
    }
    for radius in [
        corner_radius.top_left,
        corner_radius.top_right,
        corner_radius.bottom_right,
        corner_radius.bottom_left,
    ] {
        if radius.is_finite() && radius > 0.0 {
            radii.push(radius);
        }
    }
    if let Some(text) = node.text.as_deref()
        && text.font_size.is_finite()
        && text.letter_spacing.is_finite()
        && text.line_height.is_none_or(f32::is_finite)
    {
        typography.push(TypographyToken {
            font_family: text.font_family.to_string(),
            font_size: text.font_size,
            font_weight: text.font_weight,
            line_height: text.line_height,
            letter_spacing: text.letter_spacing,
        });
    }
    if node.layout.mode != LayoutMode::None {
        for value in [node.layout.gap, node.layout.row_gap, node.layout.column_gap] {
            if value.is_finite() && value > 0.0 {
                gaps.push(value);
            }
        }
        for value in [
            node.layout.padding.top,
            node.layout.padding.right,
            node.layout.padding.bottom,
            node.layout.padding.left,
        ] {
            if value.is_finite() && value > 0.0 {
                paddings.push(value);
            }
        }
    }
}

fn build_payload(document: &Document, page: Option<NodeId>) -> TokensPayload {
    let mut colors = BTreeSet::new();
    let mut typography = Vec::new();
    let mut radii = Vec::new();
    let mut gaps = Vec::new();
    let mut paddings = Vec::new();
    for id in scope_node_ids(document, page) {
        if let Some(node) = document.get(id) {
            collect_node_tokens(
                document,
                node,
                &mut colors,
                &mut typography,
                &mut radii,
                &mut gaps,
                &mut paddings,
            );
        }
    }
    typography.sort_by(|left, right| {
        left.font_family
            .cmp(&right.font_family)
            .then_with(|| left.font_size.total_cmp(&right.font_size))
            .then_with(|| left.font_weight.cmp(&right.font_weight))
            .then_with(|| option_f32_cmp(left.line_height, right.line_height))
            .then_with(|| left.letter_spacing.total_cmp(&right.letter_spacing))
    });
    typography.dedup();
    TokensPayload {
        document: document.name().to_owned(),
        colors: colors.into_iter().collect(),
        typography,
        radii: sorted_unique(radii),
        spacing: SpacingTokens {
            gap: sorted_unique(gaps),
            padding: sorted_unique(paddings),
        },
    }
}

fn format_numbers(values: &[f32]) -> String {
    if values.is_empty() {
        String::from("(none)")
    } else {
        values
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Runs `tokens`.
pub fn tokens(args: &TokensArgs) -> Result<(), CliError> {
    let document = read_document_input_strict(&args.input)?;
    let page = resolve_page_filter(&document, args.page.as_deref())?;
    let payload = build_payload(&document, page);
    if args.json {
        return print_json(&payload);
    }
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    writeln!(out, "Colors:").map_err(|error| CliError::io("write stdout", &error))?;
    if payload.colors.is_empty() {
        writeln!(out, "  (none)").map_err(|error| CliError::io("write stdout", &error))?;
    } else {
        for color in &payload.colors {
            writeln!(out, "  {color}").map_err(|error| CliError::io("write stdout", &error))?;
        }
    }
    writeln!(out, "Typography:").map_err(|error| CliError::io("write stdout", &error))?;
    if payload.typography.is_empty() {
        writeln!(out, "  (none)").map_err(|error| CliError::io("write stdout", &error))?;
    } else {
        for token in &payload.typography {
            writeln!(
                out,
                "  {} {} {} line-height={} letter-spacing={}",
                token.font_family,
                token.font_size,
                token.font_weight,
                token
                    .line_height
                    .map_or_else(|| String::from("none"), |value| value.to_string()),
                token.letter_spacing
            )
            .map_err(|error| CliError::io("write stdout", &error))?;
        }
    }
    writeln!(out, "Radii:").map_err(|error| CliError::io("write stdout", &error))?;
    let radii = format_numbers(&payload.radii);
    for line in radii.split(", ") {
        writeln!(out, "  {line}").map_err(|error| CliError::io("write stdout", &error))?;
    }
    writeln!(out, "Spacing:").map_err(|error| CliError::io("write stdout", &error))?;
    writeln!(out, "  gap: {}", format_numbers(&payload.spacing.gap))
        .map_err(|error| CliError::io("write stdout", &error))?;
    writeln!(
        out,
        "  padding: {}",
        format_numbers(&payload.spacing.padding)
    )
    .map_err(|error| CliError::io("write stdout", &error))?;
    Ok(())
}
