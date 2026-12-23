//! CSS stylesheet parsing, selector matching, and cascade resolution for SVG import.

use std::collections::BTreeMap;

use roxmltree::Node;

use crate::IoError;

/// One CSS declaration after cascade resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CssDeclaration {
    pub(crate) name: String,
    pub(crate) value: String,
    pub(crate) important: bool,
}

/// Effective declarations for one element in cascade priority order.
#[derive(Debug, Clone, Default)]
pub(crate) struct DeclarationSet {
    entries: Vec<(String, String)>,
}

impl DeclarationSet {
    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// Parses a `style` attribute into declarations, preserving source order and `!important`.
pub(crate) fn parse_inline_declarations(text: &str) -> Vec<CssDeclaration> {
    parse_declaration_block(text)
}

#[derive(Debug, Clone)]
pub(crate) struct Stylesheet {
    rules: Vec<Rule>,
}

#[derive(Debug, Clone)]
struct Rule {
    selector: ComplexSelector,
    specificity: Specificity,
    order: usize,
    declarations: Vec<CssDeclaration>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Specificity {
    ids: u32,
    classes: u32,
    types: u32,
}

#[derive(Debug, Clone)]
struct ComplexSelector {
    compounds: Vec<(Combinator, CompoundSelector)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Combinator {
    Descendant,
    Child,
    Adjacent,
    Sibling,
}

#[derive(Debug, Clone)]
struct CompoundSelector {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    attributes: Vec<AttributeSelector>,
    first_child: bool,
    last_child: bool,
    only_child: bool,
    root: bool,
}

#[derive(Debug, Clone)]
struct AttributeSelector {
    name: String,
    operator: Option<AttributeOperator>,
    value: Option<String>,
    case_insensitive: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttributeOperator {
    Equals,
    Includes,
    DashMatch,
    Prefix,
    Suffix,
    Substring,
}

impl Stylesheet {
    pub(crate) fn parse(root: Node<'_, '_>) -> Result<Self, IoError> {
        let mut rules = Vec::new();
        let mut order = 0usize;
        for node in root.descendants() {
            if !node.is_element() {
                continue;
            }
            if !node.tag_name().name().eq_ignore_ascii_case("style") {
                continue;
            }
            let Some(text) = node.text() else {
                continue;
            };
            check_css_safety(text)?;
            let source = strip_comments(text);
            let mut parser = CssParser {
                source: source.as_str(),
                pos: 0,
            };
            parser.parse_rules(&mut rules, &mut order);
        }
        Ok(Self { rules })
    }

