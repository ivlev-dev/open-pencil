use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use open_pencil_graph::{
    Color, CornerRadii, DataValue, Document, DocumentKind, NodeId, NodeKind, Paint, PaintKind,
    SourceMetadata, Stroke, StrokeAlign, StrokeCap, StrokeJoin, TextAlign, TextAutoResize,
    TextPayload, TextWrap, Transaction, Transform, VerticalAlign,
};
use smol_str::SmolStr;

use super::meta::{
    ATTRIBUTES_KEY, EDGE_KEY, EDGE_LABEL_OF_KEY, FONT_COLOR_KEY, GEOMETRY_KEY, LABEL_OF_KEY,
    LAYER_KEY, PAGE_KEY, ROLE_EDGE_LABEL, ROLE_KEY, ROLE_LAYER, ROLE_VERTEX_LABEL, SHAPE_KEY,
    geometry_to_data, object, strings_to_data,
};
use super::model::{DrawioCell, DrawioCellKind, DrawioFile, DrawioPage, DrawioStyle};
use crate::svg::{parse_color, to_dimension, to_f32};
use crate::{IoError, IoLimits};

const DRAWIO_FORMAT: &str = "drawio";

pub(super) fn build_document(file: &DrawioFile, limits: &IoLimits) -> Result<Document, IoError> {
    if file.pages.is_empty() {
        return Err(IoError::InvalidDrawio("file has no pages"));
    }
    check_limit("pages", file.pages.len(), limits.max_pages)?;
    let mut document = Document::new_named(DocumentKind::Design, "Untitled");
    let default_page = document
        .default_page()
        .ok_or(IoError::InvalidValue("document has no pages"))?;
    let mut node_count = 1usize;
    {
        let mut transaction = document.transaction();
        for (index, page) in file.pages.iter().enumerate() {
            let page_id = if index == 0 {
                transaction.rename(default_page, page.name.as_str())?;
                default_page
            } else {
                claim_node(limits, &mut node_count)?;
                transaction.create_page(page.name.as_str())?
            };
            let mut builder = Builder {
                limits,
                node_count: &mut node_count,
                page,
            };
            builder.build_page(&mut transaction, page_id)?;
        }
        transaction.commit()?;
    }
    document.validate()?;
    Ok(document)
}

struct Builder<'a> {
    limits: &'a IoLimits,
    node_count: &'a mut usize,
    page: &'a DrawioPage,
}

struct PageState<'a> {
    limits: &'a IoLimits,
    node_count: &'a mut usize,
    page: &'a DrawioPage,
    cells: BTreeMap<&'a str, &'a DrawioCell>,
    edges: BTreeSet<&'a str>,
    edge_labels: BTreeMap<&'a str, Vec<&'a DrawioCell>>,
    has_children: BTreeSet<&'a str>,
    layers: BTreeMap<&'a str, NodeId>,
    nodes: BTreeMap<&'a str, NodeId>,
    containers: BTreeMap<&'a str, NodeId>,
    depths: BTreeMap<&'a str, usize>,
    placing: BTreeSet<&'a str>,
}

impl<'a> Builder<'a> {
    fn build_page(
        &mut self,
        transaction: &mut Transaction<'_>,
        page_id: NodeId,
    ) -> Result<(), IoError> {
        check_string(self.limits, self.page.name.as_str())?;
        check_string(self.limits, self.page.id.as_str())?;
        check_attributes(self.limits, &self.page.attributes)?;
        transaction.set_source(
            page_id,
            Some(SourceMetadata {
                format: SmolStr::new(DRAWIO_FORMAT),
                external_id: Some(SmolStr::new(self.page.id.as_str())),
                raw: None,
            }),
        )?;
        let page_metadata = object([
            ("id", DataValue::String(self.page.id.clone())),
            ("root_id", DataValue::String(self.page.root_id.clone())),
            ("attributes", strings_to_data(&self.page.attributes)),
        ]);
        transaction.set_plugin_value(page_id, PAGE_KEY, page_metadata)?;
        let mut state = PageState::new(self.limits, &mut *self.node_count, self.page);
        state.build(transaction, page_id)
    }
}

