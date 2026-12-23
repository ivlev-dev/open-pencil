use std::collections::{BTreeMap, BTreeSet};

use super::model::{
    FlowArrowhead, FlowDirection, FlowEdge, FlowLabel, FlowNode, FlowShape, FlowStroke,
    FlowSubgraph, Flowchart, LabelFormat,
};
use super::preprocess::{parse_direction, read_label, strip_keyword};
use super::shapes::{bracket_shape, shape_by_name};
use super::style::split_declarations;
use crate::IoError;

#[derive(Clone, Copy)]
struct Cursor<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> Cursor<'a> {
    const fn new(input: &'a str) -> Self {
        Self { input, pos: 0 }
    }

    const fn at(input: &'a str, pos: usize) -> Self {
        Self { input, pos }
    }

    fn rest(&self) -> &'a str {
        self.input.get(self.pos..).unwrap_or("")
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos = self.pos.saturating_add(ch.len_utf8());
        Some(ch)
    }

    fn advance(&mut self, bytes: usize) {
        self.pos = self.pos.saturating_add(bytes).min(self.input.len());
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.bump();
        }
    }

    fn starts_with(&self, text: &str) -> bool {
        self.rest().starts_with(text)
    }
}

fn is_id_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn is_line_char(ch: char) -> bool {
    matches!(ch, '-' | '.' | '=' | '~')
}

fn is_class_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == ','
}

#[derive(Default)]
struct NodeUpdate {
    label: Option<FlowLabel>,
    shape: Option<FlowShape>,
    classes: Vec<String>,
    styles: Vec<String>,
}

struct FlowParserState {
    direction: FlowDirection,
    nodes: Vec<FlowNode>,
    node_index: BTreeMap<String, usize>,
    edges: Vec<FlowEdge>,
    closed_subgraphs: Vec<FlowSubgraph>,
    closed_subgraph_members: BTreeSet<String>,
    open_subgraphs: Vec<FlowSubgraph>,
    subgraph_ids: BTreeSet<String>,
    class_defs: BTreeMap<String, Vec<String>>,
    default_edge_styles: Vec<String>,
    pending_classes: BTreeMap<String, Vec<String>>,
    pending_styles: BTreeMap<String, Vec<String>>,
    title: Option<String>,
    subgraph_count: usize,
}

pub(crate) fn parse(code: &str, title: Option<String>) -> Result<Flowchart, IoError> {
    let trimmed = code.trim_start();
    let after_keyword = strip_keyword(trimmed, "flowchart")
        .or_else(|| strip_keyword(trimmed, "graph"))
        .ok_or(IoError::InvalidMermaid("expected flowchart or graph"))?;
    let mut direction = FlowDirection::Tb;
    let trimmed_horizontal = after_keyword.trim_start_matches([' ', '\t']);
    let after = if trimmed_horizontal.starts_with('\n')
        || trimmed_horizontal.starts_with(';')
        || trimmed_horizontal.is_empty()
    {
        trimmed_horizontal
    } else {
        let token_end = trimmed_horizontal
            .find(|ch: char| ch.is_whitespace() || ch == ';')
            .unwrap_or(trimmed_horizontal.len());
        let token = trimmed_horizontal.get(..token_end).unwrap_or("");
        if looks_like_direction(token) {
            direction = parse_direction(token);
            trimmed_horizontal.get(token_end..).unwrap_or("")
        } else {
            trimmed_horizontal
        }
    };
    let mut state = FlowParserState {
        direction,
        nodes: Vec::new(),
        node_index: BTreeMap::new(),
        edges: Vec::new(),
        closed_subgraphs: Vec::new(),
        closed_subgraph_members: BTreeSet::new(),
        open_subgraphs: Vec::new(),
        subgraph_ids: BTreeSet::new(),
        class_defs: BTreeMap::new(),
        default_edge_styles: Vec::new(),
        pending_classes: BTreeMap::new(),
        pending_styles: BTreeMap::new(),
        title,
        subgraph_count: 0,
    };
    for statement in split_statements(after) {
        state.parse_statement(statement)?;
    }
    if !state.open_subgraphs.is_empty() {
        return Err(IoError::InvalidMermaid("unclosed subgraph"));
    }
    Ok(state.finish())
}

fn looks_like_direction(token: &str) -> bool {
    matches!(
        token,
        "TD" | "TB" | "BT" | "LR" | "RL" | "td" | "tb" | "bt" | "lr" | "rl" | ">" | "<" | "^" | "v"
    )
}

