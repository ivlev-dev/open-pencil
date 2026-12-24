//! Testable view models for ACP questions (permission, elicitation forms, mode changes, file
//! consent). Slint only renders the view model and forwards answers; validation and mapping back
//! to ACP `QuestionResponse` values live here.

use std::collections::{BTreeMap, VecDeque};

#[cfg(test)]
use open_pencil_acp::ToolCallInfo;
use open_pencil_acp::{
    ElicitationContent, ElicitationField, ElicitationFieldKind, ElicitationForm, ElicitationValue,
    PermissionOptionKind, Question, QuestionId, QuestionRequest, QuestionResponse, StringFormat,
};

/// Local presentation kind of the current question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuestionKind {
    /// Tool permission request.
    Permission,
    /// Elicitation form.
    Elicitation,
    /// Confirmation of a mode change.
    ModeChange,
    /// Consent to access a file.
    FileConsent,
}

impl QuestionKind {
    /// Numeric value passed to Slint (`question-kind`).
    pub const fn as_i32(self) -> i32 {
        match self {
            Self::Permission => 0,
            Self::Elicitation => 1,
            Self::ModeChange => 2,
            Self::FileConsent => 3,
        }
    }
}

/// One permission option row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionOptionView {
    /// Option id returned to ACP.
    pub option_id: String,
    /// Untrusted label from the agent.
    pub label: String,
    /// Option kind string (`allow_once`, `reject_once`, ...).
    pub kind: String,
    /// Whether the option rejects the call.
    pub reject: bool,
}

/// One elicitation field row rendered by Slint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElicitationFieldView {
    /// Exact schema property key.
    pub key: String,
    /// Display label.
    pub label: String,
    /// Optional description.
    pub description: String,
    /// Numeric field kind for Slint controls:
    /// 0 string, 1 text, 2 select, 3 boolean, 4 number, 5 integer, 6 multi-select,
    /// 7 email, 8 uri, 9 date, 10 date-time.
    pub kind: i32,
    /// Whether the field must be present.
    pub required: bool,
    /// Whether the input is a secret and must be masked.
    pub secret: bool,
    /// Current text value.
    pub value: String,
    /// Current boolean value.
    pub bool_value: bool,
    /// Placeholder hint.
    pub placeholder: String,
    /// Presentation group for the wizard (consecutive fields belonging to one question).
    pub group: i32,
}

/// One option chip of a select or multi-select field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElicitationFieldOptionView {
    /// Owning field's schema key.
    pub field_key: String,
    /// Exact option value.
    pub value: String,
    /// Display title.
    pub label: String,
    /// Whether the option is currently selected (single or multi select).
    pub selected: bool,
}

/// Complete view model of the question shown in the dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionView {
    /// ACP question id.
    pub id: u64,
    /// Question presentation kind.
    pub kind: QuestionKind,
    /// Dialog title.
    pub title: String,
    /// Human-readable message.
    pub message: String,
    /// Secondary detail (path, reason, input preview).
    pub detail: String,
    /// Permission options (only for permission questions).
    pub options: Vec<QuestionOptionView>,
    /// Elicitation fields (only for forms).
    pub fields: Vec<ElicitationFieldView>,
    /// Elicitation option chips.
    pub field_options: Vec<ElicitationFieldOptionView>,
    /// Validation error to show under the form.
    pub error: String,
    /// Whether the primary accept action is available.
    pub can_accept: bool,
    /// Number of presentation groups in an elicitation form.
    pub groups: i32,
    /// Position of this question in the queue (1-based).
    pub position: usize,
    /// Number of pending questions including this one.
    pub queued: usize,
}

#[derive(Debug, Clone)]
struct FieldDraft {
    field: ElicitationField,
    text: String,
    bool_value: bool,
    selected: Vec<String>,
    touched: bool,
}

#[derive(Debug, Clone)]
struct ElicitationDraft {
    fields: Vec<FieldDraft>,
}

impl ElicitationDraft {
    fn new(form: &ElicitationForm) -> Self {
        let fields = form
            .fields
            .iter()
            .map(|field| {
                let mut draft = FieldDraft {
                    field: field.clone(),
                    text: String::new(),
                    bool_value: false,
                    selected: Vec::new(),
                    touched: false,
                };
                match &field.kind {
                    ElicitationFieldKind::String {
                        default: Some(value),
                        ..
                    } => draft.text.clone_from(value),
                    ElicitationFieldKind::Integer {
                        default: Some(value),
                        ..
                    } => draft.text = value.to_string(),
                    ElicitationFieldKind::Number {
                        default: Some(value),
                        ..
                    } => draft.text = format_number(*value),
                    ElicitationFieldKind::Boolean {
                        default: Some(value),
                    } => {
                        draft.bool_value = *value;
                        draft.touched = true;
                    }
                    ElicitationFieldKind::MultiSelect {
                        default: Some(values),
                        ..
                    } => {
                        draft.selected.clone_from(values);
                        draft.touched = !values.is_empty();
                    }
                    _ => {}
                }
                draft
            })
            .collect();
        Self { fields }
    }

