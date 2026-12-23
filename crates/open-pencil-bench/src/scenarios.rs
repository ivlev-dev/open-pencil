//! Benchmark scenarios and synthetic fixtures.

use std::hint::black_box;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use open_pencil_graph::{
    Blur, BoxShadow, Color, CornerRadii, Document, DocumentKind, Effect, NodeId, NodeKind, Paint,
    Point, Stroke, Transform, VectorNetwork,
};
use open_pencil_io::{SvgExportOptions, export_svg, read_document, write_document};
use open_pencil_layout::{
    Display, FlexDirection, FlexWrap, Gap, LayoutDimension, LayoutNode, LayoutNodeId,
    LayoutRequest, LayoutStyle, LayoutTree, Track,
};
use open_pencil_protocol::{
    DEFAULT_MAX_MESSAGE_BYTES, JsonLimits, JsonRpcMessage, JsonRpcNotification, parse_message,
    read_ndjson_line, write_ndjson_line,
};
use open_pencil_tools::{RenderOptions, render_document_png};
use serde_json::json;

use crate::{
    BenchError, ScenarioResult, current_rss_kb, finish_result, peak_rss_kb, reset_peak_rss,
};

const FIG_NODE_COUNT: usize = 2000;
const RENDER_SHAPE_COUNT: usize = 400;
const RENDER_SIDE: f32 = 1000.0;
const VECTOR_COUNT: usize = 64;
const VECTOR_SIDE: f32 = 1000.0;
const ACP_BATCH: usize = 250;
const LEAK_NODES: usize = 400;
const FIXTURE_NAME: &str = "gold-preview.fig";

#[derive(Debug, Clone)]
struct Timing {
    samples: Vec<f64>,
    peak_rss_kb: u64,
    rss_start_kb: u64,
    rss_end_kb: u64,
}

pub fn scenario_names() -> &'static [&'static str] {
    &[
        "fig_create",
        "fig_write",
        "fig_open",
        "fig_open_fixture",
        "layout_flex_grid",
        "render_png_1000",
        "render_png_2000",
        "svg_export",
        "svg_export_fixture",
        "vector_effects",
        "cli_startup",
        "acp_streaming",
        "memory_leak",
    ]
}

pub fn run_scenario(name: &str, iterations: usize) -> Result<ScenarioResult, BenchError> {
    match name {
        "fig_create" => scenario_fig_create(iterations),
        "fig_write" => scenario_fig_write(iterations),
        "fig_open" => scenario_fig_open(iterations),
        "fig_open_fixture" => scenario_fig_open_fixture(iterations),
        "layout_flex_grid" => scenario_layout(iterations),
        "render_png_1000" => scenario_render_png(iterations, 1000.0),
        "render_png_2000" => scenario_render_png(iterations, 2000.0),
        "svg_export" => scenario_svg_export(iterations),
        "svg_export_fixture" => scenario_svg_export_fixture(iterations),
        "vector_effects" => scenario_vector_effects(iterations),
        "cli_startup" => scenario_cli_startup(iterations),
        "acp_streaming" => scenario_acp_streaming(iterations),
        "memory_leak" => scenario_memory_leak(iterations),
        other => Err(BenchError::new(format!("unknown scenario: {other}"))),
    }
}

fn measure(
    iterations: usize,
    warmup: bool,
    mut operation: impl FnMut() -> Result<(), BenchError>,
) -> Result<Timing, BenchError> {
    if warmup {
        operation()?;
    }
    reset_peak_rss();
    let rss_start_kb = current_rss_kb();
    let mut samples = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let start = Instant::now();
        operation()?;
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let rss_end_kb = current_rss_kb();
    let peak_rss_kb = peak_rss_kb().max(rss_start_kb).max(rss_end_kb);
    Ok(Timing {
        samples,
        peak_rss_kb,
        rss_start_kb,
        rss_end_kb,
    })
}

