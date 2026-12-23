use super::model::{DiagramKind, FlowDirection, FlowLabel, LabelFormat};

#[derive(Debug, Clone)]
pub(crate) struct PreparedSource {
    pub(crate) code: String,
    pub(crate) title: Option<String>,
}

pub(crate) fn prepare_source(text: &str) -> PreparedSource {
    let normalized = normalize_newlines(text);
    let (without_front_matter, title) = strip_front_matter(&normalized);
    let without_directives = remove_directives(&without_front_matter);
    let without_comments = remove_comment_lines(&without_directives);
    PreparedSource {
        code: without_comments,
        title,
    }
}

fn normalize_newlines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(ch);
        }
    }
    out.strip_prefix('\u{feff}')
        .map(str::to_owned)
        .unwrap_or(out)
}

fn strip_front_matter(text: &str) -> (String, Option<String>) {
    let indent_len = text
        .bytes()
        .take_while(|byte| *byte == b' ' || *byte == b'\t')
        .count();
    let rest = text.get(indent_len..).unwrap_or("");
    let opening_end = rest.find('\n');
    let opening = match opening_end {
        Some(end) => rest.get(..end).unwrap_or("").trim_end(),
        None => rest.trim_end(),
    };
    if opening != "---" {
        return (text.to_owned(), None);
    }
    let Some(first_end) = opening_end else {
        return (text.to_owned(), None);
    };
    let body_start = indent_len + first_end + 1;
    let after_open = text.get(body_start..).unwrap_or("");
    let mut offset = 0usize;
    for line in after_open.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\n', '\r']).trim();
        let line_len = line.len();
        if trimmed == "---" || trimmed == "..." {
            let body = after_open.get(..offset).unwrap_or("");
            let consumed = body_start + offset + line_len;
            let remainder = text.get(consumed..).unwrap_or("").to_owned();
            return (remainder, front_matter_title(body));
        }
        offset = offset.saturating_add(line_len);
    }
    (text.to_owned(), None)
}

fn front_matter_title(body: &str) -> Option<String> {
    for line in body.lines() {
        let trimmed = line.trim();
        let Some(value) = trimmed.strip_prefix("title:") else {
            continue;
        };
        let value = value.trim();
        let unquoted = strip_quotes(value);
        if !unquoted.is_empty() {
            return Some(unquoted.to_owned());
        }
    }
    None
}

fn strip_quotes(value: &str) -> &str {
    if value.len() >= 2
        && ((value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\'')))
    {
        value.get(1..value.len() - 1).unwrap_or(value)
    } else {
        value
    }
}

fn remove_directives(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("%%{") {
        out.push_str(rest.get(..start).unwrap_or(""));
        let after = rest.get(start + 3..).unwrap_or("");
        if let Some(end) = after.find("}%%") {
            rest = after.get(end + 3..).unwrap_or("");
        } else if let Some(line_end) = after.find('\n') {
            rest = after.get(line_end..).unwrap_or("");
        } else {
            rest = "";
        }
    }
    out.push_str(rest);
    out
}

fn remove_comment_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("%%") {
            continue;
        }
        out.push_str(line);
    }
    out
}

pub(crate) fn strip_keyword<'a>(code: &'a str, keyword: &str) -> Option<&'a str> {
    let rest = code.strip_prefix(keyword)?;
    if keyword_boundary(rest) {
        Some(rest)
    } else {
        None
    }
}

fn keyword_boundary(rest: &str) -> bool {
    rest.chars()
        .next()
        .is_none_or(|ch| ch.is_whitespace() || ch == ';')
}

pub(crate) fn prepared_kind(code: &str) -> Option<DiagramKind> {
    let code = code.trim_start();
    if strip_keyword(code, "sequenceDiagram").is_some() {
        return Some(DiagramKind::Sequence);
    }
    if strip_keyword(code, "flowchart").is_some() || strip_keyword(code, "graph").is_some() {
        return Some(DiagramKind::Flowchart);
    }
    None
}

pub(crate) fn detect_bytes(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let prepared = prepare_source(text);
    prepared_kind(&prepared.code).is_some()
}