fn split_statements(source: &str) -> Vec<&str> {
    let mut statements = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, ch) in source.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if let Some(active) = quote {
            if ch == active {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '[' | '(' | '{' => depth = depth.saturating_add(1),
            ']' | ')' | '}' => depth = depth.saturating_sub(1),
            '\n' | ';' if depth == 0 => {
                let current = source.get(start..index).unwrap_or("");
                if ch == ';' && is_css_statement(current) {
                    continue;
                }
                let trimmed = current.trim();
                if !trimmed.is_empty() {
                    statements.push(trimmed);
                }
                start = index + ch.len_utf8();
            }
            _ => {}
        }
    }
    let trimmed = source.get(start..).unwrap_or("").trim();
    if !trimmed.is_empty() {
        statements.push(trimmed);
    }
    statements
}

fn is_css_statement(current: &str) -> bool {
    let trimmed = current.trim_start();
    ["style", "classDef", "linkStyle"]
        .iter()
        .any(|keyword| strip_keyword(trimmed, keyword).is_some())
}

fn is_ignored_statement(statement: &str) -> bool {
    let first = statement
        .split(|ch: char| ch.is_whitespace() || ch == ':')
        .next()
        .unwrap_or("");
    matches!(
        first,
        "click"
            | "call"
            | "callback"
            | "href"
            | "tooltip"
            | "link"
            | "links"
            | "properties"
            | "details"
            | "accTitle"
            | "accDescr"
            | "interpolate"
            | "init"
            | "theme"
            | "config"
            | "securityLevel"
            | "layout"
            | "themeVariables"
    )
}

impl FlowParserState {
    fn parse_statement(&mut self, statement: &str) -> Result<(), IoError> {
        let statement = statement.trim();
        if statement.is_empty() {
            return Ok(());
        }
        if let Some(rest) = strip_keyword(statement, "subgraph") {
            return self.open_subgraph(rest);
        }
        if strip_keyword(statement, "end").is_some() {
            return self.close_subgraph();
        }
        if let Some(rest) = strip_keyword(statement, "direction") {
            let direction = parse_direction(rest);
            if let Some(open) = self.open_subgraphs.last_mut() {
                open.direction = Some(direction);
            } else {
                self.direction = direction;
            }
            return Ok(());
        }
        if let Some(rest) = strip_keyword(statement, "classDef") {
            self.parse_class_def(rest);
            return Ok(());
        }
        if let Some(rest) = strip_keyword(statement, "class") {
            self.parse_class_statement(rest)?;
            return Ok(());
        }
        if let Some(rest) = strip_keyword(statement, "style") {
            self.parse_style_statement(rest)?;
            return Ok(());
        }
        if let Some(rest) = strip_keyword(statement, "linkStyle") {
            self.parse_link_style(rest)?;
            return Ok(());
        }
        if let Some(rest) = strip_keyword(statement, "title") {
            let title = rest.trim_start_matches(':').trim();
            if !title.is_empty() && self.title.is_none() {
                self.title = Some(read_label(title).text);
            }
            return Ok(());
        }
        if is_ignored_statement(statement) {
            return Ok(());
        }
        self.parse_edge_statement(statement)
    }

    fn open_subgraph(&mut self, rest: &str) -> Result<(), IoError> {
        let rest = rest.trim();
        let default_id = format!("subGraph{}", self.subgraph_count);
        self.subgraph_count = self.subgraph_count.saturating_add(1);
        let (id, title) = if rest.is_empty() {
            (default_id, FlowLabel::text(""))
        } else if rest.starts_with('"') && rest.ends_with('"') {
            (default_id, read_label(rest))
        } else if let Some(bracket) = rest.find('[') {
            let id_part = rest.get(..bracket).unwrap_or("").trim();
            let title_part = rest.get(bracket..).unwrap_or("");
            if !title_part.ends_with(']') {
                return Err(IoError::InvalidMermaid("malformed subgraph title"));
            }
            let inner = title_part
                .get(1..title_part.len().saturating_sub(1))
                .unwrap_or("");
            let id = if id_part.is_empty() {
                default_id
            } else {
                id_part.to_owned()
            };
            (id, read_label(inner))
        } else if rest.chars().any(char::is_whitespace) {
            (default_id, read_label(rest))
        } else {
            (rest.to_owned(), read_label(rest))
        };
        let mut subgraph = FlowSubgraph {
            id: id.clone(),
            title,
            members: Vec::new(),
            direction: None,
            classes: Vec::new(),
            styles: Vec::new(),
        };
        if let Some(classes) = self.pending_classes.remove(&id) {
            subgraph.classes.extend(classes);
        }
        if let Some(styles) = self.pending_styles.remove(&id) {
            subgraph.styles.extend(styles);
        }
        self.subgraph_ids.insert(id);
        self.open_subgraphs.push(subgraph);
        Ok(())
    }