    pub(crate) fn declarations_for(&self, node: Node<'_, '_>) -> DeclarationSet {
        let mut normal_css: BTreeMap<String, String> = BTreeMap::new();
        let mut important_css: BTreeMap<String, String> = BTreeMap::new();
        let mut matching: Vec<&Rule> = self
            .rules
            .iter()
            .filter(|rule| rule.selector.matches(node))
            .collect();
        matching.sort_by(|left, right| {
            left.specificity
                .cmp(&right.specificity)
                .then(left.order.cmp(&right.order))
        });
        for rule in matching {
            for declaration in &rule.declarations {
                let key = declaration.name.to_ascii_lowercase();
                if declaration.important {
                    important_css.insert(key, declaration.value.clone());
                } else {
                    normal_css.insert(key, declaration.value.clone());
                }
            }
        }
        let mut normal_inline: BTreeMap<String, String> = BTreeMap::new();
        let mut important_inline: BTreeMap<String, String> = BTreeMap::new();
        if let Some(style) = node.attribute("style") {
            for declaration in parse_inline_declarations(style) {
                let key = declaration.name.to_ascii_lowercase();
                if declaration.important {
                    important_inline.insert(key, declaration.value);
                } else {
                    normal_inline.insert(key, declaration.value);
                }
            }
        }
        let mut entries = Vec::new();
        for group in [
            &important_inline,
            &important_css,
            &normal_inline,
            &normal_css,
        ] {
            for (name, value) in group {
                entries.push((name.clone(), value.clone()));
            }
        }
        DeclarationSet { entries }
    }
}

fn check_css_safety(text: &str) -> Result<(), IoError> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("javascript:") || lower.contains("vbscript:") {
        return Err(IoError::UnsafeSvg("script URLs are not allowed"));
    }
    if lower.contains("@import") {
        return Err(IoError::UnsafeSvg("CSS @import is not allowed"));
    }
    let mut search = 0usize;
    while let Some(relative) = lower.get(search..).and_then(|rest| rest.find("url(")) {
        let start = search.saturating_add(relative).saturating_add(4);
        let Some(end_relative) = lower.get(start..).and_then(|rest| rest.find(')')) else {
            return Err(IoError::InvalidSvg("malformed url() reference"));
        };
        let end = start.saturating_add(end_relative);
        let inner = text.get(start..end).unwrap_or("").trim();
        let inner = inner
            .strip_prefix('\'')
            .and_then(|value| value.strip_suffix('\''))
            .or_else(|| {
                inner
                    .strip_prefix('"')
                    .and_then(|value| value.strip_suffix('"'))
            })
            .unwrap_or(inner)
            .trim();
        if !inner.starts_with('#') && !inner.starts_with("data:") {
            return Err(IoError::UnsafeSvg("external references are not allowed"));
        }
        if inner.starts_with("data:") && !is_safe_data_url(inner) {
            return Err(IoError::UnsafeSvg("unsupported data URL in CSS"));
        }
        search = end.saturating_add(1);
        if search >= lower.len() {
            break;
        }
    }
    Ok(())
}

fn is_safe_data_url(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.starts_with("data:image/png;")
        || lower.starts_with("data:image/jpeg;")
        || lower.starts_with("data:image/jpg;")
        || lower.starts_with("data:image/webp;")
}

fn strip_comments(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes.get(index) == Some(&b'/') && bytes.get(index.saturating_add(1)) == Some(&b'*') {
            index = index.saturating_add(2);
            while index < bytes.len() {
                if bytes.get(index) == Some(&b'*')
                    && bytes.get(index.saturating_add(1)) == Some(&b'/')
                {
                    index = index.saturating_add(2);
                    break;
                }
                index = index.saturating_add(1);
            }
        } else {
            if let Some(character) = text.get(index..).and_then(|rest| rest.chars().next()) {
                output.push(character);
                index = index.saturating_add(character.len_utf8());
            } else {
                break;
            }
        }
    }
    output
}

struct CssParser<'a> {
    source: &'a str,
    pos: usize,
}

impl CssParser<'_> {
    fn rest(&self) -> &str {
        self.source.get(self.pos..).unwrap_or("")
    }

    fn parse_rules(&mut self, rules: &mut Vec<Rule>, order: &mut usize) {
        while self.pos < self.source.len() {
            self.skip_whitespace();
            if self.pos >= self.source.len() {
                break;
            }
            if self.rest().starts_with('@') {
                self.skip_at_rule();
                continue;
            }
            let Some(prelude) = self.take_until_block() else {
                break;
            };
            let block = self.take_block();
            let declarations = parse_declaration_block(&block);
            if declarations.is_empty() {
                continue;
            }
            for selector_text in split_top_level(&prelude, ',') {
                let trimmed = selector_text.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Some(selector) = parse_complex_selector(trimmed) {
                    let specificity = selector.specificity();
                    rules.push(Rule {
                        selector,
                        specificity,
                        order: *order,
                        declarations: declarations.clone(),
                    });
                    *order = order.saturating_add(1);
                }
            }
        }
    }

    fn skip_whitespace(&mut self) {
        while let Some(character) = self.rest().chars().next() {
            if character.is_whitespace() {
                self.pos = self.pos.saturating_add(character.len_utf8());
            } else {
                break;
            }
        }
    }

    fn skip_at_rule(&mut self) {
        let Some(relative) = self.rest().find(['{', ';']) else {
            self.pos = self.source.len();
            return;
        };
        let index = self.pos.saturating_add(relative);
        if self
            .source
            .get(index..)
            .is_some_and(|rest| rest.starts_with(';'))
        {
            self.pos = index.saturating_add(1);
            return;
        }
        self.pos = index;
        let _ = self.take_block();
    }

