//! Implementation of the `query` command with a minimal XPath-like syntax.

use std::collections::{HashMap, HashSet};
use std::io::Write;

use open_pencil_graph::{Document, Node, NodeId, NodeKind, Transform};
use serde::Serialize;

use crate::cli::QueryArgs;
use crate::commands::{
    node_kind_name, print_json, read_document_input_strict, resolve_page_filter, scope_node_ids,
};
use crate::error::CliError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Axis {
    Child,
    Descendant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attribute {
    Name,
    Kind,
    Id,
    Width,
    Height,
    X,
    Y,
    Rotation,
}

impl Attribute {
    const fn is_text(self) -> bool {
        matches!(self, Self::Name | Self::Kind | Self::Id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operator {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Operator {
    fn parse(input: &str, pos: &mut usize) -> Result<Self, CliError> {
        let rest = &input[*pos..];
        let (operator, len) = if rest.starts_with("<=") {
            (Self::Le, 2)
        } else if rest.starts_with(">=") {
            (Self::Ge, 2)
        } else if rest.starts_with("!=") {
            (Self::Ne, 2)
        } else if rest.starts_with('=') {
            (Self::Eq, 1)
        } else if rest.starts_with('<') {
            (Self::Lt, 1)
        } else if rest.starts_with('>') {
            (Self::Gt, 1)
        } else {
            return Err(CliError::Usage(format!(
                "unsupported query operator near '{}'",
                rest.chars().take(8).collect::<String>()
            )));
        };
        *pos += len;
        Ok(operator)
    }

    fn matches_number(self, left: f64, right: f64) -> bool {
        match self {
            Self::Eq => left == right,
            Self::Ne => left != right,
            Self::Lt => left < right,
            Self::Le => left <= right,
            Self::Gt => left > right,
            Self::Ge => left >= right,
        }
    }

    fn matches_text(self, left: &str, right: &str) -> bool {
        match self {
            Self::Eq => left == right,
            Self::Ne => left != right,
            Self::Lt | Self::Le | Self::Gt | Self::Ge => false,
        }
    }
}

#[derive(Debug, Clone)]
enum Operand {
    Text(String),
    Number(f64),
}

#[derive(Debug, Clone)]
struct Predicate {
    attribute: Attribute,
    operator: Operator,
    operand: Operand,
}

#[derive(Debug, Clone)]
struct Step {
    axis: Axis,
    kind: Option<NodeKind>,
    predicates: Vec<Predicate>,
}

struct Parser<'a> {
    input: &'a str,
    pos: usize,
}

fn normalize_kind(raw: &str) -> String {
    raw.chars()
        .filter(|character| *character != '_' && *character != '-')
        .flat_map(char::to_lowercase)
        .collect()
}

fn parse_kind_name(raw: &str) -> Option<NodeKind> {
    let normalized = normalize_kind(raw);
    Some(match normalized.as_str() {
        "canvas" => NodeKind::Canvas,
        "frame" => NodeKind::Frame,
        "group" => NodeKind::Group,
        "section" => NodeKind::Section,
        "rectangle" => NodeKind::Rectangle,
        "ellipse" => NodeKind::Ellipse,
        "line" => NodeKind::Line,
        "polygon" => NodeKind::Polygon,
        "star" => NodeKind::Star,
        "vector" => NodeKind::Vector,
        "text" => NodeKind::Text,
        "component" => NodeKind::Component,
        "componentset" => NodeKind::ComponentSet,
        "instance" => NodeKind::Instance,
        "booleanoperation" => NodeKind::BooleanOperation,
        "connector" => NodeKind::Connector,
        "sticky" => NodeKind::Sticky,
        "slide" => NodeKind::Slide,
        "sliderow" => NodeKind::SlideRow,
        "slidegrid" => NodeKind::SlideGrid,
        "spec" => NodeKind::Spec,
        "shapewithtext" => NodeKind::ShapeWithText,
        _ => return None,
    })
}

fn parse_attribute(raw: &str) -> Result<Attribute, CliError> {
    match raw {
        "name" => Ok(Attribute::Name),
        "kind" => Ok(Attribute::Kind),
        "id" => Ok(Attribute::Id),
        "width" => Ok(Attribute::Width),
        "height" => Ok(Attribute::Height),
        "x" => Ok(Attribute::X),
        "y" => Ok(Attribute::Y),
        "rotation" => Ok(Attribute::Rotation),
        _ => Err(CliError::Usage(format!(
            "unsupported query attribute @{raw}"
        ))),
    }
}

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        Self { input, pos: 0 }
    }

    fn rest(&self) -> &'a str {
        &self.input[self.pos..]
    }

    fn skip_whitespace(&mut self) {
        while let Some(character) = self.rest().chars().next() {
            if !character.is_whitespace() {
                break;
            }
            self.pos += character.len_utf8();
        }
    }

    fn parse_axis(&mut self) -> Result<Axis, CliError> {
        let rest = self.rest();
        if rest.starts_with("//") {
            self.pos += 2;
            Ok(Axis::Descendant)
        } else if rest.starts_with('/') {
            self.pos += 1;
            Ok(Axis::Child)
        } else {
            Err(CliError::Usage(String::from(
                "query must start with / or //",
            )))
        }
    }

    fn parse_predicate(&mut self) -> Result<Predicate, CliError> {
        if !self.rest().starts_with('[') {
            return Err(CliError::Usage(String::from(
                "expected '[' to start a predicate",
            )));
        }
        self.pos += 1;
        self.skip_whitespace();
        if !self.rest().starts_with('@') {
            return Err(CliError::Usage(String::from(
                "query predicates must start with @attribute",
            )));
        }
        self.pos += 1;
        let start = self.pos;
        while let Some(character) = self.rest().chars().next() {
            if !character.is_ascii_alphanumeric() && character != '_' {
                break;
            }
            self.pos += character.len_utf8();
        }
        if self.pos == start {
            return Err(CliError::Usage(String::from(
                "query predicate attribute is empty",
            )));
        }
        let attribute = parse_attribute(&self.input[start..self.pos])?;
        self.skip_whitespace();
        let operator = Operator::parse(self.input, &mut self.pos)?;
        self.skip_whitespace();
        let operand = self.parse_operand()?;
        self.skip_whitespace();
        if !self.rest().starts_with(']') {
            return Err(CliError::Usage(String::from(
                "query predicate must end with ']'",
            )));
        }
        self.pos += 1;
        if attribute.is_text() {
            let Operand::Text(text) = &operand else {
                return Err(CliError::Usage(format!(
                    "query attribute @{attribute:?} requires a quoted string value"
                )));
            };
            if !matches!(operator, Operator::Eq | Operator::Ne) {
                return Err(CliError::Usage(format!(
                    "query attribute @{attribute:?} supports only = and !="
                )));
            }
            if attribute == Attribute::Kind && parse_kind_name(text).is_none() {
                return Err(CliError::Usage(format!(
                    "unsupported node kind in query: {text}"
                )));
            }
        } else if !matches!(operand, Operand::Number(_)) {
            return Err(CliError::Usage(format!(
                "query attribute @{attribute:?} requires a numeric value"
            )));
        }
        Ok(Predicate {
            attribute,
            operator,
            operand,
        })
    }

    fn parse_operand(&mut self) -> Result<Operand, CliError> {
        let Some(first) = self.rest().chars().next() else {
            return Err(CliError::Usage(String::from(
                "query predicate is missing a value",
            )));
        };
        if first == '\'' || first == '"' {
            return self.parse_string(first).map(Operand::Text);
        }
        let start = self.pos;
        while let Some(character) = self.rest().chars().next() {
            if character.is_whitespace() || character == ']' {
                break;
            }
            self.pos += character.len_utf8();
        }
        let raw = &self.input[start..self.pos];
        if raw.is_empty() {
            return Err(CliError::Usage(String::from(
                "query predicate is missing a value",
            )));
        }
        let number = raw
            .parse::<f64>()
            .map_err(|_| CliError::Usage(format!("invalid numeric value in query: {raw}")))?;
        if !number.is_finite() {
            return Err(CliError::Usage(format!(
                "non-finite numeric value in query: {raw}"
            )));
        }
        Ok(Operand::Number(number))
    }

    fn parse_string(&mut self, quote: char) -> Result<String, CliError> {
        self.pos += quote.len_utf8();
        let mut value = String::new();
        loop {
            let Some(character) = self.rest().chars().next() else {
                return Err(CliError::Usage(String::from(
                    "unterminated string in query",
                )));
            };
            self.pos += character.len_utf8();
            if character == quote {
                return Ok(value);
            }
            if character == '\\' {
                let Some(escaped) = self.rest().chars().next() else {
                    return Err(CliError::Usage(String::from(
                        "unterminated escape in query string",
                    )));
                };
                self.pos += escaped.len_utf8();
                value.push(match escaped {
                    'n' => '\n',
                    't' => '\t',
                    'r' => '\r',
                    other => other,
                });
            } else {
                value.push(character);
            }
        }
    }

    fn parse_step(&mut self, axis: Axis) -> Result<Step, CliError> {
        self.skip_whitespace();
        let kind =
            if self.rest().starts_with('*') {
                self.pos += 1;
                None
            } else {
                let start = self.pos;
                while let Some(character) = self.rest().chars().next() {
                    if !character.is_ascii_alphanumeric() && character != '_' && character != '-' {
                        break;
                    }
                    self.pos += character.len_utf8();
                }
                if self.pos == start {
                    return Err(CliError::Usage(String::from(
                        "query step is missing a node kind",
                    )));
                }
                let raw = &self.input[start..self.pos];
                Some(parse_kind_name(raw).ok_or_else(|| {
                    CliError::Usage(format!("unsupported node kind in query: {raw}"))
                })?)
            };
        let mut predicates = Vec::new();
        loop {
            self.skip_whitespace();
            if self.rest().starts_with('[') {
                predicates.push(self.parse_predicate()?);
            } else {
                break;
            }
        }
        Ok(Step {
            axis,
            kind,
            predicates,
        })
    }

    fn parse(mut self) -> Result<Vec<Step>, CliError> {
        if self.input.trim().is_empty() {
            return Err(CliError::Usage(String::from(
                "query expression must not be empty",
            )));
        }
        self.skip_whitespace();
        let first_axis = self.parse_axis()?;
        let mut steps = vec![self.parse_step(first_axis)?];
        loop {
            if self.pos >= self.input.len() {
                break;
            }
            self.skip_whitespace();
            if self.pos >= self.input.len() {
                break;
            }
            let axis = if self.rest().starts_with("//") {
                self.pos += 2;
                Axis::Descendant
            } else if self.rest().starts_with('/') {
                self.pos += 1;
                Axis::Child
            } else {
                return Err(CliError::Usage(format!(
                    "unsupported query syntax near '{}'",
                    self.rest().chars().take(16).collect::<String>()
                )));
            };
            steps.push(self.parse_step(axis)?);
        }
        Ok(steps)
    }
}

fn attribute_text(node: &Node, attribute: Attribute) -> Option<String> {
    match attribute {
        Attribute::Name => Some(node.name.to_string()),
        Attribute::Kind => Some(node_kind_name(node.kind).to_owned()),
        Attribute::Id => Some(node.id.to_string()),
        Attribute::Width
        | Attribute::Height
        | Attribute::X
        | Attribute::Y
        | Attribute::Rotation => None,
    }
}

fn attribute_number(node: &Node, attribute: Attribute) -> Option<f64> {
    match attribute {
        Attribute::Width => Some(f64::from(node.transform.width)),
        Attribute::Height => Some(f64::from(node.transform.height)),
        Attribute::X => Some(f64::from(node.transform.x)),
        Attribute::Y => Some(f64::from(node.transform.y)),
        Attribute::Rotation => Some(f64::from(node.transform.rotation)),
        Attribute::Name | Attribute::Kind | Attribute::Id => None,
    }
}

fn predicate_matches(node: &Node, predicate: &Predicate) -> bool {
    match (&predicate.operand, predicate.attribute) {
        (Operand::Text(value), Attribute::Kind) => {
            let matches = parse_kind_name(value).is_some_and(|kind| kind == node.kind);
            match predicate.operator {
                Operator::Eq => matches,
                Operator::Ne => !matches,
                _ => false,
            }
        }
        (Operand::Text(value), attribute) => attribute_text(node, attribute)
            .is_some_and(|actual| predicate.operator.matches_text(&actual, value)),
        (Operand::Number(value), attribute) => attribute_number(node, attribute)
            .is_some_and(|actual| predicate.operator.matches_number(actual, *value)),
    }
}

fn step_matches(node: &Node, step: &Step) -> bool {
    step.kind.is_none_or(|kind| node.kind == kind)
        && step
            .predicates
            .iter()
            .all(|predicate| predicate_matches(node, predicate))
}

fn filter_candidates(document: &Document, candidates: Vec<NodeId>, step: &Step) -> Vec<NodeId> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for id in candidates {
        if !seen.insert(id) {
            continue;
        }
        if document
            .get(id)
            .is_some_and(|node| step_matches(node, step))
        {
            result.push(id);
        }
    }
    result
}