    fn close_subgraph(&mut self) -> Result<(), IoError> {
        let Some(mut subgraph) = self.open_subgraphs.pop() else {
            return Err(IoError::InvalidMermaid("unexpected end"));
        };
        let mut own = Vec::new();
        for member in subgraph.members.drain(..) {
            if member == subgraph.id
                || self.closed_subgraph_members.contains(&member)
                || own.contains(&member)
            {
                continue;
            }
            own.push(member);
        }
        subgraph.members = own;
        if let Some(existing) = self
            .closed_subgraphs
            .iter_mut()
            .find(|candidate| candidate.id == subgraph.id)
        {
            for member in subgraph.members {
                if !existing.members.contains(&member) {
                    existing.members.push(member);
                }
            }
            existing.classes.extend(subgraph.classes);
            existing.styles.extend(subgraph.styles);
        } else {
            for member in &subgraph.members {
                self.closed_subgraph_members.insert(member.clone());
            }
            self.closed_subgraphs.push(subgraph.clone());
        }
        if let Some(parent) = self.open_subgraphs.last_mut()
            && !parent.members.contains(&subgraph.id)
        {
            parent.members.push(subgraph.id.clone());
        }
        Ok(())
    }

    fn parse_class_def(&mut self, rest: &str) {
        let rest = rest.trim();
        let mut split = rest.splitn(2, char::is_whitespace);
        let names = split.next().unwrap_or("");
        let declarations_text = split.next().unwrap_or("");
        let declarations = split_declarations(declarations_text);
        for name in names.split(',') {
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            let entry = self.class_defs.entry(name.to_owned()).or_default();
            entry.extend(declarations.iter().cloned());
        }
    }

    fn parse_class_statement(&mut self, rest: &str) -> Result<(), IoError> {
        let tokens: Vec<&str> = rest.split_whitespace().collect();
        if tokens.len() < 2 {
            return Ok(());
        }
        let class_token = tokens.last().copied().unwrap_or("");
        let ids_part = tokens
            .get(..tokens.len().saturating_sub(1))
            .map(|slice| slice.join(" "))
            .unwrap_or_default();
        let classes: Vec<&str> = class_token
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .collect();
        for id in ids_part.split(',') {
            let id = id.trim();
            if id.is_empty() {
                continue;
            }
            for class in &classes {
                self.apply_class(id, class);
            }
        }
        Ok(())
    }

    fn apply_class(&mut self, id: &str, class: &str) {
        if let Some(subgraph) = self.find_subgraph_mut(id) {
            subgraph.classes.push(class.to_owned());
            return;
        }
        if let Some(index) = self.node_index.get(id).copied() {
            if let Some(node) = self.nodes.get_mut(index) {
                node.classes.push(class.to_owned());
            }
            return;
        }
        self.pending_classes
            .entry(id.to_owned())
            .or_default()
            .push(class.to_owned());
    }

    fn parse_style_statement(&mut self, rest: &str) -> Result<(), IoError> {
        let rest = rest.trim();
        let mut split = rest.splitn(2, char::is_whitespace);
        let ids = split.next().unwrap_or("");
        let declarations_text = split.next().unwrap_or("");
        let declarations = split_declarations(declarations_text);
        if declarations.is_empty() {
            return Ok(());
        }
        for id in ids.split(',') {
            let id = id.trim();
            if id.is_empty() {
                continue;
            }
            self.apply_style(id, &declarations);
        }
        Ok(())
    }

    fn apply_style(&mut self, id: &str, declarations: &[String]) {
        if let Some(subgraph) = self.find_subgraph_mut(id) {
            subgraph.styles.extend(declarations.iter().cloned());
            return;
        }
        if let Some(index) = self.node_index.get(id).copied() {
            if let Some(node) = self.nodes.get_mut(index) {
                node.styles.extend(declarations.iter().cloned());
            }
            return;
        }
        let entry = self.pending_styles.entry(id.to_owned()).or_default();
        entry.extend(declarations.iter().cloned());
    }

