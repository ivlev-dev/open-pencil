//! Wire encoding and parsing helpers for the ACP actor.

use super::*;

pub(super) fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

pub(super) fn mode_state(info: &SessionInfo) -> Option<ModeState> {
    if let Some(option) = info
        .config_options
        .iter()
        .find(|option| option.category.as_deref() == Some("mode"))
        && let SessionConfigOptionKind::Select {
            current_value,
            values,
        } = &option.kind
    {
        return Some(ModeState {
            config_id: Some(option.id.clone()),
            current: current_value.clone(),
            available: values.iter().map(|value| value.value.clone()).collect(),
        });
    }
    info.modes.as_ref().map(|modes| ModeState {
        config_id: None,
        current: modes.current_mode_id.clone(),
        available: modes
            .available_modes
            .iter()
            .map(|mode| mode.id.clone())
            .collect(),
    })
}

pub(super) fn safe_target(available: &[String]) -> Option<&'static str> {
    ["build", "plan"]
        .into_iter()
        .find(|candidate| available.iter().any(|mode| mode == candidate))
}

pub(super) fn parse_initialize_response(value: &Value) -> Result<InitializeInfo, AcpError> {
    let object = value
        .as_object()
        .ok_or_else(|| AcpError::Protocol("initialize response must be an object".to_owned()))?;
    let protocol = object
        .get("protocolVersion")
        .and_then(Value::as_u64)
        .ok_or_else(|| AcpError::Protocol("initialize protocolVersion is missing".to_owned()))?;
    let protocol_version = u16::try_from(protocol)
        .map_err(|_| AcpError::Protocol("protocolVersion is out of range".to_owned()))?;
    if protocol_version != 1 {
        return Err(AcpError::Protocol(format!(
            "unsupported ACP protocol version {protocol_version}"
        )));
    }
    let agent_info = object.get("agentInfo").and_then(Value::as_object);
    let agent_name = agent_info
        .and_then(|info| info.get("name"))
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .map_or_else(|| "opencode".to_owned(), |name| clip_chars(name, 128));
    let agent_version = agent_info
        .and_then(|info| info.get("version"))
        .and_then(Value::as_str)
        .map(|version| clip_chars(version, 128));
    if agent_name.eq_ignore_ascii_case("opencode") {
        let Some(version) = agent_version.as_deref() else {
            return Err(AcpError::Protocol(
                "OpenCode version is required (2 or newer)".to_owned(),
            ));
        };
        let major = version
            .trim()
            .trim_start_matches('v')
            .split('.')
            .next()
            .and_then(|part| part.parse::<u32>().ok());
        if major.is_none_or(|major| major < 2) {
            return Err(AcpError::Protocol(format!(
                "OpenCode 2 or newer is required, agent reported {version}"
            )));
        }
    }
    let capabilities = object.get("agentCapabilities").and_then(Value::as_object);
    let load_session = capabilities
        .and_then(|caps| caps.get("loadSession"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let resume_session = capabilities
        .and_then(|caps| caps.get("sessionCapabilities"))
        .and_then(Value::as_object)
        .and_then(|session| session.get("resume"))
        .is_some_and(|value| !value.is_null());
    let prompt = capabilities
        .and_then(|caps| caps.get("promptCapabilities"))
        .and_then(Value::as_object);
    let image_prompts = prompt
        .and_then(|value| value.get("image"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let audio_prompts = prompt
        .and_then(|value| value.get("audio"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let embedded_context = prompt
        .and_then(|value| value.get("embeddedContext"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Ok(InitializeInfo {
        protocol_version,
        agent_name,
        agent_version,
        load_session,
        resume_session,
        image_prompts,
        audio_prompts,
        embedded_context,
    })
}

pub(super) fn parse_prompt_response(value: &Value) -> Result<PromptOutcome, AcpError> {
    let object = value
        .as_object()
        .ok_or_else(|| AcpError::Protocol("prompt response must be an object".to_owned()))?;
    let stop_reason = object
        .get("stopReason")
        .and_then(Value::as_str)
        .filter(|reason| !reason.is_empty() && reason.len() <= 64)
        .ok_or_else(|| AcpError::Protocol("prompt stopReason is missing".to_owned()))?;
    Ok(PromptOutcome {
        stop_reason: stop_reason.to_owned(),
    })
}

pub(super) fn parse_permission_options(
    value: Option<&Value>,
) -> Result<Vec<PermissionOption>, AcpError> {
    let options = value
        .and_then(Value::as_array)
        .ok_or_else(|| AcpError::InvalidParams("options must be an array".to_owned()))?;
    if options.is_empty() || options.len() > MAX_PERMISSION_OPTIONS {
        return Err(AcpError::InvalidParams(
            "permission option count is invalid".to_owned(),
        ));
    }
    let mut parsed = Vec::with_capacity(options.len());
    let mut seen = std::collections::BTreeSet::new();
    for option in options {
        let option = option
            .as_object()
            .ok_or_else(|| AcpError::InvalidParams("option must be an object".to_owned()))?;
        let option_id = option
            .get("optionId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 128 && !has_disallowed_controls(id, false))
            .ok_or_else(|| AcpError::InvalidParams("invalid optionId".to_owned()))?;
        let name = option
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| {
                !name.is_empty()
                    && name.len() <= 2048
                    && name.chars().count() <= 512
                    && !has_disallowed_controls(name, false)
            })
            .ok_or_else(|| AcpError::InvalidParams("invalid option name".to_owned()))?;
        let kind_text = option
            .get("kind")
            .and_then(Value::as_str)
            .filter(|kind| {
                !kind.is_empty() && kind.len() <= 64 && !has_disallowed_controls(kind, false)
            })
            .ok_or_else(|| AcpError::InvalidParams("invalid option kind".to_owned()))?;
        let kind = PermissionOptionKind::parse(kind_text);
        if !seen.insert(option_id.to_owned()) {
            return Err(AcpError::InvalidParams(
                "duplicate permission optionId".to_owned(),
            ));
        }
        parsed.push(PermissionOption {
            option_id: option_id.to_owned(),
            name: name.to_owned(),
            kind,
        });
    }
    Ok(parsed)
}

pub(super) fn reject_option(options: &[PermissionOption]) -> Option<&PermissionOption> {
    options
        .iter()
        .find(|option| matches!(option.kind, PermissionOptionKind::RejectOnce))
        .or_else(|| {
            options
                .iter()
                .find(|option| matches!(option.kind, PermissionOptionKind::RejectAlways))
        })
        .or_else(|| options.iter().find(|option| option.kind.is_reject()))
}

pub(super) fn build_question_wire(
    pending: &PendingQuestion,
    response: &QuestionResponse,
) -> Result<Value, AcpError> {
    match (&pending.kind, response) {
        (PendingQuestionKind::Elicitation { .. }, QuestionResponse::Accept { content }) => {
            elicitation_accept_wire(content)
        }
        (PendingQuestionKind::Elicitation { .. }, QuestionResponse::Decline) => {
            elicitation_simple_wire(ElicitationAction::Decline)
        }
        (PendingQuestionKind::Elicitation { .. }, QuestionResponse::Cancel)
        | (PendingQuestionKind::Permission { .. }, QuestionResponse::Cancel) => {
            match &pending.kind {
                PendingQuestionKind::Elicitation { .. } => {
                    elicitation_simple_wire(ElicitationAction::Cancel)
                }
                PendingQuestionKind::Permission { .. } => permission_cancelled_wire(),
            }
        }
        (
            PendingQuestionKind::Permission { options },
            QuestionResponse::Permission { option_id },
        ) => {
            if !options.iter().any(|option| option.option_id == *option_id) {
                return Err(AcpError::InvalidQuestionResponse(
                    "optionId was not offered".to_owned(),
                ));
            }
            permission_selected_wire(option_id)
        }
        (PendingQuestionKind::Permission { options }, QuestionResponse::Decline) => {
            match reject_option(options) {
                Some(option) => permission_selected_wire(&option.option_id),
                None => permission_cancelled_wire(),
            }
        }
        (PendingQuestionKind::Elicitation { .. }, QuestionResponse::Permission { .. })
        | (PendingQuestionKind::Permission { .. }, QuestionResponse::Accept { .. }) => Err(
            AcpError::InvalidQuestionResponse("response does not answer this question".to_owned()),
        ),
    }
}

pub(super) fn question_outcome(
    pending: &PendingQuestion,
    response: &QuestionResponse,
) -> (QuestionOutcome, String) {
    match (&pending.kind, response) {
        (PendingQuestionKind::Elicitation { .. }, QuestionResponse::Accept { .. }) => {
            (QuestionOutcome::Accepted, "accept".to_owned())
        }
        (PendingQuestionKind::Elicitation { .. }, QuestionResponse::Decline) => {
            (QuestionOutcome::Declined, "decline".to_owned())
        }
        (PendingQuestionKind::Elicitation { .. }, QuestionResponse::Cancel)
        | (PendingQuestionKind::Permission { .. }, QuestionResponse::Cancel) => {
            (QuestionOutcome::Cancelled, "cancel".to_owned())
        }
        (
            PendingQuestionKind::Permission { options },
            QuestionResponse::Permission { option_id },
        ) => {
            let kind = options
                .iter()
                .find(|option| option.option_id == *option_id)
                .map_or_else(
                    || PermissionOptionKind::Other("unknown".to_owned()),
                    |option| option.kind.clone(),
                );
            let outcome = if kind.is_reject() {
                QuestionOutcome::Declined
            } else {
                QuestionOutcome::Accepted
            };
            (outcome, kind.as_str().to_owned())
        }
        (PendingQuestionKind::Permission { .. }, QuestionResponse::Decline) => {
            (QuestionOutcome::Declined, "decline".to_owned())
        }
        _ => (QuestionOutcome::Cancelled, "invalid".to_owned()),
    }
}

pub(super) fn elicitation_accept_wire(content: &ElicitationContent) -> Result<Value, AcpError> {
    let mut map = BTreeMap::new();
    for (key, value) in content {
        let converted = match value {
            ElicitationValue::String(value) => ElicitationContentValue::String(value.clone()),
            ElicitationValue::Integer(value) => ElicitationContentValue::Integer(*value),
            ElicitationValue::Number(value) => ElicitationContentValue::Number(*value),
            ElicitationValue::Boolean(value) => ElicitationContentValue::Boolean(*value),
            ElicitationValue::StringArray(values) => {
                ElicitationContentValue::StringArray(values.clone())
            }
        };
        map.insert(key.clone(), converted);
    }
    let action = ElicitationAction::Accept(ElicitationAcceptAction::new().content(Some(map)));
    let response = CreateElicitationResponse::new(action);
    serde_json::to_value(&response).map_err(|error| {
        AcpError::Protocol(format!("could not encode elicitation response: {error}"))
    })
}

pub(super) fn elicitation_simple_wire(action: ElicitationAction) -> Result<Value, AcpError> {
    let response = CreateElicitationResponse::new(action);
    serde_json::to_value(&response).map_err(|error| {
        AcpError::Protocol(format!("could not encode elicitation response: {error}"))
    })
}

pub(super) fn permission_selected_wire(option_id: &str) -> Result<Value, AcpError> {
    let outcome =
        RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(option_id.to_owned()));
    let response = RequestPermissionResponse::new(outcome);
    serde_json::to_value(&response).map_err(|error| {
        AcpError::Protocol(format!("could not encode permission response: {error}"))
    })
}

pub(super) fn permission_cancelled_wire() -> Result<Value, AcpError> {
    let response = RequestPermissionResponse::new(RequestPermissionOutcome::Cancelled);
    serde_json::to_value(&response).map_err(|error| {
        AcpError::Protocol(format!("could not encode permission response: {error}"))
    })
}