fn descendants(document: &Document, id: NodeId) -> Vec<NodeId> {
    let mut iter = document.subtree_preorder(id);
    iter.next();
    iter.collect()
}

fn evaluate(document: &Document, roots: &[NodeId], steps: &[Step]) -> Vec<NodeId> {
    let Some(first) = steps.first() else {
        return Vec::new();
    };
    let mut candidates = match first.axis {
        Axis::Child => roots.to_vec(),
        Axis::Descendant => {
            let mut ids = Vec::new();
            for root in roots {
                ids.extend(document.subtree_preorder(*root));
            }
            ids
        }
    };
    let mut current = filter_candidates(document, candidates, first);
    for step in &steps[1..] {
        candidates = Vec::new();
        for id in &current {
            match step.axis {
                Axis::Child => {
                    if let Some(node) = document.get(*id) {
                        candidates.extend(node.children.iter().copied());
                    }
                }
                Axis::Descendant => candidates.extend(descendants(document, *id)),
            }
        }
        current = filter_candidates(document, candidates, step);
    }
    let order: HashMap<NodeId, usize> = scope_node_ids(document, None)
        .into_iter()
        .enumerate()
        .map(|(index, id)| (id, index))
        .collect();
    current.sort_by_key(|id| order.get(id).copied().unwrap_or(usize::MAX));
    current
}

