use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use open_pencil_graph::{
    Color, CornerRadii, DataValue, Document, DocumentKind, NodeId, NodeKind, Paint, Point,
    SourceMetadata, Stroke, StrokeAlign, StrokeCap, StrokeJoin, TextAlign, TextAutoResize,
    TextPayload, TextWrap, Transform, VerticalAlign,
};
use smol_str::SmolStr;

use super::model::{
    FlowDirection, FlowEdge, FlowNode, FlowShape, FlowStroke, Flowchart, ParsedDiagram,
    ParticipantKind, SequenceDiagram,
};
use super::style::{FlowStyle, declarations_for, parse_style};
use crate::{IoError, IoLimits};

const MERMAID_FORMAT: &str = "mermaid";
const ROLE_KEY: &str = "mermaid.role";
const NODE_ID_KEY: &str = "mermaid.node_id";
const SHAPE_KEY: &str = "mermaid.shape";
const EDGE_KEY: &str = "mermaid.edge";
const EDGE_ID_KEY: &str = "mermaid.edge_id";
const LABEL_OF_KEY: &str = "mermaid.label_of";
const EDGE_LABEL_OF_KEY: &str = "mermaid.edge_label_of";
const SUBGRAPH_KEY: &str = "mermaid.subgraph";
const PARTICIPANT_KEY: &str = "mermaid.participant";

const ROLE_NODE: &str = "node";
const ROLE_LABEL: &str = "label";
const ROLE_SUBGRAPH: &str = "subgraph";
const ROLE_SUBGRAPH_TITLE: &str = "subgraph_title";
const ROLE_EDGE: &str = "edge";
const ROLE_EDGE_LABEL: &str = "edge_label";
const ROLE_PARTICIPANT: &str = "participant";
const ROLE_PARTICIPANT_LABEL: &str = "participant_label";
const ROLE_LIFELINE: &str = "lifeline";
const ROLE_MESSAGE: &str = "message";
const ROLE_MESSAGE_LABEL: &str = "message_label";

const MARGIN: f32 = 40.0;
const PRIMARY_GAP: f32 = 80.0;
const CROSS_GAP: f32 = 60.0;
const FRAME_PAD: f32 = 24.0;
const FRAME_TITLE_HEIGHT: f32 = 32.0;