fn timing_result(name: &str, iterations: usize, timing: Timing) -> ScenarioResult {
    finish_result(
        name,
        iterations,
        timing.samples,
        timing.peak_rss_kb,
        Some(timing.rss_start_kb),
        Some(timing.rss_end_kb),
        None,
        None,
    )
}

fn skipped(name: &str, reason: impl Into<String>) -> ScenarioResult {
    ScenarioResult {
        scenario: name.to_owned(),
        iterations: 0,
        mean_ms: 0.0,
        median_ms: 0.0,
        min_ms: 0.0,
        max_ms: 0.0,
        peak_rss_kb: current_rss_kb(),
        rss_start_kb: None,
        rss_end_kb: None,
        rss_growth_kb: None,
        rss_slope_kb_per_cycle: None,
        skipped: Some(reason.into()),
    }
}

fn scenario_fig_create(iterations: usize) -> Result<ScenarioResult, BenchError> {
    let timing = measure(iterations, true, || {
        let document = synthetic_document(FIG_NODE_COUNT)?;
        black_box(document.node_count());
        Ok(())
    })?;
    Ok(timing_result("fig_create", iterations, timing))
}

fn scenario_fig_write(iterations: usize) -> Result<ScenarioResult, BenchError> {
    let document = synthetic_document(FIG_NODE_COUNT)?;
    let timing = measure(iterations, true, || {
        let bytes = write_document(&document)
            .map_err(|error| BenchError::new(format!("write_document failed: {error}")))?;
        black_box(bytes.len());
        Ok(())
    })?;
    Ok(timing_result("fig_write", iterations, timing))
}

fn scenario_fig_open(iterations: usize) -> Result<ScenarioResult, BenchError> {
    let document = synthetic_document(FIG_NODE_COUNT)?;
    let bytes = write_document(&document)
        .map_err(|error| BenchError::new(format!("write_document failed: {error}")))?;
    let timing = measure(iterations, true, || {
        let opened = read_document(&bytes)
            .map_err(|error| BenchError::new(format!("read_document failed: {error}")))?;
        black_box(opened.node_count());
        Ok(())
    })?;
    Ok(timing_result("fig_open", iterations, timing))
}

fn scenario_fig_open_fixture(iterations: usize) -> Result<ScenarioResult, BenchError> {
    let Some(bytes) = fixture_bytes(FIXTURE_NAME)? else {
        return Ok(skipped(
            "fig_open_fixture",
            format!("fixture tests/fixtures/{FIXTURE_NAME} is unavailable"),
        ));
    };
    let timing = measure(iterations, true, || {
        let opened = read_document(&bytes)
            .map_err(|error| BenchError::new(format!("read_document failed: {error}")))?;
        black_box(opened.node_count());
        Ok(())
    })?;
    Ok(timing_result("fig_open_fixture", iterations, timing))
}

fn scenario_layout(iterations: usize) -> Result<ScenarioResult, BenchError> {
    let nodes = layout_nodes();
    let expected = nodes.len();
    let root = LayoutNodeId::new(0);
    let request = LayoutRequest {
        root,
        available_width: Some(1000.0),
        available_height: Some(1400.0),
    };
    let timing = measure(iterations, true, || {
        let mut tree = LayoutTree::from_nodes(&nodes)
            .map_err(|error| BenchError::new(format!("layout tree build failed: {error}")))?;
        let result = tree
            .compute_layout_without_text(&request)
            .map_err(|error| BenchError::new(format!("layout computation failed: {error}")))?;
        if result.len() != expected {
            return Err(BenchError::new(format!(
                "layout returned {} nodes, expected {expected}",
                result.len()
            )));
        }
        black_box(result.len());
        Ok(())
    })?;
    Ok(timing_result("layout_flex_grid", iterations, timing))
}

