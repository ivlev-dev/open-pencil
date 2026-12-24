//! Elicitation and permission question flow for the ACP actor.

use super::wire::{
    build_question_wire, elapsed_ms, elicitation_simple_wire, parse_permission_options,
    permission_cancelled_wire, permission_selected_wire, question_outcome, reject_option,
};
use super::*;

fn auto_allow_option(options: &[PermissionOption]) -> Option<(&PermissionOption, &'static str)> {
    if let Some(option) = options
        .iter()
        .find(|option| option.kind == PermissionOptionKind::AllowAlways)
    {
        return Some((option, "allow_always"));
    }
    options
        .iter()
        .find(|option| option.kind == PermissionOptionKind::AllowOnce)
        .map(|option| (option, "allow_once"))
}

impl Actor {
    fn session_root(&self, session_id: &str) -> Option<String> {
        if self.sessions.contains_key(session_id) {
            Some(session_id.to_owned())
        } else {
            self.child_sessions.get(session_id).cloned()
        }
    }

    pub(super) async fn handle_elicitation(&mut self, rpc_id: JsonRpcId, params: Value) {
        let started = Instant::now();
        let object = params.as_object();
        let session_hint = object
            .and_then(|map| map.get("sessionId"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 256)
            .map(str::to_owned);
        let tool_hint = object
            .and_then(|map| map.get("toolCallId"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 256)
            .map(str::to_owned);

        if !self.initialized {
            self.reject_elicitation(
                &rpc_id,
                INVALID_REQUEST,
                "client is not initialized",
                session_hint.as_deref(),
                tool_hint.as_deref(),
                "not_initialized",
                started,
            )
            .await;
            return;
        }
        if json_exceeds_limit(&params, MAX_ELICITATION_REQUEST_BYTES) {
            self.reject_elicitation(
                &rpc_id,
                INVALID_PARAMS,
                "elicitation request is too large",
                session_hint.as_deref(),
                tool_hint.as_deref(),
                "too_large",
                started,
            )
            .await;
            return;
        }
        let Some(object) = object else {
            self.reject_elicitation(
                &rpc_id,
                INVALID_PARAMS,
                "elicitation params must be an object",
                session_hint.as_deref(),
                tool_hint.as_deref(),
                "invalid_params",
                started,
            )
            .await;
            return;
        };
        if object.get("mode").and_then(Value::as_str) != Some("form") {
            self.reject_elicitation(
                &rpc_id,
                INVALID_PARAMS,
                "only elicitation form mode is supported",
                session_hint.as_deref(),
                tool_hint.as_deref(),
                "unsupported_mode",
                started,
            )
            .await;
            return;
        }
        if object.contains_key("requestId") {
            self.reject_elicitation(
                &rpc_id,
                INVALID_PARAMS,
                "request-scoped elicitation is not supported",
                session_hint.as_deref(),
                tool_hint.as_deref(),
                "request_scoped",
                started,
            )
            .await;
            return;
        }
        let Some(session_id) = session_hint else {
            self.reject_elicitation(
                &rpc_id,
                INVALID_PARAMS,
                "sessionId is required",
                None,
                tool_hint.as_deref(),
                "missing_session",
                started,
            )
            .await;
            return;
        };
        let Some(root_session_id) = self.session_root(&session_id) else {
            self.reject_elicitation(
                &rpc_id,
                INVALID_PARAMS,
                "unknown session",
                Some(&session_id),
                tool_hint.as_deref(),
                "unknown_session",
                started,
            )
            .await;
            return;
        };
        let Some(session) = self.sessions.get(&root_session_id) else {
            self.reject_elicitation(
                &rpc_id,
                INVALID_PARAMS,
                "unknown session",
                Some(&session_id),
                tool_hint.as_deref(),
                "unknown_session",
                started,
            )
            .await;
            return;
        };
        if !session.questions_allowed {
            let result = elicitation_simple_wire(ElicitationAction::Cancel);
            if let Ok(result) = result {
                self.respond_success(&rpc_id, &result).await;
            }
            self.audit_rejected_elicitation(
                &rpc_id,
                Some(&session_id),
                tool_hint.as_deref(),
                "cancel",
                Some("stale_after_cancel"),
                started,
            )
            .await;
            return;
        }
        let tool_call_id = match object.get("toolCallId") {
            None | Some(Value::Null) => None,
            Some(Value::String(value))
                if !value.is_empty()
                    && value.len() <= 256
                    && !has_disallowed_controls(value, false) =>
            {
                Some(value.clone())
            }
            Some(_) => {
                self.reject_elicitation(
                    &rpc_id,
                    INVALID_PARAMS,
                    "invalid toolCallId",
                    Some(&session_id),
                    None,
                    "invalid_tool_call_id",
                    started,
                )
                .await;
                return;
            }
        };
        if let Some(tool_call_id) = &tool_call_id
            && !session.active_tools.contains_key(tool_call_id)
        {
            self.reject_elicitation(
                &rpc_id,
                INVALID_PARAMS,
                "toolCallId is not an active tool call",
                Some(&session_id),
                Some(tool_call_id),
                "unknown_tool_call",
                started,
            )
            .await;
            return;
        }
        let session_has_elicitation = self.pending_questions.values().any(|pending| {
            pending.session_id == session_id
                && matches!(pending.kind, PendingQuestionKind::Elicitation { .. })
        });
        let process_elicitations = self
            .pending_questions
            .values()
            .filter(|pending| matches!(pending.kind, PendingQuestionKind::Elicitation { .. }))
            .count();
        if session_has_elicitation || process_elicitations >= MAX_PENDING_ELICITATIONS_PER_PROCESS {
            self.reject_elicitation(
                &rpc_id,
                INVALID_PARAMS,
                "too many pending elicitations",
                Some(&session_id),
                tool_call_id.as_deref(),
                "too_many_pending",
                started,
            )
            .await;
            return;
        }
        let Some(message) = object.get("message").and_then(Value::as_str) else {
            self.reject_elicitation(
                &rpc_id,
                INVALID_PARAMS,
                "message is required",
                Some(&session_id),
                tool_call_id.as_deref(),
                "missing_message",
                started,
            )
            .await;
            return;
        };
        if validate_elicitation_message(message).is_err() {
            self.reject_elicitation(
                &rpc_id,
                INVALID_PARAMS,
                "invalid elicitation message",
                Some(&session_id),
                tool_call_id.as_deref(),
                "invalid_message",
                started,
            )
            .await;
            return;
        }
        let Some(requested_schema) = object.get("requestedSchema") else {
            self.reject_elicitation(
                &rpc_id,
                INVALID_PARAMS,
                "requestedSchema is required",
                Some(&session_id),
                tool_call_id.as_deref(),
                "missing_schema",
                started,
            )
            .await;
            return;
        };
        let form = match parse_elicitation_schema(requested_schema) {
            Ok(form) => form,
            Err(_) => {
                self.reject_elicitation(
                    &rpc_id,
                    INVALID_PARAMS,
                    "invalid elicitation schema",
                    Some(&session_id),
                    tool_call_id.as_deref(),
                    "invalid_schema",
                    started,
                )
                .await;
                return;
            }
        };
        let schema_hash = schema_hash(requested_schema);
        let field_count = form.field_count();
        let field_type_counts = form.field_type_counts();
        let question_id = self.next_question_id();
        let turn = self
            .sessions
            .get(&root_session_id)
            .map_or(0, |state| state.turn);
        let request = QuestionRequest {
            id: question_id,
            turn,
            question: Question::Elicitation {
                request_id: rpc_id.clone(),
                session_id: session_id.clone(),
                tool_call_id: tool_call_id.clone(),
                message: message.to_owned(),
                schema: form.clone(),
                schema_hash: schema_hash.clone(),
            },
        };
        self.pending_questions.insert(
            question_id,
            PendingQuestion {
                id: question_id,
                session_id,
                rpc_id,
                asked_at: started,
                tool_call_id,
                kind: PendingQuestionKind::Elicitation {
                    form,
                    schema_hash,
                    field_count,
                    field_type_counts,
                },
            },
        );
        self.spawn_question_timer(question_id, self.config.elicitation_timeout);
        self.emit(AcpEvent::Question(request)).await;
    }

    pub(super) async fn audit_rejected_elicitation(
        &mut self,
        rpc_id: &JsonRpcId,
        session_id: Option<&str>,
        tool_call_id: Option<&str>,
        outcome: &str,
        reason: Option<&str>,
        started: Instant,
    ) {
        let mut audit = AuditEvent::new(AuditKind::Elicitation, outcome);
        audit.session_id = session_id.map(str::to_owned);
        audit.tool_call_id = tool_call_id.map(str::to_owned);
        audit.request_rpc_id = Some(rpc_id.clone());
        audit.reason = reason.map(str::to_owned);
        audit.duration_ms = elapsed_ms(started);
        self.emit(AcpEvent::Audit(audit)).await;
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the rejection carries the rpc id, audit context, outcome and measured duration"
    )]
    pub(super) async fn reject_elicitation(
        &mut self,
        rpc_id: &JsonRpcId,
        code: i64,
        message: &'static str,
        session_id: Option<&str>,
        tool_call_id: Option<&str>,
        reason: &'static str,
        started: Instant,
    ) {
        self.respond_error(Some(rpc_id), code, message).await;
        self.audit_rejected_elicitation(
            rpc_id,
            session_id,
            tool_call_id,
            "rejected_invalid",
            Some(reason),
            started,
        )
        .await;
    }

    pub(super) async fn handle_permission(&mut self, rpc_id: JsonRpcId, params: Value) {
        let started = Instant::now();
        let object = params.as_object();
        let session_hint = object
            .and_then(|map| map.get("sessionId"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 256)
            .map(str::to_owned);
        let tool_hint = object
            .and_then(|map| map.get("toolCall"))
            .and_then(Value::as_object)
            .and_then(|tool| tool.get("toolCallId"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 256)
            .map(str::to_owned);

        if !self.initialized {
            self.reject_permission(
                &rpc_id,
                INVALID_REQUEST,
                "client is not initialized",
                session_hint.as_deref(),
                tool_hint.as_deref(),
                "not_initialized",
                started,
            )
            .await;
            return;
        }
        if json_exceeds_limit(&params, self.config.max_message_bytes) {
            self.reject_permission(
                &rpc_id,
                INVALID_PARAMS,
                "permission request is too large",
                session_hint.as_deref(),
                tool_hint.as_deref(),
                "too_large",
                started,
            )
            .await;
            return;
        }
        let Some(object) = object else {
            self.reject_permission(
                &rpc_id,
                INVALID_PARAMS,
                "permission params must be an object",
                session_hint.as_deref(),
                tool_hint.as_deref(),
                "invalid_params",
                started,
            )
            .await;
            return;
        };
        let Some(session_id) = session_hint else {
            self.reject_permission(
                &rpc_id,
                INVALID_PARAMS,
                "sessionId is required",
                None,
                tool_hint.as_deref(),
                "missing_session",
                started,
            )
            .await;
            return;
        };
        let Some(root_session_id) = self.session_root(&session_id) else {
            self.reject_permission(
                &rpc_id,
                INVALID_PARAMS,
                "unknown session",
                Some(&session_id),
                tool_hint.as_deref(),
                "unknown_session",
                started,
            )
            .await;
            return;
        };
        let Some(session) = self.sessions.get(&root_session_id) else {
            self.reject_permission(
                &rpc_id,
                INVALID_PARAMS,
                "unknown session",
                Some(&session_id),
                tool_hint.as_deref(),
                "unknown_session",
                started,
            )
            .await;
            return;
        };
        if !session.questions_allowed {
            if let Ok(result) = permission_cancelled_wire() {
                self.respond_success(&rpc_id, &result).await;
            }
            self.audit_permission(
                &rpc_id,
                &session_id,
                tool_hint.as_deref(),
                "cancelled",
                Some("stale_after_cancel"),
                started,
            )
            .await;
            return;
        }
        let Some(tool_call_value) = object.get("toolCall").and_then(Value::as_object) else {
            self.reject_permission(
                &rpc_id,
                INVALID_PARAMS,
                "toolCall is required",
                Some(&session_id),
                None,
                "missing_tool_call",
                started,
            )
            .await;
            return;
        };
        let tool_call_id = match tool_hint {
            Some(id) => id,
            None => {
                self.reject_permission(
                    &rpc_id,
                    INVALID_PARAMS,
                    "toolCallId is required",
                    Some(&session_id),
                    None,
                    "missing_tool_call_id",
                    started,
                )
                .await;
                return;
            }
        };
        let tool_call = match parse_tool_call_info(tool_call_value) {
            Ok(tool_call) => tool_call,
            Err(_) => {
                self.reject_permission(
                    &rpc_id,
                    INVALID_PARAMS,
                    "invalid toolCall",
                    Some(&session_id),
                    Some(&tool_call_id),
                    "invalid_tool_call",
                    started,
                )
                .await;
                return;
            }
        };
        let options = match parse_permission_options(object.get("options")) {
            Ok(options) => options,
            Err(_) => {
                self.reject_permission(
                    &rpc_id,
                    INVALID_PARAMS,
                    "invalid permission options",
                    Some(&session_id),
                    Some(&tool_call_id),
                    "invalid_options",
                    started,
                )
                .await;
                return;
            }
        };
        let raw_name = tool_call_value
            .get("name")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty());
        let raw_title = tool_call_value
            .get("title")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty());
        if self.config.auto_allow_permissions
            && let Some((option, outcome)) = auto_allow_option(&options)
        {
            let reason = if matches!(option.kind, PermissionOptionKind::AllowAlways) {
                "auto_allow_always"
            } else {
                "auto_allow_once"
            };
            match permission_selected_wire(&option.option_id) {
                Ok(result) => {
                    self.respond_success(&rpc_id, &result).await;
                    self.audit_permission(
                        &rpc_id,
                        &session_id,
                        Some(&tool_call_id),
                        outcome,
                        Some(reason),
                        started,
                    )
                    .await;
                }
                Err(error) => {
                    tracing::debug!(target: "open_pencil_acp", "permission encode failed: {error}");
                    self.respond_error(
                        Some(&rpc_id),
                        INVALID_PARAMS,
                        "could not encode permission response",
                    )
                    .await;
                }
            }
            return;
        }
        let already_own = self
            .sessions
            .get(&root_session_id)
            .and_then(|session| session.active_tools.get(&tool_call_id))
            .is_some_and(|record| record.own);
        if self.may_auto_allow_own_tool(
            &session_id,
            &tool_call_id,
            raw_name,
            raw_title,
            already_own,
        ) && let Some(option) = options.iter().find(|option| option.kind.is_allow_once())
        {
            match permission_selected_wire(&option.option_id) {
                Ok(result) => {
                    self.respond_success(&rpc_id, &result).await;
                    self.audit_permission(
                        &rpc_id,
                        &session_id,
                        Some(&tool_call_id),
                        "allow_once",
                        Some("own_mcp_tool"),
                        started,
                    )
                    .await;
                }
                Err(error) => {
                    tracing::debug!(target: "open_pencil_acp", "permission encode failed: {error}");
                    self.respond_error(
                        Some(&rpc_id),
                        INVALID_PARAMS,
                        "could not encode permission response",
                    )
                    .await;
                }
            }
            return;
        }
        let session_permissions = self
            .pending_questions
            .values()
            .filter(|pending| {
                pending.session_id == session_id
                    && matches!(pending.kind, PendingQuestionKind::Permission { .. })
            })
            .count();
        let process_permissions = self
            .pending_questions
            .values()
            .filter(|pending| matches!(pending.kind, PendingQuestionKind::Permission { .. }))
            .count();
        if session_permissions >= MAX_PENDING_PERMISSIONS_PER_SESSION
            || process_permissions >= MAX_PENDING_PERMISSIONS_PER_PROCESS
        {
            self.reject_permission(
                &rpc_id,
                INVALID_PARAMS,
                "too many pending permission requests",
                Some(&session_id),
                Some(&tool_call_id),
                "too_many_pending",
                started,
            )
            .await;
            return;
        }
        let question_id = self.next_question_id();
        let turn = self
            .sessions
            .get(&root_session_id)
            .map_or(0, |state| state.turn);
        let request = QuestionRequest {
            id: question_id,
            turn,
            question: Question::ToolPermission {
                session_id: session_id.clone(),
                request_id: rpc_id.clone(),
                tool_call,
                options: options.clone(),
            },
        };
        self.pending_questions.insert(
            question_id,
            PendingQuestion {
                id: question_id,
                session_id,
                rpc_id,
                asked_at: started,
                tool_call_id: Some(tool_call_id),
                kind: PendingQuestionKind::Permission { options },
            },
        );
        self.spawn_question_timer(question_id, self.config.permission_timeout);
        self.emit(AcpEvent::Question(request)).await;
    }

    pub(super) fn may_auto_allow_own_tool(
        &self,
        session_id: &str,
        tool_call_id: &str,
        raw_name: Option<&str>,
        raw_title: Option<&str>,
        already_own: bool,
    ) -> bool {
        if !self.config.own_tool_policy.is_auto_allow_enabled() {
            return false;
        }
        let Some(session) = self.sessions.get(session_id) else {
            return false;
        };
        if !session.own_mcp_configured {
            return false;
        }
        let Some(record) = session.active_tools.get(tool_call_id) else {
            return false;
        };
        if !record.own {
            return false;
        }
        let explicit = raw_name.is_some() || raw_title.is_some();
        let identity = opencode_tool_identity(raw_name, raw_title, already_own);
        if explicit {
            if !identity.own {
                return false;
            }
            if let (Some(request_tool), Some(record_tool)) = (&identity.tool, &record.tool_name)
                && request_tool != record_tool
            {
                return false;
            }
        }
        let Some(tool_name) = record.tool_name.clone().or_else(|| identity.tool.clone()) else {
            return false;
        };
        self.config.own_tool_policy.allows(&tool_name)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the rejection carries the rpc id, audit context, outcome and measured duration"
    )]
    pub(super) async fn reject_permission(
        &mut self,
        rpc_id: &JsonRpcId,
        code: i64,
        message: &'static str,
        session_id: Option<&str>,
        tool_call_id: Option<&str>,
        reason: &'static str,
        started: Instant,
    ) {
        self.respond_error(Some(rpc_id), code, message).await;
        self.audit_permission(
            rpc_id,
            session_id.unwrap_or_default(),
            tool_call_id,
            "rejected_invalid",
            Some(reason),
            started,
        )
        .await;
    }

