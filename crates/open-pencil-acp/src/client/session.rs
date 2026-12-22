//! Session open, mode safety, configuration, and update handling for the ACP actor.

use super::wire::{mode_state, safe_target};
use super::*;

impl Actor {
    pub(super) async fn continue_open_session(
        &mut self,
        open: OpenSessionRequest,
        reply: oneshot::Sender<Result<SessionInfo, AcpError>>,
        response: Result<Value, AcpError>,
    ) {
        let result = match response {
            Ok(value) => value,
            Err(error) => {
                let _ = reply.send(Err(error));
                return;
            }
        };
        let session_id = match result.get("sessionId").and_then(Value::as_str) {
            Some(id) if !id.is_empty() && id.len() <= 256 => id.to_owned(),
            _ => match &open.resume_id {
                Some(id) => id.clone(),
                None => {
                    let _ = reply.send(Err(AcpError::Protocol(
                        "session response is missing sessionId".to_owned(),
                    )));
                    return;
                }
            },
        };
        let info = match parse_session_info(
            &result,
            session_id.clone(),
            open.resume_id.is_some() || open.load,
        ) {
            Ok(info) => info,
            Err(error) => {
                let _ = reply.send(Err(AcpError::Protocol(error)));
                return;
            }
        };
        if self.config.enforce_asking_mode
            && let Some(mode) = mode_state(&info)
            && classify_mode(&mode.current) != ModeKind::Asks
        {
            let Some(target) = safe_target(&mode.available) else {
                let _ = reply.send(Err(AcpError::UnsafeModeUnavailable(mode.current)));
                return;
            };
            let (method, params) = if let Some(config_id) = &mode.config_id {
                (
                    "session/set_config_option",
                    json!({
                        "sessionId": session_id,
                        "configId": config_id,
                        "value": target,
                    }),
                )
            } else {
                (
                    "session/set_mode",
                    json!({ "sessionId": session_id, "modeId": target }),
                )
            };
            let kind = OutgoingKind::ModeFix {
                open,
                session_info: info,
                target_mode: target.to_owned(),
                reply,
            };
            let timeout = Some(self.config.request_timeout);
            if let Err((error, kind)) = self.start_request(method, params, timeout, kind).await {
                self.fail_outgoing(kind, error);
            }
            return;
        }
        self.finish_open_session(open, info, reply).await;
    }

    pub(super) async fn handle_mode_fix(
        &mut self,
        open: OpenSessionRequest,
        mut session_info: SessionInfo,
        target_mode: String,
        reply: oneshot::Sender<Result<SessionInfo, AcpError>>,
        response: Result<Value, AcpError>,
    ) {
        let result = match response {
            Ok(value) => value,
            Err(error) => {
                let _ = reply.send(Err(AcpError::UnsafeModeUnavailable(format!(
                    "could not move session to an asking mode: {error}"
                ))));
                return;
            }
        };
        let mode_config = mode_state(&session_info).and_then(|mode| mode.config_id);
        if mode_config.is_some() {
            let options = result.get("configOptions").and_then(Value::as_array);
            let Some(options) = options else {
                let _ = reply.send(Err(AcpError::UnsafeModeUnavailable(
                    "mode change response did not report config options".to_owned(),
                )));
                return;
            };
            match parse_config_options(options) {
                Ok(parsed) => session_info.config_options = parsed,
                Err(error) => {
                    let _ = reply.send(Err(AcpError::UnsafeModeUnavailable(error)));
                    return;
                }
            }
        } else if let Some(modes) = &mut session_info.modes {
            modes.current_mode_id = target_mode.clone();
        }
        let still_unsafe = mode_state(&session_info).is_some_and(|mode| {
            mode.current != target_mode || classify_mode(&mode.current) != ModeKind::Asks
        });
        if still_unsafe {
            let _ = reply.send(Err(AcpError::UnsafeModeUnavailable(
                "session did not move to an asking mode".to_owned(),
            )));
            return;
        }
        self.finish_open_session(open, session_info, reply).await;
    }

    pub(super) async fn finish_open_session(
        &mut self,
        open: OpenSessionRequest,
        info: SessionInfo,
        reply: oneshot::Sender<Result<SessionInfo, AcpError>>,
    ) {
        let own_mcp_configured =
            has_validated_own_server(&open.mcp_servers, self.config.own_mcp_url.as_deref());
        let safe_mode = mode_state(&info).and_then(|mode| {
            (classify_mode(&mode.current) == ModeKind::Asks).then_some(mode.current)
        });
        self.sessions.insert(
            info.session_id.clone(),
            SessionState {
                info: info.clone(),
                turn: 0,
                active_tools: HashMap::new(),
                questions_allowed: true,
                own_mcp_configured,
                safe_mode,
            },
        );
        let _ = reply.send(Ok(info.clone()));
        self.emit(AcpEvent::SessionOpened { info }).await;
    }