fn scenario_render_png(iterations: usize, scale: f32) -> Result<ScenarioResult, BenchError> {
    let (document, root) = render_document(RENDER_SHAPE_COUNT)?;
    let page = document
        .default_page()
        .ok_or_else(|| BenchError::new("render document has no page"))?;
    let options = RenderOptions {
        page,
        node: Some(root),
        scale,
        background: Color::WHITE,
        max_pixels: 16_000_000,
    };
    let name = if scale <= 1.0 {
        "render_png_1000"
    } else {
        "render_png_2000"
    };
    let timing = measure(iterations, true, || {
        let rendered = render_document_png(&document, &options)
            .map_err(|error| BenchError::new(format!("render failed: {error}")))?;
        black_box(rendered.png.len());
        Ok(())
    })?;
    Ok(timing_result(name, iterations, timing))
}

fn scenario_svg_export(iterations: usize) -> Result<ScenarioResult, BenchError> {
    let document = synthetic_document(FIG_NODE_COUNT)?;
    let options = SvgExportOptions::default();
    let timing = measure(iterations, true, || {
        let svg = export_svg(&document, &options)
            .map_err(|error| BenchError::new(format!("svg export failed: {error}")))?;
        black_box(svg.len());
        Ok(())
    })?;
    Ok(timing_result("svg_export", iterations, timing))
}

fn scenario_svg_export_fixture(iterations: usize) -> Result<ScenarioResult, BenchError> {
    let Some(bytes) = fixture_bytes(FIXTURE_NAME)? else {
        return Ok(skipped(
            "svg_export_fixture",
            format!("fixture tests/fixtures/{FIXTURE_NAME} is unavailable"),
        ));
    };
    let document = read_document(&bytes)
        .map_err(|error| BenchError::new(format!("fixture read failed: {error}")))?;
    let options = SvgExportOptions::default();
    let timing = measure(iterations, true, || {
        let svg = export_svg(&document, &options)
            .map_err(|error| BenchError::new(format!("svg export failed: {error}")))?;
        black_box(svg.len());
        Ok(())
    })?;
    Ok(timing_result("svg_export_fixture", iterations, timing))
}

fn scenario_vector_effects(iterations: usize) -> Result<ScenarioResult, BenchError> {
    let (document, root) = vector_effects_document()?;
    let page = document
        .default_page()
        .ok_or_else(|| BenchError::new("vector document has no page"))?;
    let options = RenderOptions {
        page,
        node: Some(root),
        scale: 1.0,
        background: Color::WHITE,
        max_pixels: 16_000_000,
    };
    let timing = measure(iterations, true, || {
        let rendered = render_document_png(&document, &options)
            .map_err(|error| BenchError::new(format!("vector render failed: {error}")))?;
        black_box(rendered.png.len());
        Ok(())
    })?;
    Ok(timing_result("vector_effects", iterations, timing))
}

fn scenario_cli_startup(iterations: usize) -> Result<ScenarioResult, BenchError> {
    let Some(binary) = cli_binary() else {
        return Ok(skipped(
            "cli_startup",
            "open-pencil CLI binary not found; build open-pencil-cli or set OPEN_PENCIL_BENCH_CLI_BIN",
        ));
    };
    let timing = measure(iterations, true, || {
        let output = Command::new(&binary)
            .arg("--version")
            .stdin(Stdio::null())
            .output()
            .map_err(|error| BenchError::new(format!("CLI spawn failed: {error}")))?;
        if !output.status.success() {
            return Err(BenchError::new(format!(
                "CLI exited with {}",
                output.status
            )));
        }
        if output.stdout.is_empty() {
            return Err(BenchError::new("CLI --version produced no output"));
        }
        Ok(())
    })?;
    Ok(timing_result("cli_startup", iterations, timing))
}