    fn take_until_block(&mut self) -> Option<String> {
        let bytes = self.source.as_bytes();
        let mut index = self.pos;
        let mut quote: Option<u8> = None;
        let mut depth = 0usize;
        while index < bytes.len() {
            let byte = bytes[index];
            if let Some(active) = quote {
                if byte == active && bytes.get(index.wrapping_sub(1)) != Some(&b'\\') {
                    quote = None;
                }
            } else if byte == b'"' || byte == b'\'' {
                quote = Some(byte);
            } else if byte == b'(' || byte == b'[' {
                depth = depth.saturating_add(1);
            } else if byte == b')' || byte == b']' {
                depth = depth.saturating_sub(1);
            } else if byte == b'{' && depth == 0 {
                let text = self.source.get(self.pos..index).unwrap_or("").to_owned();
                self.pos = index;
                return Some(text);
            } else if byte == b'}' {
                self.pos = index.saturating_add(1);
                return None;
            }
            index = index.saturating_add(1);
        }
        None
    }

    fn take_block(&mut self) -> String {
        let bytes = self.source.as_bytes();
        let Some(first) = bytes.get(self.pos) else {
            return String::new();
        };
        if *first != b'{' {
            return String::new();
        }
        let start = self.pos.saturating_add(1);
        let mut index = start;
        let mut depth = 1usize;
        let mut quote: Option<u8> = None;
        while index < bytes.len() {
            let byte = bytes[index];
            if let Some(active) = quote {
                if byte == active && bytes.get(index.wrapping_sub(1)) != Some(&b'\\') {
                    quote = None;
                }
            } else if byte == b'"' || byte == b'\'' {
                quote = Some(byte);
            } else if byte == b'{' {
                depth = depth.saturating_add(1);
            } else if byte == b'}' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let text = self.source.get(start..index).unwrap_or("").to_owned();
                    self.pos = index.saturating_add(1);
                    return text;
                }
            }
            index = index.saturating_add(1);
        }
        self.pos = bytes.len();
        self.source.get(start..).unwrap_or("").to_owned()
    }
}