    fn parse_link_style(&mut self, rest: &str) -> Result<(), IoError> {
        let rest = rest.trim();
        let mut split = rest.splitn(2, char::is_whitespace);
        let positions = split.next().unwrap_or("");
        let mut declarations_text = split.next().unwrap_or("").trim();
        if let Some(after_interpolate) = strip_keyword(declarations_text, "interpolate") {
            let after_interpolate = after_interpolate.trim_start();
            declarations_text = after_interpolate
                .split_once(char::is_whitespace)
                .map_or("", |(_, rest)| rest.trim());
        }
        let declarations = split_declarations(declarations_text);
        if positions == "default" {
            self.default_edge_styles = declarations;
            return Ok(());
        }
        for position in positions.split(',') {
            let position = position.trim();
            if position.is_empty() {
                continue;
            }
            let index = position
                .parse::<usize>()
                .map_err(|_| IoError::InvalidMermaid("invalid linkStyle index"))?;
            let Some(edge) = self.edges.get_mut(index) else {
                return Err(IoError::InvalidMermaid("linkStyle index out of bounds"));
            };
            edge.styles = declarations.clone();
        }
        Ok(())
    }

    fn find_subgraph_mut(&mut self, id: &str) -> Option<&mut FlowSubgraph> {
        if let Some(index) = self
            .open_subgraphs
            .iter()
            .rposition(|subgraph| subgraph.id == id)
            && let Some(subgraph) = self.open_subgraphs.get_mut(index)
        {
            return Some(subgraph);
        }
        self.closed_subgraphs
            .iter_mut()
            .rev()
            .find(|subgraph| subgraph.id == id)
    }

    fn add_node(&mut self, id: &str, update: NodeUpdate) {
        if id.is_empty() || self.subgraph_ids.contains(id) {
            return;
        }
        if self.edges.iter().any(|edge| edge.id == id) {
            return;
        }
        let index = if let Some(index) = self.node_index.get(id).copied() {
            index
        } else {
            let mut node = FlowNode {
                id: id.to_owned(),
                label: FlowLabel::text(id),
                shape: FlowShape::Rect,
                classes: Vec::new(),
                styles: Vec::new(),
            };
            if let Some(classes) = self.pending_classes.remove(id) {
                node.classes.extend(classes);
            }
            if let Some(styles) = self.pending_styles.remove(id) {
                node.styles.extend(styles);
            }
            let index = self.nodes.len();
            self.nodes.push(node);
            self.node_index.insert(id.to_owned(), index);
            index
        };
        if let Some(open) = self.open_subgraphs.last_mut()
            && !open.members.iter().any(|member| member == id)
        {
            open.members.push(id.to_owned());
        }
        if let Some(node) = self.nodes.get_mut(index) {
            if let Some(label) = update.label {
                node.label = label;
            }
            if let Some(shape) = update.shape {
                node.shape = shape;
            }
            node.classes.extend(update.classes);
            node.styles.extend(update.styles);
        }
    }

    fn parse_edge_statement(&mut self, statement: &str) -> Result<(), IoError> {
        let mut cursor = Cursor::new(statement);
        cursor.skip_ws();
        let mut current = self.parse_node_group(&mut cursor)?;
        loop {
            let save = cursor.pos;
            cursor.skip_ws();
            if cursor.peek().is_none() {
                break;
            }
            let Some((token, label, edge_id)) = parse_link(&mut cursor)? else {
                cursor.pos = save;
                break;
            };
            cursor.skip_ws();
            let next = self.parse_node_group(&mut cursor)?;
            self.add_edges(&current, &next, &token, label.as_ref(), edge_id.as_deref());
            current = next;
        }
        cursor.skip_ws();
        if cursor.peek().is_some() {
            return Err(IoError::InvalidMermaid("malformed flowchart statement"));
        }
        Ok(())
    }

    fn parse_node_group(&mut self, cursor: &mut Cursor<'_>) -> Result<Vec<String>, IoError> {
        let mut ids = Vec::new();
        loop {
            cursor.skip_ws();
            let id = self.parse_node_ref(cursor)?;
            ids.push(id);
            cursor.skip_ws();
            if cursor.peek() == Some('&') {
                cursor.bump();
                continue;
            }
            break;
        }
        Ok(ids)
    }

