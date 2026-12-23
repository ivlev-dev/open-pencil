#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownBlock {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph {
        text: String,
    },
    List {
        ordered: bool,
        items: Vec<String>,
    },
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    CodeBlock {
        language: Option<String>,
        text: String,
    },
    Quote {
        text: String,
    },
    Rule,
}

pub(crate) fn normalize_text(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    normalized
        .strip_prefix('\u{feff}')
        .map(str::to_owned)
        .unwrap_or(normalized)
}

pub(crate) fn split_front_matter(text: &str) -> (Option<&str>, &str) {
    let Some(first_end) = text.find('\n') else {
        return (None, text);
    };
    let first = text.get(..first_end).unwrap_or("").trim_end();
    if first != "---" || first_end == 0 {
        return (None, text);
    }
    let content_start = first_end.saturating_add(1);
    let rest = text.get(content_start..).unwrap_or("");
    let mut offset = 0usize;
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim_end_matches('\n').trim();
        if trimmed == "---" || trimmed == "..." {
            let front = rest.get(..offset).unwrap_or("");
            let consumed = content_start
                .saturating_add(offset)
                .saturating_add(line.len());
            let body = text.get(consumed..).unwrap_or("");
            return (Some(front), body);
        }
        offset = offset.saturating_add(line.len());
    }
    (None, text)
}

pub(crate) fn parse_blocks(
    body: &str,
    max_blocks: usize,
) -> Result<Vec<MarkdownBlock>, &'static str> {
    let lines: Vec<&str> = body.split('\n').collect();
    let mut blocks = Vec::new();
    let mut index = 0usize;
    while index < lines.len() {
        let line = lines.get(index).copied().unwrap_or("");
        if line.trim().is_empty() {
            index += 1;
            continue;
        }
        if blocks.len() >= max_blocks {
            return Err("too many markdown blocks");
        }
        if let Some(fence) = fence_start(line) {
            let (block, next) = parse_fence(&lines, index, fence);
            blocks.push(block);
            index = next;
            continue;
        }
        if let Some((level, text)) = heading(line) {
            blocks.push(MarkdownBlock::Heading { level, text });
            index += 1;
            continue;
        }
        if is_rule(line) {
            blocks.push(MarkdownBlock::Rule);
            index += 1;
            continue;
        }
        if line.trim_start().starts_with('>') {
            let (block, next) = parse_quote(&lines, index);
            blocks.push(block);
            index = next;
            continue;
        }
        if let Some(item) = list_marker(line) {
            let (block, next) = parse_list(&lines, index, item.ordered);
            blocks.push(block);
            index = next;
            continue;
        }
        if is_table_start(&lines, index) {
            let (block, next) = parse_table(&lines, index);
            blocks.push(block);
            index = next;
            continue;
        }
        let (block, next) = parse_paragraph(&lines, index);
        blocks.push(block);
        index = next;
    }
    Ok(blocks)
}

struct Fence {
    marker: u8,
    length: usize,
    language: Option<String>,
}

fn fence_start(line: &str) -> Option<Fence> {
    let trimmed = line.trim_start();
    let indent = line.len().saturating_sub(trimmed.len());
    if indent > 3 {
        return None;
    }
    let marker = *trimmed.as_bytes().first()?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let length = trimmed.bytes().take_while(|byte| *byte == marker).count();
    if length < 3 {
        return None;
    }
    let info = trimmed.get(length..).unwrap_or("").trim();
    if marker == b'`' && info.contains('`') {
        return None;
    }
    let language = info
        .split_whitespace()
        .next()
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    Some(Fence {
        marker,
        length,
        language,
    })
}

fn parse_fence(lines: &[&str], start: usize, fence: Fence) -> (MarkdownBlock, usize) {
    let mut content = Vec::new();
    let mut index = start.saturating_add(1);
    let mut closed = false;
    while let Some(line) = lines.get(index).copied() {
        let trimmed = line.trim_start();
        let indent = line.len().saturating_sub(trimmed.len());
        if indent <= 3
            && trimmed
                .bytes()
                .take_while(|byte| *byte == fence.marker)
                .count()
                >= fence.length
            && trimmed
                .bytes()
                .skip_while(|byte| *byte == fence.marker)
                .all(|byte| byte == b' ' || byte == b'\t')
        {
            closed = true;
            index += 1;
            break;
        }
        content.push(line);
        index += 1;
    }
    let _ = closed;
    (
        MarkdownBlock::CodeBlock {
            language: fence.language,
            text: content.join("\n"),
        },
        index,
    )
}