fn scenario_acp_streaming(iterations: usize) -> Result<ScenarioResult, BenchError> {
    let notifications = acp_notifications(ACP_BATCH);
    let limits = JsonLimits::default();
    let timing = measure(iterations, true, || {
        let mut bytes = Vec::new();
        for notification in &notifications {
            write_ndjson_line(&mut bytes, notification)
                .map_err(|error| BenchError::new(format!("ACP framing write failed: {error}")))?;
        }
        let mut reader = Cursor::new(bytes.as_slice());
        let mut parsed = 0usize;
        while let Some(line) = read_ndjson_line(&mut reader, DEFAULT_MAX_MESSAGE_BYTES)
            .map_err(|error| BenchError::new(format!("ACP framing read failed: {error}")))?
        {
            match parse_message(&line, &limits)
                .map_err(|error| BenchError::new(format!("ACP parse failed: {error}")))?
            {
                JsonRpcMessage::Notification(_) => parsed += 1,
                _ => return Err(BenchError::new("ACP stream parsed a non-notification")),
            }
        }
        if parsed != notifications.len() {
            return Err(BenchError::new(format!(
                "ACP stream parsed {parsed} messages, expected {}",
                notifications.len()
            )));
        }
        black_box(parsed);
        Ok(())
    })?;
    Ok(timing_result("acp_streaming", iterations, timing))
}

fn scenario_memory_leak(iterations: usize) -> Result<ScenarioResult, BenchError> {
    let cycles = iterations.saturating_mul(10).max(20);
    let operation = || -> Result<(), BenchError> {
        let document = synthetic_document(LEAK_NODES)?;
        let bytes = write_document(&document)
            .map_err(|error| BenchError::new(format!("write_document failed: {error}")))?;
        let opened = read_document(&bytes)
            .map_err(|error| BenchError::new(format!("read_document failed: {error}")))?;
        black_box(opened.node_count());
        Ok(())
    };
    for _ in 0..3 {
        operation()?;
    }
    reset_peak_rss();
    let rss_start_kb = current_rss_kb();
    let mut samples = Vec::with_capacity(cycles);
    let mut rss_samples = Vec::with_capacity(cycles);
    for _ in 0..cycles {
        let start = Instant::now();
        operation()?;
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
        rss_samples.push(current_rss_kb());
    }
    let rss_end_kb = rss_samples.last().copied().unwrap_or(rss_start_kb);
    let growth =
        i64::try_from(rss_end_kb).unwrap_or(i64::MAX) - i64::try_from(rss_start_kb).unwrap_or(0);
    let slope = linear_slope(&rss_samples);
    let peak = peak_rss_kb().max(rss_start_kb).max(rss_end_kb);
    Ok(finish_result(
        "memory_leak",
        cycles,
        samples,
        peak,
        Some(rss_start_kb),
        Some(rss_end_kb),
        Some(growth),
        Some(slope),
    ))
}

fn synthetic_document(node_count: usize) -> Result<Document, BenchError> {
    let mut document = Document::new(DocumentKind::Design);
    let page = document
        .default_page()
        .ok_or_else(|| BenchError::new("document has no default page"))?;
    if node_count == 0 {
        return Ok(document);
    }
    let mut transaction = document.transaction();
    let mut count = 0usize;
    let mut group = 0usize;
    while count < node_count {
        let frame = transaction
            .create_node(Some(page), NodeKind::Frame, format!("Group {group}"))
            .map_err(|error| BenchError::new(format!("create frame failed: {error}")))?;
        let column = f32::from(u16::try_from(group % 10).unwrap_or(0));
        let row = f32::from(u16::try_from(group / 10).unwrap_or(0));
        transaction
            .set_transform(
                frame,
                Transform::new(column * 184.0, row * 184.0, 176.0, 176.0),
            )
            .map_err(|error| BenchError::new(format!("set frame transform failed: {error}")))?;
        transaction
            .set_fills(frame, vec![Paint::solid(color_for(group))])
            .map_err(|error| BenchError::new(format!("set frame fill failed: {error}")))?;
        transaction
            .set_clip_content(frame, true)
            .map_err(|error| BenchError::new(format!("set clip failed: {error}")))?;
        count += 1;
        group += 1;
        let end = (count + 15).min(node_count);
        for index in count..end {
            let kind = match index % 4 {
                0 => NodeKind::Rectangle,
                1 => NodeKind::Ellipse,
                2 => NodeKind::Polygon,
                _ => NodeKind::Star,
            };
            let shape = transaction
                .create_node(Some(frame), kind, format!("Shape {index}"))
                .map_err(|error| BenchError::new(format!("create shape failed: {error}")))?;
            let x = f32::from(u16::try_from((index % 4) * 40 + 4).unwrap_or(0));
            let y = f32::from(u16::try_from(((index / 4) % 4) * 40 + 4).unwrap_or(0));
            transaction
                .set_transform(shape, Transform::new(x, y, 32.0, 32.0))
                .map_err(|error| BenchError::new(format!("set shape transform failed: {error}")))?;
            transaction
                .set_fills(shape, vec![Paint::solid(color_for(index))])
                .map_err(|error| BenchError::new(format!("set shape fill failed: {error}")))?;
            if index % 5 == 0 {
                transaction
                    .set_strokes(
                        shape,
                        vec![Stroke::solid(Color::new(0.1, 0.1, 0.1, 1.0), 1.0)],
                    )
                    .map_err(|error| BenchError::new(format!("set stroke failed: {error}")))?;
                transaction
                    .set_corner_radius(shape, CornerRadii::uniform(4.0))
                    .map_err(|error| BenchError::new(format!("set radius failed: {error}")))?;
            }
        }
        count = end;
    }
    transaction
        .commit()
        .map_err(|error| BenchError::new(format!("commit failed: {error}")))?;
    Ok(document)
}

