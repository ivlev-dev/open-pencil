use serde_json::{Map, Number, Value};

const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, Copy)]
struct Line<'a> {
    indent: usize,
    text: &'a str,
}

struct Parser<'a> {
    lines: Vec<Line<'a>>,
    index: usize,
    entries: usize,
    max_entries: usize,
}

pub(crate) fn parse_yaml(text: &str, max_entries: usize) -> Result<Value, &'static str> {
    let lines = preprocess(text)?;
    if lines.is_empty() {
        return Ok(Value::Null);
    }
    let mut parser = Parser {
        lines,
        index: 0,
        entries: 0,
        max_entries,
    };
    let indent = parser.current().map(|line| line.indent).unwrap_or(0);
    let value = parser.parse_block(indent, 0)?;
    if parser.index < parser.lines.len() {
        return Err("unexpected content");
    }
    Ok(value)
}

fn preprocess(text: &str) -> Result<Vec<Line<'_>>, &'static str> {
    let mut lines = Vec::new();
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed_end = raw.trim_end();
        if trimmed_end.trim().is_empty() {
            continue;
        }
        let trimmed_start = trimmed_end.trim_start_matches(' ');
        if trimmed_start.starts_with('#') {
            continue;
        }
        let indent = trimmed_end.len().saturating_sub(trimmed_start.len());
        let leading = trimmed_end.get(..indent).unwrap_or("");
        if leading.contains('\t') {
            return Err("tabs are not allowed in indentation");
        }
        let without_comment = strip_comment(trimmed_start);
        let content = without_comment.trim_end();
        if content.is_empty() {
            continue;
        }
        lines.push(Line {
            indent,
            text: content,
        });
    }
    Ok(lines)
}

fn strip_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut index = 0usize;
    let mut single = false;
    let mut double = false;
    let mut escaped = false;
    while let Some(byte) = bytes.get(index).copied() {
        if double {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                double = false;
            }
            index += 1;
            continue;
        }
        if single {
            if byte == b'\'' {
                if bytes.get(index.saturating_add(1)) == Some(&b'\'') {
                    index += 2;
                    continue;
                }
                single = false;
            }
            index += 1;
            continue;
        }
        match byte {
            b'"' => double = true,
            b'\'' => single = true,
            b'#' => {
                let at_start = index == 0
                    || bytes
                        .get(index.saturating_sub(1))
                        .is_some_and(u8::is_ascii_whitespace);
                if at_start && !looks_like_hex_color(line.get(index..).unwrap_or("")) {
                    return line.get(..index).unwrap_or("");
                }
            }
            _ => {}
        }
        index += 1;
    }
    line
}

fn looks_like_hex_color(rest: &str) -> bool {
    let token = rest.trim();
    let Some(hex) = token.strip_prefix('#') else {
        return false;
    };
    matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
}

