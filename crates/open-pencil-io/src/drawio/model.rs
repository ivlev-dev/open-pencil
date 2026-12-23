use std::collections::BTreeMap;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use roxmltree::{Document as XmlDocument, Node as XmlNode, ParsingOptions};

use super::embedded::{InflateBudget, inflate_raw_bounded, percent_decode};
use crate::{IoError, IoLimits};

#[derive(Debug, Clone)]
pub(super) struct DrawioPoint {
    pub(super) x: f64,
    pub(super) y: f64,
}

#[derive(Debug, Clone)]
pub(super) struct DrawioGeometry {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) width: f64,
    pub(super) height: f64,
    pub(super) relative: bool,
    pub(super) points: Vec<DrawioPoint>,
    pub(super) source_point: Option<DrawioPoint>,
    pub(super) target_point: Option<DrawioPoint>,
    pub(super) offset: Option<DrawioPoint>,
}

impl Default for DrawioGeometry {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            relative: false,
            points: Vec::new(),
            source_point: None,
            target_point: None,
            offset: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct DrawioStyle {
    pub(super) names: Vec<String>,
    pub(super) values: BTreeMap<String, String>,
}

impl DrawioStyle {
    pub(super) fn parse(text: &str) -> Self {
        let mut style = Self::default();
        for part in text.split(';') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            match part.split_once('=') {
                Some((key, value)) => {
                    style.values.insert(key.to_owned(), value.to_owned());
                }
                None => style.names.push(part.to_owned()),
            }
        }
        style
    }

    pub(super) fn value(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    pub(super) fn flag(&self, key: &str) -> bool {
        self.value(key) == Some("1")
    }

    pub(super) fn number(&self, key: &str, fallback: f64) -> f64 {
        self.value(key).and_then(parse_finite).unwrap_or(fallback)
    }

    pub(super) fn format(&self) -> String {
        let mut out = String::new();
        for name in &self.names {
            out.push_str(name);
            out.push(';');
        }
        for (key, value) in &self.values {
            out.push_str(key);
            out.push('=');
            out.push_str(value);
            out.push(';');
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DrawioCellKind {
    Vertex,
    Edge,
}

#[derive(Debug, Clone)]
pub(super) struct DrawioCell {
    pub(super) id: String,
    pub(super) parent: String,
    pub(super) kind: DrawioCellKind,
    pub(super) value: String,
    pub(super) style: DrawioStyle,
    pub(super) geometry: DrawioGeometry,
    pub(super) visible: bool,
    pub(super) source: Option<String>,
    pub(super) target: Option<String>,
    pub(super) attributes: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub(super) struct DrawioLayer {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) visible: bool,
    pub(super) locked: bool,
}

#[derive(Debug, Clone)]
pub(super) struct DrawioPage {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) attributes: BTreeMap<String, String>,
    pub(super) root_id: String,
    pub(super) layers: Vec<DrawioLayer>,
    pub(super) cells: Vec<DrawioCell>,
}

#[derive(Debug, Clone)]
pub(super) struct DrawioFile {
    pub(super) pages: Vec<DrawioPage>,
}

pub(super) fn parse_drawio_file(
    source: &str,
    limits: &IoLimits,
    budget: &mut InflateBudget,
) -> Result<DrawioFile, IoError> {
    let xml = parse_xml(source, limits)?;
    let root = xml.root_element();
    match root.tag_name().name() {
        "mxGraphModel" => {
            let page = read_model(root, String::from("page-1"), String::from("Page 1"))?;
            check_pages(1, limits)?;
            Ok(DrawioFile { pages: vec![page] })
        }
        "mxfile" => {
            let mut pages = Vec::new();
            for (index, diagram) in root
                .children()
                .filter(XmlNode::is_element)
                .filter(|node| node.tag_name().name() == "diagram")
                .enumerate()
            {
                let page_index = u64::try_from(index).unwrap_or(u64::MAX);
                let id = diagram
                    .attribute("id")
                    .filter(|value| !value.is_empty())
                    .map_or_else(
                        || format!("page-{}", page_index.saturating_add(1)),
                        str::to_owned,
                    );
                let name = diagram
                    .attribute("name")
                    .filter(|value| !value.is_empty())
                    .map_or_else(
                        || format!("Page {}", page_index.saturating_add(1)),
                        str::to_owned,
                    );
                let page = read_diagram(diagram, id, name, limits, budget)?;
                pages.push(page);
                check_pages(pages.len(), limits)?;
            }
            if pages.is_empty() {
                return Err(IoError::InvalidDrawio("file has no pages"));
            }
            Ok(DrawioFile { pages })
        }
        _ => Err(IoError::InvalidDrawio(
            "root element is not mxfile or mxGraphModel",
        )),
    }
}

fn check_pages(count: usize, limits: &IoLimits) -> Result<(), IoError> {
    if count > limits.max_pages {
        return Err(IoError::LimitExceeded {
            kind: "pages",
            limit: u64::try_from(limits.max_pages).unwrap_or(u64::MAX),
            actual: u64::try_from(count).unwrap_or(u64::MAX),
        });
    }
    Ok(())
}

fn parse_xml<'a>(source: &'a str, limits: &IoLimits) -> Result<XmlDocument<'a>, IoError> {
    let nodes_limit = u32::try_from(limits.max_records.max(1)).unwrap_or(u32::MAX);
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit,
        entity_resolver: None,
    };
    XmlDocument::parse_with_options(source, options).map_err(|error| match error {
        roxmltree::Error::DtdDetected
        | roxmltree::Error::UnknownEntityReference(..)
        | roxmltree::Error::EntityReferenceLoop(..) => {
            IoError::InvalidDrawio("DOCTYPE declarations and custom entities are not allowed")
        }
        roxmltree::Error::NodesLimitReached => IoError::LimitExceeded {
            kind: "XML nodes",
            limit: u64::try_from(limits.max_records).unwrap_or(u64::MAX),
            actual: u64::try_from(limits.max_records.saturating_add(1)).unwrap_or(u64::MAX),
        },
        _ => IoError::InvalidDrawio("malformed XML"),
    })
}