fn render_document(shape_count: usize) -> Result<(Document, NodeId), BenchError> {
    let mut document = Document::new(DocumentKind::Design);
    let page = document
        .default_page()
        .ok_or_else(|| BenchError::new("render document has no default page"))?;
    let mut transaction = document.transaction();
    let root = transaction
        .create_node(Some(page), NodeKind::Frame, "Canvas")
        .map_err(|error| BenchError::new(format!("create canvas failed: {error}")))?;
    transaction
        .set_transform(root, Transform::new(0.0, 0.0, RENDER_SIDE, RENDER_SIDE))
        .map_err(|error| BenchError::new(format!("set canvas transform failed: {error}")))?;
    transaction
        .set_fills(root, vec![Paint::solid(Color::WHITE)])
        .map_err(|error| BenchError::new(format!("set canvas fill failed: {error}")))?;
    transaction
        .set_clip_content(root, true)
        .map_err(|error| BenchError::new(format!("set canvas clip failed: {error}")))?;
    let columns = 20usize;
    let cell = RENDER_SIDE / 20.0;
    for index in 0..shape_count {
        let kind = if index % 3 == 0 {
            NodeKind::Ellipse
        } else {
            NodeKind::Rectangle
        };
        let shape = transaction
            .create_node(Some(root), kind, format!("Shape {index}"))
            .map_err(|error| BenchError::new(format!("create render shape failed: {error}")))?;
        let x = f32::from(u16::try_from(index % columns).unwrap_or(0)) * cell + 2.0;
        let y = f32::from(u16::try_from(index / columns).unwrap_or(0)) * cell + 2.0;
        transaction
            .set_transform(shape, Transform::new(x, y, cell - 4.0, cell - 4.0))
            .map_err(|error| BenchError::new(format!("set render transform failed: {error}")))?;
        transaction
            .set_fills(shape, vec![Paint::solid(color_for(index))])
            .map_err(|error| BenchError::new(format!("set render fill failed: {error}")))?;
        if index % 7 == 0 {
            transaction
                .set_strokes(shape, vec![Stroke::solid(Color::BLACK, 1.0)])
                .map_err(|error| BenchError::new(format!("set render stroke failed: {error}")))?;
        }
        if index % 5 == 0 {
            transaction
                .set_corner_radius(shape, CornerRadii::uniform(6.0))
                .map_err(|error| BenchError::new(format!("set render radius failed: {error}")))?;
        }
    }
    transaction
        .commit()
        .map_err(|error| BenchError::new(format!("commit render document failed: {error}")))?;
    Ok((document, root))
}