fn heading(line: &str) -> Option<(u8, String)> {
    let trimmed = line.trim_start();
    let indent = line.len().saturating_sub(trimmed.len());
    if indent > 3 {
        return None;
    }
    let hashes = trimmed.bytes().take_while(|byte| *byte == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = trimmed.get(hashes..)?;
    if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let text = rest.trim().trim_end_matches('#').trim();
    let level = u8::try_from(hashes).unwrap_or(6);
    Some((level, text.to_owned()))
}

fn is_rule(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.len() < 3 {
        return false;
    }
    let mut marker = None;
    let mut count = 0usize;
    for byte in trimmed.bytes() {
        if byte == b' ' || byte == b'\t' {
            continue;
        }
        if !matches!(byte, b'-' | b'*' | b'_') {
            return false;
        }
        match marker {
            None => marker = Some(byte),
            Some(existing) if existing != byte => return false,
            Some(_) => {}
        }
        count += 1;
    }
    count >= 3
}

fn parse_quote(lines: &[&str], start: usize) -> (MarkdownBlock, usize) {
    let mut content = Vec::new();
    let mut index = start;
    while let Some(line) = lines.get(index).copied() {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix('>') else {
            break;
        };
        content.push(rest.trim_start_matches(' ').to_owned());
        index += 1;
    }
    (
        MarkdownBlock::Quote {
            text: content.join("\n"),
        },
        index,
    )
}

struct ListMarker {
    ordered: bool,
    content: String,
}

fn list_marker(line: &str) -> Option<ListMarker> {
    let trimmed = line.trim_start();
    let indent = line.len().saturating_sub(trimmed.len());
    if indent > 3 {
        return None;
    }
    if let Some(rest) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
    {
        return Some(ListMarker {
            ordered: false,
            content: rest.trim().to_owned(),
        });
    }
    let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && digits <= 9 {
        let rest = trimmed.get(digits..)?;
        let rest = rest
            .strip_prefix(". ")
            .or_else(|| rest.strip_prefix(") "))?;
        return Some(ListMarker {
            ordered: true,
            content: rest.trim().to_owned(),
        });
    }
    None
}

fn parse_list(lines: &[&str], start: usize, ordered: bool) -> (MarkdownBlock, usize) {
    let mut items: Vec<String> = Vec::new();
    let mut index = start;
    while index < lines.len() {
        let line = lines.get(index).copied().unwrap_or("");
        if line.trim().is_empty() {
            let next = lines.get(index.saturating_add(1)).copied().unwrap_or("");
            if list_marker(next).is_some() {
                index += 1;
                continue;
            }
            break;
        }
        if let Some(marker) = list_marker(line) {
            if marker.ordered != ordered {
                break;
            }
            let mut text = marker.content;
            index += 1;
            while let Some(next) = lines.get(index).copied() {
                if next.trim().is_empty() || list_marker(next).is_some() {
                    break;
                }
                let next_trimmed = next.trim_start();
                let next_indent = next.len().saturating_sub(next_trimmed.len());
                if next_indent == 0 && !next_trimmed.starts_with(' ') {
                    break;
                }
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(next_trimmed.trim_end());
                index += 1;
            }
            items.push(text);
            continue;
        }
        let trimmed = line.trim_start();
        let indent = line.len().saturating_sub(trimmed.len());
        if indent > 0 {
            if let Some(last) = items.last_mut() {
                if !last.is_empty() {
                    last.push('\n');
                }
                last.push_str(trimmed.trim_end());
            }
            index += 1;
            continue;
        }
        break;
    }
    (MarkdownBlock::List { ordered, items }, index)
}

fn split_table_row(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let trimmed = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let trimmed = trimmed.strip_suffix('|').unwrap_or(trimmed);
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    for ch in trimmed.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '|' => {
                cells.push(current.trim().to_owned());
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    if escaped {
        current.push('\\');
    }
    cells.push(current.trim().to_owned());
    cells
}

fn is_table_delimiter(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.contains('-') || !trimmed.contains('|') && trimmed.matches('-').count() < 3 {
        return false;
    }
    let cells = split_table_row(trimmed);
    if cells.is_empty() {
        return false;
    }
    cells.iter().all(|cell| {
        let cell = cell.trim();
        let cell = cell.strip_prefix(':').unwrap_or(cell);
        let cell = cell.strip_suffix(':').unwrap_or(cell);
        !cell.is_empty() && cell.bytes().all(|byte| byte == b'-')
    })
}

fn is_table_start(lines: &[&str], index: usize) -> bool {
    let Some(header) = lines.get(index).copied() else {
        return false;
    };
    if !header.contains('|') {
        return false;
    }
    let Some(delimiter) = lines.get(index.saturating_add(1)).copied() else {
        return false;
    };
    delimiter.contains('|') && is_table_delimiter(delimiter)
}

fn parse_table(lines: &[&str], start: usize) -> (MarkdownBlock, usize) {
    let headers = lines
        .get(start)
        .map(|line| split_table_row(line))
        .unwrap_or_default();
    let mut rows = Vec::new();
    let mut index = start.saturating_add(2);
    while let Some(line) = lines.get(index).copied() {
        if line.trim().is_empty() || !line.contains('|') {
            break;
        }
        let mut row = split_table_row(line);
        row.resize(headers.len().max(row.len()), String::new());
        if row.len() > headers.len() {
            row.truncate(headers.len().max(1));
        }
        rows.push(row);
        index += 1;
    }
    (MarkdownBlock::Table { headers, rows }, index)
}

fn parse_paragraph(lines: &[&str], start: usize) -> (MarkdownBlock, usize) {
    let mut content = Vec::new();
    let mut index = start;
    while let Some(line) = lines.get(index).copied() {
        if line.trim().is_empty() {
            break;
        }
        if index > start
            && (fence_start(line).is_some()
                || heading(line).is_some()
                || is_rule(line)
                || line.trim_start().starts_with('>')
                || list_marker(line).is_some()
                || is_table_start(lines, index))
        {
            break;
        }
        content.push(line.trim_end());
        index += 1;
    }
    (
        MarkdownBlock::Paragraph {
            text: content.join("\n"),
        },
        index,
    )
}

pub(crate) fn render_blocks(blocks: &[MarkdownBlock]) -> String {
    blocks
        .iter()
        .map(render_block)
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn render_block(block: &MarkdownBlock) -> String {
    match block {
        MarkdownBlock::Heading { level, text } => {
            let level = usize::from((*level).clamp(1, 6));
            format!("{} {}", "#".repeat(level), text)
        }
        MarkdownBlock::Paragraph { text } => text.clone(),
        MarkdownBlock::List { ordered, items } => items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let marker = if *ordered {
                    format!("{}.", index.saturating_add(1))
                } else {
                    "-".to_owned()
                };
                format!("{marker} {item}")
            })
            .collect::<Vec<_>>()
            .join("\n"),
        MarkdownBlock::Table { headers, rows } => {
            let mut out = String::new();
            out.push_str(&format_table_row(headers));
            let separators: Vec<String> = headers.iter().map(|_| String::from("---")).collect();
            out.push('\n');
            out.push_str(&format_table_row(&separators));
            for row in rows {
                out.push('\n');
                out.push_str(&format_table_row(row));
            }
            out
        }
        MarkdownBlock::CodeBlock { language, text } => {
            let info = language.as_deref().unwrap_or("");
            let longest = text
                .split('\n')
                .filter_map(|line| {
                    let trimmed = line.trim_start();
                    if trimmed.starts_with("```") {
                        Some(trimmed.bytes().take_while(|byte| *byte == b'`').count())
                    } else {
                        None
                    }
                })
                .max()
                .unwrap_or(0);
            let fence = "`".repeat(longest.max(2).saturating_add(1).max(3));
            format!("{fence}{info}\n{text}\n{fence}")
        }
        MarkdownBlock::Quote { text } => text
            .split('\n')
            .map(|line| format!("> {line}"))
            .collect::<Vec<_>>()
            .join("\n"),
        MarkdownBlock::Rule => String::from("---"),
    }
}

fn format_table_row(cells: &[String]) -> String {
    let escaped: Vec<String> = cells.iter().map(|cell| cell.replace('|', "\\|")).collect();
    format!("| {} |", escaped.join(" | "))
}