    pub(super) async fn handle_set_config_response(
        &mut self,
        session_id: String,
        confirmed: bool,
        reply: oneshot::Sender<Result<Vec<SessionConfigOptionInfo>, AcpError>>,
        response: Result<Value, AcpError>,
    ) {
        let result = match response {
            Ok(value) => value,
            Err(error) => {
                let _ = reply.send(Err(error));
                return;
            }
        };
        let Some(options) = result.get("configOptions").and_then(Value::as_array) else {
            let _ = reply.send(Err(AcpError::Protocol(
                "config option response is missing configOptions".to_owned(),
            )));
            return;
        };
        let parsed = match parse_config_options(options) {
            Ok(parsed) => parsed,
            Err(error) => {
                let _ = reply.send(Err(AcpError::Protocol(error)));
                return;
            }
        };
        {
            let Some(session) = self.sessions.get_mut(&session_id) else {
                let _ = reply.send(Err(AcpError::UnknownSession(session_id)));
                return;
            };
            session.info.config_options = parsed.clone();
            if let Some(mode) = mode_state(&session.info)
                && classify_mode(&mode.current) == ModeKind::Asks
            {
                session.safe_mode = Some(mode.current);
            }
        }
        let mode = self
            .sessions
            .get(&session_id)
            .and_then(|session| mode_state(&session.info));
        if let Some(mode) = &mode
            && classify_mode(&mode.current) != ModeKind::Asks
            && !confirmed
        {
            let _ = reply.send(Err(AcpError::UnsafeModeUnavailable(mode.current.clone())));
            self.reject_unsafe_mode(&session_id, &mode.current).await;
            return;
        }
        let _ = reply.send(Ok(parsed));
    }

