use std::collections::BTreeMap;
use std::sync::Arc;

use open_pencil_graph::{
    AutoLayout, Blur, BoxShadow, Color, CornerRadii, CounterAxisAlign, DataValue, Document,
    DocumentKind, Effect, GradientStop, ImagePaint, ImageScaleMode, LayoutMode, NodeId, NodeKind,
    Padding, Paint, PaintKind, Point, PrimaryAxisAlign, SizingMode, SourceMetadata, Stroke,
    StrokeAlign, StrokeCap, StrokeJoin, TextAlign, TextAutoResize, TextPayload, TextWrap,
    Transaction, Transform, VariableCollectionId, VariableId, VariableType, VerticalAlign,
    fill_color_key, stroke_color_key,
};
use serde_json::{Map, Value};
use smol_str::SmolStr;

use super::model::{
    ParsedRoot, Scalar, ThemeAxis, VariableDef, is_var_ref, parse_root, parse_theme_map, var_name,
};
use crate::svg::{parse_color, to_dimension, to_f32};
use crate::{IoError, IoLimits, SVG_FILL_RULE_PLUGIN_KEY, SVG_PATH_PLUGIN_KEY};

pub(super) fn build_document(root: &Value, limits: &IoLimits) -> Result<Document, IoError> {
    let ParsedRoot {
        themes,
        variables,
        children,
    } = parse_root(root)?;
    let pages = collect_pages(&children)?;
    let mut document = Document::new_named(DocumentKind::Design, "Untitled");
    let default_page = document
        .default_page()
        .ok_or(IoError::InvalidValue("document has no pages"))?;
    let mut builder = Builder::new(limits, themes, variables)?;
    {
        let mut transaction = document.transaction();
        builder.setup_variables(&mut transaction)?;
        builder.build_pages(&mut transaction, &pages, default_page)?;
        transaction.commit()?;
    }
    document.validate()?;
    Ok(document)
}

struct PageSpec<'a> {
    name: String,
    children: &'a [Value],
}

fn collect_pages(children: &[Value]) -> Result<Vec<PageSpec<'_>>, IoError> {
    let all_pages = children.iter().all(|child| {
        child
            .as_object()
            .and_then(|object| object.get("type"))
            .and_then(Value::as_str)
            == Some("page")
    });
    if all_pages {
        let mut pages = Vec::with_capacity(children.len());
        for (index, child) in children.iter().enumerate() {
            let object = child
                .as_object()
                .ok_or(IoError::InvalidPen("page must be a JSON object"))?;
            if object.get("id").and_then(Value::as_str).is_none() {
                return Err(IoError::InvalidPen("page is missing a string id"));
            }
            let name = object
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Page {}", index.saturating_add(1)));
            let page_children = match object.get("children") {
                None => &[][..],
                Some(Value::Array(items)) => items.as_slice(),
                Some(_) => return Err(IoError::InvalidPen("node children must be an array")),
            };
            pages.push(PageSpec {
                name,
                children: page_children,
            });
        }
        return Ok(pages);
    }
    let name = children
        .first()
        .and_then(Value::as_object)
        .and_then(|object| object.get("name"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| String::from("Page 1"));
    Ok(vec![PageSpec { name, children }])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParsedSizing {
    Fixed,
    Hug,
    Fill,
}

impl ParsedSizing {
    const fn to_graph(self) -> SizingMode {
        match self {
            Self::Fixed => SizingMode::Fixed,
            Self::Hug => SizingMode::Hug,
            Self::Fill => SizingMode::Fill,
        }
    }
}

struct ParsedSize {
    value: f64,
    sizing: ParsedSizing,
}

impl ParsedSize {
    const fn fixed(value: f64) -> Self {
        Self {
            value,
            sizing: ParsedSizing::Fixed,
        }
    }
}

struct ConvertedPaint {
    paint: Paint,
    color_var: Option<String>,
}

#[derive(Clone, Copy)]
struct NodeIdentity<'a> {
    node_type: &'a str,
    pen_id: &'a str,
}

struct Builder<'a> {
    limits: &'a IoLimits,
    axes: Vec<ThemeAxis>,
    combinations: Vec<BTreeMap<String, String>>,
    mode_ids: Vec<open_pencil_graph::ModeId>,
    collection: Option<VariableCollectionId>,
    variables: BTreeMap<String, VariableDef>,
    var_ids: BTreeMap<String, (VariableId, VariableType)>,
    theme: BTreeMap<String, String>,
    node_count: usize,
}

impl<'a> Builder<'a> {
    fn new(
        limits: &'a IoLimits,
        axes: Vec<ThemeAxis>,
        variables: BTreeMap<String, VariableDef>,
    ) -> Result<Self, IoError> {
        let combinations = build_combinations(&axes, limits)?;
        let mut theme = BTreeMap::new();
        for axis in &axes {
            if let Some(first) = axis.values.first() {
                theme.insert(axis.name.clone(), first.clone());
            }
        }
        Ok(Self {
            limits,
            axes,
            combinations,
            mode_ids: Vec::new(),
            collection: None,
            variables,
            var_ids: BTreeMap::new(),
            theme,
            node_count: 1,
        })
    }