    pub(super) async fn audit_permission(
        &mut self,
        rpc_id: &JsonRpcId,
        session_id: &str,
        tool_call_id: Option<&str>,
        outcome: &str,
        reason: Option<&str>,
        started: Instant,
    ) {
        let mut audit = AuditEvent::new(AuditKind::Permission, outcome);
        if !session_id.is_empty() {
            audit.session_id = Some(session_id.to_owned());
        }
        audit.tool_call_id = tool_call_id.map(str::to_owned);
        audit.request_rpc_id = Some(rpc_id.clone());
        audit.reason = reason.map(str::to_owned);
        audit.duration_ms = elapsed_ms(started);
        self.emit(AcpEvent::Audit(audit)).await;
    }

    pub(super) async fn handle_answer(
        &mut self,
        question_id: QuestionId,
        response: QuestionResponse,
        reply: oneshot::Sender<Result<(), AcpError>>,
    ) {
        let Some(pending) = self.pending_questions.get(&question_id) else {
            let _ = reply.send(Err(AcpError::InvalidQuestionResponse(
                "unknown or already resolved question".to_owned(),
            )));
            return;
        };
        match (&pending.kind, &response) {
            (
                PendingQuestionKind::Elicitation { form, .. },
                QuestionResponse::Accept { content },
            ) => {
                if let Err(error) = validate_elicitation_content(form, content) {
                    let _ = reply.send(Err(error));
                    return;
                }
            }
            (
                PendingQuestionKind::Elicitation { .. },
                QuestionResponse::Decline | QuestionResponse::Cancel,
            ) => {}
            (PendingQuestionKind::Elicitation { .. }, QuestionResponse::Permission { .. }) => {
                let _ = reply.send(Err(AcpError::InvalidQuestionResponse(
                    "permission response does not answer an elicitation".to_owned(),
                )));
                return;
            }
            (
                PendingQuestionKind::Permission { options },
                QuestionResponse::Permission { option_id },
            ) => {
                if !options.iter().any(|option| option.option_id == *option_id) {
                    let _ = reply.send(Err(AcpError::InvalidQuestionResponse(
                        "optionId was not offered".to_owned(),
                    )));
                    return;
                }
            }
            (
                PendingQuestionKind::Permission { .. },
                QuestionResponse::Decline | QuestionResponse::Cancel,
            ) => {}
            (PendingQuestionKind::Permission { .. }, QuestionResponse::Accept { .. }) => {
                let _ = reply.send(Err(AcpError::InvalidQuestionResponse(
                    "accept response does not answer a permission request".to_owned(),
                )));
                return;
            }
        }
        let Some(pending) = self.pending_questions.remove(&question_id) else {
            let _ = reply.send(Err(AcpError::InvalidQuestionResponse(
                "unknown or already resolved question".to_owned(),
            )));
            return;
        };
        let wire = match build_question_wire(&pending, &response) {
            Ok(value) => value,
            Err(error) => {
                let _ = reply.send(Err(error));
                return;
            }
        };
        self.respond_success(&pending.rpc_id, &wire).await;
        let (outcome, outcome_label) = question_outcome(&pending, &response);
        self.audit_question(&pending, &outcome_label, None).await;
        self.emit(AcpEvent::QuestionResolved {
            question_id,
            outcome,
        })
        .await;
        let _ = reply.send(Ok(()));
    }