impl<'a> PageState<'a> {
    fn new(limits: &'a IoLimits, node_count: &'a mut usize, page: &'a DrawioPage) -> Self {
        Self {
            limits,
            node_count,
            page,
            cells: BTreeMap::new(),
            edges: BTreeSet::new(),
            edge_labels: BTreeMap::new(),
            has_children: BTreeSet::new(),
            layers: BTreeMap::new(),
            nodes: BTreeMap::new(),
            containers: BTreeMap::new(),
            depths: BTreeMap::new(),
            placing: BTreeSet::new(),
        }
    }

    fn build(&mut self, transaction: &mut Transaction<'_>, page_id: NodeId) -> Result<(), IoError> {
        for cell in &self.page.cells {
            self.cells.insert(cell.id.as_str(), cell);
            if cell.kind == DrawioCellKind::Edge {
                self.edges.insert(cell.id.as_str());
            }
        }
        for cell in &self.page.cells {
            if cell.parent != self.page.root_id && !self.edges.contains(cell.id.as_str()) {
                self.has_children.insert(cell.parent.as_str());
            }
            if self.edges.contains(cell.parent.as_str()) {
                self.edge_labels
                    .entry(cell.parent.as_str())
                    .or_default()
                    .push(cell);
            }
        }
        self.create_layers(transaction, page_id)?;
        for cell in &self.page.cells {
            if self.edges.contains(cell.parent.as_str())
                || self.layers.contains_key(cell.id.as_str())
            {
                continue;
            }
            self.place_cell(transaction, cell.id.as_str(), page_id)?;
        }
        let edge_ids: Vec<&'a str> = self
            .page
            .cells
            .iter()
            .filter(|cell| cell.kind == DrawioCellKind::Edge)
            .map(|cell| cell.id.as_str())
            .collect();
        for edge_id in edge_ids {
            self.place_edge_labels(transaction, edge_id, page_id)?;
        }
        Ok(())
    }

    fn create_layers(
        &mut self,
        transaction: &mut Transaction<'_>,
        page_id: NodeId,
    ) -> Result<(), IoError> {
        if self.page.layers.is_empty() {
            return Ok(());
        }
        if self.page.layers.len() == 1 && self.page.layers[0].visible && !self.page.layers[0].locked
        {
            let layer = &self.page.layers[0];
            check_string(self.limits, layer.id.as_str())?;
            check_string(self.limits, layer.name.as_str())?;
            self.layers.insert(layer.id.as_str(), page_id);
            return Ok(());
        }
        for (index, layer) in self.page.layers.iter().enumerate() {
            check_string(self.limits, layer.id.as_str())?;
            check_string(self.limits, layer.name.as_str())?;
            claim_node(self.limits, self.node_count)?;
            check_depth(self.limits, 1)?;
            let index_value = u64::try_from(index).unwrap_or(u64::MAX);
            let name = if layer.name.is_empty() {
                format!("Layer {}", index_value.saturating_add(1))
            } else {
                layer.name.clone()
            };
            let node = transaction.create_node(Some(page_id), NodeKind::Group, name.as_str())?;
            transaction.set_source(
                node,
                Some(SourceMetadata {
                    format: SmolStr::new(DRAWIO_FORMAT),
                    external_id: Some(SmolStr::new(layer.id.as_str())),
                    raw: None,
                }),
            )?;
            transaction.set_transform(node, Transform::new(0.0, 0.0, 0.0, 0.0))?;
            transaction.set_visible(node, layer.visible)?;
            transaction.set_locked(node, layer.locked)?;
            transaction.set_plugin_value(
                node,
                LAYER_KEY,
                object([
                    ("id", DataValue::String(layer.id.clone())),
                    ("name", DataValue::String(layer.name.clone())),
                ]),
            )?;
            transaction.set_plugin_value(
                node,
                ROLE_KEY,
                DataValue::String(String::from(ROLE_LAYER)),
            )?;
            self.layers.insert(layer.id.as_str(), node);
        }
        Ok(())
    }