#[derive(Debug, Serialize)]
struct QueryMatch {
    id: String,
    name: String,
    kind: &'static str,
    transform: Transform,
}

#[derive(Debug, Serialize)]
struct QueryPayload {
    document: String,
    expression: String,
    matches: Vec<QueryMatch>,
    count: usize,
    total: usize,
    truncated: bool,
}

/// Runs `query`.
pub fn query(args: &QueryArgs) -> Result<(), CliError> {
    let steps = Parser::new(&args.expression).parse()?;
    let document = read_document_input_strict(&args.input)?;
    let page = resolve_page_filter(&document, args.page.as_deref())?;
    let roots: Vec<NodeId> = match page {
        Some(page) => vec![page],
        None => document.pages().to_vec(),
    };
    let matched = evaluate(&document, &roots, &steps);
    let total = matched.len();
    let truncated = args.limit.is_some_and(|limit| total > limit);
    let limit = args.limit.unwrap_or(total);
    let matches: Vec<QueryMatch> = matched
        .into_iter()
        .take(limit)
        .filter_map(|id| {
            document.get(id).map(|node| QueryMatch {
                id: id.to_string(),
                name: node.name.to_string(),
                kind: node_kind_name(node.kind),
                transform: node.transform,
            })
        })
        .collect();
    let payload = QueryPayload {
        document: document.name().to_owned(),
        expression: args.expression.clone(),
        count: matches.len(),
        total,
        truncated,
        matches,
    };
    if args.json {
        return print_json(&payload);
    }
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for item in &payload.matches {
        writeln!(
            out,
            "{} [{}] {} x={} y={} width={} height={} rotation={}",
            item.name,
            item.kind,
            item.id,
            item.transform.x,
            item.transform.y,
            item.transform.width,
            item.transform.height,
            item.transform.rotation
        )
        .map_err(|error| CliError::io("write stdout", &error))?;
    }
    Ok(())
}