    fn field_index(&self, key: &str) -> Option<usize> {
        self.fields.iter().position(|draft| draft.field.key == key)
    }

    fn set_text(&mut self, key: &str, value: &str) {
        if let Some(index) = self.field_index(key)
            && let Some(draft) = self.fields.get_mut(index)
        {
            draft.text = value.to_owned();
            draft.touched = true;
        }
    }

    fn set_bool(&mut self, key: &str, value: bool) {
        if let Some(index) = self.field_index(key)
            && let Some(draft) = self.fields.get_mut(index)
        {
            draft.bool_value = value;
            draft.touched = true;
        }
    }

    fn choose_option(&mut self, key: &str, value: &str) {
        if let Some(index) = self.field_index(key)
            && let Some(draft) = self.fields.get_mut(index)
        {
            match &draft.field.kind {
                ElicitationFieldKind::MultiSelect { .. } => {
                    if let Some(position) = draft.selected.iter().position(|item| item == value) {
                        let _removed = draft.selected.remove(position);
                    } else {
                        draft.selected.push(value.to_owned());
                    }
                }
                ElicitationFieldKind::String { .. } => {
                    draft.text = value.to_owned();
                }
                _ => return,
            }
            draft.touched = true;
        }
    }

    fn accept_content(&self) -> Result<ElicitationContent, String> {
        let mut content = ElicitationContent::new();
        for draft in &self.fields {
            let field = &draft.field;
            match &field.kind {
                ElicitationFieldKind::String {
                    min_length,
                    max_length,
                    format,
                    options,
                    ..
                } => {
                    if draft.text.is_empty() && !field.required {
                        continue;
                    }
                    validate_string(
                        &draft.text,
                        *min_length,
                        *max_length,
                        *format,
                        options.as_deref(),
                    )
                    .map_err(|reason| field_error(field, reason))?;
                    content.insert(
                        field.key.clone(),
                        ElicitationValue::String(draft.text.clone()),
                    );
                }
                ElicitationFieldKind::Integer {
                    minimum, maximum, ..
                } => {
                    if draft.text.trim().is_empty() && !field.required {
                        continue;
                    }
                    if draft.text.trim().is_empty() {
                        return Err(field_error(field, "is required"));
                    }
                    let number: i64 = draft
                        .text
                        .trim()
                        .parse()
                        .map_err(|_| field_error(field, "must be a whole number"))?;
                    if number < *minimum || number > *maximum {
                        return Err(field_error(field, "is outside the allowed range"));
                    }
                    content.insert(field.key.clone(), ElicitationValue::Integer(number));
                }
                ElicitationFieldKind::Number {
                    minimum, maximum, ..
                } => {
                    if draft.text.trim().is_empty() && !field.required {
                        continue;
                    }
                    if draft.text.trim().is_empty() {
                        return Err(field_error(field, "is required"));
                    }
                    let number: f64 = draft
                        .text
                        .trim()
                        .parse()
                        .map_err(|_| field_error(field, "must be a number"))?;
                    if !number.is_finite() || number < *minimum || number > *maximum {
                        return Err(field_error(field, "is outside the allowed range"));
                    }
                    content.insert(field.key.clone(), ElicitationValue::Number(number));
                }
                ElicitationFieldKind::Boolean { .. } => {
                    if !field.required && !draft.touched {
                        continue;
                    }
                    content.insert(
                        field.key.clone(),
                        ElicitationValue::Boolean(draft.bool_value),
                    );
                }
                ElicitationFieldKind::MultiSelect {
                    options,
                    min_items,
                    max_items,
                    ..
                } => {
                    if draft.selected.is_empty() && !field.required && !draft.touched {
                        continue;
                    }
                    if draft.selected.len() < *min_items || draft.selected.len() > *max_items {
                        return Err(field_error(field, "has an invalid number of selections"));
                    }
                    if draft.selected.iter().any(|value| {
                        !options
                            .iter()
                            .any(|option| option.value.as_str() == value.as_str())
                    }) {
                        return Err(field_error(field, "contains an unknown option"));
                    }
                    content.insert(
                        field.key.clone(),
                        ElicitationValue::StringArray(draft.selected.clone()),
                    );
                }
            }
        }
        Ok(content)
    }