fn split_top_level(text: &str, delimiter: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for character in text.chars() {
        if escaped {
            current.push(character);
            escaped = false;
            continue;
        }
        if character == '\\' {
            current.push(character);
            escaped = true;
            continue;
        }
        if let Some(active) = quote {
            current.push(character);
            if character == active {
                quote = None;
            }
            continue;
        }
        if character == '"' || character == '\'' {
            quote = Some(character);
            current.push(character);
            continue;
        }
        match character {
            '(' | '[' => {
                depth = depth.saturating_add(1);
                current.push(character);
            }
            ')' | ']' => {
                depth = depth.saturating_sub(1);
                current.push(character);
            }
            value if value == delimiter && depth == 0 => {
                parts.push(std::mem::take(&mut current));
            }
            _ => current.push(character),
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

fn parse_declaration_block(text: &str) -> Vec<CssDeclaration> {
    let mut declarations = Vec::new();
    for entry in split_top_level(text, ';') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let Some((name, value)) = split_once_top_level_colon(entry) else {
            continue;
        };
        let name = name.trim();
        let mut value = value.trim();
        if name.is_empty() || value.is_empty() || !is_valid_property_name(name) {
            continue;
        }
        let mut important = false;
        let lower = value.to_ascii_lowercase();
        if let Some(index) = lower.rfind("!important") {
            let tail = value
                .get(index.saturating_add("!important".len())..)
                .unwrap_or("");
            if tail.trim().is_empty() {
                important = true;
                value = value.get(..index).unwrap_or("").trim();
            }
        }
        if value.is_empty() {
            continue;
        }
        declarations.push(CssDeclaration {
            name: name.to_ascii_lowercase(),
            value: value.to_owned(),
            important,
        });
    }
    declarations
}

fn split_once_top_level_colon(text: &str) -> Option<(&str, &str)> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (index, character) in text.char_indices() {
        if let Some(active) = quote {
            if character == active {
                quote = None;
            }
            continue;
        }
        if character == '"' || character == '\'' {
            quote = Some(character);
            continue;
        }
        match character {
            '(' | '[' => depth = depth.saturating_add(1),
            ')' | ']' => depth = depth.saturating_sub(1),
            ':' if depth == 0 => {
                return Some((text.get(..index)?, text.get(index.saturating_add(1)..)?));
            }
            _ => {}
        }
    }
    None
}

fn is_valid_property_name(name: &str) -> bool {
    name.chars()
        .all(|character| character.is_ascii_alphanumeric() || character == '-' || character == '_')
}

fn parse_complex_selector(text: &str) -> Option<ComplexSelector> {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0usize;
    while chars
        .get(index)
        .is_some_and(|character| character.is_whitespace())
    {
        index = index.saturating_add(1);
    }
    if matches!(chars.get(index), Some('>' | '+' | '~')) {
        return None;
    }
    let (first, mut next_index) = parse_compound_at(&chars, index)?;
    let mut compounds = vec![(Combinator::Descendant, first)];
    index = next_index;
    while index < chars.len() {
        let mut saw_space = false;
        while chars
            .get(index)
            .is_some_and(|character| character.is_whitespace())
        {
            saw_space = true;
            index = index.saturating_add(1);
        }
        if index >= chars.len() {
            break;
        }
        let combinator = match chars[index] {
            '>' => {
                index = index.saturating_add(1);
                Combinator::Child
            }
            '+' => {
                index = index.saturating_add(1);
                Combinator::Adjacent
            }
            '~' => {
                index = index.saturating_add(1);
                Combinator::Sibling
            }
            _ if saw_space => Combinator::Descendant,
            _ => return None,
        };
        while chars
            .get(index)
            .is_some_and(|character| character.is_whitespace())
        {
            index = index.saturating_add(1);
        }
        let (compound, after) = parse_compound_at(&chars, index)?;
        compounds.push((combinator, compound));
        next_index = after;
        index = next_index;
    }
    Some(ComplexSelector { compounds })
}

fn parse_compound_at(chars: &[char], start: usize) -> Option<(CompoundSelector, usize)> {
    if start >= chars.len() || matches!(chars[start], '>' | '+' | '~') {
        return None;
    }
    let mut index = start;
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    while index < chars.len() {
        let character = chars[index];
        if let Some(active) = quote {
            if character == active {
                quote = None;
            }
            index = index.saturating_add(1);
            continue;
        }
        match character {
            '"' | '\'' => {
                quote = Some(character);
                index = index.saturating_add(1);
            }
            '[' | '(' => {
                depth = depth.saturating_add(1);
                index = index.saturating_add(1);
            }
            ']' | ')' => {
                depth = depth.saturating_sub(1);
                index = index.saturating_add(1);
            }
            ' ' | '\t' | '\n' | '\r' | '>' | '+' | '~' if depth == 0 => break,
            _ => index = index.saturating_add(1),
        }
    }
    if start == index {
        return None;
    }
    let text: String = chars.get(start..index)?.iter().collect();
    Some((parse_compound_selector(&text)?, index))
}

fn parse_compound_selector(text: &str) -> Option<CompoundSelector> {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0usize;
    let mut selector = CompoundSelector {
        tag: None,
        id: None,
        classes: Vec::new(),
        attributes: Vec::new(),
        first_child: false,
        last_child: false,
        only_child: false,
        root: false,
    };
    if index < chars.len()
        && (chars[index] == '*' || chars[index].is_ascii_alphabetic() || chars[index] == '_')
    {
        let start = index;
        if chars[index] == '*' {
            index = index.saturating_add(1);
        } else {
            while index < chars.len()
                && (chars[index].is_ascii_alphanumeric()
                    || chars[index] == '-'
                    || chars[index] == '_')
            {
                index = index.saturating_add(1);
            }
            let name: String = chars.get(start..index)?.iter().collect();
            selector.tag = Some(name.to_ascii_lowercase());
        }
    }
    while index < chars.len() {
        match chars[index] {
            '#' => {
                index = index.saturating_add(1);
                let start = index;
                while index < chars.len() && is_identifier_char(chars[index]) {
                    index = index.saturating_add(1);
                }
                if start == index || selector.id.is_some() {
                    return None;
                }
                selector.id = Some(chars.get(start..index)?.iter().collect());
            }
            '.' => {
                index = index.saturating_add(1);
                let start = index;
                while index < chars.len() && is_identifier_char(chars[index]) {
                    index = index.saturating_add(1);
                }
                if start == index {
                    return None;
                }
                selector
                    .classes
                    .push(chars.get(start..index)?.iter().collect());
            }
            '[' => {
                let start = index.saturating_add(1);
                let mut end = start;
                let mut depth = 1usize;
                let mut quote: Option<char> = None;
                while end < chars.len() && depth > 0 {
                    let character = chars[end];
                    if let Some(active) = quote {
                        if character == active {
                            quote = None;
                        }
                    } else if character == '"' || character == '\'' {
                        quote = Some(character);
                    } else if character == '[' {
                        depth = depth.saturating_add(1);
                    } else if character == ']' {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            break;
                        }
                    }
                    end = end.saturating_add(1);
                }
                if depth != 0 {
                    return None;
                }
                let attr_text: String = chars.get(start..end)?.iter().collect();
                selector
                    .attributes
                    .push(parse_attribute_selector(&attr_text)?);
                index = end.saturating_add(1);
            }
            ':' => {
                if chars.get(index.saturating_add(1)) == Some(&':') {
                    return None;
                }
                index = index.saturating_add(1);
                let start = index;
                while index < chars.len() && is_identifier_char(chars[index]) {
                    index = index.saturating_add(1);
                }
                let pseudo: String = chars.get(start..index)?.iter().collect();
                let pseudo = pseudo.to_ascii_lowercase();
                if chars.get(index) == Some(&'(') {
                    let mut depth = 1usize;
                    index = index.saturating_add(1);
                    while index < chars.len() && depth > 0 {
                        match chars[index] {
                            '(' => depth = depth.saturating_add(1),
                            ')' => depth = depth.saturating_sub(1),
                            _ => {}
                        }
                        index = index.saturating_add(1);
                    }
                    if depth != 0 {
                        return None;
                    }
                    if pseudo == "not" {
                        return None;
                    }
                }
                match pseudo.as_str() {
                    "first-child" => selector.first_child = true,
                    "last-child" => selector.last_child = true,
                    "only-child" => selector.only_child = true,
                    "root" => selector.root = true,
                    _ => return None,
                }
            }
            _ => return None,
        }
    }
    Some(selector)
}