pub(crate) fn parse_direction(text: &str) -> FlowDirection {
    let dir = text.trim();
    if dir.contains('<') {
        FlowDirection::Rl
    } else if dir.contains('^') {
        FlowDirection::Bt
    } else if dir.contains('>') {
        FlowDirection::Lr
    } else if dir.contains('v') {
        FlowDirection::Tb
    } else {
        match dir {
            "BT" => FlowDirection::Bt,
            "LR" => FlowDirection::Lr,
            "RL" => FlowDirection::Rl,
            _ => FlowDirection::Tb,
        }
    }
}

pub(crate) fn read_label(raw: &str) -> FlowLabel {
    let mut text = raw.trim();
    if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
        text = text.get(1..text.len() - 1).unwrap_or(text);
    }
    let mut markdown = false;
    if text.len() >= 2 && text.starts_with('`') && text.ends_with('`') {
        text = text.get(1..text.len() - 1).unwrap_or(text);
        markdown = true;
    }
    let shown = if markdown {
        decode_entities(text)
    } else {
        decode_entities(&strip_html_tags(text))
    };
    FlowLabel {
        text: shown.trim().to_owned(),
        format: if markdown {
            LabelFormat::Markdown
        } else {
            LabelFormat::Text
        },
    }
}

pub(crate) fn strip_html_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < text.len() {
        let Some(ch) = text.get(index..).and_then(|rest| rest.chars().next()) else {
            break;
        };
        if ch == '<'
            && let Some(relative) = text.get(index + 1..).and_then(|rest| rest.find('>'))
        {
            let tag = text
                .get(index + 1..index + 1 + relative)
                .unwrap_or("")
                .trim();
            let lower = tag.to_ascii_lowercase();
            if lower == "br"
                || lower == "/br"
                || lower.starts_with("br/")
                || lower.starts_with("br ")
            {
                out.push('\n');
            }
            index = index.saturating_add(relative).saturating_add(2);
            continue;
        }
        out.push(ch);
        index = index.saturating_add(ch.len_utf8());
    }
    out
}

pub(crate) fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < text.len() {
        let Some(ch) = text.get(index..).and_then(|rest| rest.chars().next()) else {
            break;
        };
        if (ch == '&' || ch == '#')
            && let Some((decoded, consumed)) = decode_entity_at(text, index, ch == '&')
        {
            out.push_str(&decoded);
            index = index.saturating_add(consumed);
            continue;
        }
        out.push(ch);
        index = index.saturating_add(ch.len_utf8());
    }
    out
}

fn decode_entity_at(text: &str, start: usize, has_amp: bool) -> Option<(String, usize)> {
    let body_start = start.saturating_add(1);
    let rest = text.get(body_start..)?;
    let mut semi = None;
    for (offset, ch) in rest.char_indices() {
        if offset > 32 {
            break;
        }
        if ch == ';' {
            semi = Some(offset);
            break;
        }
        if ch == '&' || ch.is_whitespace() {
            break;
        }
    }
    let semi = semi?;
    if semi > 32 {
        return None;
    }
    let token = rest.get(..semi)?;
    if token.is_empty() {
        return None;
    }
    let decoded = if has_amp {
        decode_entity_token(token)?
    } else if let Some(hex) = token.strip_prefix('x').or_else(|| token.strip_prefix('X')) {
        let value = u32::from_str_radix(hex, 16).ok()?;
        char::from_u32(value)?.to_string()
    } else if token.bytes().all(|byte| byte.is_ascii_digit()) {
        let value = token.parse::<u32>().ok()?;
        char::from_u32(value)?.to_string()
    } else {
        decode_named_entity(token)?
    };
    Some((
        decoded,
        (body_start - start).saturating_add(semi).saturating_add(1),
    ))
}

fn decode_entity_token(token: &str) -> Option<String> {
    if let Some(numeric) = token
        .strip_prefix("#x")
        .or_else(|| token.strip_prefix("#X"))
    {
        let value = u32::from_str_radix(numeric, 16).ok()?;
        return char::from_u32(value).map(|ch| ch.to_string());
    }
    if let Some(numeric) = token.strip_prefix('#') {
        let value = numeric.parse::<u32>().ok()?;
        return char::from_u32(value).map(|ch| ch.to_string());
    }
    decode_named_entity(token)
}

fn decode_named_entity(token: &str) -> Option<String> {
    let decoded = match token {
        "quot" => "\"",
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "apos" => "'",
        "nbsp" => " ",
        _ => return None,
    };
    Some(decoded.to_owned())
}
