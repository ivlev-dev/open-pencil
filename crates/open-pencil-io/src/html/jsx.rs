use std::collections::BTreeMap;

use crate::IoError;

const VOID_TAGS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

pub(crate) fn jsx_to_html(input: &str) -> Result<String, IoError> {
    let components = collect_components(input);
    let source = extract_default_expression(input).unwrap_or(input);
    let mut parser = Parser {
        source,
        position: 0,
        components,
        depth: 0,
    };
    let html = parser.parse_children(None)?;
    if html.trim().is_empty() {
        return Err(IoError::InvalidJsx("JSX contains no elements"));
    }
    Ok(html)
}

fn collect_components(input: &str) -> BTreeMap<String, &str> {
    let mut components = BTreeMap::new();
    let mut search = 0usize;
    while let Some(found) = input[search..].find("function ") {
        let start = search + found + "function ".len();
        let rest = &input[start..];
        let name_end = rest
            .char_indices()
            .find(|(_, character)| !character.is_ascii_alphanumeric() && *character != '_')
            .map_or(rest.len(), |(index, _)| index);
        let name = &rest[..name_end];
        if name.is_empty() {
            search = start;
            continue;
        }
        if let Some(return_found) = rest.find("return")
            && let Some(expression) = return_expression(&rest[return_found..])
        {
            components.entry(name.to_owned()).or_insert(expression);
        }
        search = start.saturating_add(name_end.max(1));
    }
    components
}

fn return_expression(segment: &str) -> Option<&str> {
    let after = segment.strip_prefix("return")?.trim_start();
    if let Some(inner) = after.strip_prefix('(') {
        let mut depth = 1usize;
        let mut quote: Option<char> = None;
        for (index, character) in inner.char_indices() {
            if let Some(active) = quote {
                if character == active {
                    quote = None;
                }
                continue;
            }
            match character {
                '"' | '\'' | '`' => quote = Some(character),
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(inner[..index].trim());
                    }
                }
                _ => {}
            }
        }
        None
    } else if after.starts_with('<') {
        let end = after.find("\n}")?;
        Some(after[..end].trim())
    } else {
        None
    }
}

fn extract_default_expression(input: &str) -> Option<&str> {
    let default_index = input.find("export default function")?;
    let rest = &input[default_index..];
    let return_index = rest.find("return")?;
    return_expression(&rest[return_index..])
}

struct Parser<'a> {
    source: &'a str,
    position: usize,
    components: BTreeMap<String, &'a str>,
    depth: usize,
}