    fn view_fields(
        &self,
    ) -> (
        Vec<ElicitationFieldView>,
        Vec<ElicitationFieldOptionView>,
        i32,
    ) {
        let mut fields = Vec::with_capacity(self.fields.len());
        let mut field_options = Vec::new();
        let mut group = 0i32;
        let mut first = true;
        for draft in &self.fields {
            let field = &draft.field;
            if first {
                first = false;
            } else if !field
                .label
                .trim_end()
                .to_ascii_lowercase()
                .ends_with("(other)")
            {
                group += 1;
            }
            let (kind, placeholder) = field_kind_view(&field.kind, field.secret);
            let bool_value = draft.bool_value;
            let value = match &field.kind {
                ElicitationFieldKind::Boolean { .. } => String::new(),
                ElicitationFieldKind::MultiSelect { .. } => String::new(),
                _ => draft.text.clone(),
            };
            if let ElicitationFieldKind::String {
                options: Some(options),
                ..
            } = &field.kind
            {
                for option in options {
                    field_options.push(ElicitationFieldOptionView {
                        field_key: field.key.clone(),
                        value: option.value.clone(),
                        label: option.title.clone(),
                        selected: draft.text == option.value,
                    });
                }
            }
            if let ElicitationFieldKind::MultiSelect { options, .. } = &field.kind {
                for option in options {
                    field_options.push(ElicitationFieldOptionView {
                        field_key: field.key.clone(),
                        value: option.value.clone(),
                        label: option.title.clone(),
                        selected: draft.selected.contains(&option.value),
                    });
                }
            }
            fields.push(ElicitationFieldView {
                key: field.key.clone(),
                label: field.label.clone(),
                description: field.description.clone().unwrap_or_default(),
                kind,
                required: field.required,
                secret: field.secret,
                value,
                bool_value,
                placeholder,
                group,
            });
        }
        (
            fields,
            field_options,
            if self.fields.is_empty() { 0 } else { group + 1 },
        )
    }
}

#[derive(Debug, Clone)]
struct PendingQuestion {
    request: QuestionRequest,
    draft: Option<ElicitationDraft>,
    error: Option<String>,
}

/// FIFO queue of pending questions plus the editable state of the front form.
#[derive(Debug, Default)]
pub struct QuestionQueue {
    pending: VecDeque<PendingQuestion>,
}

impl QuestionQueue {
    /// Creates an empty queue.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of pending questions.
    #[must_use]
    pub fn len(&self) -> usize {
        self.pending.len()
    }

    /// Whether the queue is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// Adds a question to the back of the queue unless its id is already pending.
    pub fn push(&mut self, request: QuestionRequest) {
        if self
            .pending
            .iter()
            .any(|item| item.request.id == request.id)
        {
            return;
        }
        let draft = match &request.question {
            Question::Elicitation { schema, .. } => Some(ElicitationDraft::new(schema)),
            _ => None,
        };
        self.pending.push_back(PendingQuestion {
            request,
            draft,
            error: None,
        });
    }

    /// Removes a question by id; returns whether it was pending.
    pub fn remove(&mut self, id: QuestionId) -> bool {
        let before = self.pending.len();
        self.pending.retain(|item| item.request.id != id);
        self.pending.len() != before
    }

    /// Id of the question currently shown in the dialog.
    #[must_use]
    pub fn current_id(&self) -> Option<QuestionId> {
        self.pending.front().map(|item| item.request.id)
    }

    /// Raw current request, for tests and diagnostics.
    #[must_use]
    pub fn current_request(&self) -> Option<&QuestionRequest> {
        self.pending.front().map(|item| &item.request)
    }

