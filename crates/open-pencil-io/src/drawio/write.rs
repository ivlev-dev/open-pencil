use std::collections::{BTreeMap, BTreeSet};

use open_pencil_graph::{
    Color, Document, Node, NodeId, NodeKind, PaintKind, Stroke, TextAlign, TextPayload,
    VerticalAlign,
};

use super::meta::{
    EDGE_KEY, EDGE_LABEL_OF_KEY, FONT_COLOR_KEY, GEOMETRY_KEY, LABEL_OF_KEY, LAYER_KEY, PAGE_KEY,
    ROLE_EDGE_LABEL, ROLE_KEY, ROLE_LAYER, ROLE_VERTEX_LABEL, SHAPE_KEY, data_object, data_str,
    external_id, field, geometry_from_data, plugin, plugin_str, strings_from_data,
};
use super::model::{DrawioGeometry, DrawioPoint, DrawioStyle};
use crate::svg::parse_color;
use crate::{IoError, IoLimits};

pub(super) fn write_drawio(document: &Document, limits: &IoLimits) -> Result<Vec<u8>, IoError> {
    document.validate()?;
    check_limit("pages", document.pages().len(), limits.max_pages)?;
    check_limit("nodes", document.node_count(), limits.max_nodes)?;
    let mut out = String::from("<mxfile host=\"OpenPencil\">");
    for (index, page_id) in document.pages().iter().enumerate() {
        let page = document
            .get(*page_id)
            .ok_or(IoError::InvalidValue("document page is missing"))?;
        let writer = PageWriter::new(document, page, index)?;
        writer.write(&mut out)?;
    }
    out.push_str("</mxfile>");
    let bytes = out.into_bytes();
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > limits.max_output_bytes {
        return Err(IoError::OutputTooLarge {
            actual,
            limit: limits.max_output_bytes,
        });
    }
    Ok(bytes)
}

struct Ids {
    assigned: BTreeMap<NodeId, String>,
    by_external: BTreeMap<String, String>,
    used: BTreeSet<String>,
    next: u64,
}

impl Ids {
    fn new(root_id: &str, has_layers: bool, default_layer: &str) -> Self {
        let mut used = BTreeSet::new();
        used.insert(root_id.to_owned());
        if !has_layers {
            used.insert(default_layer.to_owned());
        }
        Self {
            assigned: BTreeMap::new(),
            by_external: BTreeMap::new(),
            used,
            next: 2,
        }
    }

    fn allocate(&mut self, preferred: Option<&str>) -> String {
        if let Some(preferred) = preferred
            && !preferred.is_empty()
            && !self.used.contains(preferred)
        {
            self.used.insert(preferred.to_owned());
            return preferred.to_owned();
        }
        loop {
            let candidate = self.next.to_string();
            self.next = self.next.saturating_add(1);
            if !self.used.contains(&candidate) {
                self.used.insert(candidate.clone());
                return candidate;
            }
        }
    }

    fn assign(&mut self, document: &Document, node_id: NodeId) {
        let Some(node) = document.get(node_id) else {
            return;
        };
        if plugin_str(node, ROLE_KEY) == Some(ROLE_VERTEX_LABEL) {
            return;
        }
        let preferred = preferred_id(node);
        let id = self.allocate(preferred.as_deref());
        if let Some(external) = external_id(node)
            && !external.is_empty()
        {
            self.by_external
                .entry(external.to_owned())
                .or_insert_with(|| id.clone());
        }
        self.assigned.insert(node_id, id);
        for child in &node.children {
            self.assign(document, *child);
        }
    }
}