    fn setup_variables(&mut self, transaction: &mut Transaction<'_>) -> Result<(), IoError> {
        if self.variables.is_empty() && self.axes.is_empty() {
            return Ok(());
        }
        let collection = transaction.create_variable_collection("Variables")?;
        let default_mode = transaction
            .document()
            .get_variable_collection(&collection)
            .map(|entry| entry.default_mode.clone())
            .ok_or(IoError::InvalidValue("variable collection is missing"))?;
        let mut modes = Vec::new();
        if self.combinations.len() == 1 && self.combinations[0].is_empty() {
            modes.push(default_mode);
        } else {
            let first_name = self.combination_name(&self.combinations[0]);
            transaction.rename_variable_mode(&collection, &default_mode, first_name)?;
            modes.push(default_mode);
            for combination in self.combinations.iter().skip(1) {
                let name = self.combination_name(combination);
                let mode = transaction.add_variable_mode(&collection, name)?;
                modes.push(mode);
            }
        }
        let mut created = BTreeMap::new();
        for (name, definition) in &self.variables {
            let variable = transaction.create_variable(
                &collection,
                name.as_str(),
                definition.kind.variable_type(),
            )?;
            created.insert(name.clone(), (variable, definition.kind.variable_type()));
        }
        for (name, definition) in &self.variables {
            let Some((variable, _)) = created.get(name) else {
                continue;
            };
            for (index, combination) in self.combinations.iter().enumerate() {
                let Some(mode) = modes.get(index) else {
                    continue;
                };
                let mut seen = Vec::new();
                let scalar = self.resolve_named_in(name, combination, &mut seen);
                let value = definition.scalar_to_graph(scalar);
                transaction.set_variable_value(variable, mode, value)?;
            }
        }
        self.collection = Some(collection);
        self.mode_ids = modes;
        self.var_ids = created;
        Ok(())
    }

    fn combination_name(&self, combination: &BTreeMap<String, String>) -> String {
        let parts: Vec<&str> = self
            .axes
            .iter()
            .filter_map(|axis| combination.get(&axis.name).map(String::as_str))
            .collect();
        if parts.is_empty() {
            String::from("Default")
        } else {
            parts.join(" / ")
        }
    }

    fn resolve_named_in(
        &self,
        name: &str,
        theme: &BTreeMap<String, String>,
        seen: &mut Vec<String>,
    ) -> Option<Scalar> {
        if seen.iter().any(|entry| entry == name) {
            return None;
        }
        let definition = self.variables.get(name)?;
        let scalar = definition.raw_scalar(theme)?;
        if let Scalar::String(text) = &scalar
            && is_var_ref(text)
        {
            seen.push(name.to_owned());
            let resolved = self.resolve_named_in(var_name(text), theme, seen);
            seen.pop();
            return resolved;
        }
        Some(scalar)
    }

    fn lookup_current(&self, name: &str) -> Option<Scalar> {
        let mut seen = Vec::new();
        self.resolve_named_in(name, &self.theme, &mut seen)
    }

    fn apply_theme(&mut self, theme: &BTreeMap<String, String>) -> bool {
        let updates: Vec<(String, String)> = self
            .axes
            .iter()
            .filter_map(|axis| {
                let value = theme.get(&axis.name)?;
                if axis.values.iter().any(|candidate| candidate == value) {
                    Some((axis.name.clone(), value.clone()))
                } else {
                    None
                }
            })
            .collect();
        let mut changed = false;
        for (name, value) in updates {
            if self.theme.get(&name) != Some(&value) {
                self.theme.insert(name, value);
                changed = true;
            }
        }
        changed
    }

    fn current_mode(&self) -> Option<&open_pencil_graph::ModeId> {
        let index = self.combinations.iter().position(|combination| {
            self.axes
                .iter()
                .all(|axis| combination.get(&axis.name) == self.theme.get(&axis.name))
        })?;
        self.mode_ids.get(index)
    }

    fn claim_node(&mut self) -> Result<(), IoError> {
        let next = self.node_count.saturating_add(1);
        let limit = u64::try_from(self.limits.max_nodes).unwrap_or(u64::MAX);
        if next > self.limits.max_nodes {
            return Err(IoError::LimitExceeded {
                kind: "nodes",
                limit,
                actual: u64::try_from(next).unwrap_or(u64::MAX),
            });
        }
        self.node_count = next;
        Ok(())
    }

    fn check_depth(&self, depth: usize) -> Result<(), IoError> {
        let actual = u64::try_from(depth).unwrap_or(u64::MAX);
        let limit = u64::try_from(self.limits.max_depth).unwrap_or(u64::MAX);
        if depth > self.limits.max_depth {
            return Err(IoError::LimitExceeded {
                kind: "depth",
                limit,
                actual,
            });
        }
        Ok(())
    }

    fn check_string_len(&self, value: &str) -> Result<(), IoError> {
        let actual = u64::try_from(value.len()).unwrap_or(u64::MAX);
        let limit = u64::try_from(self.limits.max_string_bytes).unwrap_or(u64::MAX);
        if value.len() > self.limits.max_string_bytes {
            return Err(IoError::LimitExceeded {
                kind: "string bytes",
                limit,
                actual,
            });
        }
        Ok(())
    }

    fn check_style_len(&self, len: usize) -> Result<(), IoError> {
        let actual = u64::try_from(len).unwrap_or(u64::MAX);
        let limit = u64::try_from(self.limits.max_style_entries).unwrap_or(u64::MAX);
        if len > self.limits.max_style_entries {
            return Err(IoError::LimitExceeded {
                kind: "style entries",
                limit,
                actual,
            });
        }
        Ok(())
    }