    fn default_container(&self, page_id: NodeId) -> NodeId {
        self.layers.values().next().copied().unwrap_or(page_id)
    }

    fn place_cell(
        &mut self,
        transaction: &mut Transaction<'_>,
        cell_id: &'a str,
        page_id: NodeId,
    ) -> Result<NodeId, IoError> {
        if let Some(node) = self.nodes.get(cell_id) {
            return Ok(*node);
        }
        if !self.placing.insert(cell_id) {
            return Err(IoError::InvalidDrawio("cyclic cell hierarchy"));
        }
        let cell = *self
            .cells
            .get(cell_id)
            .ok_or(IoError::InvalidDrawio("cell is missing"))?;
        check_string(self.limits, cell.id.as_str())?;
        check_string(self.limits, cell.value.as_str())?;
        check_string(self.limits, cell.parent.as_str())?;
        check_style(self.limits, &cell.style)?;
        check_attributes(self.limits, &cell.attributes)?;

        let (parent_id, parent_depth) =
            if let Some(layer_node) = self.layers.get(cell.parent.as_str()) {
                (*layer_node, if *layer_node == page_id { 0 } else { 1 })
            } else if self.cells.contains_key(cell.parent.as_str())
                && !self.edges.contains(cell.parent.as_str())
            {
                let parent_node = self.place_cell(transaction, cell.parent.as_str(), page_id)?;
                let depth = self
                    .depths
                    .get(cell.parent.as_str())
                    .copied()
                    .unwrap_or_default();
                (parent_node, depth)
            } else {
                let container = self.default_container(page_id);
                (container, if container == page_id { 0 } else { 1 })
            };
        let depth = parent_depth.saturating_add(1);
        check_depth(self.limits, depth)?;
        let node = if cell.kind == DrawioCellKind::Edge {
            self.build_edge(transaction, parent_id, cell)?
        } else {
            self.build_vertex(transaction, parent_id, cell, depth)?
        };
        self.nodes.insert(cell_id, node);
        self.containers.insert(cell_id, parent_id);
        self.depths.insert(cell_id, depth);
        self.placing.remove(cell_id);
        Ok(node)
    }