fn preferred_id(node: &Node) -> Option<String> {
    if plugin_str(node, ROLE_KEY) == Some(ROLE_LAYER)
        && let Some(meta) = plugin(node, LAYER_KEY).and_then(data_object)
        && let Some(id) = field(meta, "id").and_then(data_str)
        && !id.is_empty()
    {
        return Some(id.to_owned());
    }
    external_id(node)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

struct PageWriter<'a> {
    document: &'a Document,
    page: &'a Node,
    index: usize,
    ids: Ids,
    label_for: BTreeMap<String, NodeId>,
    edge_labels: BTreeMap<String, Vec<NodeId>>,
    layer_nodes: Vec<NodeId>,
    default_layer_id: String,
}

impl<'a> PageWriter<'a> {
    fn new(document: &'a Document, page: &'a Node, index: usize) -> Result<Self, IoError> {
        let page_id = page.id;
        let layer_nodes: Vec<NodeId> = page
            .children
            .iter()
            .copied()
            .filter(|child| {
                document
                    .get(*child)
                    .is_some_and(|node| plugin_str(node, ROLE_KEY) == Some(ROLE_LAYER))
            })
            .collect();
        let (root_id, _diagram_id, _attributes) = page_meta(page, index);
        let default_layer_id = if root_id == "1" {
            String::from("2")
        } else {
            String::from("1")
        };
        let mut ids = Ids::new(&root_id, !layer_nodes.is_empty(), &default_layer_id);
        for child in &page.children {
            ids.assign(document, *child);
        }
        let mut label_for = BTreeMap::new();
        let mut edge_labels: BTreeMap<String, Vec<NodeId>> = BTreeMap::new();
        for id in document.subtree_ids(page_id) {
            if id == page_id {
                continue;
            }
            let Some(node) = document.get(id) else {
                continue;
            };
            if plugin_str(node, ROLE_KEY) == Some(ROLE_VERTEX_LABEL)
                && let Some(target) = plugin_str(node, LABEL_OF_KEY)
            {
                label_for.insert(target.to_owned(), id);
            }
            if let Some(target) = plugin_str(node, EDGE_LABEL_OF_KEY) {
                edge_labels.entry(target.to_owned()).or_default().push(id);
            }
        }
        Ok(Self {
            document,
            page,
            index,
            ids,
            label_for,
            edge_labels,
            layer_nodes,
            default_layer_id,
        })
    }

    fn write(&self, out: &mut String) -> Result<(), IoError> {
        let (root_id, diagram_id, attributes) = page_meta(self.page, self.index);
        out.push_str("<diagram id=\"");
        push_escaped_attr(out, &diagram_id)?;
        out.push_str("\" name=\"");
        push_escaped_attr(out, self.page.name.as_str())?;
        out.push_str("\"><mxGraphModel");
        if attributes.is_empty() {
            push_attr(out, "grid", "1")?;
            push_attr(out, "gridSize", "10")?;
        } else {
            for (key, value) in &attributes {
                push_attr(out, key, value)?;
            }
        }
        out.push_str("><root>");
        out.push_str("<mxCell id=\"");
        push_escaped_attr(out, &root_id)?;
        out.push_str("\"/>");
        if self.layer_nodes.is_empty() {
            out.push_str("<mxCell id=\"");
            push_escaped_attr(out, &self.default_layer_id)?;
            out.push_str("\" parent=\"");
            push_escaped_attr(out, &root_id)?;
            out.push_str("\"/>");
            self.emit_children(self.page.id, &self.default_layer_id, out)?;
        } else {
            let mut first_layer_cell = None;
            for layer_id in &self.layer_nodes {
                let Some(layer) = self.document.get(*layer_id) else {
                    continue;
                };
                let cell_id = self
                    .ids
                    .assigned
                    .get(layer_id)
                    .cloned()
                    .unwrap_or_else(|| self.default_layer_id.clone());
                if first_layer_cell.is_none() {
                    first_layer_cell = Some(cell_id.clone());
                }
                let (name, _) = layer_meta(layer);
                out.push_str("<mxCell id=\"");
                push_escaped_attr(out, &cell_id)?;
                out.push('"');
                if !name.is_empty() {
                    push_attr(out, "value", &name)?;
                }
                if layer.locked {
                    push_attr(out, "style", "locked=1;")?;
                }
                if !layer.visible {
                    push_attr(out, "visible", "0")?;
                }
                push_attr(out, "parent", &root_id)?;
                out.push_str("/>");
                self.emit_children(*layer_id, &cell_id, out)?;
            }
            let fallback = first_layer_cell.unwrap_or_else(|| self.default_layer_id.clone());
            for child in &self.page.children {
                if self.layer_nodes.contains(child) {
                    continue;
                }
                self.emit_node(*child, &fallback, out)?;
            }
        }
        out.push_str("</root></mxGraphModel></diagram>");
        Ok(())
    }