    /// Builds the presentation view model of the front question.
    #[must_use]
    pub fn view(&self) -> Option<QuestionView> {
        let item = self.pending.front()?;
        let position = 1;
        let queued = self.pending.len();
        let error = item.error.clone().unwrap_or_default();
        let view = match &item.request.question {
            Question::ToolPermission {
                tool_call, options, ..
            } => {
                let name = tool_call
                    .title
                    .as_deref()
                    .or(tool_call.name.as_deref())
                    .unwrap_or("Tool call");
                let mut detail = String::new();
                if let Some(kind) = &tool_call.kind {
                    detail.push_str("Kind: ");
                    detail.push_str(kind);
                    detail.push('\n');
                }
                if let Some(input) = &tool_call.raw_input {
                    let encoded = serde_json::to_string(input).unwrap_or_default();
                    detail.push_str("Input: ");
                    detail.extend(encoded.chars().take(360));
                }
                if !tool_call.locations.is_empty() {
                    if !detail.is_empty() {
                        detail.push('\n');
                    }
                    detail.push_str("Locations: ");
                    for (index, location) in tool_call.locations.iter().take(4).enumerate() {
                        if index > 0 {
                            detail.push_str(", ");
                        }
                        detail.push_str(location.path.as_str());
                    }
                }
                let options = options
                    .iter()
                    .map(|option| QuestionOptionView {
                        option_id: option.option_id.clone(),
                        label: option.name.clone(),
                        kind: permission_kind_label(&option.kind).to_owned(),
                        reject: option.kind.is_reject(),
                    })
                    .collect();
                QuestionView {
                    id: item.request.id.as_u64(),
                    kind: QuestionKind::Permission,
                    title: format!("Allow “{name}”?"),
                    message: "The agent requests permission to run this tool call.".to_owned(),
                    detail,
                    options,
                    fields: Vec::new(),
                    field_options: Vec::new(),
                    error,
                    can_accept: false,
                    groups: 1,
                    position,
                    queued,
                }
            }
            Question::Elicitation {
                message, schema, ..
            } => {
                let (fields, field_options, groups) = item
                    .draft
                    .as_ref()
                    .map(ElicitationDraft::view_fields)
                    .unwrap_or_default();
                let mut detail = schema
                    .description
                    .clone()
                    .unwrap_or_default()
                    .chars()
                    .take(600)
                    .collect::<String>();
                if schema.contains_secret_fields() {
                    if !detail.is_empty() {
                        detail.push('\n');
                    }
                    detail.push_str("This form includes secret fields; values are hidden.");
                }
                QuestionView {
                    id: item.request.id.as_u64(),
                    kind: QuestionKind::Elicitation,
                    title: schema
                        .title
                        .clone()
                        .unwrap_or_else(|| "Additional information requested".to_owned()),
                    message: message.clone(),
                    detail,
                    options: Vec::new(),
                    fields,
                    field_options,
                    error,
                    can_accept: true,
                    groups,
                    position,
                    queued,
                }
            }
            Question::ModeChange {
                current_mode,
                requested_mode,
                reason,
                ..
            } => {
                let detail = format!(
                    "Current mode: {}\nRequested mode: {}\n{}",
                    current_mode.as_deref().unwrap_or("unknown"),
                    requested_mode,
                    reason.as_deref().unwrap_or("")
                );
                QuestionView {
                    id: item.request.id.as_u64(),
                    kind: QuestionKind::ModeChange,
                    title: "Confirm mode change".to_owned(),
                    message: format!(
                        "Switch the session to “{requested_mode}”? Modes that never ask need explicit confirmation."
                    ),
                    detail: detail.trim().to_owned(),
                    options: Vec::new(),
                    fields: Vec::new(),
                    field_options: Vec::new(),
                    error,
                    can_accept: true,
                    groups: 1,
                    position,
                    queued,
                }
            }
            Question::FileConsent {
                path,
                write,
                reason,
                ..
            } => {
                let action = if *write { "write" } else { "read" };
                let mut detail = format!("Path: {path}");
                if let Some(reason) = reason {
                    detail.push_str("\nReason: ");
                    detail.push_str(reason);
                }
                QuestionView {
                    id: item.request.id.as_u64(),
                    kind: QuestionKind::FileConsent,
                    title: "Allow file access?".to_owned(),
                    message: format!("The agent wants to {action} this file."),
                    detail,
                    options: Vec::new(),
                    fields: Vec::new(),
                    field_options: Vec::new(),
                    error,
                    can_accept: true,
                    groups: 1,
                    position,
                    queued,
                }
            }
        };
        Some(view)
    }

    fn front_mut(&mut self) -> Option<&mut PendingQuestion> {
        self.pending.front_mut()
    }

    /// Validates and builds the answer for the current question without removing it.
    ///
    /// Returns `Ok((question_id, response))`; on validation error the message is stored on the
    /// question view and returned to the caller so the dialog can show it.
    pub fn build_answer(
        &mut self,
        answer: PendingAnswer,
    ) -> Result<(QuestionId, QuestionResponse), String> {
        let Some(item) = self.front_mut() else {
            return Err("There is no pending question.".to_owned());
        };
        let question_id = item.request.id;
        let result: Result<QuestionResponse, String> = match (&item.request.question, answer) {
            (Question::ToolPermission { options, .. }, PendingAnswer::Permission(option_id)) => {
                if options.iter().any(|option| option.option_id == option_id) {
                    Ok(QuestionResponse::Permission { option_id })
                } else {
                    Err("That permission option is no longer offered.".to_owned())
                }
            }
            (Question::ToolPermission { .. }, PendingAnswer::Decline) => {
                Ok(QuestionResponse::Decline)
            }
            (Question::ToolPermission { .. }, PendingAnswer::Cancel) => {
                Ok(QuestionResponse::Cancel)
            }
            (Question::Elicitation { .. }, PendingAnswer::Accept) => {
                match item.draft.as_ref().map(ElicitationDraft::accept_content) {
                    Some(Ok(content)) => Ok(QuestionResponse::Accept { content }),
                    Some(Err(error)) => Err(error),
                    None => Err("The elicitation form is unavailable.".to_owned()),
                }
            }
            (Question::Elicitation { .. }, PendingAnswer::Decline) => Ok(QuestionResponse::Decline),
            (Question::Elicitation { .. }, PendingAnswer::Cancel) => Ok(QuestionResponse::Cancel),
            (Question::ModeChange { .. } | Question::FileConsent { .. }, PendingAnswer::Accept) => {
                Ok(QuestionResponse::Accept {
                    content: BTreeMap::new(),
                })
            }
            (
                Question::ModeChange { .. } | Question::FileConsent { .. },
                PendingAnswer::Decline,
            ) => Ok(QuestionResponse::Decline),
            (Question::ModeChange { .. } | Question::FileConsent { .. }, PendingAnswer::Cancel) => {
                Ok(QuestionResponse::Cancel)
            }
            (
                Question::Elicitation { .. }
                | Question::ModeChange { .. }
                | Question::FileConsent { .. },
                PendingAnswer::Permission(_) | PendingAnswer::InvalidPermission,
            ) => Err("Choose one of the offered permission options.".to_owned()),
            (Question::ToolPermission { .. }, PendingAnswer::Accept) => {
                Err("Choose one of the offered permission options.".to_owned())
            }
            (_, PendingAnswer::InvalidPermission) => {
                Err("Choose one of the offered permission options.".to_owned())
            }
        };
        match result {
            Ok(response) => {
                item.error = None;
                Ok((question_id, response))
            }
            Err(error) => {
                item.error = Some(error.clone());
                Err(error)
            }
        }
    }