    fn build_vertex(
        &mut self,
        transaction: &mut Transaction<'_>,
        parent_id: NodeId,
        cell: &'a DrawioCell,
        depth: usize,
    ) -> Result<NodeId, IoError> {
        let style = &cell.style;
        let shape = shape_name(style);
        let has_children = self.has_children.contains(cell.id.as_str());
        let kind = vertex_kind(shape, style, has_children);
        let label = parse_label(cell.value.as_str(), style);
        check_string(self.limits, label.text.as_str())?;
        let fallback = fallback_name(kind, shape);
        let name = first_line(label.text.as_str()).unwrap_or_else(|| fallback.to_owned());
        check_string(self.limits, name.as_str())?;
        let transform = cell_transform(cell, style);
        claim_node(self.limits, self.node_count)?;
        let node = transaction.create_node(Some(parent_id), kind, name.as_str())?;
        transaction.set_source(
            node,
            Some(SourceMetadata {
                format: SmolStr::new(DRAWIO_FORMAT),
                external_id: Some(SmolStr::new(cell.id.as_str())),
                raw: None,
            }),
        )?;
        transaction.set_transform(node, transform)?;
        transaction.set_visible(node, cell.visible)?;
        if style.flag("locked") {
            transaction.set_locked(node, true)?;
        }
        let opacity = percent(style.number("opacity", 100.0));
        if opacity < 1.0 {
            transaction.set_opacity(node, to_f32(f64::from(opacity)))?;
        }
        if !cell.attributes.is_empty() {
            transaction.set_plugin_value(
                node,
                ATTRIBUTES_KEY,
                strings_to_data(&cell.attributes),
            )?;
        }
        if kind == NodeKind::ShapeWithText {
            transaction.set_plugin_value(node, SHAPE_KEY, DataValue::String(shape.to_owned()))?;
        }
        match kind {
            NodeKind::Text => {
                let color =
                    style_color(style, "fontColor", Some(Color::BLACK)).unwrap_or(Color::BLACK);
                transaction.set_fills(
                    node,
                    vec![Paint {
                        kind: PaintKind::Solid(color),
                        opacity: 1.0,
                        visible: true,
                    }],
                )?;
                transaction.set_text(node, text_payload(&label, style, TextAlign::Left))?;
            }
            NodeKind::Line => {
                let (_, strokes) = shape_paints(style, None, Some(Color::BLACK));
                if !strokes.is_empty() {
                    transaction.set_strokes(node, strokes)?;
                }
            }
            NodeKind::Group => {}
            NodeKind::Frame => {
                let (fills, strokes) = shape_paints(style, Some(Color::WHITE), Some(Color::BLACK));
                if !fills.is_empty() {
                    transaction.set_fills(node, fills)?;
                }
                if !strokes.is_empty() {
                    transaction.set_strokes(node, strokes)?;
                }
            }
            NodeKind::ShapeWithText => {
                let (fills, strokes) = shape_paints(style, Some(Color::WHITE), Some(Color::BLACK));
                if !fills.is_empty() {
                    transaction.set_fills(node, fills)?;
                }
                if !strokes.is_empty() {
                    transaction.set_strokes(node, strokes)?;
                }
                let color =
                    style_color(style, "fontColor", Some(Color::BLACK)).unwrap_or(Color::BLACK);
                transaction.set_plugin_value(
                    node,
                    FONT_COLOR_KEY,
                    DataValue::String(color_hex(color)),
                )?;
                transaction.set_text(node, text_payload(&label, style, TextAlign::Center))?;
            }
            _ => {
                let (fills, strokes) = shape_paints(style, Some(Color::WHITE), Some(Color::BLACK));
                if !fills.is_empty() {
                    transaction.set_fills(node, fills)?;
                }
                if !strokes.is_empty() {
                    transaction.set_strokes(node, strokes)?;
                }
                if kind == NodeKind::Rectangle
                    && style.flag("rounded")
                    && transform.width > 0.0
                    && transform.height > 0.0
                {
                    let limit = transform.width.min(transform.height) * 0.5;
                    let radius = to_f32(
                        (f64::from(transform.width.min(transform.height)) * 0.15)
                            .clamp(0.0, f64::from(limit)),
                    );
                    if radius > 0.0 {
                        transaction.set_corner_radius(node, CornerRadii::uniform(radius))?;
                    }
                }
            }
        }
        if !label.text.is_empty() && !kind.supports_text() {
            self.create_vertex_label(
                transaction,
                parent_id,
                cell,
                kind,
                transform,
                &label,
                style,
                depth,
            )?;
        }
        Ok(node)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "label creation carries the owner cell geometry, text and style"
    )]
    fn create_vertex_label(
        &mut self,
        transaction: &mut Transaction<'_>,
        parent_id: NodeId,
        cell: &'a DrawioCell,
        kind: NodeKind,
        transform: Transform,
        label: &Label,
        style: &DrawioStyle,
        depth: usize,
    ) -> Result<NodeId, IoError> {
        check_depth(self.limits, depth)?;
        let name = first_line(label.text.as_str()).unwrap_or_else(|| String::from("Label"));
        check_string(self.limits, name.as_str())?;
        claim_node(self.limits, self.node_count)?;
        let node = transaction.create_node(Some(parent_id), NodeKind::Text, name.as_str())?;
        transaction.set_source(
            node,
            Some(SourceMetadata {
                format: SmolStr::new(DRAWIO_FORMAT),
                external_id: None,
                raw: None,
            }),
        )?;
        transaction.set_transform(node, transform)?;
        transaction.set_visible(node, cell.visible)?;
        let color = style_color(style, "fontColor", Some(Color::BLACK)).unwrap_or(Color::BLACK);
        transaction.set_fills(
            node,
            vec![Paint {
                kind: PaintKind::Solid(color),
                opacity: 1.0,
                visible: true,
            }],
        )?;
        let align = if kind == NodeKind::Text {
            TextAlign::Left
        } else {
            TextAlign::Center
        };
        transaction.set_text(node, text_payload(label, style, align))?;
        transaction.set_plugin_value(
            node,
            ROLE_KEY,
            DataValue::String(String::from(ROLE_VERTEX_LABEL)),
        )?;
        transaction.set_plugin_value(node, LABEL_OF_KEY, DataValue::String(cell.id.clone()))?;
        Ok(node)
    }

    fn build_edge(
        &mut self,
        transaction: &mut Transaction<'_>,
        parent_id: NodeId,
        cell: &'a DrawioCell,
    ) -> Result<NodeId, IoError> {
        let style = &cell.style;
        let label = parse_label(cell.value.as_str(), style);
        check_string(self.limits, label.text.as_str())?;
        let name = first_line(label.text.as_str()).unwrap_or_else(|| String::from("Connector"));
        check_string(self.limits, name.as_str())?;
        claim_node(self.limits, self.node_count)?;
        let node = transaction.create_node(Some(parent_id), NodeKind::Connector, name.as_str())?;
        transaction.set_source(
            node,
            Some(SourceMetadata {
                format: SmolStr::new(DRAWIO_FORMAT),
                external_id: Some(SmolStr::new(cell.id.as_str())),
                raw: None,
            }),
        )?;
        let transform = Transform::new(
            to_f32(cell.geometry.x),
            to_f32(cell.geometry.y),
            to_dimension(cell.geometry.width),
            to_dimension(cell.geometry.height),
        );
        transaction.set_transform(node, transform)?;
        transaction.set_visible(node, cell.visible)?;
        let opacity = percent(style.number("opacity", 100.0));
        if opacity < 1.0 {
            transaction.set_opacity(node, to_f32(f64::from(opacity)))?;
        }
        let (_, strokes) = shape_paints(style, None, Some(Color::BLACK));
        if !strokes.is_empty() {
            transaction.set_strokes(node, strokes)?;
        }
        if !cell.attributes.is_empty() {
            transaction.set_plugin_value(
                node,
                ATTRIBUTES_KEY,
                strings_to_data(&cell.attributes),
            )?;
        }
        let source = cell
            .source
            .clone()
            .map_or(DataValue::Null, DataValue::String);
        let target = cell
            .target
            .clone()
            .map_or(DataValue::Null, DataValue::String);
        transaction.set_plugin_value(
            node,
            EDGE_KEY,
            object([
                ("source", source),
                ("target", target),
                ("value", DataValue::String(label.text.clone())),
                ("geometry", geometry_to_data(&cell.geometry)),
            ]),
        )?;
        Ok(node)
    }

    fn place_edge_labels(
        &mut self,
        transaction: &mut Transaction<'_>,
        edge_id: &'a str,
        page_id: NodeId,
    ) -> Result<(), IoError> {
        let Some(labels) = self.edge_labels.get(edge_id).cloned() else {
            return Ok(());
        };
        let container = self
            .containers
            .get(edge_id)
            .copied()
            .unwrap_or_else(|| self.default_container(page_id));
        let edge_depth = self
            .depths
            .get(edge_id)
            .copied()
            .unwrap_or_else(|| if container == page_id { 1 } else { 2 });
        for label_cell in labels {
            check_string(self.limits, label_cell.id.as_str())?;
            check_string(self.limits, label_cell.value.as_str())?;
            check_style(self.limits, &label_cell.style)?;
            check_depth(self.limits, edge_depth)?;
            let label = parse_label(label_cell.value.as_str(), &label_cell.style);
            check_string(self.limits, label.text.as_str())?;
            let name =
                first_line(label.text.as_str()).unwrap_or_else(|| String::from("Edge label"));
            check_string(self.limits, name.as_str())?;
            claim_node(self.limits, self.node_count)?;
            let node = transaction.create_node(Some(container), NodeKind::Text, name.as_str())?;
            transaction.set_source(
                node,
                Some(SourceMetadata {
                    format: SmolStr::new(DRAWIO_FORMAT),
                    external_id: Some(SmolStr::new(label_cell.id.as_str())),
                    raw: None,
                }),
            )?;
            transaction.set_transform(
                node,
                Transform::new(
                    to_f32(label_cell.geometry.x),
                    to_f32(label_cell.geometry.y),
                    to_dimension(label_cell.geometry.width),
                    to_dimension(label_cell.geometry.height),
                ),
            )?;
            transaction.set_visible(node, label_cell.visible)?;
            let color = style_color(&label_cell.style, "fontColor", Some(Color::BLACK))
                .unwrap_or(Color::BLACK);
            transaction.set_fills(
                node,
                vec![Paint {
                    kind: PaintKind::Solid(color),
                    opacity: 1.0,
                    visible: true,
                }],
            )?;
            transaction.set_text(
                node,
                text_payload(&label, &label_cell.style, TextAlign::Center),
            )?;
            transaction.set_plugin_value(
                node,
                ROLE_KEY,
                DataValue::String(String::from(ROLE_EDGE_LABEL)),
            )?;
            transaction.set_plugin_value(
                node,
                EDGE_LABEL_OF_KEY,
                DataValue::String(edge_id.to_owned()),
            )?;
            transaction.set_plugin_value(
                node,
                GEOMETRY_KEY,
                geometry_to_data(&label_cell.geometry),
            )?;
            self.nodes.insert(label_cell.id.as_str(), node);
            self.containers.insert(label_cell.id.as_str(), container);
            self.depths.insert(label_cell.id.as_str(), edge_depth);
        }
        Ok(())
    }
}