    fn build_pages(
        &mut self,
        transaction: &mut Transaction<'_>,
        pages: &[PageSpec<'_>],
        default_page: NodeId,
    ) -> Result<(), IoError> {
        let actual = u64::try_from(pages.len()).unwrap_or(u64::MAX);
        let limit = u64::try_from(self.limits.max_pages).unwrap_or(u64::MAX);
        if pages.len() > self.limits.max_pages {
            return Err(IoError::LimitExceeded {
                kind: "pages",
                limit,
                actual,
            });
        }
        for (index, page) in pages.iter().enumerate() {
            self.check_string_len(&page.name)?;
            let page_id = if index == 0 {
                transaction.set_name(default_page, page.name.as_str())?;
                default_page
            } else {
                self.claim_node()?;
                transaction.create_page(page.name.as_str())?
            };
            self.build_nodes(transaction, page_id, page.children, 1)?;
        }
        Ok(())
    }

    fn build_nodes(
        &mut self,
        transaction: &mut Transaction<'_>,
        parent: NodeId,
        nodes: &[Value],
        depth: usize,
    ) -> Result<(), IoError> {
        for node in nodes {
            self.build_node(transaction, parent, node, depth)?;
        }
        Ok(())
    }

    fn build_node(
        &mut self,
        transaction: &mut Transaction<'_>,
        parent: NodeId,
        value: &Value,
        depth: usize,
    ) -> Result<(), IoError> {
        self.check_depth(depth)?;
        let object = value
            .as_object()
            .ok_or(IoError::InvalidPen("node must be a JSON object"))?;
        let node_type = object
            .get("type")
            .and_then(Value::as_str)
            .ok_or(IoError::InvalidPen("node is missing a string type"))?;
        let pen_id = object
            .get("id")
            .and_then(Value::as_str)
            .ok_or(IoError::InvalidPen("node is missing a string id"))?;
        self.check_string_len(node_type)?;
        self.check_string_len(pen_id)?;
        if node_type == "prompt" {
            return Ok(());
        }
        let saved_theme = self.theme.clone();
        let mut has_theme = false;
        if let Some(theme_value) = object.get("theme") {
            let theme = parse_theme_map(Some(theme_value));
            if !theme.is_empty() {
                has_theme = true;
                self.apply_theme(&theme);
            }
        }
        let result = self.build_node_properties(
            transaction,
            parent,
            object,
            NodeIdentity { node_type, pen_id },
            depth,
            has_theme,
        );
        self.theme = saved_theme;
        result
    }

    fn build_node_properties(
        &mut self,
        transaction: &mut Transaction<'_>,
        parent: NodeId,
        object: &Map<String, Value>,
        identity: NodeIdentity<'_>,
        depth: usize,
        has_theme: bool,
    ) -> Result<(), IoError> {
        let NodeIdentity { node_type, pen_id } = identity;
        let kind = node_kind(node_type, object);
        let name = match object.get("name").and_then(Value::as_str) {
            Some(name) => name.to_owned(),
            None if node_type == "icon_font" => object
                .get("iconFontName")
                .and_then(Value::as_str)
                .unwrap_or("Icon")
                .to_owned(),
            None => node_type.to_owned(),
        };
        self.check_string_len(&name)?;

        let is_text_like = matches!(node_type, "text" | "icon_font");
        let layout_mode = layout_mode(node_type, object);
        let default_size = if is_text_like { 20.0 } else { 100.0 };
        let default_width = if is_text_like && object.get("width").is_none() {
            0.0
        } else {
            default_size
        };
        let mut width = self.parse_size(object.get("width"), default_width);
        let mut height = self.parse_size(object.get("height"), default_size);
        if object.get("width").is_none() && layout_mode != LayoutMode::None {
            width.sizing = ParsedSizing::Hug;
        }
        if object.get("height").is_none() && layout_mode != LayoutMode::None {
            height.sizing = ParsedSizing::Hug;
        }
        let x = to_f32(self.resolve_number_f64(object.get("x"), 0.0));
        let y = to_f32(self.resolve_number_f64(object.get("y"), 0.0));
        let rotation = to_f32(self.resolve_number_f64(object.get("rotation"), 0.0));
        let transform = Transform::new(x, y, to_dimension(width.value), to_dimension(height.value))
            .with_rotation(-rotation);

        self.claim_node()?;
        let node_id = transaction.create_node(Some(parent), kind, name.as_str())?;
        transaction.set_source(
            node_id,
            Some(SourceMetadata {
                format: SmolStr::new("pen"),
                external_id: Some(SmolStr::new(pen_id)),
                raw: None,
            }),
        )?;
        transaction.set_transform(node_id, transform)?;

        let mut bindings = BTreeMap::new();
        let visible = self.resolve_bool(object.get("enabled"), true);
        transaction.set_visible(node_id, visible)?;
        self.bind_variable(
            &mut bindings,
            "visible",
            object.get("enabled"),
            Some(VariableType::Boolean),
        );
        let opacity = to_f32(
            self.resolve_number_f64(object.get("opacity"), 1.0)
                .clamp(0.0, 1.0),
        );
        transaction.set_opacity(node_id, opacity)?;
        self.bind_variable(
            &mut bindings,
            "opacity",
            object.get("opacity"),
            Some(VariableType::Float),
        );
        let clip = self.resolve_bool(object.get("clip"), false);
        transaction.set_clip_content(node_id, clip)?;
        self.bind_variable(
            &mut bindings,
            "width",
            object.get("width"),
            Some(VariableType::Float),
        );
        self.bind_variable(
            &mut bindings,
            "height",
            object.get("height"),
            Some(VariableType::Float),
        );

        if let Some(radius_value) = object.get("cornerRadius") {
            let radius = self.parse_corner_radius(radius_value, &mut bindings);
            transaction.set_corner_radius(node_id, radius)?;
        }

        let fills = self.convert_paints(
            object.get("fill"),
            transform.width,
            transform.height,
            &mut bindings,
            false,
        )?;
        if !fills.is_empty() {
            transaction.set_fills(node_id, fills)?;
        }
        let strokes =
            self.convert_strokes(object, transform.width, transform.height, &mut bindings)?;
        if !strokes.is_empty() {
            transaction.set_strokes(node_id, strokes)?;
        }
        let effects = self.convert_effects(object.get("effect"))?;
        if !effects.is_empty() {
            transaction.set_effects(node_id, effects)?;
        }
        let layout = self.convert_layout(layout_mode, &width, &height, object, &mut bindings);
        transaction.set_layout(node_id, layout)?;
        if is_text_like {
            let text = self.convert_text(object, node_type, &mut bindings)?;
            transaction.set_text(node_id, text)?;
        }
        if node_type == "path" {
            self.apply_path_data(transaction, node_id, object)?;
        }
        if let Some(reference) = object.get("ref").and_then(Value::as_str) {
            transaction.set_plugin_value(
                node_id,
                "pen.ref",
                DataValue::String(reference.to_owned()),
            )?;
        }
        if !bindings.is_empty() {
            transaction.set_bound_variables(node_id, bindings)?;
        }
        if has_theme
            && let (Some(collection), Some(mode)) = (self.collection.as_ref(), self.current_mode())
        {
            transaction.set_node_variable_mode(node_id, collection, Some(mode))?;
        }

        if let Some(children_value) = object.get("children") {
            let children = children_value
                .as_array()
                .ok_or(IoError::InvalidPen("node children must be an array"))?;
            if kind.can_have_children() {
                for child in children {
                    self.build_node(transaction, node_id, child, depth.saturating_add(1))?;
                }
            }
        }
        Ok(())
    }

    fn apply_path_data(
        &self,
        transaction: &mut Transaction<'_>,
        node_id: NodeId,
        object: &Map<String, Value>,
    ) -> Result<(), IoError> {
        if let Some(geometry) = object.get("geometry").and_then(Value::as_str) {
            self.check_string_len(geometry)?;
            if !geometry.is_empty() {
                transaction.set_plugin_value(
                    node_id,
                    SVG_PATH_PLUGIN_KEY,
                    DataValue::String(geometry.to_owned()),
                )?;
            }
        }
        if object.get("fillRule").and_then(Value::as_str) == Some("evenodd") {
            transaction.set_plugin_value(
                node_id,
                SVG_FILL_RULE_PLUGIN_KEY,
                DataValue::String(String::from("evenodd")),
            )?;
        }
        if let Some(Value::Array(view_box)) = object.get("viewBox")
            && view_box.len() == 4
        {
            let mut values = Vec::with_capacity(4);
            let mut valid = true;
            for entry in view_box {
                if let Some(number) = entry.as_f64().filter(|number| number.is_finite()) {
                    values.push(DataValue::Number(number));
                } else {
                    valid = false;
                    break;
                }
            }
            if valid {
                transaction.set_plugin_value(node_id, "pen.viewBox", DataValue::Array(values))?;
            }
        }
        Ok(())
    }

    fn resolve_number_f64(&self, value: Option<&Value>, fallback: f64) -> f64 {
        let Some(value) = value else {
            return fallback;
        };
        match value {
            Value::Number(number) => number
                .as_f64()
                .filter(|number| number.is_finite())
                .unwrap_or(fallback),
            Value::String(text) => {
                if is_var_ref(text) {
                    self.scalar_number(self.lookup_current(var_name(text)))
                } else {
                    text.trim()
                        .parse::<f64>()
                        .ok()
                        .filter(|number| number.is_finite())
                        .unwrap_or(fallback)
                }
            }
            _ => fallback,
        }
    }

    fn scalar_number(&self, scalar: Option<Scalar>) -> f64 {
        match scalar {
            Some(Scalar::Number(number)) if number.is_finite() => number,
            Some(Scalar::String(text)) => text
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|number| number.is_finite())
                .unwrap_or(0.0),
            Some(Scalar::Bool(true)) => 1.0,
            Some(Scalar::Bool(false)) => 0.0,
            _ => 0.0,
        }
    }