    /// Removes the front question after its answer was sent successfully.
    pub fn pop_current(&mut self) -> Option<QuestionId> {
        self.pending.pop_front().map(|item| item.request.id)
    }

    /// Updates the text value of an elicitation field on the front form.
    pub fn set_field_text(&mut self, key: &str, value: &str) {
        if let Some(item) = self.front_mut()
            && let Some(draft) = item.draft.as_mut()
        {
            draft.set_text(key, value);
            item.error = None;
        }
    }

    /// Updates a boolean field on the front form.
    pub fn set_field_bool(&mut self, key: &str, value: bool) {
        if let Some(item) = self.front_mut()
            && let Some(draft) = item.draft.as_mut()
        {
            draft.set_bool(key, value);
            item.error = None;
        }
    }

    /// Selects an option or toggles a multi-select option on the front form.
    pub fn choose_field_option(&mut self, key: &str, value: &str) {
        if let Some(item) = self.front_mut()
            && let Some(draft) = item.draft.as_mut()
        {
            draft.choose_option(key, value);
            item.error = None;
        }
    }
}

/// High-level answer requested by the Slint dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingAnswer {
    /// Choose a permission option id.
    Permission(String),
    /// Accept/confirm (elicitation content or empty mode/file consent).
    Accept,
    /// Decline the request.
    Decline,
    /// Cancel the request or turn.
    Cancel,
    /// Placeholder for malformed arguments; always rejected.
    InvalidPermission,
}

// Keep the public shape explicit for the permission-only variant path.
impl From<String> for PendingAnswer {
    fn from(option_id: String) -> Self {
        Self::Permission(option_id)
    }
}

fn field_error(field: &ElicitationField, reason: &str) -> String {
    format!("“{}” {reason}.", field.label)
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{value:.0}")
    } else {
        value.to_string()
    }
}

fn permission_kind_label(kind: &PermissionOptionKind) -> &str {
    match kind {
        PermissionOptionKind::AllowOnce => "allow_once",
        PermissionOptionKind::AllowAlways => "allow_always",
        PermissionOptionKind::RejectOnce => "reject_once",
        PermissionOptionKind::RejectAlways => "reject_always",
        PermissionOptionKind::Other(_) => "other",
    }
}

fn field_kind_view(kind: &ElicitationFieldKind, secret: bool) -> (i32, String) {
    match kind {
        ElicitationFieldKind::String {
            max_length,
            format,
            options,
            ..
        } => {
            if options.is_some() {
                return (2, "Choose an option".to_owned());
            }
            let (kind, placeholder) = match format {
                Some(StringFormat::Email) => (7, "name@example.com"),
                Some(StringFormat::Uri) => (8, "https://example.com"),
                Some(StringFormat::Date) => (9, "YYYY-MM-DD"),
                Some(StringFormat::DateTime) => (10, "YYYY-MM-DDTHH:MM:SSZ"),
                None if *max_length > 256 => (1, "Enter text"),
                None => (0, "Enter a value"),
            };
            let placeholder = if secret {
                "Secret value".to_owned()
            } else {
                placeholder.to_owned()
            };
            (kind, placeholder)
        }
        ElicitationFieldKind::Integer {
            minimum, maximum, ..
        } => (5, format!("{minimum}..={maximum}")),
        ElicitationFieldKind::Number {
            minimum, maximum, ..
        } => (4, format!("{minimum}..={maximum}")),
        ElicitationFieldKind::Boolean { .. } => (3, String::new()),
        ElicitationFieldKind::MultiSelect { .. } => (6, String::new()),
    }
}

fn validate_string(
    value: &str,
    min_length: usize,
    max_length: usize,
    format: Option<StringFormat>,
    options: Option<&[open_pencil_acp::ElicitationOption]>,
) -> Result<(), &'static str> {
    if value.len() > 4096 {
        return Err("is too long");
    }
    let chars = value.chars().count();
    if chars < min_length {
        return Err("is too short");
    }
    if chars > max_length {
        return Err("is too long");
    }
    if value.chars().any(|ch| {
        if matches!(ch, '\n' | '\t') {
            return false;
        }
        ch.is_control() || is_bidi_control(ch)
    }) {
        return Err("contains unsupported characters");
    }
    if let Some(options) = options
        && !options.iter().any(|option| option.value == value)
    {
        return Err("is not an offered option");
    }
    if let Some(format) = format {
        let valid = match format {
            StringFormat::Email => is_email(value),
            StringFormat::Uri => is_uri(value),
            StringFormat::Date => is_date(value),
            StringFormat::DateTime => is_date_time(value),
        };
        if !valid {
            return Err("does not match the requested format");
        }
    }
    Ok(())
}