struct Label {
    text: String,
}

fn parse_label(value: &str, style: &DrawioStyle) -> Label {
    if style.flag("html") {
        Label {
            text: strip_html(value),
        }
    } else {
        Label {
            text: value.to_owned(),
        }
    }
}

fn strip_html(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '<' {
            let mut tag = String::new();
            for next in chars.by_ref() {
                if next == '>' {
                    break;
                }
                tag.push(next);
            }
            let tag = tag.trim().to_ascii_lowercase();
            let line_break = tag == "br" || tag.starts_with("br ") || tag.starts_with("br/");
            let block_end = matches!(
                tag.as_str(),
                "/div" | "/p" | "/li" | "/tr" | "/h1" | "/h2" | "/h3" | "/h4" | "/h5" | "/h6"
            );
            if line_break || (block_end && !output.is_empty() && !output.ends_with('\n')) {
                output.push('\n');
            }
            continue;
        }
        output.push(character);
    }
    output.trim_end_matches([' ', '\n']).to_owned()
}

fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

fn shape_name(style: &DrawioStyle) -> &str {
    if let Some(shape) = style.value("shape")
        && !shape.is_empty()
    {
        return shape;
    }
    for name in &style.names {
        if is_shape_name(name) {
            return name.as_str();
        }
    }
    "rectangle"
}