fn read_diagram(
    diagram: XmlNode<'_, '_>,
    id: String,
    name: String,
    limits: &IoLimits,
    budget: &mut InflateBudget,
) -> Result<DrawioPage, IoError> {
    if let Some(model) = child_element(diagram, "mxGraphModel") {
        return read_model(model, id, name);
    }
    let encoded: String = diagram
        .children()
        .filter(XmlNode::is_text)
        .filter_map(|node| node.text())
        .collect();
    let encoded = encoded.trim();
    if encoded.is_empty() {
        return Err(IoError::InvalidDrawio("diagram has no model"));
    }
    let compact: String = encoded
        .chars()
        .filter(|character| !character.is_ascii_whitespace())
        .collect();
    let bytes = STANDARD
        .decode(compact)
        .map_err(|_| IoError::InvalidDrawio("malformed compressed diagram"))?;
    let inflated = inflate_raw_bounded(&bytes, budget)?;
    let decoded = String::from_utf8_lossy(&inflated);
    let markup = percent_decode(&decoded);
    let xml = parse_xml(&markup, limits)?;
    let model = xml.root_element();
    if model.tag_name().name() != "mxGraphModel" {
        return Err(IoError::InvalidDrawio(
            "compressed diagram is not mxGraphModel",
        ));
    }
    read_model(model, id, name)
}

fn read_model(model: XmlNode<'_, '_>, id: String, name: String) -> Result<DrawioPage, IoError> {
    let root =
        child_element(model, "root").ok_or(IoError::InvalidDrawio("mxGraphModel has no root"))?;
    let mut entries = Vec::new();
    for element in root.children().filter(XmlNode::is_element) {
        let Some((cell, wrapper)) = cell_elements(element) else {
            continue;
        };
        let id = wrapper
            .and_then(|node| node.attribute("id"))
            .or_else(|| cell.attribute("id"))
            .unwrap_or("");
        if id.is_empty() {
            continue;
        }
        entries.push((cell, wrapper, id.to_owned()));
    }

    let root_id = entries
        .iter()
        .find(|(cell, _, _)| cell.attribute("parent").is_none())
        .map(|(_, _, id)| id.clone())
        .ok_or(IoError::InvalidDrawio("model has no root cell"))?;

    let mut seen = BTreeMap::new();
    for (_, _, id) in &entries {
        if seen.insert(id.clone(), ()).is_some() {
            return Err(IoError::InvalidDrawio("duplicate cell id"));
        }
    }

    let mut layers = Vec::new();
    let mut cells = Vec::new();
    for (cell, wrapper, id) in entries {
        let Some(parent) = cell.attribute("parent").map(str::to_owned) else {
            continue;
        };
        if parent.is_empty() {
            continue;
        }
        let is_edge = cell.attribute("edge") == Some("1");
        let is_vertex = cell.attribute("vertex") == Some("1");
        if !is_edge && !is_vertex && parent == root_id {
            let style = DrawioStyle::parse(cell.attribute("style").unwrap_or(""));
            layers.push(DrawioLayer {
                id,
                name: cell.attribute("value").unwrap_or("").to_owned(),
                visible: cell.attribute("visible") != Some("0"),
                locked: style.flag("locked"),
            });
        } else if is_edge || is_vertex {
            cells.push(read_cell(cell, wrapper, id, parent, is_edge));
        }
    }

    Ok(DrawioPage {
        id,
        name,
        attributes: attributes_of(model),
        root_id,
        layers,
        cells,
    })
}