pub(crate) fn build_document(
    diagram: ParsedDiagram,
    limits: &IoLimits,
) -> Result<Document, IoError> {
    match diagram {
        ParsedDiagram::Flowchart(chart) => build_flowchart(&chart, limits),
        ParsedDiagram::Sequence(sequence) => build_sequence(&sequence, limits),
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct NodeBox {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl NodeBox {
    const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    fn right(self) -> f32 {
        self.x + self.width
    }

    fn bottom(self) -> f32 {
        self.y + self.height
    }

    fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        Self::new(x, y, right - x, bottom - y)
    }

    fn center(self) -> Point {
        Point::new(self.x + self.width * 0.5, self.y + self.height * 0.5)
    }
}

#[derive(Debug, Clone, Copy)]
struct CreatedNode {
    id: NodeId,
    layout: NodeBox,
}

fn check_limit(kind: &'static str, actual: usize, limit: usize) -> Result<(), IoError> {
    if actual > limit {
        return Err(IoError::LimitExceeded {
            kind,
            limit: u64::try_from(limit).unwrap_or(u64::MAX),
            actual: u64::try_from(actual).unwrap_or(u64::MAX),
        });
    }
    Ok(())
}

fn check_depth(limits: &IoLimits, depth: usize) -> Result<(), IoError> {
    check_limit("depth", depth, limits.max_depth)
}

fn check_string(limits: &IoLimits, value: &str) -> Result<(), IoError> {
    if value.len() > limits.max_string_bytes {
        return Err(IoError::LimitExceeded {
            kind: "string bytes",
            limit: u64::try_from(limits.max_string_bytes).unwrap_or(u64::MAX),
            actual: u64::try_from(value.len()).unwrap_or(u64::MAX),
        });
    }
    Ok(())
}

fn claim_node(limits: &IoLimits, node_count: &mut usize) -> Result<(), IoError> {
    let next = node_count.saturating_add(1);
    check_limit("nodes", next, limits.max_nodes)?;
    *node_count = next;
    Ok(())
}

fn new_document(
    limits: &IoLimits,
    title: Option<&str>,
) -> Result<(Document, NodeId, usize), IoError> {
    check_limit("pages", 1, limits.max_pages)?;
    check_limit("nodes", 1, limits.max_nodes)?;
    if let Some(title) = title {
        check_string(limits, title)?;
    }
    let name = title
        .filter(|value| !value.is_empty())
        .unwrap_or("Untitled");
    let document = Document::new_named(DocumentKind::Design, name);
    let page = document
        .default_page()
        .ok_or(IoError::InvalidValue("document has no pages"))?;
    Ok((document, page, 1))
}

fn prepare_style(
    class_defs: &BTreeMap<String, Vec<String>>,
    classes: &[String],
    styles: &[String],
    limits: &IoLimits,
) -> Result<FlowStyle, IoError> {
    for class in classes {
        check_string(limits, class)?;
    }
    let declarations = declarations_for(class_defs, classes, styles);
    check_limit(
        "style entries",
        declarations.len(),
        limits.max_style_entries,
    )?;
    for declaration in &declarations {
        check_string(limits, declaration)?;
    }
    Ok(parse_style(&declarations))
}

fn object(entries: impl IntoIterator<Item = (&'static str, DataValue)>) -> DataValue {
    DataValue::Object(
        entries
            .into_iter()
            .map(|(key, value)| (SmolStr::new(key), value))
            .collect(),
    )
}

fn point_value(point: Point) -> DataValue {
    object([
        ("x", DataValue::Number(f64::from(point.x))),
        ("y", DataValue::Number(f64::from(point.y))),
    ])
}

fn source(external_id: Option<&str>) -> SourceMetadata {
    SourceMetadata {
        format: SmolStr::new(MERMAID_FORMAT),
        external_id: external_id.map(SmolStr::new),
        raw: None,
    }
}

fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

fn paint(color: Color) -> Paint {
    Paint::solid(color)
}

fn text_payload(
    content: &str,
    font_size: f32,
    font_weight: u16,
    align: TextAlign,
    vertical_align: VerticalAlign,
    wrap: TextWrap,
) -> TextPayload {
    TextPayload {
        content: Arc::from(content),
        font_family: SmolStr::new("Inter"),
        font_size,
        font_weight,
        italic: false,
        letter_spacing: 0.0,
        line_height: None,
        align,
        vertical_align,
        wrap,
        auto_resize: TextAutoResize::None,
        ..TextPayload::default()
    }
}

fn shape_paints(
    style: &FlowStyle,
    default_fill: Option<Color>,
    default_stroke: Option<Color>,
) -> (Vec<Paint>, Vec<Stroke>) {
    let fill = style.fill.unwrap_or(default_fill);
    let fills = fill.map(|color| vec![paint(color)]).unwrap_or_default();
    let stroke_color = style.stroke.unwrap_or(default_stroke);
    let weight = style.stroke_width.unwrap_or(1.0);
    let strokes = if let Some(color) = stroke_color
        && weight.is_finite()
        && weight > 0.0
    {
        vec![Stroke {
            paint: paint(color),
            weight,
            align: StrokeAlign::Center,
            cap: StrokeCap::Butt,
            join: StrokeJoin::Miter,
            dash_pattern: style.dash_pattern.clone().unwrap_or_default(),
            visible: true,
        }]
    } else {
        Vec::new()
    };
    (fills, strokes)
}

fn edge_strokes(style: &FlowStyle, kind: FlowStroke) -> Vec<Stroke> {
    let stroke_color = style.stroke.unwrap_or(Some(Color::BLACK));
    let Some(color) = stroke_color else {
        return Vec::new();
    };
    let mut weight = 1.5_f32;
    if matches!(kind, FlowStroke::Thick) {
        weight *= 1.5;
    }
    if let Some(width) = style.stroke_width {
        weight = width;
    }
    if !weight.is_finite() || weight <= 0.0 {
        return Vec::new();
    }
    let dash_pattern = if let Some(pattern) = &style.dash_pattern {
        pattern.clone()
    } else if matches!(kind, FlowStroke::Dotted) {
        vec![weight * 2.0, weight * 2.0]
    } else {
        Vec::new()
    };
    vec![Stroke {
        paint: paint(color),
        weight,
        align: StrokeAlign::Center,
        cap: StrokeCap::Butt,
        join: StrokeJoin::Miter,
        dash_pattern,
        visible: true,
    }]
}

fn flow_node_size(node: &FlowNode) -> (f32, f32) {
    let text = if node.label.text.is_empty() {
        node.id.as_str()
    } else {
        node.label.text.as_str()
    };
    let line_count = u16::try_from(text.lines().count().max(1)).map_or(f32::MAX, f32::from);
    let max_chars = text
        .lines()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0)
        .max(node.id.chars().count());
    let max_chars = u16::try_from(max_chars.min(60)).map_or(60.0, f32::from);
    let mut width = (max_chars * 8.0 + 40.0).clamp(96.0, 320.0);
    let mut height = (line_count * 20.0 + 24.0).max(56.0);
    match node.shape {
        FlowShape::Text => {
            width = (max_chars * 8.0 + 24.0).clamp(48.0, 320.0);
            height = (line_count * 20.0 + 12.0).max(28.0);
        }
        FlowShape::Circle | FlowShape::DoubleCircle => {
            let diameter = width.max(height).max(64.0);
            width = diameter;
            height = diameter;
        }
        FlowShape::Diamond | FlowShape::Hexagon => {
            width = width.max(120.0);
            height = height.max(72.0);
        }
        _ => {}
    }
    (width, height)
}

fn flow_node_kind(shape: FlowShape) -> NodeKind {
    match shape {
        FlowShape::Text => NodeKind::Text,
        FlowShape::Circle | FlowShape::DoubleCircle | FlowShape::Ellipse => NodeKind::Ellipse,
        FlowShape::Diamond
        | FlowShape::Hexagon
        | FlowShape::Odd
        | FlowShape::TrapezoidBottom
        | FlowShape::TrapezoidTop
        | FlowShape::LeanRight
        | FlowShape::LeanLeft
        | FlowShape::Document => NodeKind::ShapeWithText,
        FlowShape::Rect
        | FlowShape::Rounded
        | FlowShape::Stadium
        | FlowShape::Subroutine
        | FlowShape::Cylinder => NodeKind::Rectangle,
    }
}

fn compute_flow_layout(chart: &Flowchart) -> Vec<NodeBox> {
    let count = chart.nodes.len();
    if count == 0 {
        return Vec::new();
    }
    let index: BTreeMap<&str, usize> = chart
        .nodes
        .iter()
        .enumerate()
        .map(|(position, node)| (node.id.as_str(), position))
        .collect();
    let mut adjacency: Vec<Vec<(usize, usize)>> = vec![Vec::new(); count];
    let mut indegree = vec![0usize; count];
    for edge in &chart.edges {
        if edge.from == edge.to {
            continue;
        }
        let Some(&from) = index.get(edge.from.as_str()) else {
            continue;
        };
        let Some(&to) = index.get(edge.to.as_str()) else {
            continue;
        };
        let length = edge.length.clamp(1, 10);
        adjacency[from].push((to, length));
        indegree[to] = indegree[to].saturating_add(1);
    }
    let mut ranks = vec![0usize; count];
    let mut processed = vec![false; count];
    let mut queue: VecDeque<usize> = (0..count).filter(|i| indegree[*i] == 0).collect();
    while let Some(from) = queue.pop_front() {
        if processed[from] {
            continue;
        }
        processed[from] = true;
        for &(to, length) in &adjacency[from] {
            let candidate = ranks[from].saturating_add(length);
            if ranks[to] < candidate {
                ranks[to] = candidate;
            }
            indegree[to] = indegree[to].saturating_sub(1);
            if indegree[to] == 0 {
                queue.push_back(to);
            }
        }
    }
    for to in 0..count {
        if processed[to] {
            continue;
        }
        let mut best = ranks[to];
        for from in 0..count {
            for &(target, length) in &adjacency[from] {
                if target == to && from != to && (processed[from] || from < to) {
                    best = best.max(ranks[from].saturating_add(length));
                }
            }
        }
        ranks[to] = best;
        processed[to] = true;
    }
    let sizes: Vec<(f32, f32)> = chart.nodes.iter().map(flow_node_size).collect();
    let mut by_rank: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (position, &rank) in ranks.iter().enumerate() {
        by_rank.entry(rank).or_default().push(position);
    }
    let vertical = chart.direction.is_vertical();
    let mut rank_primary_size: BTreeMap<usize, f32> = BTreeMap::new();
    let mut cross_total = 0.0_f32;
    for (&rank, members) in &by_rank {
        let primary = members
            .iter()
            .map(|&member| {
                let (width, height) = sizes[member];
                if vertical { height } else { width }
            })
            .fold(0.0_f32, f32::max);
        rank_primary_size.insert(rank, primary);
        let mut cross = 0.0_f32;
        for (offset, &member) in members.iter().enumerate() {
            if offset > 0 {
                cross += CROSS_GAP;
            }
            let (width, height) = sizes[member];
            cross += if vertical { width } else { height };
        }
        cross_total = cross_total.max(cross);
    }
    let mut primary_start: BTreeMap<usize, f32> = BTreeMap::new();
    let mut cursor = MARGIN;
    for (&rank, &primary) in &rank_primary_size {
        primary_start.insert(rank, cursor);
        cursor += primary + PRIMARY_GAP;
    }
    let mut layouts = vec![NodeBox::default(); count];
    for (&rank, members) in &by_rank {
        let rank_cross = members
            .iter()
            .enumerate()
            .map(|(offset, &member)| {
                let (width, height) = sizes[member];
                let cross = if vertical { width } else { height };
                cross + if offset > 0 { CROSS_GAP } else { 0.0 }
            })
            .sum::<f32>();
        let mut cross_cursor = MARGIN + (cross_total - rank_cross) * 0.5;
        let primary_coord = primary_start.get(&rank).copied().unwrap_or(MARGIN);
        for &member in members {
            let (width, height) = sizes[member];
            let (x, y) = if vertical {
                (cross_cursor, primary_coord)
            } else {
                (primary_coord, cross_cursor)
            };
            layouts[member] = NodeBox::new(x, y, width, height);
            cross_cursor += if vertical { width } else { height } + CROSS_GAP;
        }
    }
    if chart.direction.is_reversed() {
        let max_primary = layouts
            .iter()
            .map(|node| {
                if vertical {
                    node.bottom()
                } else {
                    node.right()
                }
            })
            .fold(0.0_f32, f32::max)
            + MARGIN;
        for node in &mut layouts {
            if vertical {
                node.y = max_primary - (node.y + node.height);
            } else {
                node.x = max_primary - (node.x + node.width);
            }
        }
    }
    layouts
}

fn connect_points(from: NodeBox, to: NodeBox) -> (Point, Point) {
    let first = from.center();
    let second = to.center();
    let dx = second.x - first.x;
    let dy = second.y - first.y;
    if dx.abs() < 1.0e-4 && dy.abs() < 1.0e-4 {
        return (
            Point::new(first.x, from.bottom()),
            Point::new(second.x, to.y),
        );
    }
    let from_tx = if dx.abs() > 1.0e-6 {
        (from.width * 0.5) / dx.abs()
    } else {
        f32::MAX
    };
    let from_ty = if dy.abs() > 1.0e-6 {
        (from.height * 0.5) / dy.abs()
    } else {
        f32::MAX
    };
    let from_t = from_tx.min(from_ty);
    let start = Point::new(first.x + dx * from_t, first.y + dy * from_t);
    let to_tx = if dx.abs() > 1.0e-6 {
        (to.width * 0.5) / dx.abs()
    } else {
        f32::MAX
    };
    let to_ty = if dy.abs() > 1.0e-6 {
        (to.height * 0.5) / dy.abs()
    } else {
        f32::MAX
    };
    let to_t = to_tx.min(to_ty);
    let end = Point::new(second.x - dx * to_t, second.y - dy * to_t);
    (start, end)
}

fn edge_box(start: Point, end: Point) -> NodeBox {
    NodeBox::new(
        start.x.min(end.x),
        start.y.min(end.y),
        (end.x - start.x).abs(),
        (end.y - start.y).abs(),
    )
}

fn build_flowchart(chart: &Flowchart, limits: &IoLimits) -> Result<Document, IoError> {
    for node in &chart.nodes {
        check_string(limits, &node.id)?;
        check_string(limits, &node.label.text)?;
        for class in &node.classes {
            check_string(limits, class)?;
        }
        for style in &node.styles {
            check_string(limits, style)?;
        }
    }
    for edge in &chart.edges {
        check_string(limits, &edge.id)?;
        if let Some(label) = &edge.label {
            check_string(limits, &label.text)?;
        }
        for style in &edge.styles {
            check_string(limits, style)?;
        }
    }
    for subgraph in &chart.subgraphs {
        check_string(limits, &subgraph.id)?;
        check_string(limits, &subgraph.title.text)?;
        for class in &subgraph.classes {
            check_string(limits, class)?;
        }
        for style in &subgraph.styles {
            check_string(limits, style)?;
        }
    }
    for (name, declarations) in &chart.class_defs {
        check_string(limits, name)?;
        check_limit(
            "style entries",
            declarations.len(),
            limits.max_style_entries,
        )?;
        for declaration in declarations {
            check_string(limits, declaration)?;
        }
    }
    let (mut document, page, mut node_count) = new_document(limits, chart.title.as_deref())?;
    let layouts = compute_flow_layout(chart);
    let node_layouts: BTreeMap<&str, NodeBox> = chart
        .nodes
        .iter()
        .zip(layouts.iter().copied())
        .map(|(node, layout)| (node.id.as_str(), layout))
        .collect();
    let mut enclosing: BTreeMap<String, String> = BTreeMap::new();
    for subgraph in &chart.subgraphs {
        for member in &subgraph.members {
            enclosing.insert(member.clone(), subgraph.id.clone());
        }
    }
    let mut frame_rects: BTreeMap<String, NodeBox> = BTreeMap::new();
    for (position, subgraph) in chart.subgraphs.iter().enumerate() {
        let mut bounds: Option<NodeBox> = None;
        for member in &subgraph.members {
            if let Some(layout) = node_layouts.get(member.as_str()) {
                bounds = Some(bounds.map_or(*layout, |current| current.union(*layout)));
            } else if let Some(frame) = frame_rects.get(member) {
                bounds = Some(bounds.map_or(*frame, |current| current.union(*frame)));
            }
        }
        let base = bounds.unwrap_or_else(|| {
            let offset = u16::try_from(position).map_or(0.0, f32::from) * 20.0;
            NodeBox::new(MARGIN + offset, MARGIN + 40.0 + offset, 160.0, 80.0)
        });
        frame_rects.insert(
            subgraph.id.clone(),
            NodeBox::new(
                base.x - FRAME_PAD,
                base.y - FRAME_PAD - FRAME_TITLE_HEIGHT,
                base.width + FRAME_PAD * 2.0,
                base.height + FRAME_PAD * 2.0 + FRAME_TITLE_HEIGHT,
            ),
        );
    }
    let all_subgraphs: BTreeSet<String> = chart
        .subgraphs
        .iter()
        .map(|subgraph| subgraph.id.clone())
        .collect();
    let mut frame_nodes: BTreeMap<String, CreatedNode> = BTreeMap::new();
    let mut frame_depths: BTreeMap<String, usize> = BTreeMap::new();
    let mut node_layouts_created: BTreeMap<String, CreatedNode> = BTreeMap::new();
    {
        let mut transaction = document.transaction();
        if let Some(title) = chart.title.as_deref().filter(|value| !value.is_empty()) {
            transaction.rename(page, title)?;
        }
        let mut remaining: Vec<usize> = (0..chart.subgraphs.len()).collect();
        while !remaining.is_empty() {
            let mut next = Vec::new();
            let mut progress = false;
            for index in remaining {
                let Some(subgraph) = chart.subgraphs.get(index) else {
                    continue;
                };
                let parent_subgraph = enclosing
                    .get(&subgraph.id)
                    .filter(|parent| all_subgraphs.contains(parent.as_str()))
                    .cloned();
                if let Some(parent) = &parent_subgraph
                    && !frame_nodes.contains_key(parent)
                {
                    next.push(index);
                    continue;
                }
                let (parent_id, parent_depth, parent_rect) = match parent_subgraph
                    .as_ref()
                    .and_then(|parent| frame_nodes.get(parent).map(|node| (node, parent)))
                {
                    Some((parent_node, parent)) => (
                        parent_node.id,
                        frame_depths.get(parent).copied().unwrap_or(0),
                        Some(parent_node.layout),
                    ),
                    None => (page, 0, None),
                };
                let rectangle = frame_rects
                    .get(&subgraph.id)
                    .copied()
                    .unwrap_or(NodeBox::new(MARGIN, MARGIN, 160.0, 80.0));
                let style = prepare_style(
                    &chart.class_defs,
                    &subgraph.classes,
                    &subgraph.styles,
                    limits,
                )?;
                let depth = parent_depth.saturating_add(1);
                check_depth(limits, depth)?;
                let title_text = if subgraph.title.text.is_empty() {
                    subgraph.id.clone()
                } else {
                    subgraph.title.text.clone()
                };
                let name = first_line(&title_text).unwrap_or_else(|| subgraph.id.clone());
                check_string(limits, &name)?;
                claim_node(limits, &mut node_count)?;
                let frame =
                    transaction.create_node(Some(parent_id), NodeKind::Frame, name.as_str())?;
                transaction.set_source(frame, Some(source(Some(subgraph.id.as_str()))))?;
                let (local_x, local_y) = match parent_rect {
                    Some(parent_rect) => (rectangle.x - parent_rect.x, rectangle.y - parent_rect.y),
                    None => (rectangle.x, rectangle.y),
                };
                transaction.set_transform(
                    frame,
                    Transform::new(local_x, local_y, rectangle.width, rectangle.height),
                )?;
                transaction.set_corner_radius(frame, CornerRadii::uniform(8.0))?;
                let (fills, strokes) = shape_paints(
                    &style,
                    Some(Color::WHITE),
                    Some(Color::from_rgb8(0x66, 0x66, 0x66)),
                );
                if !fills.is_empty() {
                    transaction.set_fills(frame, fills)?;
                }
                if !strokes.is_empty() {
                    transaction.set_strokes(frame, strokes)?;
                }
                if let Some(opacity) = style.opacity
                    && opacity < 1.0
                {
                    transaction.set_opacity(frame, opacity)?;
                }
                transaction.set_plugin_value(
                    frame,
                    ROLE_KEY,
                    DataValue::String(String::from(ROLE_SUBGRAPH)),
                )?;
                transaction.set_plugin_value(
                    frame,
                    SUBGRAPH_KEY,
                    object([
                        ("id", DataValue::String(subgraph.id.clone())),
                        ("title", DataValue::String(subgraph.title.text.clone())),
                        (
                            "direction",
                            DataValue::String(
                                subgraph
                                    .direction
                                    .map_or("TB", FlowDirection::as_str)
                                    .to_owned(),
                            ),
                        ),
                    ]),
                )?;
                let title_depth = depth.saturating_add(1);
                check_depth(limits, title_depth)?;
                claim_node(limits, &mut node_count)?;
                check_string(limits, &title_text)?;
                let title_node =
                    transaction.create_node(Some(frame), NodeKind::Text, name.as_str())?;
                transaction.set_source(title_node, Some(source(None)))?;
                let title_width = (rectangle.width - 32.0).max(24.0);
                transaction
                    .set_transform(title_node, Transform::new(16.0, 8.0, title_width, 24.0))?;
                let title_color = style.color.unwrap_or(Color::from_rgb8(0x33, 0x33, 0x33));
                transaction.set_fills(title_node, vec![paint(title_color)])?;
                transaction.set_text(
                    title_node,
                    text_payload(
                        &title_text,
                        14.0,
                        600,
                        TextAlign::Left,
                        VerticalAlign::Center,
                        TextWrap::NoWrap,
                    ),
                )?;
                transaction.set_plugin_value(
                    title_node,
                    ROLE_KEY,
                    DataValue::String(String::from(ROLE_SUBGRAPH_TITLE)),
                )?;
                transaction.set_plugin_value(
                    title_node,
                    LABEL_OF_KEY,
                    DataValue::String(subgraph.id.clone()),
                )?;
                frame_nodes.insert(
                    subgraph.id.clone(),
                    CreatedNode {
                        id: frame,
                        layout: rectangle,
                    },
                );
                frame_depths.insert(subgraph.id.clone(), depth);
                progress = true;
            }
            if !progress {
                return Err(IoError::InvalidMermaid("cyclic subgraph hierarchy"));
            }
            remaining = next;
        }
        for (node, layout) in chart.nodes.iter().zip(layouts.iter().copied()) {
            let parent_frame = enclosing
                .get(&node.id)
                .and_then(|subgraph| frame_nodes.get(subgraph).copied());
            let (parent_id, parent_depth, parent_rect) = match parent_frame {
                Some(frame) => (
                    frame.id,
                    enclosing
                        .get(&node.id)
                        .and_then(|subgraph| frame_depths.get(subgraph))
                        .copied()
                        .unwrap_or(0),
                    Some(frame.layout),
                ),
                None => (page, 0, None),
            };
            let depth = parent_depth.saturating_add(1);
            check_depth(limits, depth)?;
            let style = prepare_style(&chart.class_defs, &node.classes, &node.styles, limits)?;
            let kind = flow_node_kind(node.shape);
            let label_text = if node.label.text.is_empty() {
                node.id.clone()
            } else {
                node.label.text.clone()
            };
            let name = first_line(&label_text).unwrap_or_else(|| node.id.clone());
            check_string(limits, &name)?;
            claim_node(limits, &mut node_count)?;
            let created = transaction.create_node(Some(parent_id), kind, name.as_str())?;
            transaction.set_source(created, Some(source(Some(node.id.as_str()))))?;
            let (local_x, local_y) = match parent_rect {
                Some(parent_rect) => (layout.x - parent_rect.x, layout.y - parent_rect.y),
                None => (layout.x, layout.y),
            };
            let transform = Transform::new(local_x, local_y, layout.width, layout.height);
            transaction.set_transform(created, transform)?;
            let text_color = style.color.unwrap_or(Color::BLACK);
            match kind {
                NodeKind::Text => {
                    transaction.set_fills(created, vec![paint(text_color)])?;
                    transaction.set_text(
                        created,
                        text_payload(
                            &label_text,
                            14.0,
                            400,
                            TextAlign::Center,
                            VerticalAlign::Center,
                            TextWrap::Word,
                        ),
                    )?;
                }
                NodeKind::ShapeWithText => {
                    let (fills, strokes) =
                        shape_paints(&style, Some(Color::WHITE), Some(Color::BLACK));
                    if !fills.is_empty() {
                        transaction.set_fills(created, fills)?;
                    }
                    if !strokes.is_empty() {
                        transaction.set_strokes(created, strokes)?;
                    }
                    transaction.set_text(
                        created,
                        text_payload(
                            &label_text,
                            14.0,
                            400,
                            TextAlign::Center,
                            VerticalAlign::Center,
                            TextWrap::Word,
                        ),
                    )?;
                }
                _ => {
                    let (fills, strokes) =
                        shape_paints(&style, Some(Color::WHITE), Some(Color::BLACK));
                    if !fills.is_empty() {
                        transaction.set_fills(created, fills)?;
                    }
                    if !strokes.is_empty() {
                        transaction.set_strokes(created, strokes)?;
                    }
                    if kind == NodeKind::Rectangle {
                        let radius = match node.shape {
                            FlowShape::Rounded => layout.width.min(layout.height) * 0.15,
                            FlowShape::Stadium => layout.width.min(layout.height) * 0.5,
                            _ => 0.0,
                        };
                        if radius > 0.0 {
                            transaction.set_corner_radius(created, CornerRadii::uniform(radius))?;
                        }
                    }
                }
            }
            if let Some(opacity) = style.opacity
                && opacity < 1.0
            {
                transaction.set_opacity(created, opacity)?;
            }
            transaction.set_plugin_value(
                created,
                ROLE_KEY,
                DataValue::String(String::from(ROLE_NODE)),
            )?;
            transaction.set_plugin_value(
                created,
                NODE_ID_KEY,
                DataValue::String(node.id.clone()),
            )?;
            transaction.set_plugin_value(
                created,
                SHAPE_KEY,
                DataValue::String(node.shape.canonical_name().to_owned()),
            )?;
            if matches!(
                kind,
                NodeKind::Rectangle | NodeKind::Ellipse | NodeKind::ShapeWithText
            ) && !label_text.is_empty()
                && kind != NodeKind::ShapeWithText
            {
                check_depth(limits, depth)?;
                claim_node(limits, &mut node_count)?;
                let label_name = first_line(&label_text).unwrap_or_else(|| node.id.clone());
                check_string(limits, &label_name)?;
                let label_node = transaction.create_node(
                    Some(parent_id),
                    NodeKind::Text,
                    label_name.as_str(),
                )?;
                transaction.set_source(label_node, Some(source(Some(node.id.as_str()))))?;
                transaction.set_transform(label_node, transform)?;
                transaction.set_fills(label_node, vec![paint(text_color)])?;
                transaction.set_text(
                    label_node,
                    text_payload(
                        &label_text,
                        14.0,
                        400,
                        TextAlign::Center,
                        VerticalAlign::Center,
                        TextWrap::Word,
                    ),
                )?;
                transaction.set_plugin_value(
                    label_node,
                    ROLE_KEY,
                    DataValue::String(String::from(ROLE_LABEL)),
                )?;
                transaction.set_plugin_value(
                    label_node,
                    LABEL_OF_KEY,
                    DataValue::String(node.id.clone()),
                )?;
            }
            node_layouts_created.insert(
                node.id.clone(),
                CreatedNode {
                    id: created,
                    layout,
                },
            );
        }
        for edge in &chart.edges {
            let style = prepare_style(&chart.class_defs, &[], &edge.styles, limits)?;
            let label = edge
                .label
                .as_ref()
                .map(|label| label.text.as_str())
                .filter(|text| !text.is_empty());
            if let Some(label) = label {
                check_string(limits, label)?;
            }
            if matches!(edge.stroke, FlowStroke::Invisible) {
                continue;
            }
            let from_box = node_layouts_created
                .get(&edge.from)
                .map(|node| node.layout)
                .or_else(|| frame_nodes.get(&edge.from).map(|frame| frame.layout))
                .ok_or(IoError::InvalidMermaid("edge references unknown node"))?;
            let to_box = node_layouts_created
                .get(&edge.to)
                .map(|node| node.layout)
                .or_else(|| frame_nodes.get(&edge.to).map(|frame| frame.layout))
                .ok_or(IoError::InvalidMermaid("edge references unknown node"))?;
            check_depth(limits, 1)?;
            let (start, end) = connect_points(from_box, to_box);
            let box_rect = edge_box(start, end);
            let name = label
                .and_then(first_line)
                .unwrap_or_else(|| String::from("Connector"));
            check_string(limits, &name)?;
            claim_node(limits, &mut node_count)?;
            let created =
                transaction.create_node(Some(page), NodeKind::Connector, name.as_str())?;
            transaction.set_source(created, Some(source(Some(edge.id.as_str()))))?;
            transaction.set_transform(
                created,
                Transform::new(box_rect.x, box_rect.y, box_rect.width, box_rect.height),
            )?;
            let strokes = edge_strokes(&style, edge.stroke);
            if !strokes.is_empty() {
                transaction.set_strokes(created, strokes)?;
            }
            transaction.set_plugin_value(
                created,
                ROLE_KEY,
                DataValue::String(String::from(ROLE_EDGE)),
            )?;
            transaction.set_plugin_value(
                created,
                EDGE_ID_KEY,
                DataValue::String(edge.id.clone()),
            )?;
            transaction.set_plugin_value(
                created,
                EDGE_KEY,
                edge_value(&edge_metadata(edge, label, start, end)),
            )?;
            if let Some(label) = label {
                let (mid, width, height, transform) =
                    edge_label_transform(start, end, label, false);
                check_depth(limits, 1)?;
                claim_node(limits, &mut node_count)?;
                let label_name = first_line(label).unwrap_or_else(|| String::from("Edge label"));
                check_string(limits, &label_name)?;
                let label_node =
                    transaction.create_node(Some(page), NodeKind::Text, label_name.as_str())?;
                transaction.set_source(label_node, Some(source(Some(edge.id.as_str()))))?;
                transaction.set_transform(label_node, transform)?;
                let label_color = style.color.unwrap_or(Color::BLACK);
                transaction.set_fills(label_node, vec![paint(label_color)])?;
                transaction.set_text(
                    label_node,
                    text_payload(
                        label,
                        12.0,
                        400,
                        TextAlign::Center,
                        VerticalAlign::Center,
                        TextWrap::NoWrap,
                    ),
                )?;
                transaction.set_plugin_value(
                    label_node,
                    ROLE_KEY,
                    DataValue::String(String::from(ROLE_EDGE_LABEL)),
                )?;
                transaction.set_plugin_value(
                    label_node,
                    EDGE_LABEL_OF_KEY,
                    DataValue::String(edge.id.clone()),
                )?;
                let _ = (mid, width, height);
            }
        }
        transaction.commit()?;
    }
    document.validate()?;
    Ok(document)
}

struct EdgeMetadata<'a> {
    id: &'a str,
    from: &'a str,
    to: &'a str,
    label: Option<&'a str>,
    stroke: &'static str,
    start_arrow: &'static str,
    end_arrow: &'static str,
    length: usize,
    start: Point,
    end: Point,
    sequence: bool,
    arrow: Option<&'a str>,
}

fn edge_metadata<'a>(
    edge: &'a FlowEdge,
    label: Option<&'a str>,
    start: Point,
    end: Point,
) -> EdgeMetadata<'a> {
    EdgeMetadata {
        id: &edge.id,
        from: &edge.from,
        to: &edge.to,
        label,
        stroke: edge.stroke.as_str(),
        start_arrow: edge.start_arrow.as_str(),
        end_arrow: edge.end_arrow.as_str(),
        length: edge.length,
        start,
        end,
        sequence: false,
        arrow: None,
    }
}