fn is_shape_name(name: &str) -> bool {
    matches!(
        name,
        "rectangle"
            | "label"
            | "ellipse"
            | "doubleEllipse"
            | "rhombus"
            | "triangle"
            | "parallelogram"
            | "trapezoid"
            | "hexagon"
            | "cylinder"
            | "cylinder3"
            | "datastore"
            | "document"
            | "process"
            | "manualInput"
            | "internalStorage"
            | "step"
            | "note"
            | "folder"
            | "cross"
            | "singleArrow"
            | "callout"
            | "sumEllipse"
            | "orEllipse"
            | "text"
            | "swimlane"
            | "group"
            | "image"
            | "line"
    ) || name.starts_with("mxgraph.")
}

fn vertex_kind(shape: &str, style: &DrawioStyle, has_children: bool) -> NodeKind {
    if shape == "group" {
        return NodeKind::Group;
    }
    if shape == "swimlane" || style.flag("container") {
        return NodeKind::Frame;
    }
    if shape == "text" {
        return if has_children {
            NodeKind::Frame
        } else {
            NodeKind::Text
        };
    }
    if has_children {
        return if matches!(
            shape,
            "rectangle" | "label" | "image" | "ellipse" | "doubleEllipse" | "line"
        ) {
            NodeKind::Frame
        } else {
            NodeKind::Group
        };
    }
    match shape {
        "line" => NodeKind::Line,
        "ellipse" | "doubleEllipse" => NodeKind::Ellipse,
        "rectangle" | "label" | "image" => NodeKind::Rectangle,
        "group" => NodeKind::Group,
        "text" => NodeKind::Text,
        "swimlane" => NodeKind::Frame,
        _ => NodeKind::ShapeWithText,
    }
}