    fn emit_children(
        &self,
        parent_id: NodeId,
        parent_cell_id: &str,
        out: &mut String,
    ) -> Result<(), IoError> {
        let Some(parent) = self.document.get(parent_id) else {
            return Ok(());
        };
        for child in &parent.children {
            self.emit_node(*child, parent_cell_id, out)?;
        }
        Ok(())
    }

    fn emit_node(
        &self,
        node_id: NodeId,
        parent_cell_id: &str,
        out: &mut String,
    ) -> Result<(), IoError> {
        let Some(node) = self.document.get(node_id) else {
            return Ok(());
        };
        let role = plugin_str(node, ROLE_KEY);
        if matches!(role, Some(ROLE_VERTEX_LABEL) | Some(ROLE_EDGE_LABEL)) {
            return Ok(());
        }
        let Some(cell_id) = self.ids.assigned.get(&node_id).cloned() else {
            return Ok(());
        };
        if node.kind == NodeKind::Connector {
            self.emit_edge(node, &cell_id, parent_cell_id, out)?;
            return Ok(());
        }
        self.emit_vertex(node, &cell_id, parent_cell_id, out)?;
        if node.kind.can_have_children() {
            self.emit_children(node_id, &cell_id, out)?;
        }
        Ok(())
    }

    fn emit_vertex(
        &self,
        node: &Node,
        cell_id: &str,
        parent_cell_id: &str,
        out: &mut String,
    ) -> Result<(), IoError> {
        let value = shape_value(node, &self.label_for, self.document);
        let mut style = DrawioStyle::default();
        let mut geometry = vertex_geometry(node);
        match node.kind {
            NodeKind::Text => {
                style.names.push(String::from("text"));
                if let Some(payload) = node.text.as_deref() {
                    add_font_values(&mut style.values, payload, solid_fill_color(node));
                }
                add_common_values(&mut style.values, node);
            }
            NodeKind::Rectangle => {
                if node.corner_radius.top_left > 0.0
                    || node.corner_radius.top_right > 0.0
                    || node.corner_radius.bottom_right > 0.0
                    || node.corner_radius.bottom_left > 0.0
                {
                    style
                        .values
                        .insert(String::from("rounded"), String::from("1"));
                }
                add_paint_values(&mut style.values, node, true);
                add_common_values(&mut style.values, node);
                add_label_font_values(&mut style.values, node, &self.label_for, self.document);
            }
            NodeKind::Ellipse => {
                style.names.push(String::from("ellipse"));
                add_paint_values(&mut style.values, node, true);
                add_common_values(&mut style.values, node);
                add_label_font_values(&mut style.values, node, &self.label_for, self.document);
            }
            NodeKind::Line => {
                style.names.push(String::from("line"));
                add_paint_values(&mut style.values, node, false);
                add_common_values(&mut style.values, node);
            }
            NodeKind::Group => {
                style.names.push(String::from("group"));
                add_common_values(&mut style.values, node);
            }
            NodeKind::ShapeWithText => {
                let shape = plugin_str(node, SHAPE_KEY).unwrap_or("rhombus");
                style.values.insert(String::from("shape"), shape.to_owned());
                add_paint_values(&mut style.values, node, true);
                add_common_values(&mut style.values, node);
                if let Some(payload) = node.text.as_deref() {
                    let color = plugin_str(node, FONT_COLOR_KEY)
                        .and_then(parse_color)
                        .or(Some(Color::BLACK));
                    add_font_values(&mut style.values, payload, color);
                }
            }
            NodeKind::Frame => {
                style
                    .values
                    .insert(String::from("container"), String::from("1"));
                add_paint_values(&mut style.values, node, true);
                add_common_values(&mut style.values, node);
                add_label_font_values(&mut style.values, node, &self.label_for, self.document);
            }
            NodeKind::Section => {
                style.names.push(String::from("swimlane"));
                add_paint_values(&mut style.values, node, true);
                add_common_values(&mut style.values, node);
                add_label_font_values(&mut style.values, node, &self.label_for, self.document);
            }
            _ => {
                add_paint_values(&mut style.values, node, true);
                add_common_values(&mut style.values, node);
                if let Some(payload) = node.text.as_deref() {
                    add_font_values(&mut style.values, payload, solid_fill_color(node));
                }
            }
        }
        if node.transform.rotation != 0.0 {
            style.values.insert(
                String::from("rotation"),
                format_number(f64::from(node.transform.rotation)),
            );
        }
        if geometry.width < 0.0 {
            geometry.width = 0.0;
        }
        if geometry.height < 0.0 {
            geometry.height = 0.0;
        }
        emit_vertex_cell(
            out,
            cell_id,
            parent_cell_id,
            &value,
            &style.format(),
            &geometry,
            node.visible,
        )
    }