fn is_identifier_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '-' || character == '_'
}

fn parse_attribute_selector(text: &str) -> Option<AttributeSelector> {
    let trimmed = text.trim();
    let mut index = 0usize;
    let bytes = trimmed.as_bytes();
    while index < bytes.len()
        && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'-' || bytes[index] == b'_')
    {
        index = index.saturating_add(1);
    }
    if index == 0 {
        return None;
    }
    let name = trimmed.get(..index)?.to_ascii_lowercase();
    let rest = trimmed.get(index..)?.trim();
    if rest.is_empty() {
        return Some(AttributeSelector {
            name,
            operator: None,
            value: None,
            case_insensitive: false,
        });
    }
    let (operator, after) = if let Some(after) = rest.strip_prefix("~=") {
        (AttributeOperator::Includes, after)
    } else if let Some(after) = rest.strip_prefix("|=") {
        (AttributeOperator::DashMatch, after)
    } else if let Some(after) = rest.strip_prefix("^=") {
        (AttributeOperator::Prefix, after)
    } else if let Some(after) = rest.strip_prefix("$=") {
        (AttributeOperator::Suffix, after)
    } else if let Some(after) = rest.strip_prefix("*=") {
        (AttributeOperator::Substring, after)
    } else {
        (AttributeOperator::Equals, rest.strip_prefix('=')?)
    };
    let mut after = after.trim().to_owned();
    let mut case_insensitive = false;
    if let Some(stripped) = after.strip_suffix(['i', 'I']) {
        case_insensitive = true;
        after = stripped.trim().to_owned();
    }
    let value = if (after.starts_with('"') && after.ends_with('"') && after.len() >= 2)
        || (after.starts_with('\'') && after.ends_with('\'') && after.len() >= 2)
    {
        after.get(1..after.len().saturating_sub(1))?.to_owned()
    } else {
        after
    };
    Some(AttributeSelector {
        name,
        operator: Some(operator),
        value: Some(value),
        case_insensitive,
    })
}

impl ComplexSelector {
    fn specificity(&self) -> Specificity {
        let mut specificity = Specificity {
            ids: 0,
            classes: 0,
            types: 0,
        };
        for (_, compound) in &self.compounds {
            if compound.id.is_some() {
                specificity.ids = specificity.ids.saturating_add(1);
            }
            specificity.classes = specificity
                .classes
                .saturating_add(u32::try_from(compound.classes.len()).unwrap_or(u32::MAX))
                .saturating_add(u32::try_from(compound.attributes.len()).unwrap_or(u32::MAX))
                .saturating_add(u32::from(
                    compound.first_child
                        || compound.last_child
                        || compound.only_child
                        || compound.root,
                ));
            if compound.tag.is_some() {
                specificity.types = specificity.types.saturating_add(1);
            }
        }
        specificity
    }