fn fallback_name(kind: NodeKind, shape: &str) -> String {
    match kind {
        NodeKind::Text => String::from("Text"),
        NodeKind::Group => String::from("Group"),
        NodeKind::Frame => String::from("Frame"),
        NodeKind::Ellipse => String::from("Ellipse"),
        NodeKind::Rectangle => String::from("Rectangle"),
        NodeKind::Line => String::from("Line"),
        NodeKind::ShapeWithText => {
            if shape.is_empty() || shape == "rectangle" {
                String::from("Shape")
            } else {
                shape.to_owned()
            }
        }
        _ => kind.default_name().to_owned(),
    }
}

fn cell_transform(cell: &DrawioCell, style: &DrawioStyle) -> Transform {
    let turn = style.number("rotation", 0.0);
    let flip_h = style.flag("flipH");
    let flip_v = style.flag("flipV");
    let rotation = if flip_h != flip_v { -turn } else { turn };
    Transform::new(
        to_f32(cell.geometry.x),
        to_f32(cell.geometry.y),
        to_dimension(cell.geometry.width),
        to_dimension(cell.geometry.height),
    )
    .with_rotation(to_f32(rotation))
}

fn style_color(style: &DrawioStyle, key: &str, fallback: Option<Color>) -> Option<Color> {
    match style.value(key) {
        None | Some("default") => fallback,
        Some("none") => None,
        Some(value) => parse_color(value).or(fallback),
    }
}

fn percent(value: f64) -> f32 {
    to_f32((value / 100.0).clamp(0.0, 1.0))
}