    pub(super) async fn handle_session_update(&mut self, params: &Value) {
        let (session_id, update) = match parse_session_notification(params) {
            Ok(parsed) => parsed,
            Err(_) => {
                self.emit_error("invalid session update".to_owned()).await;
                return;
            }
        };
        let root_id = if self.sessions.contains_key(&session_id) {
            session_id.clone()
        } else if let Some(root) = self.child_sessions.get(&session_id) {
            root.clone()
        } else {
            tracing::debug!(
                target: "open_pencil_acp",
                "ignoring update for unknown session"
            );
            return;
        };
        if root_id != session_id {
            self.emit(AcpEvent::Update { session_id, update }).await;
            return;
        }
        if let AcpUpdate::SubagentUpdate {
            session_id: child_id,
            ..
        } = &update
            && child_id != &session_id
            && self.child_sessions.len() < 128
        {
            self.child_sessions
                .insert(child_id.clone(), session_id.clone());
        }
        let raw_update = params.get("update").and_then(Value::as_object);
        match update {
            AcpUpdate::ToolCall { tool_call } => {
                let finished = self
                    .track_tool_call(&session_id, raw_update, &tool_call)
                    .await;
                self.emit(AcpEvent::Update {
                    session_id: session_id.clone(),
                    update: AcpUpdate::ToolCall { tool_call },
                })
                .await;
                if let Some(tool_call_id) = finished {
                    self.cancel_questions_for_tool_call(
                        &session_id,
                        &tool_call_id,
                        "tool_call_finished",
                    )
                    .await;
                }
            }
            AcpUpdate::ToolCallUpdate { tool_call } => {
                let finished = self
                    .track_tool_call(&session_id, raw_update, &tool_call)
                    .await;
                self.emit(AcpEvent::Update {
                    session_id: session_id.clone(),
                    update: AcpUpdate::ToolCallUpdate { tool_call },
                })
                .await;
                if let Some(tool_call_id) = finished {
                    self.cancel_questions_for_tool_call(
                        &session_id,
                        &tool_call_id,
                        "tool_call_finished",
                    )
                    .await;
                }
            }
            AcpUpdate::CurrentModeUpdate { mode_id } => {
                if classify_mode(&mode_id) != ModeKind::Asks {
                    self.reject_unsafe_mode(&session_id, &mode_id).await;
                    return;
                }
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    if let Some(modes) = &mut session.info.modes {
                        modes.current_mode_id = mode_id.clone();
                    }
                    session.safe_mode = Some(mode_id.clone());
                }
                self.emit(AcpEvent::Update {
                    session_id,
                    update: AcpUpdate::CurrentModeUpdate { mode_id },
                })
                .await;
            }
            AcpUpdate::ConfigOptionUpdate { config_options } => {
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    session.info.config_options = config_options.clone();
                }
                let mode = self
                    .sessions
                    .get(&session_id)
                    .and_then(|session| mode_state(&session.info));
                if let Some(mode) = mode {
                    if classify_mode(&mode.current) != ModeKind::Asks {
                        self.reject_unsafe_mode(&session_id, &mode.current).await;
                        return;
                    }
                    if let Some(session) = self.sessions.get_mut(&session_id) {
                        session.safe_mode = Some(mode.current);
                    }
                }
                self.emit(AcpEvent::Update {
                    session_id,
                    update: AcpUpdate::ConfigOptionUpdate { config_options },
                })
                .await;
            }
            other => {
                self.emit(AcpEvent::Update {
                    session_id,
                    update: other,
                })
                .await;
            }
        }
    }

    pub(super) async fn track_tool_call(
        &mut self,
        session_id: &str,
        raw_update: Option<&Map<String, Value>>,
        tool_call: &ToolCallInfo,
    ) -> Option<String> {
        let raw_name = raw_update
            .and_then(|update| update.get("name"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty());
        let raw_title = raw_update
            .and_then(|update| update.get("title"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty());
        let status = raw_update
            .and_then(|update| update.get("status"))
            .and_then(Value::as_str);
        let finished = matches!(status, Some("completed" | "failed"));
        let session = self.sessions.get_mut(session_id)?;
        let existing = session.active_tools.get(&tool_call.tool_call_id);
        let already_own = existing.is_some_and(|record| record.own);
        let previous_name = existing.and_then(|record| record.tool_name.clone());
        let explicit = raw_name.is_some() || raw_title.is_some();
        let identity = opencode_tool_identity(raw_name, raw_title, already_own);
        let own = if explicit { identity.own } else { already_own };
        let tool_name = identity.tool.or(previous_name);
        if finished {
            session.active_tools.remove(&tool_call.tool_call_id);
            return Some(tool_call.tool_call_id.clone());
        }
        if existing.is_some() {
            session.active_tools.insert(
                tool_call.tool_call_id.clone(),
                ToolRecord { own, tool_name },
            );
        } else if session.active_tools.len() >= MAX_ACTIVE_TOOL_CALLS {
            self.emit_error("agent reported too many active tool calls".to_owned())
                .await;
        } else {
            session.active_tools.insert(
                tool_call.tool_call_id.clone(),
                ToolRecord { own, tool_name },
            );
        }
        None
    }

    pub(super) async fn reject_unsafe_mode(&mut self, session_id: &str, mode: &str) {
        let target = {
            let Some(session) = self.sessions.get_mut(session_id) else {
                return;
            };
            session.turn = session.turn.wrapping_add(1);
            session.questions_allowed = false;
            session.safe_mode.clone()
        };
        let _ = self
            .send_notification("session/cancel", &json!({ "sessionId": session_id }))
            .await;
        self.cancel_questions_for_session(session_id, "unsafe_mode")
            .await;
        let (method, params, can_revert) = if let Some(session) = self.sessions.get(session_id) {
            if let Some(state) = mode_state(&session.info) {
                let target = target
                    .or_else(|| safe_target(&state.available).map(str::to_owned))
                    .unwrap_or_else(|| "build".to_owned());
                if let Some(config_id) = state.config_id {
                    (
                        "session/set_config_option",
                        json!({
                            "sessionId": session_id,
                            "configId": config_id,
                            "value": target,
                        }),
                        Some(target),
                    )
                } else if state.available.iter().any(|mode| mode == &target) {
                    (
                        "session/set_mode",
                        json!({ "sessionId": session_id, "modeId": target }),
                        Some(target),
                    )
                } else {
                    ("", Value::Null, None)
                }
            } else {
                ("", Value::Null, None)
            }
        } else {
            ("", Value::Null, None)
        };
        let reverted = if let Some(target) = can_revert {
            let kind = OutgoingKind::ModeRevert {
                session_id: session_id.to_owned(),
                target_mode: target,
            };
            let timeout = Some(self.config.request_timeout);
            match self.start_request(method, params, timeout, kind).await {
                Ok(_) => true,
                Err((error, kind)) => {
                    self.fail_outgoing(kind, error);
                    false
                }
            }
        } else {
            false
        };
        let mut audit = AuditEvent::new(AuditKind::Mode, "blocked");
        audit.session_id = Some(session_id.to_owned());
        audit.mode = Some(mode.to_owned());
        audit.reason = Some("agent_switched_to_unsafe_mode".to_owned());
        self.emit(AcpEvent::Audit(audit)).await;
        self.emit(AcpEvent::ModeViolation {
            session_id: session_id.to_owned(),
            mode: mode.to_owned(),
            reverted,
        })
        .await;
    }

    pub(super) async fn handle_request_timeout(&mut self, id: JsonRpcId) -> bool {
        let Some(pending) = self.pending_outgoing.remove(&id) else {
            return false;
        };
        let error = AcpError::Timeout {
            method: pending.method.clone(),
        };
        let is_initialize = matches!(pending.kind, OutgoingKind::Initialize { .. });
        if let Err(error) = self
            .send_notification("$/cancel_request", &json!({ "requestId": id }))
            .await
        {
            tracing::debug!(target: "open_pencil_acp", "cancel request failed: {error}");
        }
        if let OutgoingKind::Prompt { session_id, .. } = &pending.kind {
            let _ = self
                .send_notification("session/cancel", &json!({ "sessionId": session_id }))
                .await;
        }
        self.fail_outgoing(pending.kind, error);
        if is_initialize {
            self.emit_error("agent did not initialize in time".to_owned())
                .await;
            self.close_unexpected("initialize timed out", None).await;
            true
        } else {
            false
        }
    }
}