fn vector_effects_document() -> Result<(Document, NodeId), BenchError> {
    let mut document = Document::new(DocumentKind::Design);
    let page = document
        .default_page()
        .ok_or_else(|| BenchError::new("vector document has no default page"))?;
    let network = VectorNetwork::from_svg_path("M 0 20 C 0 5 15 0 40 0 L 80 40 L 40 80 L 0 40 Z")
        .map_err(|error| BenchError::new(format!("vector path failed: {error}")))?;
    let mut transaction = document.transaction();
    let root = transaction
        .create_node(Some(page), NodeKind::Frame, "Vectors")
        .map_err(|error| BenchError::new(format!("create vector canvas failed: {error}")))?;
    transaction
        .set_transform(root, Transform::new(0.0, 0.0, VECTOR_SIDE, VECTOR_SIDE))
        .map_err(|error| BenchError::new(format!("set vector canvas transform failed: {error}")))?;
    transaction
        .set_fills(root, vec![Paint::solid(Color::WHITE)])
        .map_err(|error| BenchError::new(format!("set vector canvas fill failed: {error}")))?;
    transaction
        .set_clip_content(root, true)
        .map_err(|error| BenchError::new(format!("set vector canvas clip failed: {error}")))?;
    let columns = 8usize;
    let cell = VECTOR_SIDE / 8.0;
    for index in 0..VECTOR_COUNT {
        let id = transaction
            .create_node(Some(root), NodeKind::Vector, format!("Vector {index}"))
            .map_err(|error| BenchError::new(format!("create vector failed: {error}")))?;
        let x = f32::from(u16::try_from(index % columns).unwrap_or(0)) * cell + 10.0;
        let y = f32::from(u16::try_from(index / columns).unwrap_or(0)) * cell + 10.0;
        transaction
            .set_transform(id, Transform::new(x, y, 100.0, 100.0))
            .map_err(|error| BenchError::new(format!("set vector transform failed: {error}")))?;
        transaction
            .set_vector_network(id, Some(network.clone()))
            .map_err(|error| BenchError::new(format!("set vector network failed: {error}")))?;
        transaction
            .set_fills(id, vec![Paint::solid(color_for(index))])
            .map_err(|error| BenchError::new(format!("set vector fill failed: {error}")))?;
        transaction
            .set_strokes(id, vec![Stroke::solid(Color::BLACK, 2.0)])
            .map_err(|error| BenchError::new(format!("set vector stroke failed: {error}")))?;
        let effects = if index % 2 == 0 {
            vec![Effect::DropShadow(BoxShadow {
                color: Color::new(0.0, 0.0, 0.0, 0.4),
                offset: Point::new(4.0, 6.0),
                blur: 8.0,
                spread: 0.0,
                visible: true,
            })]
        } else {
            vec![Effect::LayerBlur(Blur {
                radius: 2.0,
                visible: true,
            })]
        };
        transaction
            .set_effects(id, effects)
            .map_err(|error| BenchError::new(format!("set vector effects failed: {error}")))?;
    }
    transaction
        .commit()
        .map_err(|error| BenchError::new(format!("commit vector document failed: {error}")))?;
    Ok((document, root))
}