    fn resolve_bool(&self, value: Option<&Value>, fallback: bool) -> bool {
        let Some(value) = value else {
            return fallback;
        };
        match value {
            Value::Bool(flag) => *flag,
            Value::String(text) => {
                if is_var_ref(text) {
                    match self.lookup_current(var_name(text)) {
                        Some(Scalar::Bool(flag)) => flag,
                        Some(Scalar::String(text)) => text != "false",
                        Some(Scalar::Number(number)) => number != 0.0,
                        None => false,
                    }
                } else {
                    text != "false"
                }
            }
            Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
            _ => fallback,
        }
    }

    fn resolve_string(&self, value: Option<&Value>) -> Option<String> {
        let Value::String(text) = value? else {
            return None;
        };
        if !is_var_ref(text) {
            return Some(text.clone());
        }
        Some(match self.lookup_current(var_name(text)) {
            Some(Scalar::String(text)) => text,
            Some(Scalar::Number(number)) => number.to_string(),
            Some(Scalar::Bool(flag)) => flag.to_string(),
            None => String::new(),
        })
    }

    fn resolve_color(&self, value: &Value) -> Option<Color> {
        let Value::String(text) = value else {
            return None;
        };
        if is_var_ref(text) {
            return Some(match self.lookup_current(var_name(text)) {
                Some(Scalar::String(text)) => parse_color(&text).unwrap_or(Color::BLACK),
                Some(Scalar::Number(_) | Scalar::Bool(_)) | None => Color::BLACK,
            });
        }
        parse_color(text)
    }

    fn bind_variable(
        &self,
        bindings: &mut BTreeMap<SmolStr, VariableId>,
        key: &str,
        value: Option<&Value>,
        expected: Option<VariableType>,
    ) {
        let Some(Value::String(text)) = value else {
            return;
        };
        if !is_var_ref(text) {
            return;
        }
        self.bind_var_name(bindings, key, var_name(text), expected);
    }

    fn bind_var_name(
        &self,
        bindings: &mut BTreeMap<SmolStr, VariableId>,
        key: &str,
        name: &str,
        expected: Option<VariableType>,
    ) {
        let Some((variable, kind)) = self.var_ids.get(name) else {
            return;
        };
        if expected.is_none() || expected == Some(*kind) {
            bindings.insert(SmolStr::new(key), variable.clone());
        }
    }

    fn parse_size(&self, value: Option<&Value>, fallback: f64) -> ParsedSize {
        let Some(value) = value else {
            return ParsedSize::fixed(fallback);
        };
        match value {
            Value::Number(number) => number
                .as_f64()
                .filter(|number| number.is_finite())
                .map_or_else(|| ParsedSize::fixed(fallback), ParsedSize::fixed),
            Value::String(text) => match parse_size_string(text, fallback) {
                Some(parsed) => parsed,
                None if is_var_ref(text) => ParsedSize::fixed(
                    self.resolve_number_f64(Some(value), fallback)
                        .clamp(-1.0e8, 1.0e8),
                ),
                None => ParsedSize::fixed(fallback),
            },
            _ => ParsedSize::fixed(fallback),
        }
    }

