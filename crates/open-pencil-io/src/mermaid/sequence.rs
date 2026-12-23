use std::collections::BTreeMap;

use super::model::{
    ParticipantKind, SequenceDiagram, SequenceEndArrow, SequenceMessage, SequenceParticipant,
};
use super::preprocess::{read_label, strip_keyword};
use crate::IoError;

const ARROWS: &[&str] = &[
    "<<-->>", "<<->>", "<-->>", "<->>", "-->>", "->>", "-->", "->", "--x", "-x", "--)", "-)",
    "<<->", "<<--", "<->", "<--",
];

struct SequenceParserState {
    participants: Vec<SequenceParticipant>,
    participant_index: BTreeMap<String, usize>,
    messages: Vec<SequenceMessage>,
    title: Option<String>,
}

pub(crate) fn parse(code: &str, title: Option<String>) -> Result<SequenceDiagram, IoError> {
    let trimmed = code.trim_start();
    let after_keyword = strip_keyword(trimmed, "sequenceDiagram")
        .ok_or(IoError::InvalidMermaid("expected sequenceDiagram"))?;
    let after_keyword = after_keyword.trim_start_matches(';');
    let mut state = SequenceParserState {
        participants: Vec::new(),
        participant_index: BTreeMap::new(),
        messages: Vec::new(),
        title,
    };
    for line in after_keyword.lines() {
        let line = line.trim().trim_start_matches(';').trim();
        if line.is_empty() {
            continue;
        }
        state.parse_line(line)?;
    }
    Ok(SequenceDiagram {
        participants: state.participants,
        messages: state.messages,
        title: state.title,
    })
}

impl SequenceParserState {
    fn parse_line(&mut self, line: &str) -> Result<(), IoError> {
        if let Some(rest) = strip_word_prefix(line, "title") {
            let rest = rest.trim_start_matches(':').trim();
            if !rest.is_empty() && self.title.is_none() {
                self.title = Some(read_label(rest).text);
            }
            return Ok(());
        }
        if let Some(rest) =
            strip_word_prefix(line, "create").or_else(|| strip_word_prefix(line, "destroy"))
        {
            if let Some(decl) = strip_word_prefix(rest.trim_start(), "participant") {
                self.declare_participant(decl, ParticipantKind::Participant)?;
            } else if let Some(decl) = strip_word_prefix(rest.trim_start(), "actor") {
                self.declare_participant(decl, ParticipantKind::Actor)?;
            }
            return Ok(());
        }
        if let Some(rest) = strip_word_prefix(line, "participant") {
            return self.declare_participant(rest, ParticipantKind::Participant);
        }
        if let Some(rest) = strip_word_prefix(line, "actor") {
            return self.declare_participant(rest, ParticipantKind::Actor);
        }
        if is_ignored_sequence_line(line) {
            return Ok(());
        }
        if !looks_like_message(line) {
            return Ok(());
        }
        let (left, label) = match line.split_once(':') {
            Some((left, label)) => (left.trim(), label.trim()),
            None => (line.trim(), ""),
        };
        let parsed = parse_message_expression(left)?;
        let from = parsed.from;
        let to = parsed.to;
        self.ensure_participant(&from, None, ParticipantKind::Participant);
        self.ensure_participant(&to, None, ParticipantKind::Participant);
        let label = read_label(label).text;
        self.messages.push(SequenceMessage {
            from,
            to,
            label,
            arrow: parsed.arrow,
            dashed: parsed.dashed,
            start_arrow: parsed.start_arrow,
            end_arrow: parsed.end_arrow,
        });
        Ok(())
    }

    fn declare_participant(&mut self, rest: &str, kind: ParticipantKind) -> Result<(), IoError> {
        let rest = rest.trim();
        if rest.is_empty() {
            return Err(IoError::InvalidMermaid("invalid participant declaration"));
        }
        let (id, label) = split_participant_declaration(rest);
        if id.is_empty() {
            return Err(IoError::InvalidMermaid("invalid participant declaration"));
        }
        let display = label.map_or_else(|| id.clone(), |value| read_label(value).text);
        if let Some(index) = self.participant_index.get(&id).copied() {
            if let Some(participant) = self.participants.get_mut(index) {
                participant.label = display;
                participant.kind = kind;
            }
            return Ok(());
        }
        let index = self.participants.len();
        self.participants.push(SequenceParticipant {
            id: id.clone(),
            label: display,
            kind,
        });
        self.participant_index.insert(id, index);
        Ok(())
    }

    fn ensure_participant(&mut self, id: &str, label: Option<&str>, kind: ParticipantKind) {
        if let Some(index) = self.participant_index.get(id).copied() {
            if let Some(label) = label
                && let Some(participant) = self.participants.get_mut(index)
            {
                participant.label = label.to_owned();
            }
            return;
        }
        let index = self.participants.len();
        self.participants.push(SequenceParticipant {
            id: id.to_owned(),
            label: label.map_or_else(|| id.to_owned(), str::to_owned),
            kind,
        });
        self.participant_index.insert(id.to_owned(), index);
    }
}