impl<'a> Parser<'a> {
    fn current(&self) -> Option<Line<'a>> {
        self.lines.get(self.index).copied()
    }

    fn count_entry(&mut self) -> Result<(), &'static str> {
        self.entries = self.entries.saturating_add(1);
        if self.entries > self.max_entries {
            return Err("too many entries");
        }
        Ok(())
    }

    fn parse_block(&mut self, indent: usize, depth: usize) -> Result<Value, &'static str> {
        if depth > MAX_DEPTH {
            return Err("nesting is too deep");
        }
        let Some(line) = self.current() else {
            return Ok(Value::Null);
        };
        if line.indent < indent {
            return Ok(Value::Null);
        }
        if line.indent > indent {
            return Err("unexpected indentation");
        }
        if is_sequence_item(line.text) {
            self.parse_sequence(indent, depth)
        } else {
            self.parse_mapping(indent, depth)
        }
    }

    fn parse_mapping(&mut self, indent: usize, depth: usize) -> Result<Value, &'static str> {
        let mut map = Map::new();
        while let Some(line) = self.current() {
            if line.indent < indent {
                break;
            }
            if line.indent > indent {
                return Err("unexpected indentation");
            }
            if is_sequence_item(line.text) {
                return Err("unexpected sequence item");
            }
            let (key_raw, rest) = split_key_value(line.text)?;
            let key = parse_key(key_raw)?;
            self.index = self.index.saturating_add(1);
            self.count_entry()?;
            let value = self.parse_value(rest, indent, depth)?;
            map.insert(key, value);
        }
        Ok(Value::Object(map))
    }

    fn parse_sequence(&mut self, indent: usize, depth: usize) -> Result<Value, &'static str> {
        let mut items = Vec::new();
        while let Some(line) = self.current() {
            if line.indent < indent {
                break;
            }
            if line.indent > indent {
                return Err("unexpected indentation");
            }
            if !is_sequence_item(line.text) {
                break;
            }
            let rest = line
                .text
                .strip_prefix('-')
                .unwrap_or("")
                .trim_start_matches(' ');
            self.index = self.index.saturating_add(1);
            self.count_entry()?;
            let value = if rest.is_empty() {
                self.parse_nested_or_null(indent, depth)?
            } else if rest.starts_with('"')
                || rest.starts_with('\'')
                || rest.starts_with('[')
                || rest.starts_with('{')
            {
                parse_inline(rest, depth.saturating_add(1))?
            } else if split_key_value(rest).is_ok() {
                let (key_raw, pair_rest) = split_key_value(rest)?;
                let key = parse_key(key_raw)?;
                let mut map = Map::new();
                let value = self.parse_value(pair_rest, indent, depth)?;
                map.insert(key, value);
                if let Some(next) = self.current()
                    && next.indent > indent
                {
                    let next_indent = next.indent;
                    let block = self.parse_block(next_indent, depth.saturating_add(1))?;
                    match block {
                        Value::Object(inner) => {
                            for (key, value) in inner {
                                map.insert(key, value);
                            }
                        }
                        Value::Null => {}
                        _ => return Err("expected a mapping"),
                    }
                }
                Value::Object(map)
            } else {
                parse_inline(rest, depth.saturating_add(1))?
            };
            items.push(value);
        }
        Ok(Value::Array(items))
    }

    fn parse_nested_or_null(&mut self, indent: usize, depth: usize) -> Result<Value, &'static str> {
        if let Some(next) = self.current()
            && next.indent > indent
        {
            let next_indent = next.indent;
            return self.parse_block(next_indent, depth.saturating_add(1));
        }
        Ok(Value::Null)
    }

    fn parse_value(
        &mut self,
        rest: &str,
        indent: usize,
        depth: usize,
    ) -> Result<Value, &'static str> {
        if rest.is_empty() {
            return self.parse_nested_or_null(indent, depth);
        }
        let trimmed = rest.trim();
        if trimmed == "|" || trimmed == ">" || trimmed.starts_with('|') || trimmed.starts_with('>')
        {
            let folded = trimmed.starts_with('>');
            return self.parse_block_scalar(indent, folded);
        }
        parse_inline(trimmed, depth.saturating_add(1))
    }

    fn parse_block_scalar(&mut self, indent: usize, folded: bool) -> Result<Value, &'static str> {
        let mut raw_lines: Vec<&'a str> = Vec::new();
        let mut base: Option<usize> = None;
        while let Some(index) = self.lines.get(self.index).map(|_| self.index) {
            let Some(line) = self.lines.get(index).copied() else {
                break;
            };
            if line.indent <= indent {
                break;
            }
            base = Some(match base {
                Some(current) => current.min(line.indent),
                None => line.indent,
            });
            raw_lines.push(line.text);
            self.index = self.index.saturating_add(1);
        }
        let _ = base;
        let joiner = if folded { " " } else { "\n" };
        let text = raw_lines.join(joiner);
        Ok(Value::String(text))
    }
}

fn is_sequence_item(text: &str) -> bool {
    text == "-" || text.starts_with("- ")
}

fn split_key_value(text: &str) -> Result<(&str, &str), &'static str> {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    let mut single = false;
    let mut double = false;
    let mut escaped = false;
    let mut depth = 0usize;
    while let Some(byte) = bytes.get(index).copied() {
        if double {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                double = false;
            }
            index += 1;
            continue;
        }
        if single {
            if byte == b'\'' {
                if bytes.get(index.saturating_add(1)) == Some(&b'\'') {
                    index += 2;
                    continue;
                }
                single = false;
            }
            index += 1;
            continue;
        }
        match byte {
            b'"' => double = true,
            b'\'' => single = true,
            b'[' | b'{' => depth = depth.saturating_add(1),
            b']' | b'}' => depth = depth.saturating_sub(1),
            b':' if depth == 0 => {
                let next = bytes.get(index.saturating_add(1)).copied();
                if next.is_none_or(|value| value == b' ' || value == b'\t') {
                    let key = text.get(..index).unwrap_or("").trim();
                    let rest = text.get(index.saturating_add(1)..).unwrap_or("").trim();
                    if key.is_empty() {
                        return Err("mapping key is empty");
                    }
                    return Ok((key, rest));
                }
            }
            _ => {}
        }
        index += 1;
    }
    Err("expected a key/value pair")
}

fn parse_key(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("mapping key is empty");
    }
    if trimmed.starts_with('&') || trimmed.starts_with('*') {
        return Err("anchors and aliases are not supported");
    }
    if trimmed.starts_with('"') {
        return parse_double_quoted(trimmed);
    }
    if trimmed.starts_with('\'') {
        return parse_single_quoted(trimmed);
    }
    Ok(trimmed.to_owned())
}