    fn emit_edge(
        &self,
        node: &Node,
        cell_id: &str,
        parent_cell_id: &str,
        out: &mut String,
    ) -> Result<(), IoError> {
        let metadata = plugin(node, EDGE_KEY).and_then(data_object);
        let geometry = metadata
            .and_then(|map| field(map, "geometry"))
            .and_then(geometry_from_data)
            .unwrap_or_else(|| {
                let mut geometry = vertex_geometry(node);
                geometry.relative = true;
                geometry
            });
        let source = metadata
            .and_then(|map| field(map, "source"))
            .and_then(data_str)
            .and_then(|value| self.ids.by_external.get(value).cloned());
        let target = metadata
            .and_then(|map| field(map, "target"))
            .and_then(data_str)
            .and_then(|value| self.ids.by_external.get(value).cloned());
        let value = metadata
            .and_then(|map| field(map, "value"))
            .and_then(data_str)
            .map(str::to_owned)
            .unwrap_or_else(|| {
                if external_id(node).is_some() || node.name.as_str() == "Connector" {
                    String::new()
                } else {
                    node.name.to_string()
                }
            });
        let mut style = DrawioStyle::default();
        if !geometry.points.is_empty() {
            style.values.insert(
                String::from("edgeStyle"),
                String::from("orthogonalEdgeStyle"),
            );
        }
        add_paint_values(&mut style.values, node, false);
        add_common_values(&mut style.values, node);
        out.push_str("<mxCell id=\"");
        push_escaped_attr(out, cell_id)?;
        out.push('"');
        if !value.is_empty() {
            push_attr(out, "value", &value)?;
        }
        let style_text = style.format();
        if !style_text.is_empty() {
            push_attr(out, "style", &style_text)?;
        }
        push_attr(out, "edge", "1")?;
        if !node.visible {
            push_attr(out, "visible", "0")?;
        }
        push_attr(out, "parent", parent_cell_id)?;
        if let Some(source) = &source {
            push_attr(out, "source", source)?;
        }
        if let Some(target) = &target {
            push_attr(out, "target", target)?;
        }
        out.push('>');
        push_geometry(out, &geometry)?;
        out.push_str("</mxCell>");
        if let Some(external) = external_id(node)
            && let Some(labels) = self.edge_labels.get(external)
        {
            for label_id in labels {
                self.emit_edge_label(*label_id, cell_id, out)?;
            }
        }
        Ok(())
    }