fn edge_value(metadata: &EdgeMetadata<'_>) -> DataValue {
    let mut entries: Vec<(&'static str, DataValue)> = vec![
        ("id", DataValue::String(metadata.id.to_owned())),
        ("from", DataValue::String(metadata.from.to_owned())),
        ("to", DataValue::String(metadata.to.to_owned())),
        ("source", DataValue::String(metadata.from.to_owned())),
        ("target", DataValue::String(metadata.to.to_owned())),
        (
            "label",
            metadata
                .label
                .map_or(DataValue::Null, |label| DataValue::String(label.to_owned())),
        ),
        ("stroke", DataValue::String(metadata.stroke.to_owned())),
        (
            "start_arrow",
            DataValue::String(metadata.start_arrow.to_owned()),
        ),
        (
            "end_arrow",
            DataValue::String(metadata.end_arrow.to_owned()),
        ),
        (
            "length",
            DataValue::Number(f64::from(
                u32::try_from(metadata.length).unwrap_or(u32::MAX),
            )),
        ),
        ("start", point_value(metadata.start)),
        ("end", point_value(metadata.end)),
        ("sequence", DataValue::Bool(metadata.sequence)),
    ];
    if let Some(arrow) = metadata.arrow {
        entries.push(("arrow", DataValue::String(arrow.to_owned())));
    }
    object(entries)
}