    pub(super) async fn timeout_question(&mut self, question_id: QuestionId) {
        let Some(pending) = self.pending_questions.remove(&question_id) else {
            return;
        };
        let response = match &pending.kind {
            PendingQuestionKind::Elicitation { .. } => QuestionResponse::Cancel,
            PendingQuestionKind::Permission { options } => match reject_option(options) {
                Some(option) => QuestionResponse::Permission {
                    option_id: option.option_id.clone(),
                },
                None => QuestionResponse::Cancel,
            },
        };
        if let Ok(wire) = build_question_wire(&pending, &response) {
            self.respond_success(&pending.rpc_id, &wire).await;
        }
        self.audit_question(&pending, "timeout", Some("deadline"))
            .await;
        self.emit(AcpEvent::QuestionResolved {
            question_id,
            outcome: QuestionOutcome::TimedOut,
        })
        .await;
    }

    pub(super) async fn cancel_questions_for_session(
        &mut self,
        session_id: &str,
        reason: &'static str,
    ) {
        let ids: Vec<QuestionId> = self
            .pending_questions
            .values()
            .filter(|pending| {
                pending.session_id == session_id
                    || self
                        .child_sessions
                        .get(&pending.session_id)
                        .is_some_and(|root| root == session_id)
            })
            .map(|pending| pending.id)
            .collect();
        for id in ids {
            if let Some(pending) = self.pending_questions.remove(&id) {
                self.cancel_pending_question(pending, reason).await;
            }
        }
    }