    fn emit_edge_label(
        &self,
        label_id: NodeId,
        edge_cell_id: &str,
        out: &mut String,
    ) -> Result<(), IoError> {
        let Some(label) = self.document.get(label_id) else {
            return Ok(());
        };
        let Some(cell_id) = self.ids.assigned.get(&label_id).cloned() else {
            return Ok(());
        };
        let value = label
            .text
            .as_deref()
            .map(|payload| payload.content.to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| label.name.to_string());
        let mut style = DrawioStyle::default();
        style.names.push(String::from("edgeLabel"));
        if let Some(payload) = label.text.as_deref() {
            add_font_values(&mut style.values, payload, solid_fill_color(label));
        }
        add_common_values(&mut style.values, label);
        let mut geometry = plugin(label, GEOMETRY_KEY)
            .and_then(geometry_from_data)
            .unwrap_or_else(|| {
                let mut geometry = vertex_geometry(label);
                geometry.relative = true;
                geometry
            });
        geometry.relative = true;
        emit_vertex_cell(
            out,
            &cell_id,
            edge_cell_id,
            &value,
            &style.format(),
            &geometry,
            label.visible,
        )
    }
}

fn page_meta(page: &Node, index: usize) -> (String, String, BTreeMap<String, String>) {
    let metadata = plugin(page, PAGE_KEY).and_then(data_object);
    let root_id = metadata
        .and_then(|map| field(map, "root_id"))
        .and_then(data_str)
        .filter(|value| !value.is_empty())
        .unwrap_or("0")
        .to_owned();
    let page_index = u64::try_from(index).unwrap_or(u64::MAX);
    let diagram_id = metadata
        .and_then(|map| field(map, "id"))
        .and_then(data_str)
        .filter(|value| !value.is_empty())
        .or_else(|| external_id(page))
        .map_or_else(
            || format!("page-{}", page_index.saturating_add(1)),
            str::to_owned,
        );
    let attributes = metadata
        .and_then(|map| field(map, "attributes"))
        .map(strings_from_data)
        .unwrap_or_default();
    (root_id, diagram_id, attributes)
}

fn layer_meta(node: &Node) -> (String, String) {
    let metadata = plugin(node, LAYER_KEY).and_then(data_object);
    let id = metadata
        .and_then(|map| field(map, "id"))
        .and_then(data_str)
        .filter(|value| !value.is_empty())
        .unwrap_or("")
        .to_owned();
    let name = metadata
        .and_then(|map| field(map, "name"))
        .and_then(data_str)
        .map_or_else(|| node.name.to_string(), str::to_owned);
    (name, id)
}

fn shape_value(node: &Node, labels: &BTreeMap<String, NodeId>, document: &Document) -> String {
    if node.kind.supports_text()
        && let Some(payload) = node.text.as_deref()
        && !payload.content.is_empty()
    {
        return payload.content.to_string();
    }
    if let Some(external) = external_id(node)
        && let Some(label_id) = labels.get(external)
        && let Some(label) = document.get(*label_id)
        && let Some(payload) = label.text.as_deref()
        && !payload.content.is_empty()
    {
        return payload.content.to_string();
    }
    if external_id(node).is_some() {
        return String::new();
    }
    if node.name.as_str() == node.kind.default_name() {
        String::new()
    } else {
        node.name.to_string()
    }
}

fn add_label_font_values(
    values: &mut BTreeMap<String, String>,
    node: &Node,
    labels: &BTreeMap<String, NodeId>,
    document: &Document,
) {
    if let Some(external) = external_id(node)
        && let Some(label_id) = labels.get(external)
        && let Some(label) = document.get(*label_id)
        && let Some(payload) = label.text.as_deref()
    {
        add_font_values(values, payload, solid_fill_color(label));
    }
}