fn edge_label_transform(
    start: Point,
    end: Point,
    label: &str,
    sequence: bool,
) -> (Point, f32, f32, Transform) {
    let chars = u16::try_from(
        label
            .lines()
            .map(|line| line.chars().count())
            .max()
            .unwrap_or(0)
            .min(40),
    )
    .map_or(40.0, f32::from);
    let width = (chars * 8.0 + 16.0).max(40.0);
    let height = 20.0_f32;
    let mid = Point::new((start.x + end.x) * 0.5, (start.y + end.y) * 0.5);
    let (x, y) = if sequence {
        (start.x.min(end.x), mid.y - 28.0)
    } else {
        (mid.x - width * 0.5, mid.y - height * 0.5)
    };
    (mid, width, height, Transform::new(x, y, width, height))
}

fn build_sequence(sequence: &SequenceDiagram, limits: &IoLimits) -> Result<Document, IoError> {
    for participant in &sequence.participants {
        check_string(limits, &participant.id)?;
        check_string(limits, &participant.label)?;
    }
    for message in &sequence.messages {
        check_string(limits, &message.from)?;
        check_string(limits, &message.to)?;
        check_string(limits, &message.label)?;
        check_string(limits, &message.arrow)?;
    }
    let (mut document, page, mut node_count) = new_document(limits, sequence.title.as_deref())?;
    let participant_width = 140.0_f32;
    let participant_height = 48.0_f32;
    let column_gap = 120.0_f32;
    let top = 40.0_f32;
    let lifeline_top = top + participant_height;
    let message_start = lifeline_top + 72.0;
    let message_gap = 70.0_f32;
    let message_count = u16::try_from(sequence.messages.len()).map_or(f32::MAX, f32::from);
    let lifeline_bottom = if message_count == 0.0 {
        lifeline_top + 80.0
    } else {
        message_start + (message_count - 1.0) * message_gap + 48.0
    };
    let mut centers: BTreeMap<String, f32> = BTreeMap::new();
    {
        let mut transaction = document.transaction();
        if let Some(title) = sequence.title.as_deref().filter(|value| !value.is_empty()) {
            transaction.rename(page, title)?;
        }
        for (index, participant) in sequence.participants.iter().enumerate() {
            let index_f = u16::try_from(index).map_or(f32::MAX, f32::from);
            let center_x =
                MARGIN + participant_width * 0.5 + index_f * (participant_width + column_gap);
            centers.insert(participant.id.clone(), center_x);
            let box_x = center_x - participant_width * 0.5;
            let name = first_line(&participant.label).unwrap_or_else(|| participant.id.clone());
            check_string(limits, &name)?;
            check_depth(limits, 1)?;
            claim_node(limits, &mut node_count)?;
            let node = transaction.create_node(Some(page), NodeKind::Rectangle, name.as_str())?;
            transaction.set_source(node, Some(source(Some(participant.id.as_str()))))?;
            transaction.set_transform(
                node,
                Transform::new(box_x, top, participant_width, participant_height),
            )?;
            transaction.set_fills(node, vec![paint(Color::from_rgb8(0xf3, 0xf4, 0xf6))])?;
            transaction.set_strokes(
                node,
                vec![Stroke::solid(Color::from_rgb8(0x33, 0x33, 0x33), 1.0)],
            )?;
            transaction.set_plugin_value(
                node,
                ROLE_KEY,
                DataValue::String(String::from(ROLE_PARTICIPANT)),
            )?;
            transaction.set_plugin_value(
                node,
                PARTICIPANT_KEY,
                object([
                    ("id", DataValue::String(participant.id.clone())),
                    ("label", DataValue::String(participant.label.clone())),
                    (
                        "kind",
                        DataValue::String(
                            match participant.kind {
                                ParticipantKind::Participant => "participant",
                                ParticipantKind::Actor => "actor",
                            }
                            .to_owned(),
                        ),
                    ),
                ]),
            )?;
            check_depth(limits, 1)?;
            claim_node(limits, &mut node_count)?;
            let label_node = transaction.create_node(Some(page), NodeKind::Text, name.as_str())?;
            transaction.set_source(label_node, Some(source(Some(participant.id.as_str()))))?;
            transaction.set_transform(
                label_node,
                Transform::new(box_x, top, participant_width, participant_height),
            )?;
            transaction.set_fills(label_node, vec![paint(Color::BLACK)])?;
            transaction.set_text(
                label_node,
                text_payload(
                    &participant.label,
                    14.0,
                    500,
                    TextAlign::Center,
                    VerticalAlign::Center,
                    TextWrap::NoWrap,
                ),
            )?;
            transaction.set_plugin_value(
                label_node,
                ROLE_KEY,
                DataValue::String(String::from(ROLE_PARTICIPANT_LABEL)),
            )?;
            transaction.set_plugin_value(
                label_node,
                LABEL_OF_KEY,
                DataValue::String(participant.id.clone()),
            )?;
            check_depth(limits, 1)?;
            claim_node(limits, &mut node_count)?;
            let lifeline = transaction.create_node(
                Some(page),
                NodeKind::Line,
                format!("{} lifeline", participant.id),
            )?;
            transaction.set_source(lifeline, Some(source(Some(participant.id.as_str()))))?;
            transaction.set_transform(
                lifeline,
                Transform::new(
                    center_x,
                    lifeline_top,
                    0.0,
                    (lifeline_bottom - lifeline_top).max(0.0),
                ),
            )?;
            let mut lifeline_stroke = Stroke::solid(Color::from_rgb8(0x88, 0x88, 0x88), 1.0);
            lifeline_stroke.dash_pattern = vec![4.0, 4.0];
            transaction.set_strokes(lifeline, vec![lifeline_stroke])?;
            transaction.set_plugin_value(
                lifeline,
                ROLE_KEY,
                DataValue::String(String::from(ROLE_LIFELINE)),
            )?;
            transaction.set_plugin_value(
                lifeline,
                PARTICIPANT_KEY,
                DataValue::String(participant.id.clone()),
            )?;
        }
        for (index, message) in sequence.messages.iter().enumerate() {
            let index_f = u16::try_from(index).map_or(f32::MAX, f32::from);
            let y = message_start + index_f * message_gap;
            let from_x = centers
                .get(&message.from)
                .copied()
                .unwrap_or(MARGIN + participant_width * 0.5);
            let to_x = centers.get(&message.to).copied().unwrap_or(from_x);
            let (start, end) = if (from_x - to_x).abs() < 0.5 {
                (Point::new(from_x, y), Point::new(from_x + 60.0, y))
            } else {
                (Point::new(from_x, y), Point::new(to_x, y))
            };
            let box_rect = edge_box(start, end);
            let id = format!("L_{}_{}_{}", message.from, message.to, index);
            let label = if message.label.is_empty() {
                None
            } else {
                Some(message.label.as_str())
            };
            let name = label
                .and_then(first_line)
                .unwrap_or_else(|| format!("{} -> {}", message.from, message.to));
            check_string(limits, &name)?;
            check_depth(limits, 1)?;
            claim_node(limits, &mut node_count)?;
            let created =
                transaction.create_node(Some(page), NodeKind::Connector, name.as_str())?;
            transaction.set_source(created, Some(source(Some(id.as_str()))))?;
            transaction.set_transform(
                created,
                Transform::new(box_rect.x, box_rect.y, box_rect.width, box_rect.height),
            )?;
            let mut stroke = Stroke::solid(Color::from_rgb8(0x33, 0x33, 0x33), 1.5);
            if message.dashed {
                stroke.dash_pattern = vec![6.0, 4.0];
            }
            transaction.set_strokes(created, vec![stroke])?;
            transaction.set_plugin_value(
                created,
                ROLE_KEY,
                DataValue::String(String::from(ROLE_MESSAGE)),
            )?;
            transaction.set_plugin_value(created, EDGE_ID_KEY, DataValue::String(id.clone()))?;
            let metadata = EdgeMetadata {
                id: &id,
                from: &message.from,
                to: &message.to,
                label,
                stroke: if message.dashed { "dashed" } else { "solid" },
                start_arrow: if message.start_arrow { "arrow" } else { "none" },
                end_arrow: message.end_arrow.as_str(),
                length: 1,
                start,
                end,
                sequence: true,
                arrow: Some(message.arrow.as_str()),
            };
            transaction.set_plugin_value(created, EDGE_KEY, edge_value(&metadata))?;
            if let Some(label) = label {
                let (_, _, _, transform) = edge_label_transform(start, end, label, true);
                check_depth(limits, 1)?;
                claim_node(limits, &mut node_count)?;
                let label_name = first_line(label).unwrap_or_else(|| String::from("Message label"));
                check_string(limits, &label_name)?;
                let label_node =
                    transaction.create_node(Some(page), NodeKind::Text, label_name.as_str())?;
                transaction.set_source(label_node, Some(source(Some(id.as_str()))))?;
                transaction.set_transform(label_node, transform)?;
                transaction.set_fills(label_node, vec![paint(Color::BLACK)])?;
                transaction.set_text(
                    label_node,
                    text_payload(
                        label,
                        12.0,
                        400,
                        TextAlign::Center,
                        VerticalAlign::Center,
                        TextWrap::NoWrap,
                    ),
                )?;
                transaction.set_plugin_value(
                    label_node,
                    ROLE_KEY,
                    DataValue::String(String::from(ROLE_MESSAGE_LABEL)),
                )?;
                transaction.set_plugin_value(
                    label_node,
                    EDGE_LABEL_OF_KEY,
                    DataValue::String(id),
                )?;
            }
        }
        transaction.commit()?;
    }
    document.validate()?;
    Ok(document)
}
