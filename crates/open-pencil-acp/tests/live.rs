//! Live end-to-end checks against the real `opencode acp` binary.
//!
//! These tests are ignored and require `OPEN_PENCIL_ACP_LIVE=1` so regular `cargo test` never
//! spawns the real agent or touches the network.

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use open_pencil_acp::{
        AcpClient, AcpConfig, AcpEvent, AcpEvents, AcpSession, AcpUpdate, ChunkContent,
        InitializeInfo, PromptOutcome, SessionConfigOptionInfo, SessionConfigOptionKind,
    };
    use tokio::time::{Instant, timeout};

    const EVENT_TIMEOUT: Duration = Duration::from_secs(10);
    const PROMPT_TIMEOUT: Duration = Duration::from_secs(120);
    const CANCEL_TIMEOUT: Duration = Duration::from_secs(60);

    fn live_enabled() -> bool {
        if std::env::var_os("OPEN_PENCIL_ACP_LIVE").is_some_and(|value| value == "1") {
            return true;
        }
        eprintln!("skipping live opencode test: set OPEN_PENCIL_ACP_LIVE=1 to run");
        false
    }

    fn live_config(workspace: &std::path::Path) -> AcpConfig {
        AcpConfig::new(workspace)
            .with_request_timeout(Duration::from_secs(30))
            .with_prompt_timeout(Some(PROMPT_TIMEOUT))
            .with_permission_timeout(Duration::from_secs(30))
            .with_elicitation_timeout(Duration::from_secs(30))
    }

    async fn next_event(events: &mut AcpEvents) -> AcpEvent {
        timeout(EVENT_TIMEOUT, events.recv())
            .await
            .expect("timed out waiting for agent event")
            .expect("event stream closed")
    }

    async fn wait_for_closed(events: &mut AcpEvents) -> (Option<i32>, bool) {
        loop {
            if let AcpEvent::Closed { code, unexpected } = next_event(events).await {
                return (code, unexpected);
            }
        }
    }

    fn find_option<'a>(
        options: &'a [SessionConfigOptionInfo],
        id: &str,
    ) -> Option<&'a SessionConfigOptionInfo> {
        options.iter().find(|option| option.id == id)
    }

    fn select_values(option: &SessionConfigOptionInfo) -> Vec<String> {
        match &option.kind {
            SessionConfigOptionKind::Select { values, .. } => {
                values.iter().map(|value| value.value.clone()).collect()
            }
            _ => Vec::new(),
        }
    }

    fn select_current(option: &SessionConfigOptionInfo) -> Option<&str> {
        match &option.kind {
            SessionConfigOptionKind::Select { current_value, .. } => Some(current_value.as_str()),
            _ => None,
        }
    }

    struct PromptLog {
        outcome: PromptOutcome,
        message_text: String,
        thought_text: String,
        update_kinds: std::collections::BTreeMap<String, usize>,
    }

    async fn run_prompt(
        session: &AcpSession,
        events: &mut AcpEvents,
        text: &str,
        auto_answer_questions: bool,
    ) -> PromptLog {
        let prompt = session.prompt(text);
        tokio::pin!(prompt);
        let deadline = Instant::now() + PROMPT_TIMEOUT;
        let mut log = PromptLog {
            outcome: PromptOutcome {
                stop_reason: String::new(),
            },
            message_text: String::new(),
            thought_text: String::new(),
            update_kinds: std::collections::BTreeMap::new(),
        };
        loop {
            tokio::select! {
                result = &mut prompt => {
                    log.outcome = result.expect("prompt call succeeds");
                    break;
                }
                () = tokio::time::sleep_until(deadline) => {
                    panic!("prompt did not finish within {PROMPT_TIMEOUT:?}");
                }
                event = events.recv() => {
                    let Some(event) = event else {
                        panic!("event stream closed during prompt");
                    };
                    match event {
                        AcpEvent::Update { update, .. } => record_update(&mut log, &update),
                        AcpEvent::Question(request) => {
                            assert!(auto_answer_questions, "unexpected question: {request:?}");
                            let open_pencil_acp::Question::ToolPermission { options, .. } =
                                &request.question
                            else {
                                panic!("unexpected non-permission question: {request:?}");
                            };
                            let choice = options
                                .iter()
                                .find(|option| {
                                    option.kind == open_pencil_acp::PermissionOptionKind::AllowOnce
                                })
                                .or_else(|| {
                                    options.iter().find(|option| {
                                        option.kind
                                            == open_pencil_acp::PermissionOptionKind::AllowAlways
                                    })
                                })
                                .unwrap_or_else(|| panic!("no allow option in {options:?}"));
                            eprintln!("auto-answering permission with `{}`", choice.name);
                            session
                                .answer(
                                    request.id,
                                    open_pencil_acp::QuestionResponse::Permission {
                                        option_id: choice.option_id.clone(),
                                    },
                                )
                                .await
                                .expect("permission answer sent");
                        }
                        AcpEvent::Error { message } => panic!("agent error event: {message}"),
                        AcpEvent::Closed { unexpected, code } => {
                            panic!("connection closed during prompt: unexpected={unexpected} code={code:?}")
                        }
                        _ => {}
                    }
                }
            }
        }
        log
    }

    fn record_update(log: &mut PromptLog, update: &AcpUpdate) {
        let kind = match update {
            AcpUpdate::UserMessageChunk { .. } => "user_message_chunk",
            AcpUpdate::AgentMessageChunk { content, .. } => {
                if let ChunkContent::Text { text } = content {
                    log.message_text.push_str(text);
                }
                "agent_message_chunk"
            }
            AcpUpdate::AgentThoughtChunk { content, .. } => {
                if let ChunkContent::Text { text } = content {
                    log.thought_text.push_str(text);
                }
                "agent_thought_chunk"
            }
            AcpUpdate::ToolCall { .. } => "tool_call",
            AcpUpdate::ToolCallUpdate { .. } => "tool_call_update",
            AcpUpdate::Plan { .. } => "plan",
            AcpUpdate::Usage { .. } => "usage_update",
            AcpUpdate::CurrentModeUpdate { .. } => "current_mode_update",
            AcpUpdate::ConfigOptionUpdate { .. } => "config_option_update",
            AcpUpdate::SessionInfoUpdate { .. } => "session_info_update",
            AcpUpdate::AvailableCommands { .. } => "available_commands_update",
            AcpUpdate::SubagentUpdate { .. } => "subagent_update",
            AcpUpdate::Unknown { .. } => "unknown",
        };
        *log.update_kinds.entry(kind.to_owned()).or_default() += 1;
    }

    async fn drain_updates(events: &mut AcpEvents, wait: Duration) -> Vec<AcpEvent> {
        let mut collected = Vec::new();
        let deadline = Instant::now() + wait;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match timeout(remaining, events.recv()).await {
                Ok(Some(event)) => collected.push(event),
                _ => break,
            }
        }
        collected
    }

    async fn shutdown(client: &AcpClient, events: &mut AcpEvents) {
        client.shutdown().await.expect("graceful shutdown");
        let (_, unexpected) = wait_for_closed(events).await;
        assert!(!unexpected, "shutdown must close gracefully");
    }

    fn log_initialize(info: &InitializeInfo) {
        eprintln!(
            "initialize: agent={} version={:?} load={} resume={} image={} audio={} embedded={}",
            info.agent_name,
            info.agent_version,
            info.load_session,
            info.resume_session,
            info.image_prompts,
            info.audio_prompts,
            info.embedded_context
        );
    }

    fn log_config_options(options: &[SessionConfigOptionInfo]) {
        for option in options {
            let values = select_values(option);
            eprintln!(
                "config option: id={} name={:?} category={:?} current={:?} values={:?}",
                option.id,
                option.name,
                option.category,
                select_current(option),
                values
            );
        }
    }

    #[tokio::test]
    #[ignore = "requires real opencode binary and OPEN_PENCIL_ACP_LIVE=1"]
    async fn live_opencode_initialize_session_prompt_config_cancel_resume_load() {
        if !live_enabled() {
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path();
        std::fs::write(workspace.join("hello.txt"), "hello from workspace\n")
            .expect("write workspace");

        let (client, mut events) = AcpClient::connect(live_config(workspace))
            .await
            .expect("connect live opencode");
        let info = client.initialize().await.expect("initialize live opencode");
        log_initialize(&info);
        assert_eq!(info.protocol_version, 1);
        assert!(
            info.agent_name.eq_ignore_ascii_case("opencode"),
            "{}",
            info.agent_name
        );
        assert!(info.load_session, "opencode advertises session/load");
        assert!(info.resume_session, "opencode advertises session/resume");

        let session = client
            .new_session(Vec::new())
            .await
            .expect("new live session");
        eprintln!("new session: {}", session.id());
        assert!(!session.id().is_empty());
        assert!(!session.info().resumed);
        let options = &session.info().config_options;
        log_config_options(options);
        let mut opened = drain_updates(&mut events, Duration::from_millis(200)).await;
        eprintln!("post-open updates: {}", opened.len());
        opened.clear();

        let mode_option = find_option(options, "mode").expect("mode config option");
        let mode_values = select_values(mode_option);
        eprintln!("mode values: {mode_values:?}");
        for value in ["build", "plan"] {
            if mode_values.iter().any(|candidate| candidate == value) {
                let changed = session
                    .set_config_option("mode", value, false)
                    .await
                    .unwrap_or_else(|error| panic!("set mode {value}: {error}"));
                let mode = find_option(&changed, "mode").expect("mode after change");
                assert_eq!(select_current(mode), Some(value));
                eprintln!("set_config_option mode={value} ok");
            }
        }
        if mode_values.iter().any(|value| value == "build") {
            let changed = session
                .set_config_option("mode", "build", false)
                .await
                .expect("restore build mode");
            assert_eq!(
                find_option(&changed, "mode").and_then(select_current),
                Some("build")
            );
        }
        let unsafe_error = session
            .set_config_option("mode", "yolo", false)
            .await
            .expect_err("unsafe mode requires confirmation");
        eprintln!("unsafe config option rejected locally: {unsafe_error}");
        assert!(matches!(
            unsafe_error,
            open_pencil_acp::AcpError::UnsafeModeRequiresConfirmation(_)
        ));
        let unsafe_confirmed = session.set_config_option("mode", "yolo", true).await;
        eprintln!("unsafe config option with confirmation: {unsafe_confirmed:?}");
        assert!(
            unsafe_confirmed.is_err(),
            "opencode must reject unknown mode"
        );
        let unsafe_mode_local = session
            .set_mode("yolo", false)
            .await
            .expect_err("unsafe set_mode requires confirmation");
        assert!(matches!(
            unsafe_mode_local,
            open_pencil_acp::AcpError::UnsafeModeRequiresConfirmation(_)
        ));
        let set_mode_result = session.set_mode("plan", false).await;
        eprintln!("set_mode plan: {set_mode_result:?}");
        if set_mode_result.is_ok() {
            let changed = session
                .set_config_option("mode", "build", false)
                .await
                .expect("restore build via config option");
            assert_eq!(
                find_option(&changed, "mode").and_then(select_current),
                Some("build")
            );
        }

        if let Some(effort) = find_option(options, "effort") {
            let effort_values = select_values(effort);
            eprintln!("effort values: {effort_values:?}");
            if effort_values.iter().any(|value| value == "low") {
                let changed = session
                    .set_config_option("effort", "low", false)
                    .await
                    .expect("set effort low");
                assert_eq!(
                    find_option(&changed, "effort").and_then(select_current),
                    Some("low")
                );
                eprintln!("set_config_option effort=low ok");
            }
            let current = select_current(effort).unwrap_or("default").to_owned();
            let changed = session
                .set_config_option("effort", current.clone(), false)
                .await
                .expect("restore effort");
            eprintln!(
                "restored effort={current}: {:?}",
                select_current(find_option(&changed, "effort").expect("effort"))
            );
        }

        let log = run_prompt(&session, &mut events, "Reply with exactly: pong", false).await;
        eprintln!(
            "prompt pong: stop={} kinds={:?} text={:?} thought_len={}",
            log.outcome.stop_reason,
            log.update_kinds,
            log.message_text.trim(),
            log.thought_text.chars().count()
        );
        assert_eq!(log.outcome.stop_reason, "end_turn");
        assert_eq!(log.message_text.trim().trim_matches('`').trim(), "pong");
        assert!(
            log.update_kinds
                .get("agent_message_chunk")
                .is_some_and(|count| *count >= 1),
            "expected streamed agent_message_chunk: {:?}",
            log.update_kinds
        );

        let cancel_session = session.clone();
        let mut cancel_task = tokio::spawn(async move {
            cancel_session
                .prompt("Count from 1 to 200 slowly, one number per line. Do not use tools.")
                .await
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        session.cancel().await.expect("cancel notification sent");
        let cancel_deadline = Instant::now() + CANCEL_TIMEOUT;
        let mut cancel_updates = 0usize;
        let cancel_outcome = loop {
            tokio::select! {
                result = &mut cancel_task => {
                    break result.expect("cancel prompt task").expect("cancelled prompt returns");
                }
                () = tokio::time::sleep_until(cancel_deadline) => {
                    panic!("prompt did not return after cancel within {CANCEL_TIMEOUT:?}");
                }
                event = events.recv() => {
                    match event {
                        Some(AcpEvent::Update { .. }) => cancel_updates += 1,
                        Some(AcpEvent::Error { message }) => panic!("agent error during cancel: {message}"),
                        Some(AcpEvent::Question(request)) => panic!("unexpected question during cancel: {request:?}"),
                        Some(AcpEvent::Closed { unexpected, code }) => {
                            panic!("closed during cancel: unexpected={unexpected} code={code:?}")
                        }
                        Some(_) => {}
                        None => panic!("event stream closed during cancel"),
                    }
                }
            }
        };
        eprintln!(
            "cancel prompt: stop={} updates_during_cancel={}",
            cancel_outcome.stop_reason, cancel_updates
        );
        assert_eq!(cancel_outcome.stop_reason, "cancelled");

        let session_id = session.id().to_owned();
        let resume_result = client.resume_session(session_id.clone(), Vec::new()).await;
        match resume_result {
            Ok(resumed) => {
                let opened = drain_updates(&mut events, Duration::from_millis(200)).await;
                eprintln!(
                    "resume same connection: id={} resumed={} options={} events={}",
                    resumed.id(),
                    resumed.info().resumed,
                    resumed.info().config_options.len(),
                    opened.len()
                );
                assert_eq!(resumed.id(), session_id);
                assert!(resumed.info().resumed);
            }
            Err(error) => panic!("resume_session failed: {error}"),
        }
        let load_result = client.load_session(session_id.clone(), Vec::new()).await;
        match load_result {
            Ok(loaded) => {
                let replayed = drain_updates(&mut events, Duration::from_millis(500)).await;
                eprintln!(
                    "load same connection: id={} resumed={} options={} replayed_events={}",
                    loaded.id(),
                    loaded.info().resumed,
                    loaded.info().config_options.len(),
                    replayed.len()
                );
                assert_eq!(loaded.id(), session_id);
                assert!(loaded.info().resumed);
                assert!(!replayed.is_empty(), "load replays session history updates");
            }
            Err(error) => panic!("load_session failed: {error}"),
        }
        shutdown(&client, &mut events).await;

        let (client2, mut events2) = AcpClient::connect(live_config(workspace))
            .await
            .expect("connect second live opencode");
        let info2 = client2
            .initialize()
            .await
            .expect("initialize second connection");
        log_initialize(&info2);
        let resumed = client2
            .resume_session(session_id.clone(), Vec::new())
            .await
            .expect("resume across processes");
        eprintln!(
            "resume new process: id={} resumed={} options={}",
            resumed.id(),
            resumed.info().resumed,
            resumed.info().config_options.len()
        );
        assert_eq!(resumed.id(), session_id);
        assert!(resumed.info().resumed);
        let follow_up = run_prompt(&resumed, &mut events2, "Reply with exactly: pong", false).await;
        eprintln!(
            "resumed prompt: stop={} text={:?}",
            follow_up.outcome.stop_reason,
            follow_up.message_text.trim()
        );
        assert_eq!(follow_up.outcome.stop_reason, "end_turn");
        assert_eq!(follow_up.message_text.trim(), "pong");
        shutdown(&client2, &mut events2).await;
    }

    #[tokio::test]
    #[ignore = "requires real opencode binary and OPEN_PENCIL_ACP_LIVE=1"]
    async fn live_opencode_subagent_stream() {
        if !live_enabled() {
            return;
        }
        if std::env::var_os("OPEN_PENCIL_ACP_LIVE_SUBAGENTS").is_none_or(|value| value != "1") {
            eprintln!("skipping live subagent prompt: set OPEN_PENCIL_ACP_LIVE_SUBAGENTS=1 to run");
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path();
        std::fs::write(workspace.join("hello.txt"), "hello from workspace\n")
            .expect("write workspace");
        let (client, mut events) = AcpClient::connect(live_config(workspace))
            .await
            .expect("connect live opencode");
        let info = client.initialize().await.expect("initialize live opencode");
        log_initialize(&info);
        let session = client
            .new_session(Vec::new())
            .await
            .expect("new live session");
        eprintln!("subagent session: {}", session.id());
        let _ = drain_updates(&mut events, Duration::from_millis(200)).await;

        let prompt_session = session.clone();
        let prompt = prompt_session.prompt(
        "Use the task tool to launch a subagent that reads hello.txt and reports its contents. Then reply with the subagent's answer.",
    );
        tokio::pin!(prompt);
        let deadline = Instant::now() + PROMPT_TIMEOUT;
        let mut subagent_updates = 0usize;
        let mut message_updates = 0usize;
        let mut outcome = None;
        while outcome.is_none() {
            tokio::select! {
                result = &mut prompt => {
                    outcome = Some(result.expect("subagent prompt returns"));
                }
                () = tokio::time::sleep_until(deadline) => {
                    panic!("subagent prompt did not finish within {PROMPT_TIMEOUT:?}");
                }
                event = events.recv() => {
                    let Some(event) = event else {
                        panic!("event stream closed during subagent prompt");
                    };
                    match event {
                        AcpEvent::Update { update, session_id } => match update {
                            AcpUpdate::SubagentUpdate { session_id: child, title, status, .. } => {
                                subagent_updates += 1;
                                eprintln!("subagent update: root={session_id} child={child} title={title:?} status={status:?}");
                            }
                            AcpUpdate::AgentMessageChunk { content, .. } => {
                                message_updates += 1;
                                if let ChunkContent::Text { text } = content {
                                    eprint!("{text}");
                                }
                            }
                            _ => {}
                        },
                        AcpEvent::Question(request) => match request.question {
                            open_pencil_acp::Question::ToolPermission { options, .. } => {
                                let choice = options
                                    .iter()
                                    .find(|option| option.kind == open_pencil_acp::PermissionOptionKind::AllowOnce)
                                    .or_else(|| options.iter().find(|option| option.kind == open_pencil_acp::PermissionOptionKind::AllowAlways))
                                    .unwrap_or_else(|| panic!("no allow option in {options:?}"));
                                eprintln!("auto-answering permission `{}`", choice.name);
                                session.answer(request.id, open_pencil_acp::QuestionResponse::Permission { option_id: choice.option_id.clone() }).await.expect("permission answer");
                            }
                            other => panic!("unexpected question: {other:?}"),
                        },
                        AcpEvent::Error { message } => panic!("agent error: {message}"),
                        AcpEvent::Closed { unexpected, code } => {
                            panic!("closed during subagent prompt: unexpected={unexpected} code={code:?}");
                        }
                        _ => {}
                    }
                }
            }
        }
        eprintln!(
            "\nsubagent prompt outcome={:?} subagent_updates={subagent_updates} message_chunks={message_updates}",
            outcome.expect("outcome")
        );
        let drain_deadline = Instant::now() + Duration::from_secs(30);
        while subagent_updates == 0 {
            let remaining = drain_deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let Ok(Some(event)) = timeout(remaining, events.recv()).await else {
                break;
            };
            match event {
                AcpEvent::Update { update, session_id } => match update {
                    AcpUpdate::SubagentUpdate {
                        session_id: child,
                        title,
                        status,
                        ..
                    } => {
                        subagent_updates += 1;
                        eprintln!(
                            "post-prompt subagent update: root={session_id} child={child} title={title:?} status={status:?}"
                        );
                    }
                    AcpUpdate::AgentMessageChunk { content, .. } => {
                        message_updates += 1;
                        if let ChunkContent::Text { text } = content {
                            eprint!("{text}");
                        }
                    }
                    other => eprintln!("post-prompt update on {session_id}: {other:?}"),
                },
                AcpEvent::Question(request) => match request.question {
                    open_pencil_acp::Question::ToolPermission { options, .. } => {
                        let choice = options
                            .iter()
                            .find(|option| {
                                option.kind == open_pencil_acp::PermissionOptionKind::AllowOnce
                            })
                            .or_else(|| {
                                options.iter().find(|option| {
                                    option.kind
                                        == open_pencil_acp::PermissionOptionKind::AllowAlways
                                })
                            })
                            .unwrap_or_else(|| panic!("no allow option in {options:?}"));
                        session
                            .answer(
                                request.id,
                                open_pencil_acp::QuestionResponse::Permission {
                                    option_id: choice.option_id.clone(),
                                },
                            )
                            .await
                            .expect("permission answer");
                    }
                    other => panic!("unexpected question: {other:?}"),
                },
                AcpEvent::Error { message } => panic!("agent error: {message}"),
                AcpEvent::Closed { unexpected, code } => {
                    panic!("closed after subagent prompt: unexpected={unexpected} code={code:?}");
                }
                _ => {}
            }
        }
        eprintln!("total subagent_updates={subagent_updates} message_chunks={message_updates}");
        assert!(
            subagent_updates > 0,
            "expected at least one subagent_update from a task-tool prompt"
        );
        shutdown(&client, &mut events).await;
    }
}