    fn parse_corner_radius(
        &self,
        value: &Value,
        bindings: &mut BTreeMap<SmolStr, VariableId>,
    ) -> CornerRadii {
        match value {
            Value::Array(items) => {
                let mut radii = [0.0_f32; 4];
                let keys = [
                    "cornerRadius.topLeft",
                    "cornerRadius.topRight",
                    "cornerRadius.bottomRight",
                    "cornerRadius.bottomLeft",
                ];
                for (index, key) in keys.iter().enumerate() {
                    if let Some(entry) = items.get(index) {
                        radii[index] = to_f32(self.resolve_number_f64(Some(entry), 0.0).max(0.0));
                        self.bind_variable(bindings, key, Some(entry), Some(VariableType::Float));
                    }
                }
                CornerRadii {
                    top_left: radii[0],
                    top_right: radii[1],
                    bottom_right: radii[2],
                    bottom_left: radii[3],
                }
            }
            Value::Number(_) | Value::String(_) => {
                self.bind_variable(
                    bindings,
                    "cornerRadius",
                    Some(value),
                    Some(VariableType::Float),
                );
                CornerRadii::uniform(to_f32(self.resolve_number_f64(Some(value), 0.0).max(0.0)))
            }
            _ => CornerRadii::default(),
        }
    }

    fn convert_padding(&self, value: Option<&Value>) -> Padding {
        let Some(value) = value else {
            return Padding::default();
        };
        let number = |entry: Option<&Value>| to_f32(self.resolve_number_f64(entry, 0.0).max(0.0));
        match value {
            Value::Array(items) if items.len() == 2 => {
                let vertical = number(items.first());
                let horizontal = number(items.get(1));
                Padding {
                    top: vertical,
                    right: horizontal,
                    bottom: vertical,
                    left: horizontal,
                }
            }
            Value::Array(items) if items.len() == 1 => Padding::uniform(number(items.first())),
            Value::Array(items) => Padding {
                top: number(items.first()),
                right: number(items.get(1)),
                bottom: number(items.get(2)),
                left: number(items.get(3)),
            },
            other => Padding::uniform(number(Some(other))),
        }
    }

    fn convert_layout(
        &self,
        mode: LayoutMode,
        width: &ParsedSize,
        height: &ParsedSize,
        object: &Map<String, Value>,
        bindings: &mut BTreeMap<SmolStr, VariableId>,
    ) -> AutoLayout {
        let mut layout = AutoLayout {
            mode,
            gap: to_f32(self.resolve_number_f64(object.get("gap"), 0.0).max(0.0)),
            padding: self.convert_padding(object.get("padding")),
            horizontal_sizing: width.sizing.to_graph(),
            vertical_sizing: height.sizing.to_graph(),
            ..AutoLayout::default()
        };
        if mode != LayoutMode::None {
            layout.primary_align =
                map_primary_align(object.get("justifyContent").and_then(Value::as_str));
            layout.counter_align =
                map_counter_align(object.get("alignItems").and_then(Value::as_str));
            if layout.primary_align == PrimaryAxisAlign::SpaceBetween {
                let hug = match mode {
                    LayoutMode::Horizontal => width.sizing == ParsedSizing::Hug,
                    LayoutMode::Vertical => height.sizing == ParsedSizing::Hug,
                    _ => false,
                };
                if hug {
                    layout.primary_align = PrimaryAxisAlign::Min;
                }
            }
            self.bind_variable(
                bindings,
                "itemSpacing",
                object.get("gap"),
                Some(VariableType::Float),
            );
        }
        layout
    }

    fn convert_text(
        &self,
        object: &Map<String, Value>,
        node_type: &str,
        bindings: &mut BTreeMap<SmolStr, VariableId>,
    ) -> Result<TextPayload, IoError> {
        let is_icon_font = node_type == "icon_font";
        let content = if is_icon_font {
            object
                .get("iconFontName")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned()
        } else {
            object
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned()
        };
        self.check_string_len(&content)?;
        let font_family = if is_icon_font {
            object
                .get("iconFontFamily")
                .and_then(Value::as_str)
                .unwrap_or("Material Symbols Sharp")
                .to_owned()
        } else {
            match object.get("fontFamily") {
                None => String::from("Inter"),
                Some(value) => self
                    .resolve_string(Some(value))
                    .unwrap_or_else(|| String::from("Inter")),
            }
        };
        self.check_string_len(&font_family)?;
        let font_size_value = self.resolve_number_f64(object.get("fontSize"), 14.0);
        let font_size = to_f32(if font_size_value.is_finite() && font_size_value > 0.0 {
            font_size_value
        } else {
            14.0
        });
        let weight_value = if is_icon_font {
            object.get("weight").or_else(|| object.get("fontWeight"))
        } else {
            object.get("fontWeight")
        };
        let font_weight = self.resolve_font_weight(weight_value);
        let italic = self
            .resolve_string(object.get("fontStyle"))
            .is_some_and(|style| style.eq_ignore_ascii_case("italic"));
        let letter_spacing = to_f32(self.resolve_number_f64(object.get("letterSpacing"), 0.0));
        let line_height = match object.get("lineHeight") {
            None => None,
            Some(value) => {
                let multiplier = self.resolve_number_f64(Some(value), 1.0);
                let pixels = multiplier * f64::from(font_size);
                (pixels.is_finite() && pixels > 0.0).then(|| to_f32(pixels))
            }
        };
        let align = match object.get("textAlign").and_then(Value::as_str) {
            Some("center") => TextAlign::Center,
            Some("right") => TextAlign::Right,
            Some("justify" | "justified") => TextAlign::Justified,
            _ => TextAlign::Left,
        };
        let vertical_align = match object.get("textAlignVertical").and_then(Value::as_str) {
            Some("middle" | "center") => VerticalAlign::Center,
            Some("bottom") => VerticalAlign::Bottom,
            _ => VerticalAlign::Top,
        };
        let auto_resize = match object.get("textGrowth").and_then(Value::as_str) {
            Some("fixed-width") => TextAutoResize::Height,
            Some("fixed-width-height") => TextAutoResize::None,
            _ => TextAutoResize::WidthAndHeight,
        };
        let wrap = match auto_resize {
            TextAutoResize::WidthAndHeight => TextWrap::NoWrap,
            _ => TextWrap::Word,
        };
        self.bind_variable(
            bindings,
            "fontFamily",
            object.get("fontFamily"),
            Some(VariableType::String),
        );
        self.bind_variable(
            bindings,
            "fontSize",
            object.get("fontSize"),
            Some(VariableType::Float),
        );
        Ok(TextPayload {
            content: Arc::from(content),
            font_family: SmolStr::new(font_family),
            font_size,
            font_weight,
            italic,
            letter_spacing,
            line_height,
            align,
            vertical_align,
            wrap,
            auto_resize,
            ..TextPayload::default()
        })
    }