    fn parse_node_ref(&mut self, cursor: &mut Cursor<'_>) -> Result<String, IoError> {
        let id_start = cursor.pos;
        while cursor.peek().is_some_and(is_id_char) {
            cursor.bump();
        }
        let id = cursor
            .input
            .get(id_start..cursor.pos)
            .unwrap_or("")
            .to_owned();
        if id.is_empty() {
            return Err(IoError::InvalidMermaid("expected node id"));
        }
        let mut update = NodeUpdate::default();
        loop {
            if cursor.starts_with("@{") {
                self.parse_shape_data(cursor, &mut update)?;
                continue;
            }
            if cursor.starts_with(":::") {
                cursor.advance(3);
                let class_start = cursor.pos;
                while cursor.peek().is_some_and(is_class_char) {
                    cursor.bump();
                }
                let classes_raw = cursor.input.get(class_start..cursor.pos).unwrap_or("");
                if classes_raw.is_empty() {
                    return Err(IoError::InvalidMermaid("expected class name"));
                }
                for class in classes_raw.split(',') {
                    let class = class.trim();
                    if !class.is_empty() {
                        update.classes.push(class.to_owned());
                    }
                }
                continue;
            }
            if let Some((shape, label)) = parse_bracket(cursor)? {
                update.shape = Some(shape);
                update.label = Some(label);
                continue;
            }
            break;
        }
        self.add_node(&id, update);
        Ok(id)
    }

    fn parse_shape_data(
        &mut self,
        cursor: &mut Cursor<'_>,
        update: &mut NodeUpdate,
    ) -> Result<(), IoError> {
        cursor.advance(2);
        let start = cursor.pos;
        let mut depth = 1usize;
        let mut quote = false;
        let mut escaped = false;
        let mut end = None;
        while let Some(ch) = cursor.peek() {
            if escaped {
                escaped = false;
                cursor.bump();
                continue;
            }
            if ch == '\\' {
                escaped = true;
                cursor.bump();
                continue;
            }
            if quote {
                if ch == '"' {
                    quote = false;
                }
                cursor.bump();
                continue;
            }
            match ch {
                '"' => quote = true,
                '{' => depth = depth.saturating_add(1),
                '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = Some(cursor.pos);
                        cursor.bump();
                        break;
                    }
                }
                _ => {}
            }
            cursor.bump();
        }
        let Some(end) = end else {
            return Err(IoError::InvalidMermaid("unterminated shape data"));
        };
        let content = cursor.input.get(start..end).unwrap_or("");
        let mut shape_name: Option<String> = None;
        let mut label_value: Option<String> = None;
        let mut label_markdown = true;
        for pair in split_shape_pairs(content) {
            let Some((key, value)) = pair.split_once(':') else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim();
            match key.as_str() {
                "shape" => shape_name = Some(unquote(value).to_owned()),
                "label" => label_value = Some(value.to_owned()),
                "labeltype" => {
                    let kind = unquote(value).to_ascii_lowercase();
                    label_markdown = !(kind == "text" || kind == "string");
                }
                _ => {}
            }
        }
        if let Some(name) = shape_name {
            let shape =
                shape_by_name(&name).ok_or(IoError::InvalidMermaid("unknown Mermaid shape"))?;
            update.shape = Some(shape);
        }
        if let Some(value) = label_value {
            let mut label = read_label(&value);
            label.format = if label_markdown {
                LabelFormat::Markdown
            } else {
                LabelFormat::Text
            };
            update.label = Some(label);
        }
        Ok(())
    }

    fn add_edges(
        &mut self,
        starts: &[String],
        ends: &[String],
        token: &LinkToken,
        label: Option<&FlowLabel>,
        edge_id: Option<&str>,
    ) {
        let (start_arrow, end_arrow) = arrowheads(token);
        for from in starts {
            for to in ends {
                let named = starts.last().is_some_and(|value| value == from)
                    && ends.first().is_some_and(|value| value == to);
                let id = if named
                    && let Some(edge_id) = edge_id
                    && !self.edges.iter().any(|edge| edge.id == edge_id)
                {
                    edge_id.to_owned()
                } else {
                    let count = self
                        .edges
                        .iter()
                        .filter(|edge| edge.from == *from && edge.to == *to)
                        .count();
                    format!("L_{from}_{to}_{count}")
                };
                self.edges.push(FlowEdge {
                    id,
                    from: from.clone(),
                    to: to.clone(),
                    label: label.cloned(),
                    start_arrow,
                    end_arrow,
                    stroke: token.stroke,
                    length: token.length,
                    styles: Vec::new(),
                });
            }
        }
    }

    fn finish(mut self) -> Flowchart {
        let subgraph_ids: BTreeSet<String> = self
            .closed_subgraphs
            .iter()
            .map(|sg| sg.id.clone())
            .collect();
        for subgraph in &mut self.closed_subgraphs {
            if let Some(index) = self.node_index.get(&subgraph.id).copied()
                && let Some(node) = self.nodes.get(index)
            {
                for style in &node.styles {
                    if !subgraph.styles.contains(style) {
                        subgraph.styles.push(style.clone());
                    }
                }
                for class in &node.classes {
                    if !subgraph.classes.contains(class) {
                        subgraph.classes.push(class.clone());
                    }
                }
            }
        }
        let nodes = self
            .nodes
            .into_iter()
            .filter(|node| !subgraph_ids.contains(&node.id))
            .collect();
        let mut edges = self.edges;
        for edge in &mut edges {
            let mut combined = self.default_edge_styles.clone();
            combined.append(&mut edge.styles);
            edge.styles = combined;
        }
        Flowchart {
            direction: self.direction,
            nodes,
            edges,
            subgraphs: self.closed_subgraphs,
            class_defs: self.class_defs,
            title: self.title,
        }
    }
}