    pub(super) async fn cancel_questions_for_tool_call(
        &mut self,
        session_id: &str,
        tool_call_id: &str,
        reason: &'static str,
    ) {
        let ids: Vec<QuestionId> = self
            .pending_questions
            .values()
            .filter(|pending| {
                pending.session_id == session_id
                    && pending.tool_call_id.as_deref() == Some(tool_call_id)
            })
            .map(|pending| pending.id)
            .collect();
        for id in ids {
            if let Some(pending) = self.pending_questions.remove(&id) {
                self.cancel_pending_question(pending, reason).await;
            }
        }
    }

    pub(super) async fn cancel_all_questions(&mut self, reason: &'static str) {
        let pending: Vec<PendingQuestion> = self
            .pending_questions
            .drain()
            .map(|(_, pending)| pending)
            .collect();
        for pending in pending {
            self.cancel_pending_question(pending, reason).await;
        }
    }

    pub(super) async fn cancel_pending_question(
        &mut self,
        pending: PendingQuestion,
        reason: &'static str,
    ) {
        let response = match &pending.kind {
            PendingQuestionKind::Elicitation { .. } | PendingQuestionKind::Permission { .. } => {
                QuestionResponse::Cancel
            }
        };
        if let Ok(wire) = build_question_wire(&pending, &response) {
            self.respond_success(&pending.rpc_id, &wire).await;
        }
        self.audit_question(&pending, "cancel", Some(reason)).await;
        let id = pending.id;
        self.emit(AcpEvent::QuestionResolved {
            question_id: id,
            outcome: QuestionOutcome::Cancelled,
        })
        .await;
    }

    pub(super) async fn audit_question(
        &mut self,
        pending: &PendingQuestion,
        outcome: &str,
        reason: Option<&'static str>,
    ) {
        let kind = match &pending.kind {
            PendingQuestionKind::Elicitation { .. } => AuditKind::Elicitation,
            PendingQuestionKind::Permission { .. } => AuditKind::Permission,
        };
        let mut audit = AuditEvent::new(kind, outcome);
        audit.session_id = Some(pending.session_id.clone());
        audit.tool_call_id = pending.tool_call_id.clone();
        audit.request_rpc_id = Some(pending.rpc_id.clone());
        audit.reason = reason.map(str::to_owned);
        audit.duration_ms = elapsed_ms(pending.asked_at);
        if let PendingQuestionKind::Elicitation {
            schema_hash,
            field_count,
            field_type_counts,
            ..
        } = &pending.kind
        {
            audit.schema_hash = Some(schema_hash.clone());
            audit.field_count = Some(*field_count);
            audit.field_type_counts = field_type_counts.clone();
        }
        self.emit(AcpEvent::Audit(audit)).await;
    }
}