    fn resolve_font_weight(&self, value: Option<&Value>) -> u16 {
        let Some(value) = value else {
            return 400;
        };
        match value {
            Value::Number(number) => number.as_f64().map(weight_from_number).unwrap_or(400),
            Value::String(text) => {
                if is_var_ref(text) {
                    match self.lookup_current(var_name(text)) {
                        Some(Scalar::Number(number)) => weight_from_number(number),
                        Some(Scalar::String(text)) => weight_from_text(&text).unwrap_or(400),
                        _ => 400,
                    }
                } else {
                    weight_from_text(text).unwrap_or(400)
                }
            }
            _ => 400,
        }
    }

    fn convert_paints(
        &self,
        value: Option<&Value>,
        width: f32,
        height: f32,
        bindings: &mut BTreeMap<SmolStr, VariableId>,
        strokes: bool,
    ) -> Result<Vec<Paint>, IoError> {
        let Some(value) = value else {
            return Ok(Vec::new());
        };
        let entries: Vec<&Value> = match value {
            Value::Array(items) => {
                self.check_style_len(items.len())?;
                items.iter().collect()
            }
            Value::Null => return Ok(Vec::new()),
            other => vec![other],
        };
        let mut paints = Vec::new();
        for entry in entries {
            let Some(converted) = self.convert_paint(entry, width, height) else {
                continue;
            };
            let index = paints.len();
            if let Some(color_var) = converted.color_var {
                let key = if strokes {
                    stroke_color_key(index)
                } else {
                    fill_color_key(index)
                };
                self.bind_var_name(
                    bindings,
                    key.as_str(),
                    color_var.as_str(),
                    Some(VariableType::Color),
                );
            }
            paints.push(converted.paint);
        }
        Ok(paints)
    }

    fn convert_paint(&self, value: &Value, width: f32, height: f32) -> Option<ConvertedPaint> {
        match value {
            Value::String(text) => {
                let color = self.resolve_color(value)?;
                let color_var = is_var_ref(text).then(|| var_name(text).to_owned());
                Some(ConvertedPaint {
                    paint: Paint::solid(color),
                    color_var,
                })
            }
            Value::Object(object) => match object.get("type").and_then(Value::as_str)? {
                "color" => {
                    let color_value = object.get("color")?;
                    let color = self.resolve_color(color_value)?;
                    let color_var = match color_value {
                        Value::String(text) if is_var_ref(text) => Some(var_name(text).to_owned()),
                        _ => None,
                    };
                    Some(ConvertedPaint {
                        paint: Paint {
                            kind: PaintKind::Solid(color),
                            opacity: self.opacity_entry(object.get("opacity"), 1.0),
                            visible: self.resolve_bool(object.get("enabled"), true),
                        },
                        color_var,
                    })
                }
                "gradient" => self.convert_gradient(object, width, height),
                "image" => self.convert_image_paint(object),
                _ => None,
            },
            _ => None,
        }
    }

    fn opacity_entry(&self, value: Option<&Value>, fallback: f32) -> f32 {
        to_f32(
            self.resolve_number_f64(value, f64::from(fallback))
                .clamp(0.0, 1.0),
        )
    }

    fn convert_gradient(
        &self,
        object: &Map<String, Value>,
        width: f32,
        height: f32,
    ) -> Option<ConvertedPaint> {
        let gradient_type = object
            .get("gradientType")
            .and_then(Value::as_str)
            .unwrap_or("linear");
        let color_entries = object.get("colors").and_then(Value::as_array)?;
        let mut stops = Vec::with_capacity(color_entries.len());
        for entry in color_entries {
            let stop = entry.as_object()?;
            let color = self.resolve_color(stop.get("color")?)?;
            let position = to_f32(
                self.resolve_number_f64(stop.get("position"), 0.0)
                    .clamp(0.0, 1.0),
            );
            stops.push(GradientStop { position, color });
        }
        if stops.is_empty() {
            return None;
        }
        let opacity = self.opacity_entry(object.get("opacity"), 1.0);
        let visible = self.resolve_bool(object.get("enabled"), true);
        let center = object.get("center").and_then(Value::as_object);
        let center_x = center
            .and_then(|center| center.get("x"))
            .map_or(0.5, |value| self.resolve_number_f64(Some(value), 0.5));
        let center_y = center
            .and_then(|center| center.get("y"))
            .map_or(0.5, |value| self.resolve_number_f64(Some(value), 0.5));
        let size = object.get("size").and_then(Value::as_object);
        let size_width = size
            .and_then(|size| size.get("width"))
            .map_or(1.0, |value| self.resolve_number_f64(Some(value), 1.0));
        let size_height = size
            .and_then(|size| size.get("height"))
            .map_or(1.0, |value| self.resolve_number_f64(Some(value), 1.0));
        let rotation = self.resolve_number_f64(object.get("rotation"), 0.0);
        let width_f = f64::from(width);
        let height_f = f64::from(height);
        let kind = match gradient_type {
            "linear" => {
                let angle = rotation.to_radians();
                let up_x = -angle.sin();
                let up_y = -angle.cos();
                let from = Point::new(
                    to_f32((center_x - up_x * size_height / 2.0) * width_f),
                    to_f32((center_y - up_y * size_height / 2.0) * height_f),
                );
                let to = Point::new(
                    to_f32((center_x + up_x * size_height / 2.0) * width_f),
                    to_f32((center_y + up_y * size_height / 2.0) * height_f),
                );
                PaintKind::LinearGradient { stops, from, to }
            }
            "radial" => {
                let center = Point::new(to_f32(center_x * width_f), to_f32(center_y * height_f));
                let radius = to_f32(
                    ((width_f * size_width).abs()).max((height_f * size_height).abs()) / 2.0,
                )
                .max(0.0);
                PaintKind::RadialGradient {
                    stops,
                    center,
                    radius,
                }
            }
            _ => return None,
        };
        Some(ConvertedPaint {
            paint: Paint {
                kind,
                opacity,
                visible,
            },
            color_var: None,
        })
    }