fn is_bidi_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

fn is_email(value: &str) -> bool {
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !local.contains('@')
        && !domain.contains('@')
        && !value.contains(char::is_whitespace)
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains("..")
}

fn is_uri(value: &str) -> bool {
    if value.contains(char::is_whitespace) || value.len() < 3 {
        return false;
    }
    let Some((scheme, rest)) = value.split_once(':') else {
        return false;
    };
    if rest.is_empty() || scheme.is_empty() {
        return false;
    }
    let mut chars = scheme.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'))
}

fn is_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !value.is_ascii()
        || !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit())
    {
        return false;
    }
    let (Ok(year), Ok(month), Ok(day)) = (
        value[0..4].parse::<u32>(),
        value[5..7].parse::<u32>(),
        value[8..10].parse::<u32>(),
    ) else {
        return false;
    };
    valid_date(year, month, day)
}

fn valid_date(year: u32, month: u32, day: u32) -> bool {
    let leap = (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=max_day).contains(&day)
}

fn is_date_time(value: &str) -> bool {
    let Some((date, rest)) = value.split_once(['T', 't']) else {
        return false;
    };
    if !is_date(date) {
        return false;
    }
    let (time, offset) = match rest.strip_suffix(['Z', 'z']) {
        Some(time) => (time, None),
        None => {
            let Some(pos) = rest.rfind(['+', '-']) else {
                return false;
            };
            (&rest[..pos], Some(&rest[pos..]))
        }
    };
    let (clock, fraction) = match time.split_once('.') {
        Some((clock, fraction)) => (clock, Some(fraction)),
        None => (time, None),
    };
    if clock.len() != 8
        || !clock.is_ascii()
        || clock.as_bytes()[2] != b':'
        || clock.as_bytes()[5] != b':'
        || !clock
            .as_bytes()
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 2 | 5) || byte.is_ascii_digit())
    {
        return false;
    }
    let (Ok(hour), Ok(minute), Ok(second)) = (
        clock[0..2].parse::<u32>(),
        clock[3..5].parse::<u32>(),
        clock[6..8].parse::<u32>(),
    ) else {
        return false;
    };
    if hour > 23 || minute > 59 || second > 60 {
        return false;
    }
    if let Some(fraction) = fraction
        && (fraction.is_empty()
            || fraction.len() > 9
            || !fraction.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    if let Some(offset) = offset {
        if offset.len() != 6
            || !offset.is_ascii()
            || offset.as_bytes()[3] != b':'
            || !offset
                .as_bytes()
                .iter()
                .enumerate()
                .all(|(index, byte)| matches!(index, 0 | 3) || byte.is_ascii_digit())
        {
            return false;
        }
        let (Ok(offset_hour), Ok(offset_minute)) =
            (offset[1..3].parse::<u32>(), offset[4..6].parse::<u32>())
        else {
            return false;
        };
        if offset_hour > 23 || offset_minute > 59 {
            return false;
        }
    }
    true
}