fn dash_of(style: &DrawioStyle, weight: f64) -> Vec<f32> {
    if !style.flag("dashed") {
        return Vec::new();
    }
    let pattern = style.value("dashPattern").unwrap_or("3 3");
    let parsed: Vec<f32> = pattern
        .split_whitespace()
        .filter_map(|part| part.parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
        .map(|value| to_f32(value * weight))
        .collect();
    if parsed.is_empty() {
        vec![to_f32(3.0 * weight), to_f32(3.0 * weight)]
    } else {
        parsed
    }
}

fn shape_paints(
    style: &DrawioStyle,
    default_fill: Option<Color>,
    default_stroke: Option<Color>,
) -> (Vec<Paint>, Vec<Stroke>) {
    let fill = style_color(style, "fillColor", default_fill);
    let stroke = style_color(style, "strokeColor", default_stroke);
    let weight = style.number("strokeWidth", 1.0);
    let fills = fill
        .map(|color| {
            vec![Paint {
                kind: PaintKind::Solid(color),
                opacity: percent(style.number("fillOpacity", 100.0)),
                visible: true,
            }]
        })
        .unwrap_or_default();
    let strokes = if let Some(color) = stroke
        && weight.is_finite()
        && weight > 0.0
    {
        vec![Stroke {
            paint: Paint {
                kind: PaintKind::Solid(color),
                opacity: percent(style.number("strokeOpacity", 100.0)),
                visible: true,
            },
            weight: to_f32(weight),
            align: StrokeAlign::Center,
            cap: StrokeCap::Butt,
            join: StrokeJoin::Miter,
            dash_pattern: dash_of(style, weight),
            visible: true,
        }]
    } else {
        Vec::new()
    };
    (fills, strokes)
}

fn text_payload(label: &Label, style: &DrawioStyle, default_align: TextAlign) -> TextPayload {
    let font_size = style.number("fontSize", 12.0);
    let font_size = if font_size.is_finite() && font_size > 0.0 {
        to_f32(font_size)
    } else {
        12.0
    };
    let bits = style
        .value("fontStyle")
        .and_then(|value| value.trim().parse::<i64>().ok())
        .unwrap_or(0);
    let bold = bits & 1 != 0;
    let italic = bits & 2 != 0;
    let align = match style.value("align").unwrap_or("left") {
        "center" => TextAlign::Center,
        "right" => TextAlign::Right,
        "justify" | "justified" => TextAlign::Justified,
        "left" => TextAlign::Left,
        _ => default_align,
    };
    let vertical_align = match style.value("verticalAlign").unwrap_or("middle") {
        "top" => VerticalAlign::Top,
        "bottom" => VerticalAlign::Bottom,
        "middle" | "center" => VerticalAlign::Center,
        _ => VerticalAlign::Center,
    };
    let wrap = if style.value("whiteSpace") == Some("wrap") {
        TextWrap::Word
    } else {
        TextWrap::NoWrap
    };
    TextPayload {
        content: Arc::from(label.text.as_str()),
        font_family: SmolStr::new(font_family(style)),
        font_size,
        font_weight: if bold { 700 } else { 400 },
        italic,
        letter_spacing: 0.0,
        line_height: None,
        align,
        vertical_align,
        wrap,
        auto_resize: TextAutoResize::None,
        ..TextPayload::default()
    }
}

fn font_family(style: &DrawioStyle) -> String {
    let raw = style.value("fontFamily").unwrap_or("Inter");
    let first = raw.split(',').next().unwrap_or("Inter").trim();
    let first = first.trim_matches('"').trim_matches('\'').trim();
    if first.is_empty() {
        String::from("Inter")
    } else {
        first.to_owned()
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the channel is clamped to 0..=1 before scaling and rounding into u8"
)]
fn channel_to_u8(value: f32) -> u8 {
    (f64::from(value.clamp(0.0, 1.0)) * 255.0).round() as u8
}

fn color_hex(color: Color) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        channel_to_u8(color.r),
        channel_to_u8(color.g),
        channel_to_u8(color.b)
    )
}

fn claim_node(limits: &IoLimits, node_count: &mut usize) -> Result<(), IoError> {
    let next = node_count.saturating_add(1);
    check_limit("nodes", next, limits.max_nodes)?;
    *node_count = next;
    Ok(())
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

fn check_style(limits: &IoLimits, style: &DrawioStyle) -> Result<(), IoError> {
    let entries = style.names.len().saturating_add(style.values.len());
    check_limit("style entries", entries, limits.max_style_entries)?;
    for value in style.values.values() {
        check_string(limits, value)?;
    }
    for name in &style.names {
        check_string(limits, name)?;
    }
    Ok(())
}

fn check_attributes(
    limits: &IoLimits,
    attributes: &BTreeMap<String, String>,
) -> Result<(), IoError> {
    check_limit("style entries", attributes.len(), limits.max_style_entries)?;
    for (key, value) in attributes {
        check_string(limits, key)?;
        check_string(limits, value)?;
    }
    Ok(())
}