fn unquote(value: &str) -> &str {
    let trimmed = value.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed.get(1..trimmed.len() - 1).unwrap_or(trimmed)
    } else {
        trimmed
    }
}

fn split_shape_pairs(content: &str) -> Vec<&str> {
    let mut pairs = Vec::new();
    let mut start = 0usize;
    let mut quote = false;
    let mut escaped = false;
    for (index, ch) in content.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && quote {
            escaped = true;
            continue;
        }
        if ch == '"' {
            quote = !quote;
            continue;
        }
        if !quote && (ch == ',' || ch == '\n') {
            let part = content.get(start..index).unwrap_or("").trim();
            if !part.is_empty() {
                pairs.push(part);
            }
            start = index + ch.len_utf8();
        }
    }
    let part = content.get(start..).unwrap_or("").trim();
    if !part.is_empty() {
        pairs.push(part);
    }
    pairs
}

fn parse_bracket(cursor: &mut Cursor<'_>) -> Result<Option<(FlowShape, FlowLabel)>, IoError> {
    let rest = cursor.rest();
    if rest.starts_with("(((") {
        return bracket_with(cursor, "(((", ")))", "doublecircle");
    }
    if rest.starts_with("((") {
        return bracket_with(cursor, "((", "))", "circle");
    }
    if rest.starts_with("([") {
        return bracket_with(cursor, "([", "])", "stadium");
    }
    if rest.starts_with("[[") {
        return bracket_with(cursor, "[[", "]]", "subroutine");
    }
    if rest.starts_with("[(") {
        return bracket_with(cursor, "[(", ")]", "cylinder");
    }
    if rest.starts_with("(-") {
        return bracket_with(cursor, "(-", "-)", "ellipse");
    }
    if rest.starts_with("[/") || rest.starts_with("[\\") {
        let open = rest.chars().nth(1).unwrap_or('/');
        cursor.advance(2);
        let Some((raw_content, close_pos)) = scan_to_char(cursor, ']') else {
            return Err(IoError::InvalidMermaid("malformed node shape"));
        };
        cursor.advance(close_pos.saturating_add(1));
        let close_slash = raw_content.chars().last().unwrap_or(' ');
        let label_raw = raw_content
            .get(..raw_content.len().saturating_sub(close_slash.len_utf8()))
            .unwrap_or("");
        let kind = match (open, close_slash) {
            ('/', '/') => "lean_right",
            ('\\', '\\') => "lean_left",
            ('/', '\\') => "trapezoid",
            _ => "inv_trapezoid",
        };
        return Ok(Some((bracket_shape(kind), read_label(label_raw))));
    }
    if rest.starts_with('[') {
        return bracket_with(cursor, "[", "]", "square");
    }
    if rest.starts_with('(') {
        return bracket_with(cursor, "(", ")", "round");
    }
    if rest.starts_with("{{") {
        return bracket_with(cursor, "{{", "}}", "hexagon");
    }
    if rest.starts_with('{') {
        return bracket_with(cursor, "{", "}", "diamond");
    }
    if rest.starts_with('>') {
        return bracket_with(cursor, ">", "]", "odd");
    }
    Ok(None)
}