/// Builds a schema-hash-free test tool call for view-model tests.
#[cfg(test)]
fn sample_tool_call() -> ToolCallInfo {
    ToolCallInfo {
        tool_call_id: "call-1".to_owned(),
        title: Some("Run shell command".to_owned()),
        name: Some("bash".to_owned()),
        kind: Some("execute".to_owned()),
        ..ToolCallInfo::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_pencil_acp::{JsonRpcId, PermissionOption};
    use serde_json::json;

    fn permission_request() -> QuestionRequest {
        QuestionRequest {
            id: QuestionId::new(1),
            turn: 0,
            question: Question::ToolPermission {
                session_id: "s1".to_owned(),
                request_id: JsonRpcId::Number(7),
                tool_call: sample_tool_call(),
                options: vec![
                    PermissionOption {
                        option_id: "allow-once".to_owned(),
                        name: "Allow once".to_owned(),
                        kind: PermissionOptionKind::AllowOnce,
                    },
                    PermissionOption {
                        option_id: "allow-always".to_owned(),
                        name: "Always allow".to_owned(),
                        kind: PermissionOptionKind::AllowAlways,
                    },
                    PermissionOption {
                        option_id: "reject".to_owned(),
                        name: "Reject".to_owned(),
                        kind: PermissionOptionKind::RejectOnce,
                    },
                ],
            },
        }
    }

    fn elicitation_request() -> QuestionRequest {
        let schema_json = json!({
            "type": "object",
            "title": "Configure deploy",
            "properties": {
                "email": { "type": "string", "title": "Email", "format": "email" },
                "count": { "type": "integer", "title": "Count", "minimum": 1, "maximum": 10, "default": 3 },
                "ratio": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                "confirm": { "type": "boolean", "title": "Confirm", "default": false },
                "env": { "type": "string", "enum": ["dev", "prod"], "default": "dev" },
                "regions": { "type": "array", "items": { "type": "string", "enum": ["eu", "us"] }, "minItems": 1 },
                "token": { "type": "string", "title": "API token", "minLength": 4 }
            },
            "required": ["email", "confirm", "regions"]
        });
        let schema = ElicitationForm {
            title: Some("Configure deploy".to_owned()),
            description: Some("Deployment settings".to_owned()),
            fields: vec![
                ElicitationField {
                    id: "field-0".to_owned(),
                    key: "email".to_owned(),
                    label: "Email".to_owned(),
                    description: None,
                    required: true,
                    secret: false,
                    kind: ElicitationFieldKind::String {
                        min_length: 0,
                        max_length: 4096,
                        format: Some(StringFormat::Email),
                        options: None,
                        default: None,
                    },
                },
                ElicitationField {
                    id: "field-1".to_owned(),
                    key: "count".to_owned(),
                    label: "Count".to_owned(),
                    description: None,
                    required: false,
                    secret: false,
                    kind: ElicitationFieldKind::Integer {
                        minimum: 1,
                        maximum: 10,
                        default: Some(3),
                    },
                },
                ElicitationField {
                    id: "field-2".to_owned(),
                    key: "ratio".to_owned(),
                    label: "Ratio".to_owned(),
                    description: None,
                    required: false,
                    secret: false,
                    kind: ElicitationFieldKind::Number {
                        minimum: 0.0,
                        maximum: 1.0,
                        default: None,
                    },
                },
                ElicitationField {
                    id: "field-3".to_owned(),
                    key: "confirm".to_owned(),
                    label: "Confirm".to_owned(),
                    description: None,
                    required: true,
                    secret: false,
                    kind: ElicitationFieldKind::Boolean {
                        default: Some(false),
                    },
                },
                ElicitationField {
                    id: "field-4".to_owned(),
                    key: "env".to_owned(),
                    label: "Env".to_owned(),
                    description: None,
                    required: false,
                    secret: false,
                    kind: ElicitationFieldKind::String {
                        min_length: 0,
                        max_length: 4096,
                        format: None,
                        options: Some(vec![
                            open_pencil_acp::ElicitationOption {
                                value: "dev".to_owned(),
                                title: "dev".to_owned(),
                                description: None,
                            },
                            open_pencil_acp::ElicitationOption {
                                value: "prod".to_owned(),
                                title: "prod".to_owned(),
                                description: None,
                            },
                        ]),
                        default: Some("dev".to_owned()),
                    },
                },
                ElicitationField {
                    id: "field-5".to_owned(),
                    key: "regions".to_owned(),
                    label: "Regions".to_owned(),
                    description: None,
                    required: true,
                    secret: false,
                    kind: ElicitationFieldKind::MultiSelect {
                        options: vec![
                            open_pencil_acp::ElicitationOption {
                                value: "eu".to_owned(),
                                title: "eu".to_owned(),
                                description: None,
                            },
                            open_pencil_acp::ElicitationOption {
                                value: "us".to_owned(),
                                title: "us".to_owned(),
                                description: None,
                            },
                        ],
                        min_items: 1,
                        max_items: 2,
                        default: None,
                    },
                },
                ElicitationField {
                    id: "field-6".to_owned(),
                    key: "token".to_owned(),
                    label: "API token".to_owned(),
                    description: None,
                    required: false,
                    secret: true,
                    kind: ElicitationFieldKind::String {
                        min_length: 4,
                        max_length: 4096,
                        format: None,
                        options: None,
                        default: None,
                    },
                },
            ],
        };
        let _ = schema_json;
        QuestionRequest {
            id: QuestionId::new(2),
            turn: 0,
            question: Question::Elicitation {
                request_id: JsonRpcId::Number(8),
                session_id: "s1".to_owned(),
                tool_call_id: None,
                message: "Fill in deploy settings".to_owned(),
                schema,
                schema_hash: String::new(),
            },
        }
    }

    #[test]
    fn permission_question_view_and_answer() {
        let mut queue = QuestionQueue::new();
        queue.push(permission_request());
        let view = queue.view().unwrap();
        assert_eq!(view.kind, QuestionKind::Permission);
        assert_eq!(view.options.len(), 3);
        assert_eq!(view.options[1].kind, "allow_always");
        assert!(view.options[2].reject);
        assert!(view.title.contains("Run shell command"));

        let err = queue
            .build_answer(PendingAnswer::Permission("bogus".to_owned()))
            .unwrap_err();
        assert!(err.contains("no longer offered"));
        assert_eq!(queue.len(), 1);

        let (id, response) = queue
            .build_answer(PendingAnswer::Permission("allow-once".to_owned()))
            .unwrap();
        assert_eq!(id, QuestionId::new(1));
        assert_eq!(
            response,
            QuestionResponse::Permission {
                option_id: "allow-once".to_owned()
            }
        );
        assert_eq!(queue.pop_current(), Some(QuestionId::new(1)));
        assert!(queue.view().is_none());
    }

    #[test]
    fn elicitation_validates_and_builds_typed_content() {
        let mut queue = QuestionQueue::new();
        queue.push(elicitation_request());
        let view = queue.view().unwrap();
        assert_eq!(view.kind, QuestionKind::Elicitation);
        assert!(
            view.fields
                .iter()
                .any(|field| field.secret && field.label == "API token" && field.kind == 1)
        );
        assert!(
            view.fields
                .iter()
                .any(|field| field.kind == 5 && field.value == "3")
        );
        assert!(
            view.field_options
                .iter()
                .any(|option| option.field_key == "env" && option.selected)
        );

        // Missing required email and regions fails validation, keeps the question open.
        let err = queue.build_answer(PendingAnswer::Accept).unwrap_err();
        assert!(err.contains("Email"));
        assert_eq!(queue.len(), 1);
        assert!(queue.view().unwrap().error.contains("Email"));

        queue.set_field_text("email", "dev@example.com");
        queue.set_field_text("ratio", "0.5");
        queue.set_field_text("token", "s3cret");
        queue.choose_field_option("regions", "eu");
        queue.set_field_bool("confirm", true);

        let (_, response) = queue.build_answer(PendingAnswer::Accept).unwrap();
        let QuestionResponse::Accept { content } = response else {
            panic!("expected accept");
        };
        assert_eq!(
            content.get("email"),
            Some(&ElicitationValue::String("dev@example.com".to_owned()))
        );
        assert_eq!(content.get("count"), Some(&ElicitationValue::Integer(3)));
        assert_eq!(content.get("ratio"), Some(&ElicitationValue::Number(0.5)));
        assert_eq!(
            content.get("confirm"),
            Some(&ElicitationValue::Boolean(true))
        );
        assert_eq!(
            content.get("env"),
            Some(&ElicitationValue::String("dev".to_owned()))
        );
        assert_eq!(
            content.get("regions"),
            Some(&ElicitationValue::StringArray(vec!["eu".to_owned()]))
        );
        assert_eq!(
            content.get("token"),
            Some(&ElicitationValue::String("s3cret".to_owned()))
        );

        let mut decline = QuestionQueue::new();
        decline.push(elicitation_request());
        let (_, response) = decline.build_answer(PendingAnswer::Decline).unwrap();
        assert_eq!(response, QuestionResponse::Decline);
        let (_, response) = decline.build_answer(PendingAnswer::Cancel).unwrap();
        assert_eq!(response, QuestionResponse::Cancel);
    }

    #[test]
    fn queue_keeps_fifo_order_and_removes_resolved_questions() {
        let mut queue = QuestionQueue::new();
        let mut second = permission_request();
        second.id = QuestionId::new(2);
        queue.push(permission_request());
        queue.push(second);
        assert_eq!(queue.len(), 2);
        assert_eq!(queue.view().unwrap().id, 1);
        assert_eq!(queue.view().unwrap().queued, 2);
        assert!(queue.remove(QuestionId::new(2)));
        assert_eq!(queue.len(), 1);
        assert_eq!(queue.view().unwrap().id, 1);
        // Duplicate ids are ignored.
        queue.push(permission_request());
        assert_eq!(queue.len(), 1);
    }

    #[test]
    fn mode_and_file_consent_accept_with_empty_content() {
        let mut queue = QuestionQueue::new();
        queue.push(QuestionRequest {
            id: QuestionId::new(9),
            turn: 1,
            question: Question::ModeChange {
                session_id: "s1".to_owned(),
                current_mode: Some("build".to_owned()),
                requested_mode: "yolo".to_owned(),
                reason: Some("Faster edits".to_owned()),
            },
        });
        let view = queue.view().unwrap();
        assert_eq!(view.kind, QuestionKind::ModeChange);
        assert!(view.detail.contains("yolo"));
        let (_, response) = queue.build_answer(PendingAnswer::Accept).unwrap();
        assert_eq!(
            response,
            QuestionResponse::Accept {
                content: ElicitationContent::new()
            }
        );

        let mut files = QuestionQueue::new();
        files.push(QuestionRequest {
            id: QuestionId::new(10),
            turn: 1,
            question: Question::FileConsent {
                session_id: "s1".to_owned(),
                tool_call_id: Some("t1".to_owned()),
                path: "/tmp/example.fig".to_owned(),
                write: true,
                reason: None,
            },
        });
        let view = files.view().unwrap();
        assert_eq!(view.kind, QuestionKind::FileConsent);
        assert!(view.message.contains("write"));
        let (_, response) = files.build_answer(PendingAnswer::Decline).unwrap();
        assert_eq!(response, QuestionResponse::Decline);
    }
}