fn strip_word_prefix<'a>(line: &'a str, word: &str) -> Option<&'a str> {
    let head = line.get(..word.len())?;
    if !head.eq_ignore_ascii_case(word) {
        return None;
    }
    let rest = line.get(word.len()..)?;
    if rest.is_empty()
        || rest
            .chars()
            .next()
            .is_some_and(|ch| ch.is_whitespace() || ch == ':' || ch == ';')
    {
        Some(rest)
    } else {
        None
    }
}

fn is_ignored_sequence_line(line: &str) -> bool {
    let first = line
        .split(|ch: char| ch.is_whitespace() || ch == ':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        first.as_str(),
        "autonumber"
            | "activate"
            | "deactivate"
            | "loop"
            | "alt"
            | "else"
            | "opt"
            | "par"
            | "and"
            | "critical"
            | "option"
            | "break"
            | "rect"
            | "end"
            | "box"
            | "note"
            | "link"
            | "links"
            | "properties"
            | "details"
            | "acctitle"
            | "accdescr"
    )
}

fn split_participant_declaration(rest: &str) -> (String, Option<&str>) {
    let id_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let id = rest.get(..id_end).unwrap_or("").to_owned();
    let tail = rest.get(id_end..).unwrap_or("").trim_start();
    if tail.is_empty() {
        return (id, None);
    }
    let lower = tail.to_ascii_lowercase();
    if lower.starts_with("as") {
        let boundary = tail
            .get(2..3)
            .is_some_and(|next| next.chars().all(char::is_whitespace));
        if boundary {
            let label = tail.get(2..).unwrap_or("").trim();
            if !label.is_empty() {
                return (id, Some(label));
            }
        }
    }
    (id, None)
}

fn looks_like_message(line: &str) -> bool {
    line.contains("->")
        || line.contains("--")
        || line.contains("<<")
        || line.contains("-x")
        || line.contains("-)")
        || line.contains("x-")
}

struct ParsedMessage {
    from: String,
    to: String,
    arrow: String,
    dashed: bool,
    start_arrow: bool,
    end_arrow: SequenceEndArrow,
}

fn parse_message_expression(left: &str) -> Result<ParsedMessage, IoError> {
    let mut index = 0usize;
    let from = read_participant_id(left, &mut index)
        .ok_or(IoError::InvalidMermaid("malformed sequence message"))?;
    skip_ws(left, &mut index);
    let rest = left.get(index..).unwrap_or("");
    let arrow = ARROWS
        .iter()
        .copied()
        .find(|candidate| rest.starts_with(candidate))
        .ok_or(IoError::InvalidMermaid("malformed sequence message"))?;
    index = index.saturating_add(arrow.len());
    skip_ws(left, &mut index);
    if left
        .get(index..)
        .and_then(|slice| slice.chars().next())
        .is_some_and(|ch| ch == '+' || ch == '-')
    {
        index = index.saturating_add(1);
    }
    skip_ws(left, &mut index);
    let to = read_participant_id(left, &mut index)
        .ok_or(IoError::InvalidMermaid("malformed sequence message"))?;
    skip_ws(left, &mut index);
    if left
        .get(index..)
        .and_then(|slice| slice.chars().next())
        .is_some_and(|ch| ch == '+' || ch == '-')
    {
        index = index.saturating_add(1);
        skip_ws(left, &mut index);
    }
    if !left.get(index..).unwrap_or("").is_empty() {
        return Err(IoError::InvalidMermaid("malformed sequence message"));
    }
    let dashed = arrow.contains("--");
    let start_arrow = arrow.starts_with("<<") || arrow.starts_with('<');
    let end_arrow = if arrow.ends_with(">>") {
        SequenceEndArrow::Arrow
    } else if arrow.ends_with('>') {
        SequenceEndArrow::Open
    } else if arrow.ends_with('x') {
        SequenceEndArrow::Cross
    } else if arrow.ends_with(')') {
        SequenceEndArrow::Async
    } else {
        SequenceEndArrow::Arrow
    };
    Ok(ParsedMessage {
        from,
        to,
        arrow: arrow.to_owned(),
        dashed,
        start_arrow,
        end_arrow,
    })
}

fn skip_ws(text: &str, index: &mut usize) {
    while let Some(ch) = text.get(*index..).and_then(|slice| slice.chars().next()) {
        if ch.is_whitespace() {
            *index = index.saturating_add(ch.len_utf8());
        } else {
            break;
        }
    }
}

fn read_participant_id(text: &str, index: &mut usize) -> Option<String> {
    let rest = text.get(*index..)?;
    let mut end = 0usize;
    for ch in rest.chars() {
        if ch.is_alphanumeric() || ch == '_' || ch == '.' {
            end = end.saturating_add(ch.len_utf8());
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    let id = rest.get(..end)?.to_owned();
    *index = index.saturating_add(end);
    Some(id)
}