fn bracket_with(
    cursor: &mut Cursor<'_>,
    open: &str,
    close: &str,
    kind: &str,
) -> Result<Option<(FlowShape, FlowLabel)>, IoError> {
    if !cursor.starts_with(open) {
        return Ok(None);
    }
    cursor.advance(open.len());
    let start = cursor.pos;
    let rest = cursor.rest();
    let mut quote = false;
    let mut escaped = false;
    let mut end = None;
    for (offset, ch) in rest.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if quote {
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                quote = false;
            }
            continue;
        }
        if ch == '"' {
            quote = true;
            continue;
        }
        if rest
            .get(offset..)
            .is_some_and(|slice| slice.starts_with(close))
        {
            end = Some(offset);
            break;
        }
    }
    let Some(end) = end else {
        return Err(IoError::InvalidMermaid("unterminated node shape"));
    };
    let label_raw = cursor.input.get(start..start + end).unwrap_or("");
    cursor.advance(end + close.len());
    Ok(Some((bracket_shape(kind), read_label(label_raw))))
}

fn scan_to_char(cursor: &Cursor<'_>, delimiter: char) -> Option<(String, usize)> {
    let rest = cursor.rest();
    let mut quote = false;
    let mut escaped = false;
    for (offset, ch) in rest.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if quote {
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                quote = false;
            }
            continue;
        }
        if ch == '"' {
            quote = true;
            continue;
        }
        if ch == delimiter {
            return Some((rest.get(..offset).unwrap_or("").to_owned(), offset));
        }
    }
    None
}

struct LinkToken {
    start_head: Option<char>,
    end_head: Option<char>,
    stroke: FlowStroke,
    length: usize,
}

fn arrowheads(token: &LinkToken) -> (FlowArrowhead, FlowArrowhead) {
    let start = match token.start_head {
        Some('<') => FlowArrowhead::Arrow,
        Some('o') => FlowArrowhead::Circle,
        Some('x') => FlowArrowhead::Cross,
        _ => FlowArrowhead::None,
    };
    let end = match token.end_head {
        Some('>') => FlowArrowhead::Arrow,
        Some('o') => FlowArrowhead::Circle,
        Some('x') => FlowArrowhead::Cross,
        _ => FlowArrowhead::None,
    };
    (start, end)
}

type ParsedLink = (LinkToken, Option<FlowLabel>, Option<String>);

fn parse_link(cursor: &mut Cursor<'_>) -> Result<Option<ParsedLink>, IoError> {
    let start = cursor.pos;
    cursor.skip_ws();
    let core_start = cursor.pos;
    let mut probe = *cursor;
    let id_start = probe.pos;
    while probe.peek().is_some_and(is_id_char) {
        probe.bump();
    }
    let mut edge_id = None;
    let mut core_cursor = Cursor::at(cursor.input, core_start);
    if probe.pos > id_start && probe.peek() == Some('@') {
        let id = cursor
            .input
            .get(id_start..probe.pos)
            .unwrap_or("")
            .to_owned();
        probe.bump();
        probe.skip_ws();
        edge_id = Some(id);
        core_cursor = probe;
    }
    let Some((token, label)) = parse_link_core(&mut core_cursor)? else {
        cursor.pos = start;
        return Ok(None);
    };
    cursor.pos = core_cursor.pos;
    Ok(Some((token, label, edge_id)))
}