fn read_cell(
    cell: XmlNode<'_, '_>,
    wrapper: Option<XmlNode<'_, '_>>,
    id: String,
    parent: String,
    is_edge: bool,
) -> DrawioCell {
    let value = wrapper
        .and_then(|node| node.attribute("label"))
        .or_else(|| cell.attribute("value"))
        .unwrap_or("")
        .to_owned();
    let mut attributes = wrapper.map(attributes_of).unwrap_or_default();
    attributes.remove("id");
    attributes.remove("label");
    DrawioCell {
        id,
        parent,
        kind: if is_edge {
            DrawioCellKind::Edge
        } else {
            DrawioCellKind::Vertex
        },
        value,
        style: DrawioStyle::parse(cell.attribute("style").unwrap_or("")),
        geometry: read_geometry(cell),
        visible: cell.attribute("visible") != Some("0"),
        source: cell
            .attribute("source")
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        target: cell
            .attribute("target")
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        attributes,
    }
}

fn read_geometry(cell: XmlNode<'_, '_>) -> DrawioGeometry {
    let Some(geometry) = child_element(cell, "mxGeometry") else {
        return DrawioGeometry::default();
    };
    let points = child_element(geometry, "Array")
        .filter(|array| array.attribute("as") == Some("points"))
        .map(|array| {
            array
                .children()
                .filter(XmlNode::is_element)
                .filter(|point| point.tag_name().name() == "mxPoint")
                .map(|point| point_of(point))
                .collect()
        })
        .unwrap_or_default();
    let point = |name: &str| {
        child_element(geometry, "mxPoint")
            .filter(|point| point.attribute("as") == Some(name))
            .map(|point| point_of(point))
    };
    DrawioGeometry {
        x: number_attribute(geometry, "x"),
        y: number_attribute(geometry, "y"),
        width: number_attribute(geometry, "width"),
        height: number_attribute(geometry, "height"),
        relative: geometry.attribute("relative") == Some("1"),
        points,
        source_point: point("sourcePoint"),
        target_point: point("targetPoint"),
        offset: point("offset"),
    }
}

fn point_of(point: XmlNode<'_, '_>) -> DrawioPoint {
    DrawioPoint {
        x: number_attribute(point, "x"),
        y: number_attribute(point, "y"),
    }
}

fn number_attribute(node: XmlNode<'_, '_>, name: &str) -> f64 {
    node.attribute(name).and_then(parse_finite).unwrap_or(0.0)
}

fn parse_finite(text: &str) -> Option<f64> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

fn cell_elements<'a, 'input>(
    element: XmlNode<'a, 'input>,
) -> Option<(XmlNode<'a, 'input>, Option<XmlNode<'a, 'input>>)> {
    match element.tag_name().name() {
        "mxCell" => Some((element, None)),
        "UserObject" | "object" => {
            let cell = child_element(element, "mxCell")?;
            Some((cell, Some(element)))
        }
        _ => None,
    }
}

fn child_element<'a, 'input>(
    parent: XmlNode<'a, 'input>,
    name: &str,
) -> Option<XmlNode<'a, 'input>> {
    parent
        .children()
        .filter(XmlNode::is_element)
        .find(|node| node.tag_name().name() == name)
}

fn attributes_of(node: XmlNode<'_, '_>) -> BTreeMap<String, String> {
    node.attributes()
        .map(|attribute| (attribute.name().to_owned(), attribute.value().to_owned()))
        .collect()
}