fn layout_nodes() -> Vec<LayoutNode> {
    let root_id = LayoutNodeId::new(0);
    let root_style = LayoutStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Column,
        width: LayoutDimension::Fixed(1000.0),
        height: LayoutDimension::Fixed(1400.0),
        gap: Gap::new(8.0, 8.0),
        ..LayoutStyle::default()
    };
    let mut root = LayoutNode::new(root_id, root_style);
    let mut nodes = vec![LayoutNode::new(root_id, LayoutStyle::default())];
    let sections = 12usize;
    let per_section = 160usize;
    for section_index in 0..sections {
        let section_id = LayoutNodeId::new(u64::try_from(section_index + 1).unwrap_or(u64::MAX));
        let mut style = LayoutStyle::default();
        if section_index % 2 == 0 {
            style.display = Display::Flex;
            style.flex_direction = FlexDirection::Row;
            style.flex_wrap = FlexWrap::Wrap;
        } else {
            style.display = Display::Grid;
            style.grid_template_columns = (0..10).map(|_| Track::Fixed(48.0)).collect();
            style.grid_auto_rows = vec![Track::Fixed(32.0)];
        }
        style.gap = Gap::new(4.0, 4.0);
        style.width = LayoutDimension::Fixed(960.0);
        style.height = LayoutDimension::Auto;
        let mut section = LayoutNode::new(section_id, style);
        for item in 0..per_section {
            let index = 1 + sections + section_index * per_section + item;
            let child_id = LayoutNodeId::new(u64::try_from(index).unwrap_or(u64::MAX));
            let child_style = LayoutStyle {
                width: LayoutDimension::Fixed(44.0),
                height: LayoutDimension::Fixed(28.0),
                ..LayoutStyle::default()
            };
            section.children.push(child_id);
            nodes.push(LayoutNode::new(child_id, child_style));
        }
        root.children.push(section_id);
        nodes.push(section);
    }
    nodes[0] = root;
    nodes
}

fn acp_notifications(count: usize) -> Vec<JsonRpcNotification> {
    (0..count)
        .map(|index| JsonRpcNotification {
            jsonrpc: "2.0".to_owned(),
            method: "session/update".to_owned(),
            params: Some(json!({
                "sessionId": "bench-session",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {
                        "type": "text",
                        "text": format!("streamed chunk {index}: the quick brown fox jumps over the lazy dog")
                    }
                }
            })),
        })
        .collect()
}

fn color_for(index: usize) -> Color {
    let r = u8::try_from((index * 37) % 256).unwrap_or(0);
    let g = u8::try_from((index * 73 + 40) % 256).unwrap_or(0);
    let b = u8::try_from((index * 109 + 80) % 256).unwrap_or(0);
    Color::new(
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        1.0,
    )
}

fn linear_slope(samples: &[u64]) -> f64 {
    if samples.len() < 2 {
        return 0.0;
    }
    let count = samples.len() as f64;
    let mean_x = (samples.len() - 1) as f64 / 2.0;
    let mean_y = samples.iter().map(|value| *value as f64).sum::<f64>() / count;
    let mut numerator = 0.0;
    let mut denominator = 0.0;
    for (index, value) in samples.iter().enumerate() {
        let dx = index as f64 - mean_x;
        numerator += dx * (*value as f64 - mean_y);
        denominator += dx * dx;
    }
    if denominator == 0.0 {
        0.0
    } else {
        numerator / denominator
    }
}

fn fixture_bytes(name: &str) -> Result<Option<Vec<u8>>, BenchError> {
    let path = fixture_path(name);
    let Ok(bytes) = std::fs::read(&path) else {
        return Ok(None);
    };
    if bytes.starts_with(b"version https://git-lfs") {
        return Ok(None);
    }
    Ok(Some(bytes))
}

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("tests/fixtures")
        .join(name)
}

fn cli_binary() -> Option<PathBuf> {
    if let Some(configured) = std::env::var_os("OPEN_PENCIL_BENCH_CLI_BIN") {
        let path = PathBuf::from(configured);
        if path.is_file() {
            return Some(path);
        }
    }
    let name = format!("open-pencil{}", std::env::consts::EXE_SUFFIX);
    let executable = std::env::current_exe().ok()?;
    let mut directories = Vec::new();
    if let Some(parent) = executable.parent() {
        directories.push(parent.to_path_buf());
        if let Some(grandparent) = parent.parent() {
            directories.push(grandparent.to_path_buf());
        }
    }
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    directories.push(manifest.join("../../target/release"));
    directories.push(manifest.join("../../target/debug"));
    directories
        .into_iter()
        .map(|directory| directory.join(&name))
        .find(|candidate| candidate.is_file())
}