fn add_paint_values(values: &mut BTreeMap<String, String>, node: &Node, include_fill: bool) {
    if include_fill {
        match first_solid_fill(node) {
            Some((color, opacity)) => {
                values.insert(String::from("fillColor"), color_hex(color));
                if opacity < 1.0 {
                    values.insert(
                        String::from("fillOpacity"),
                        format_number(f64::from(opacity) * 100.0),
                    );
                }
            }
            None => {
                values.insert(String::from("fillColor"), String::from("none"));
            }
        }
    }
    match first_stroke(node) {
        Some((color, weight, dash, opacity)) => {
            values.insert(String::from("strokeColor"), color_hex(color));
            if (weight - 1.0).abs() > 1.0e-6 {
                values.insert(
                    String::from("strokeWidth"),
                    format_number(f64::from(weight)),
                );
            }
            if !dash.is_empty() {
                values.insert(String::from("dashed"), String::from("1"));
                let weight = if weight > 0.0 { f64::from(weight) } else { 1.0 };
                let pattern: Vec<String> = dash
                    .iter()
                    .map(|value| format_number(f64::from(*value) / weight))
                    .collect();
                values.insert(String::from("dashPattern"), pattern.join(" "));
            }
            if opacity < 1.0 {
                values.insert(
                    String::from("strokeOpacity"),
                    format_number(f64::from(opacity) * 100.0),
                );
            }
        }
        None => {
            values.insert(String::from("strokeColor"), String::from("none"));
        }
    }
}

fn add_common_values(values: &mut BTreeMap<String, String>, node: &Node) {
    if node.opacity < 1.0 {
        values.insert(
            String::from("opacity"),
            format_number(f64::from(node.opacity) * 100.0),
        );
    }
    if node.locked {
        values.insert(String::from("locked"), String::from("1"));
    }
}

fn add_font_values(
    values: &mut BTreeMap<String, String>,
    payload: &TextPayload,
    color: Option<Color>,
) {
    values.insert(
        String::from("fontSize"),
        format_number(f64::from(payload.font_size)),
    );
    if payload.font_family.as_str() != "Inter" {
        values.insert(String::from("fontFamily"), payload.font_family.to_string());
    }
    if let Some(color) = color {
        values.insert(String::from("fontColor"), color_hex(color));
    }
    let bits = u8::from(payload.font_weight >= 600) | (u8::from(payload.italic) << 1);
    if bits != 0 {
        values.insert(String::from("fontStyle"), bits.to_string());
    }
    let align = match payload.align {
        TextAlign::Center => "center",
        TextAlign::Right => "right",
        TextAlign::Left | TextAlign::Justified => "left",
    };
    values.insert(String::from("align"), align.to_owned());
    let vertical = match payload.vertical_align {
        VerticalAlign::Top => "top",
        VerticalAlign::Center => "center",
        VerticalAlign::Bottom => "bottom",
    };
    values.insert(String::from("verticalAlign"), vertical.to_owned());
}

fn first_solid_fill(node: &Node) -> Option<(Color, f32)> {
    node.fills.iter().find_map(|paint| {
        if !paint.visible {
            return None;
        }
        match paint.kind {
            PaintKind::Solid(color) => Some((color, paint.opacity)),
            _ => None,
        }
    })
}

fn solid_fill_color(node: &Node) -> Option<Color> {
    first_solid_fill(node).map(|(color, _)| color)
}

fn first_stroke(node: &Node) -> Option<(Color, f32, &[f32], f32)> {
    node.strokes.iter().find_map(|stroke: &Stroke| {
        if !stroke.visible || !stroke.paint.visible {
            return None;
        }
        match stroke.paint.kind {
            PaintKind::Solid(color) => Some((
                color,
                stroke.weight,
                stroke.dash_pattern.as_slice(),
                stroke.paint.opacity,
            )),
            _ => None,
        }
    })
}