fn parse_inline(text: &str, depth: usize) -> Result<Value, &'static str> {
    if depth > MAX_DEPTH {
        return Err("nesting is too deep");
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(Value::Null);
    }
    if trimmed.starts_with('&') || trimmed.starts_with('*') {
        return Err("anchors and aliases are not supported");
    }
    if let Some(inner) = trimmed.strip_prefix('{') {
        let Some(inner) = inner.strip_suffix('}') else {
            return Err("unclosed flow mapping");
        };
        return parse_flow_map(inner, depth);
    }
    if let Some(inner) = trimmed.strip_prefix('[') {
        let Some(inner) = inner.strip_suffix(']') else {
            return Err("unclosed flow sequence");
        };
        return parse_flow_sequence(inner, depth);
    }
    if trimmed.starts_with('"') {
        return parse_double_quoted(trimmed).map(Value::String);
    }
    if trimmed.starts_with('\'') {
        return parse_single_quoted(trimmed).map(Value::String);
    }
    Ok(parse_scalar(trimmed))
}

fn parse_flow_map(inner: &str, depth: usize) -> Result<Value, &'static str> {
    let mut map = Map::new();
    for entry in split_top_level(inner, b',')? {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let pair = split_top_level(entry, b':')?;
        if pair.len() < 2 {
            return Err("expected key/value in flow mapping");
        }
        let key_raw = pair.first().copied().unwrap_or("").trim();
        let key = parse_key(key_raw)?;
        let value_raw = entry
            .get(key_raw.len()..)
            .unwrap_or("")
            .trim_start()
            .strip_prefix(':')
            .unwrap_or("")
            .trim();
        let value = if value_raw.is_empty() {
            Value::Null
        } else {
            parse_inline(value_raw, depth.saturating_add(1))?
        };
        map.insert(key, value);
    }
    Ok(Value::Object(map))
}

fn parse_flow_sequence(inner: &str, depth: usize) -> Result<Value, &'static str> {
    let mut items = Vec::new();
    for entry in split_top_level(inner, b',')? {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        items.push(parse_inline(entry, depth.saturating_add(1))?);
    }
    Ok(Value::Array(items))
}

fn split_top_level(text: &str, separator: u8) -> Result<Vec<&str>, &'static str> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;
    let mut single = false;
    let mut double = false;
    let mut escaped = false;
    let mut depth = 0usize;
    while let Some(byte) = bytes.get(index).copied() {
        if double {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                double = false;
            }
            index += 1;
            continue;
        }
        if single {
            if byte == b'\'' {
                if bytes.get(index.saturating_add(1)) == Some(&b'\'') {
                    index += 2;
                    continue;
                }
                single = false;
            }
            index += 1;
            continue;
        }
        match byte {
            b'"' => double = true,
            b'\'' => single = true,
            b'[' | b'{' => depth = depth.saturating_add(1),
            b']' | b'}' => {
                if depth == 0 {
                    return Err("unbalanced brackets");
                }
                depth = depth.saturating_sub(1);
            }
            _ if byte == separator && depth == 0 => {
                parts.push(text.get(start..index).unwrap_or(""));
                start = index.saturating_add(1);
            }
            _ => {}
        }
        index += 1;
    }
    if single || double || depth != 0 {
        return Err("unbalanced flow value");
    }
    parts.push(text.get(start..).unwrap_or(""));
    Ok(parts)
}

fn parse_double_quoted(trimmed: &str) -> Result<String, &'static str> {
    let value: String =
        serde_json::from_str(trimmed).map_err(|_| "malformed double-quoted string")?;
    Ok(value)
}

fn parse_single_quoted(trimmed: &str) -> Result<String, &'static str> {
    let inner = trimmed
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
        .ok_or("malformed single-quoted string")?;
    Ok(inner.replace("''", "'"))
}

fn parse_scalar(text: &str) -> Value {
    match text {
        "null" | "Null" | "NULL" | "~" => return Value::Null,
        "true" | "True" | "TRUE" => return Value::Bool(true),
        "false" | "False" | "FALSE" => return Value::Bool(false),
        _ => {}
    }
    if let Ok(integer) = text.parse::<i64>() {
        return Value::Number(Number::from(integer));
    }
    if looks_numeric(text)
        && let Ok(number) = text.parse::<f64>()
        && let Some(number) = Number::from_f64(number)
    {
        return Value::Number(number);
    }
    Value::String(text.to_owned())
}

fn looks_numeric(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    if matches!(bytes.get(index), Some(b'+' | b'-')) {
        index += 1;
    }
    let mut digits = 0usize;
    while matches!(bytes.get(index), Some(byte) if byte.is_ascii_digit()) {
        index += 1;
        digits += 1;
    }
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        while matches!(bytes.get(index), Some(byte) if byte.is_ascii_digit()) {
            index += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return false;
    }
    if matches!(bytes.get(index), Some(b'e' | b'E')) {
        index += 1;
        if matches!(bytes.get(index), Some(b'+' | b'-')) {
            index += 1;
        }
        let mut exponent = 0usize;
        while matches!(bytes.get(index), Some(byte) if byte.is_ascii_digit()) {
            index += 1;
            exponent += 1;
        }
        if exponent == 0 {
            return false;
        }
    }
    index == bytes.len()
}