    fn matches(&self, node: Node<'_, '_>) -> bool {
        let Some((combinator, compound)) = self.compounds.last() else {
            return false;
        };
        if !compound.matches(node) {
            return false;
        }
        if self.compounds.len() == 1 {
            return true;
        }
        let rest = Self {
            compounds: self
                .compounds
                .get(..self.compounds.len().saturating_sub(1))
                .unwrap_or(&[])
                .to_vec(),
        };
        match combinator {
            Combinator::Child => node
                .parent_element()
                .is_some_and(|parent| rest.matches(parent)),
            Combinator::Descendant => {
                let mut current = node.parent_element();
                while let Some(parent) = current {
                    if rest.matches(parent) {
                        return true;
                    }
                    current = parent.parent_element();
                }
                false
            }
            Combinator::Adjacent => node
                .prev_siblings()
                .find(roxmltree::Node::is_element)
                .is_some_and(|sibling| rest.matches(sibling)),
            Combinator::Sibling => node
                .prev_siblings()
                .filter(roxmltree::Node::is_element)
                .any(|sibling| rest.matches(sibling)),
        }
    }
}

impl CompoundSelector {
    fn matches(&self, node: Node<'_, '_>) -> bool {
        if !node.is_element() {
            return false;
        }
        if let Some(tag) = &self.tag
            && !node.tag_name().name().eq_ignore_ascii_case(tag)
        {
            return false;
        }
        if let Some(id) = &self.id
            && node.attribute("id") != Some(id.as_str())
        {
            return false;
        }
        if !self.classes.is_empty() {
            let Some(classes) = node.attribute("class") else {
                return false;
            };
            let existing: Vec<&str> = classes.split_whitespace().collect();
            if !self
                .classes
                .iter()
                .all(|wanted| existing.iter().any(|value| value == wanted))
            {
                return false;
            }
        }
        for attribute in &self.attributes {
            if !attribute.matches(node) {
                return false;
            }
        }
        if self.first_child && node.prev_siblings().any(|node| node.is_element()) {
            return false;
        }
        if self.last_child && node.next_siblings().any(|node| node.is_element()) {
            return false;
        }
        if self.only_child
            && (node.prev_siblings().any(|sibling| sibling.is_element())
                || node.next_siblings().any(|sibling| sibling.is_element()))
        {
            return false;
        }
        if self.root && node.parent_element().is_some() {
            return false;
        }
        true
    }
}

impl AttributeSelector {
    fn matches(&self, node: Node<'_, '_>) -> bool {
        let found = node.attributes().find(|attribute| {
            attribute.name().eq_ignore_ascii_case(&self.name)
                || attribute
                    .name()
                    .rsplit(':')
                    .next()
                    .is_some_and(|local| local.eq_ignore_ascii_case(&self.name))
        });
        let Some(attribute) = found else {
            return false;
        };
        let Some(operator) = self.operator else {
            return true;
        };
        let Some(expected) = self.value.as_deref() else {
            return false;
        };
        let actual = attribute.value();
        let (actual, expected_owned) = if self.case_insensitive {
            (actual.to_ascii_lowercase(), expected.to_ascii_lowercase())
        } else {
            (actual.to_owned(), expected.to_owned())
        };
        match operator {
            AttributeOperator::Equals => actual == expected_owned,
            AttributeOperator::Includes => actual
                .split_whitespace()
                .any(|value| value == expected_owned),
            AttributeOperator::DashMatch => {
                actual == expected_owned
                    || actual
                        .strip_prefix(expected_owned.as_str())
                        .is_some_and(|rest| rest.starts_with('-'))
            }
            AttributeOperator::Prefix => actual.starts_with(expected_owned.as_str()),
            AttributeOperator::Suffix => actual.ends_with(expected_owned.as_str()),
            AttributeOperator::Substring => actual.contains(expected_owned.as_str()),
        }
    }
}