fn vertex_geometry(node: &Node) -> DrawioGeometry {
    DrawioGeometry {
        x: f64::from(node.transform.x),
        y: f64::from(node.transform.y),
        width: f64::from(node.transform.width),
        height: f64::from(node.transform.height),
        relative: false,
        points: Vec::new(),
        source_point: None,
        target_point: None,
        offset: None,
    }
}

fn emit_vertex_cell(
    out: &mut String,
    cell_id: &str,
    parent_cell_id: &str,
    value: &str,
    style: &str,
    geometry: &DrawioGeometry,
    visible: bool,
) -> Result<(), IoError> {
    out.push_str("<mxCell id=\"");
    push_escaped_attr(out, cell_id)?;
    out.push('"');
    if !value.is_empty() {
        push_attr(out, "value", value)?;
    }
    if !style.is_empty() {
        push_attr(out, "style", style)?;
    }
    push_attr(out, "vertex", "1")?;
    if !visible {
        push_attr(out, "visible", "0")?;
    }
    push_attr(out, "parent", parent_cell_id)?;
    out.push('>');
    push_geometry(out, geometry)?;
    out.push_str("</mxCell>");
    Ok(())
}

fn push_geometry(out: &mut String, geometry: &DrawioGeometry) -> Result<(), IoError> {
    out.push_str("<mxGeometry");
    push_number_attr(out, "x", geometry.x)?;
    push_number_attr(out, "y", geometry.y)?;
    push_number_attr(out, "width", geometry.width)?;
    push_number_attr(out, "height", geometry.height)?;
    if geometry.relative {
        push_attr(out, "relative", "1")?;
    }
    push_attr(out, "as", "geometry")?;
    let has_children = geometry.source_point.is_some()
        || geometry.target_point.is_some()
        || !geometry.points.is_empty()
        || geometry.offset.is_some();
    if !has_children {
        out.push_str("/>");
        return Ok(());
    }
    out.push('>');
    if let Some(point) = &geometry.source_point {
        push_point(out, point, Some("sourcePoint"))?;
    }
    if let Some(point) = &geometry.target_point {
        push_point(out, point, Some("targetPoint"))?;
    }
    if !geometry.points.is_empty() {
        out.push_str("<Array as=\"points\">");
        for point in &geometry.points {
            push_point(out, point, None)?;
        }
        out.push_str("</Array>");
    }
    if let Some(point) = &geometry.offset {
        push_point(out, point, Some("offset"))?;
    }
    out.push_str("</mxGeometry>");
    Ok(())
}

fn push_point(out: &mut String, point: &DrawioPoint, kind: Option<&str>) -> Result<(), IoError> {
    out.push_str("<mxPoint");
    push_number_attr(out, "x", point.x)?;
    push_number_attr(out, "y", point.y)?;
    if let Some(kind) = kind {
        push_attr(out, "as", kind)?;
    }
    out.push_str("/>");
    Ok(())
}

fn push_number_attr(out: &mut String, name: &str, value: f64) -> Result<(), IoError> {
    if value == 0.0 || !value.is_finite() {
        return Ok(());
    }
    push_attr(out, name, &format_number(value))
}

fn format_number(value: f64) -> String {
    if !value.is_finite() {
        return String::from("0");
    }
    let rounded = (value * 100.0).round() / 100.0;
    if rounded == 0.0 {
        String::from("0")
    } else {
        format!("{rounded}")
    }
}

fn push_attr(out: &mut String, name: &str, value: &str) -> Result<(), IoError> {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    push_escaped_attr(out, value)?;
    out.push('"');
    Ok(())
}

fn push_escaped_attr(out: &mut String, value: &str) -> Result<(), IoError> {
    for character in value.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            character if character.is_control() => {}
            character => out.push(character),
        }
    }
    Ok(())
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