    fn convert_image_paint(&self, object: &Map<String, Value>) -> Option<ConvertedPaint> {
        let url = object.get("url").and_then(Value::as_str)?.trim();
        if url.is_empty() {
            return None;
        }
        let scale_mode = match object.get("mode").and_then(Value::as_str) {
            Some("contain") => ImageScaleMode::Fit,
            Some("stretch") => ImageScaleMode::Crop,
            Some("tile") => ImageScaleMode::Tile,
            _ => ImageScaleMode::Fill,
        };
        Some(ConvertedPaint {
            paint: Paint {
                kind: PaintKind::Image(ImagePaint {
                    image_ref: SmolStr::new(url),
                    scale_mode,
                    adjustments: Default::default(),
                }),
                opacity: self.opacity_entry(object.get("opacity"), 1.0),
                visible: self.resolve_bool(object.get("enabled"), true),
            },
            color_var: None,
        })
    }

    fn convert_strokes(
        &self,
        object: &Map<String, Value>,
        width: f32,
        height: f32,
        bindings: &mut BTreeMap<SmolStr, VariableId>,
    ) -> Result<Vec<Stroke>, IoError> {
        let legacy = object
            .get("stroke")
            .and_then(Value::as_object)
            .filter(|stroke| stroke.contains_key("thickness"));
        let (paints, width_value, align_value, cap_value, join_value) = match legacy {
            Some(stroke) => (
                stroke.get("fill"),
                stroke.get("thickness"),
                stroke.get("align"),
                stroke.get("cap"),
                stroke.get("join"),
            ),
            None => (
                object.get("stroke"),
                object.get("strokeWidth"),
                object.get("strokeAlignment"),
                object.get("strokeLinecap"),
                object.get("strokeLinejoin"),
            ),
        };
        let (Some(paints), Some(width_value)) = (paints, width_value) else {
            return Ok(Vec::new());
        };
        let weight = self.stroke_weight(width_value);
        if weight <= 0.0 {
            return Ok(Vec::new());
        }
        if !matches!(width_value, Value::Object(_)) {
            self.bind_variable(
                bindings,
                "strokeWeight",
                Some(width_value),
                Some(VariableType::Float),
            );
        }
        let converted = self.convert_paints(Some(paints), width, height, bindings, true)?;
        if converted.is_empty() {
            return Ok(Vec::new());
        }
        let align = match align_value.and_then(Value::as_str) {
            Some("inside" | "inner") => StrokeAlign::Inside,
            Some("outside" | "outer") => StrokeAlign::Outside,
            _ => StrokeAlign::Center,
        };
        let cap = match cap_value.and_then(Value::as_str) {
            Some("round") => StrokeCap::Round,
            Some("square") => StrokeCap::Square,
            _ => StrokeCap::Butt,
        };
        let join = match join_value.and_then(Value::as_str) {
            Some("round") => StrokeJoin::Round,
            Some("bevel") => StrokeJoin::Bevel,
            _ => StrokeJoin::Miter,
        };
        Ok(converted
            .into_iter()
            .map(|paint| Stroke {
                paint,
                weight,
                align,
                cap,
                join,
                dash_pattern: Vec::new(),
                visible: true,
            })
            .collect())
    }

    fn stroke_weight(&self, value: &Value) -> f32 {
        match value {
            Value::Object(sides) => {
                let side = |key: &str| self.resolve_number_f64(sides.get(key), 0.0).max(0.0);
                let weight = side("top")
                    .max(side("right"))
                    .max(side("bottom"))
                    .max(side("left"));
                to_f32(weight)
            }
            _ => to_f32(self.resolve_number_f64(Some(value), 0.0).max(0.0)),
        }
    }

    fn convert_effects(&self, value: Option<&Value>) -> Result<Vec<Effect>, IoError> {
        let Some(value) = value else {
            return Ok(Vec::new());
        };
        let entries: Vec<&Value> = match value {
            Value::Array(items) => {
                self.check_style_len(items.len())?;
                items.iter().collect()
            }
            Value::Null => return Ok(Vec::new()),
            other => vec![other],
        };
        let mut effects = Vec::new();
        for entry in entries {
            let Some(object) = entry.as_object() else {
                continue;
            };
            let Some(kind) = object.get("type").and_then(Value::as_str) else {
                continue;
            };
            let visible = self.resolve_bool(object.get("enabled"), true);
            match kind {
                "blur" | "background_blur" => {
                    let radius =
                        to_f32(self.resolve_number_f64(object.get("radius"), 0.0).max(0.0));
                    let blur = Blur { radius, visible };
                    effects.push(if kind == "blur" {
                        Effect::LayerBlur(blur)
                    } else {
                        Effect::BackgroundBlur(blur)
                    });
                }
                "shadow" => {
                    let color = object
                        .get("color")
                        .and_then(|value| self.resolve_color(value))
                        .unwrap_or_else(|| Color::new(0.0, 0.0, 0.0, 0.25));
                    let offset = object.get("offset").and_then(Value::as_object);
                    let offset_x = to_f32(
                        self.resolve_number_f64(offset.and_then(|offset| offset.get("x")), 0.0),
                    );
                    let offset_y = to_f32(
                        self.resolve_number_f64(offset.and_then(|offset| offset.get("y")), 0.0),
                    );
                    let blur = to_f32(self.resolve_number_f64(object.get("blur"), 0.0).max(0.0));
                    let spread = to_f32(self.resolve_number_f64(object.get("spread"), 0.0));
                    let shadow = BoxShadow {
                        color,
                        offset: Point::new(offset_x, offset_y),
                        blur,
                        spread,
                        visible,
                    };
                    effects.push(
                        if object.get("shadowType").and_then(Value::as_str) == Some("inner") {
                            Effect::InnerShadow(shadow)
                        } else {
                            Effect::DropShadow(shadow)
                        },
                    );
                }
                _ => {}
            }
        }
        Ok(effects)
    }
}