fn parse_link_core(
    cursor: &mut Cursor<'_>,
) -> Result<Option<(LinkToken, Option<FlowLabel>)>, IoError> {
    let mut probe = *cursor;
    let start_head = take_start_head(&mut probe);
    let inline = inline_prefix_len(probe.rest()).is_some();
    if inline {
        let Some(prefix_len) = inline_prefix_len(probe.rest()) else {
            return Ok(None);
        };
        probe.advance(prefix_len);
        probe.skip_ws();
        let label_start = probe.pos;
        let label_rest = probe.rest();
        let mut found = None;
        for (offset, ch) in label_rest.char_indices() {
            if !matches!(ch, '-' | '.' | '=' | '~' | '<' | 'o' | 'x') {
                continue;
            }
            let absolute = label_start.saturating_add(offset);
            let mut candidate = Cursor::at(cursor.input, absolute);
            if let Some((token, end)) = parse_link_token_at(&mut candidate) {
                let combined = LinkToken {
                    start_head: start_head.or(token.start_head),
                    end_head: token.end_head,
                    stroke: token.stroke,
                    length: token.length,
                };
                let label_raw = cursor.input.get(label_start..absolute).unwrap_or("").trim();
                let label = read_label(label_raw);
                let label = if label.text.is_empty() {
                    None
                } else {
                    Some(label)
                };
                found = Some((combined, label, end));
                break;
            }
        }
        let Some((token, label, end)) = found else {
            return Err(IoError::InvalidMermaid("malformed edge link"));
        };
        cursor.pos = end;
        return Ok(Some((token, label)));
    }
    let Some((mut token, end)) = parse_link_token_at(&mut probe) else {
        return Ok(None);
    };
    probe.pos = end;
    if token.start_head.is_none() {
        token.start_head = start_head;
    }
    let after_token = probe.pos;
    probe.skip_ws();
    let label = if probe.peek() == Some('|') {
        probe.bump();
        let label_start = probe.pos;
        let rest = probe.rest();
        let mut quote = false;
        let mut escaped = false;
        let mut closing = None;
        for (offset, ch) in rest.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            if quote {
                if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    quote = false;
                }
                continue;
            }
            if ch == '"' {
                quote = true;
                continue;
            }
            if ch == '|' {
                closing = Some(offset);
                break;
            }
        }
        let Some(closing) = closing else {
            return Err(IoError::InvalidMermaid("unterminated edge label"));
        };
        let raw = probe
            .input
            .get(label_start..label_start.saturating_add(closing))
            .unwrap_or("");
        let label = read_label(raw);
        probe.advance(closing + 1);
        if label.text.is_empty() {
            None
        } else {
            Some(label)
        }
    } else {
        probe.pos = after_token;
        None
    };
    cursor.pos = probe.pos;
    Ok(Some((token, label)))
}

fn take_start_head(cursor: &mut Cursor<'_>) -> Option<char> {
    let rest = cursor.rest();
    let ch = rest.chars().next()?;
    if matches!(ch, '<' | 'o' | 'x') {
        let following = rest.get(ch.len_utf8()..).and_then(|s| s.chars().next());
        if following.is_some_and(is_line_char) {
            cursor.bump();
            return Some(ch);
        }
    }
    None
}

fn inline_prefix_len(rest: &str) -> Option<usize> {
    let prefix = if rest.starts_with("--") || rest.starts_with("==") || rest.starts_with("-.") {
        rest.get(..2)
    } else {
        None
    }?;
    let after = rest.get(2..)?;
    let next = after.chars().next()?;
    if next.is_whitespace() {
        Some(prefix.len())
    } else {
        None
    }
}

fn parse_link_token_at(cursor: &mut Cursor<'_>) -> Option<(LinkToken, usize)> {
    let mut probe = *cursor;
    let start_head = take_start_head(&mut probe);
    let body_start = probe.pos;
    while probe.peek().is_some_and(is_line_char) {
        probe.bump();
    }
    let body_end = probe.pos;
    if body_end == body_start {
        return None;
    }
    let end_head = match probe.peek() {
        Some('>') => {
            probe.bump();
            Some('>')
        }
        Some(ch @ ('o' | 'x')) => {
            probe.bump();
            Some(ch)
        }
        _ => None,
    };
    let body = cursor.input.get(body_start..body_end)?;
    let stroke = if body.chars().all(|ch| ch == '~') {
        FlowStroke::Invisible
    } else if body.chars().all(|ch| ch == '=') {
        FlowStroke::Thick
    } else if body.chars().all(|ch| ch == '-' || ch == '.') && body.contains('.') {
        FlowStroke::Dotted
    } else if body.chars().all(|ch| ch == '-') {
        FlowStroke::Normal
    } else {
        return None;
    };
    let valid = match stroke {
        FlowStroke::Invisible => body.len() >= 3,
        FlowStroke::Thick => body.len() >= 2,
        FlowStroke::Dotted => body.contains('.') && body.ends_with('-') && body.len() >= 2,
        FlowStroke::Normal => {
            if end_head.is_some() {
                body.len() >= 2
            } else {
                body.len() >= 3
            }
        }
    };
    if !valid {
        return None;
    }
    let line_len = if end_head.is_some() {
        body.len()
    } else {
        body.len().saturating_sub(1)
    };
    let length = match stroke {
        FlowStroke::Dotted => body.chars().filter(|ch| *ch == '.').count(),
        _ => line_len.saturating_sub(1),
    }
    .clamp(1, 10);
    cursor.pos = probe.pos;
    Some((
        LinkToken {
            start_head,
            end_head,
            stroke,
            length,
        },
        probe.pos,
    ))
}