impl Parser<'_> {
    fn rest(&self) -> &str {
        &self.source[self.position..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn advance(&mut self) -> Option<char> {
        let character = self.peek()?;
        self.position += character.len_utf8();
        Some(character)
    }

    fn starts_with(&self, value: &str) -> bool {
        self.rest().starts_with(value)
    }

    fn skip_ws(&mut self) {
        loop {
            while self.peek().is_some_and(char::is_whitespace) {
                self.advance();
            }
            if self.starts_with("{/*")
                && let Some(end) = self.rest().find("*/}")
            {
                self.position += end + 3;
                continue;
            }
            break;
        }
    }

    fn parse_children(&mut self, closing: Option<&str>) -> Result<String, IoError> {
        let mut output = String::new();
        loop {
            if self.position >= self.source.len() {
                if closing.is_some() {
                    return Err(IoError::InvalidJsx("unclosed JSX element"));
                }
                return Ok(output);
            }
            if let Some(tag) = closing
                && self.starts_with("</")
            {
                self.position += 2;
                self.skip_ws();
                let name = self.read_name();
                self.skip_ws();
                self.advance();
                if name == tag {
                    return Ok(output);
                }
                return Err(IoError::InvalidJsx("mismatched JSX closing tag"));
            }
            if self.starts_with("</") {
                return Err(IoError::InvalidJsx("unexpected JSX closing tag"));
            }
            if self.starts_with("{/*") {
                self.skip_ws();
                continue;
            }
            if self.starts_with("<") {
                output.push_str(&self.parse_element()?);
                continue;
            }
            if self.starts_with("{") {
                let expression = self.read_braced()?;
                if let Some(text) = expression_string(&expression) {
                    output.push_str(&escape_text(&text));
                }
                continue;
            }
            let mut text = String::new();
            while let Some(character) = self.peek() {
                if character == '<' || character == '{' {
                    break;
                }
                self.advance();
                text.push(character);
            }
            output.push_str(&escape_text(&text));
        }
    }

    fn parse_element(&mut self) -> Result<String, IoError> {
        self.advance();
        self.skip_ws();
        if self.starts_with(">") {
            self.advance();
            let children = self.parse_children(Some(""))?;
            return Ok(children);
        }
        let name = self.read_name();
        if name.is_empty() {
            return Err(IoError::InvalidJsx("expected a JSX tag name"));
        }
        let mut attrs = BTreeMap::new();
        let mut self_closing = false;
        loop {
            self.skip_ws();
            if self.starts_with("/>") {
                self.position += 2;
                self_closing = true;
                break;
            }
            if self.starts_with(">") {
                self.advance();
                break;
            }
            if self.position >= self.source.len() {
                return Err(IoError::InvalidJsx("unclosed JSX opening tag"));
            }
            if self.starts_with("{") {
                let _ = self.read_braced()?;
                continue;
            }
            let attr_name = self.read_attr_name();
            if attr_name.is_empty() {
                return Err(IoError::InvalidJsx("malformed JSX attribute"));
            }
            self.skip_ws();
            let raw_value = if self.starts_with("=") {
                self.advance();
                self.skip_ws();
                self.read_attribute_value()?
            } else {
                String::new()
            };
            let mapped = match attr_name.as_str() {
                "className" => "class".to_owned(),
                "htmlFor" => "for".to_owned(),
                _ => attr_name,
            };
            if mapped == "key" || mapped.starts_with("on") {
                continue;
            }
            let value = if mapped == "style" {
                raw_value
            } else if raw_value.starts_with('{') && raw_value.ends_with('}') {
                expression_value(&raw_value).unwrap_or_default()
            } else {
                raw_value
            };
            attrs.insert(mapped, value);
        }
        let component = name
            .chars()
            .next()
            .is_some_and(char::is_uppercase)
            .then(|| self.components.get(&name).copied())
            .flatten();
        if let Some(template) = component {
            if !self_closing {
                let _ = self.parse_children(Some(&name))?;
            }
            if self.depth >= 64 {
                return Err(IoError::InvalidJsx("JSX components nest too deeply"));
            }
            let mut parser = Parser {
                source: template,
                position: 0,
                components: self.components.clone(),
                depth: self.depth + 1,
            };
            return parser.parse_children(None);
        }
        let mapped_tag = if name.chars().next().is_some_and(char::is_uppercase) {
            "div".to_owned()
        } else {
            name.to_ascii_lowercase()
        };
        let mut opening = format!("<{mapped_tag}");
        for (name, value) in attrs {
            if name == "style" {
                let css = parse_style_value(&value)?;
                opening.push_str(&format!(" style=\"{}\"", escape_attr(&css)));
            } else if value.is_empty() && is_boolean_attr(&name) {
                opening.push_str(&format!(" {name}"));
            } else {
                opening.push_str(&format!(" {name}=\"{}\"", escape_attr(&value)));
            }
        }
        if VOID_TAGS.contains(&mapped_tag.as_str()) {
            opening.push('>');
            return Ok(opening);
        }
        if self_closing {
            opening.push_str(&format!("></{mapped_tag}>"));
            return Ok(opening);
        }
        opening.push('>');
        let children = if self.starts_with("</") {
            self.position += 2;
            self.skip_ws();
            let closing = self.read_name();
            self.skip_ws();
            self.advance();
            if closing != name {
                return Err(IoError::InvalidJsx("mismatched JSX closing tag"));
            }
            String::new()
        } else {
            self.parse_children(Some(&name))?
        };
        Ok(format!("{opening}{children}</{mapped_tag}>"))
    }

    fn read_name(&mut self) -> String {
        let mut name = String::new();
        while let Some(character) = self.peek() {
            if character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.' | ':') {
                self.advance();
                name.push(character);
            } else {
                break;
            }
        }
        name
    }

    fn read_attr_name(&mut self) -> String {
        let mut name = String::new();
        while let Some(character) = self.peek() {
            if character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | ':' | '$') {
                self.advance();
                name.push(character);
            } else if character == '.' {
                self.advance();
            } else {
                break;
            }
        }
        name
    }

    fn read_attribute_value(&mut self) -> Result<String, IoError> {
        match self.peek() {
            Some('"') | Some('\'') => {
                let quote = self.advance().unwrap_or('"');
                let mut value = String::new();
                while let Some(character) = self.advance() {
                    if character == quote {
                        return Ok(value);
                    }
                    if character == '\\' {
                        if let Some(escaped) = self.advance() {
                            value.push(match escaped {
                                'n' => '\n',
                                't' => '\t',
                                other => other,
                            });
                        }
                    } else {
                        value.push(character);
                    }
                }
                Err(IoError::InvalidJsx("unclosed JSX attribute string"))
            }
            Some('{') => self.read_braced(),
            _ => Err(IoError::InvalidJsx("malformed JSX attribute value")),
        }
    }

    fn read_braced(&mut self) -> Result<String, IoError> {
        if self.advance() != Some('{') {
            return Err(IoError::InvalidJsx("expected '{'"));
        }
        let mut depth = 1usize;
        let start = self.position;
        while let Some(character) = self.advance() {
            match character {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        let end = self.position - 1;
                        return Ok(self.source[start..end].to_owned());
                    }
                }
                '"' | '\'' | '`' => {
                    let quote = character;
                    while let Some(inner) = self.advance() {
                        if inner == '\\' {
                            let _ = self.advance();
                        } else if inner == quote {
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        Err(IoError::InvalidJsx("unclosed JSX expression"))
    }
}

fn expression_string(expression: &str) -> Option<String> {
    let trimmed = expression.trim();
    if let Some(text) = single_quoted(trimmed) {
        return Some(text);
    }
    expression_value(trimmed)
}

fn expression_value(expression: &str) -> Option<String> {
    let trimmed = expression.trim();
    if trimmed == "true" {
        return Some(String::new());
    }
    if trimmed == "false" || trimmed == "null" || trimmed == "undefined" {
        return None;
    }
    if let Some(text) = single_quoted(trimmed) {
        return Some(text);
    }
    if trimmed.starts_with('{') && trimmed.ends_with('}') {
        return Some(trimmed[1..trimmed.len() - 1].trim().to_owned());
    }
    if trimmed.parse::<f64>().is_ok() {
        return Some(trimmed.to_owned());
    }
    None
}

fn single_quoted(value: &str) -> Option<String> {
    let quote = value.chars().next()?;
    if !matches!(quote, '"' | '\'' | '`') || !value.ends_with(quote) || value.len() < 2 {
        return None;
    }
    let inner = &value[quote.len_utf8()..value.len() - quote.len_utf8()];
    let mut output = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(character) = chars.next() {
        if character == '\\' {
            match chars.next() {
                Some('n') => output.push('\n'),
                Some('t') => output.push('\t'),
                Some(other) => output.push(other),
                None => break,
            }
        } else if character == '\n' && quote == '`' {
            output.push('\n');
        } else {
            output.push(character);
        }
    }
    Some(output)
}

fn parse_style_value(value: &str) -> Result<String, IoError> {
    let trimmed = value.trim();
    if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
        return Ok(trimmed.trim_matches(|c| c == '"' || c == '\'').to_owned());
    }
    let inner = trimmed[1..trimmed.len() - 1].trim();
    let mut declarations = Vec::new();
    for entry in split_top_level(inner, ',') {
        let Some((property, value)) = entry.split_once(':') else {
            continue;
        };
        let property = css_property_name(property.trim());
        let value = value.trim();
        let value = expression_value(value)
            .or_else(|| single_quoted(value))
            .unwrap_or_default();
        if value.is_empty() {
            continue;
        }
        let value = if value.parse::<f64>().is_ok() && needs_px(&property) {
            format!("{value}px")
        } else {
            value
        };
        declarations.push(format!("{property}: {value}"));
    }
    Ok(declarations.join("; "))
}

fn css_property_name(name: &str) -> String {
    if name.starts_with("--") {
        return name.to_owned();
    }
    let mut output = String::new();
    for character in name.chars() {
        if character.is_ascii_uppercase() {
            output.push('-');
            output.push(character.to_ascii_lowercase());
        } else {
            output.push(character);
        }
    }
    output
}

fn needs_px(property: &str) -> bool {
    !matches!(
        property,
        "opacity"
            | "z-index"
            | "font-weight"
            | "line-height"
            | "flex"
            | "flex-grow"
            | "flex-shrink"
            | "order"
            | "zoom"
    )
}

fn split_top_level(value: &str, delimiter: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for character in value.chars() {
        if let Some(active) = quote {
            current.push(character);
            if character == active {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '\'' | '`' => {
                quote = Some(character);
                current.push(character);
            }
            '(' | '[' | '{' => {
                depth += 1;
                current.push(character);
            }
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
                current.push(character);
            }
            value if value == delimiter && depth == 0 => {
                parts.push(std::mem::take(&mut current));
            }
            _ => current.push(character),
        }
    }
    if !current.trim().is_empty() {
        parts.push(current);
    }
    parts
}

fn is_boolean_attr(name: &str) -> bool {
    matches!(
        name,
        "disabled"
            | "checked"
            | "selected"
            | "readonly"
            | "readOnly"
            | "required"
            | "hidden"
            | "multiple"
            | "autofocus"
            | "open"
            | "controls"
            | "loop"
            | "muted"
    )
}

fn escape_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_attr(text: &str) -> String {
    escape_text(text).replace('"', "&quot;")
}