fn build_combinations(
    axes: &[ThemeAxis],
    limits: &IoLimits,
) -> Result<Vec<BTreeMap<String, String>>, IoError> {
    let mut result = vec![BTreeMap::new()];
    for axis in axes {
        let mut next = Vec::new();
        for base in &result {
            for value in &axis.values {
                let mut combination = base.clone();
                combination.insert(axis.name.clone(), value.clone());
                next.push(combination);
                if next.len() > limits.max_style_entries {
                    return Err(IoError::LimitExceeded {
                        kind: "variable modes",
                        limit: u64::try_from(limits.max_style_entries).unwrap_or(u64::MAX),
                        actual: u64::try_from(next.len()).unwrap_or(u64::MAX),
                    });
                }
            }
        }
        result = next;
    }
    Ok(result)
}

fn parse_size_string(text: &str, fallback: f64) -> Option<ParsedSize> {
    let trimmed = text.trim();
    match trimmed {
        "fill_container" => {
            return Some(ParsedSize {
                value: fallback,
                sizing: ParsedSizing::Fill,
            });
        }
        "fit_content" | "hug_content" => {
            return Some(ParsedSize {
                value: fallback,
                sizing: ParsedSizing::Hug,
            });
        }
        _ => {}
    }
    if let Some(value) = parse_parameterized(trimmed, "fill_container(") {
        return Some(ParsedSize {
            value,
            sizing: ParsedSizing::Fill,
        });
    }
    if let Some(value) = parse_parameterized(trimmed, "fit_content(")
        .or_else(|| parse_parameterized(trimmed, "hug_content("))
    {
        return Some(ParsedSize {
            value,
            sizing: ParsedSizing::Hug,
        });
    }
    trimmed
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .map(ParsedSize::fixed)
}

fn parse_parameterized(text: &str, prefix: &str) -> Option<f64> {
    let inner = text.strip_prefix(prefix)?.strip_suffix(')')?.trim();
    if inner.is_empty() {
        return None;
    }
    inner.parse::<f64>().ok().filter(|value| value.is_finite())
}

fn node_kind(node_type: &str, object: &Map<String, Value>) -> NodeKind {
    match node_type {
        "frame" => {
            let reusable = match object.get("reusable") {
                None | Some(Value::Null) => false,
                Some(Value::Bool(flag)) => *flag,
                Some(Value::Object(_) | Value::Array(_)) => true,
                Some(_) => false,
            };
            if reusable {
                NodeKind::Component
            } else {
                NodeKind::Frame
            }
        }
        "variants" => NodeKind::ComponentSet,
        "rectangle" => NodeKind::Rectangle,
        "ellipse" => NodeKind::Ellipse,
        "polygon" => NodeKind::Polygon,
        "group" => NodeKind::Group,
        "text" | "icon_font" => NodeKind::Text,
        "path" => NodeKind::Vector,
        "line" => NodeKind::Line,
        "star" => NodeKind::Star,
        _ => NodeKind::Frame,
    }
}

fn layout_mode(node_type: &str, object: &Map<String, Value>) -> LayoutMode {
    if let Some(direction) = object.get("layout").and_then(Value::as_str) {
        match direction.trim().to_ascii_lowercase().as_str() {
            "row" | "horizontal" => return LayoutMode::Horizontal,
            "column" | "col" | "vertical" => return LayoutMode::Vertical,
            "grid" => return LayoutMode::Grid,
            _ => return LayoutMode::None,
        }
    }
    if matches!(node_type, "frame" | "variants") && !object.contains_key("layout") {
        LayoutMode::Horizontal
    } else {
        LayoutMode::None
    }
}

fn map_primary_align(value: Option<&str>) -> PrimaryAxisAlign {
    match value.map(str::trim) {
        Some("center" | "flex-center") => PrimaryAxisAlign::Center,
        Some("end" | "flex-end" | "flow-end") => PrimaryAxisAlign::Max,
        Some("space_between" | "space-between" | "between") => PrimaryAxisAlign::SpaceBetween,
        _ => PrimaryAxisAlign::Min,
    }
}

fn map_counter_align(value: Option<&str>) -> CounterAxisAlign {
    match value.map(str::trim) {
        Some("center" | "flex-center") => CounterAxisAlign::Center,
        Some("end" | "flex-end" | "flow-end") => CounterAxisAlign::Max,
        Some("stretch") => CounterAxisAlign::Stretch,
        _ => CounterAxisAlign::Min,
    }
}

fn weight_from_number(number: f64) -> u16 {
    if !number.is_finite() || number <= 0.0 {
        return 400;
    }
    clamp_weight(number)
}

fn weight_from_text(text: &str) -> Option<u16> {
    let trimmed = text.trim();
    if let Ok(number) = trimmed.parse::<f64>()
        && number.is_finite()
        && number > 0.0
    {
        return Some(clamp_weight(number));
    }
    let weight = match trimmed.to_ascii_lowercase().as_str() {
        "thin" => 100,
        "extralight" => 200,
        "light" => 300,
        "normal" | "regular" => 400,
        "medium" => 500,
        "semibold" => 600,
        "bold" => 700,
        "extrabold" => 800,
        "black" => 900,
        _ => return None,
    };
    Some(weight)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to 1..=1000 before conversion"
)]
fn clamp_weight(number: f64) -> u16 {
    number.round().clamp(1.0, 1000.0) as u16
}
