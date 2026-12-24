//! End-to-end ACP flows against an in-memory fake agent.

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use open_pencil_acp::{
        AcpClient, AcpConfig, AcpError, AcpEvent, AcpEvents, AcpSession, AcpTransport, AcpUpdate,
        ChunkContent, ElicitationContent, ElicitationValue, McpHeader, McpServerConfig, Question,
        QuestionOutcome, QuestionRequest, QuestionResponse, SessionInfo, ToolCallContentInfo,
    };
    use serde_json::{Value, json};
    use tempfile::TempDir;
    use tokio::io::{
        AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf, duplex, split,
    };

    const EVENT_TIMEOUT: Duration = Duration::from_secs(3);

    struct FakeAgent {
        reader: BufReader<ReadHalf<DuplexStream>>,
        writer: WriteHalf<DuplexStream>,
    }

    impl FakeAgent {
        fn new(stream: DuplexStream) -> Self {
            let (reader, writer) = split(stream);
            Self {
                reader: BufReader::new(reader),
                writer,
            }
        }

        async fn recv(&mut self) -> Value {
            let mut line = String::new();
            let read = tokio::time::timeout(EVENT_TIMEOUT, self.reader.read_line(&mut line))
                .await
                .expect("timed out waiting for agent request")
                .expect("read agent request");
            assert!(read > 0, "agent stream closed while a line was expected");
            serde_json::from_str(&line).expect("agent request is JSON")
        }

        async fn try_recv(&mut self, wait: Duration) -> Option<Value> {
            let mut line = String::new();
            match tokio::time::timeout(wait, self.reader.read_line(&mut line)).await {
                Ok(Ok(read)) if read > 0 => Some(serde_json::from_str(&line).expect("JSON line")),
                _ => None,
            }
        }

        async fn read_eof(&mut self) -> bool {
            let mut line = String::new();
            matches!(
                tokio::time::timeout(EVENT_TIMEOUT, self.reader.read_line(&mut line)).await,
                Ok(Ok(0))
            )
        }

        async fn send(&mut self, value: &Value) {
            let mut line = serde_json::to_string(value).expect("serialize agent message");
            line.push('\n');
            self.writer
                .write_all(line.as_bytes())
                .await
                .expect("write agent message");
            self.writer.flush().await.expect("flush agent message");
        }

        async fn send_raw(&mut self, line: &str) {
            self.writer
                .write_all(line.as_bytes())
                .await
                .expect("write raw line");
            self.writer
                .write_all(b"\n")
                .await
                .expect("write raw newline");
            self.writer.flush().await.expect("flush raw line");
        }

        async fn send_result(&mut self, id: Value, result: Value) {
            self.send(&json!({ "jsonrpc": "2.0", "id": id, "result": result }))
                .await;
        }

        async fn send_request(&mut self, id: Value, method: &str, params: Value) {
            self.send(&json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": method,
                "params": params
            }))
            .await;
        }

        async fn send_notification(&mut self, method: &str, params: Value) {
            self.send(&json!({
                "jsonrpc": "2.0",
                "method": method,
                "params": params
            }))
            .await;
        }
    }

    struct Harness {
        _dir: TempDir,
        workspace: std::path::PathBuf,
        client: AcpClient,
        events: AcpEvents,
        agent: FakeAgent,
    }

    async fn harness_with(build: impl FnOnce(&Path) -> AcpConfig) -> Harness {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().to_path_buf();
        let config = build(dir.path());
        let (client_side, fake_side) = duplex(128 * 1024);
        let (reader, writer) = split(client_side);
        let transport = AcpTransport::from_split_io(reader, writer);
        let (client, events) = AcpClient::connect_with_transport(config, transport)
            .await
            .expect("connect fake agent");
        Harness {
            _dir: dir,
            workspace,
            client,
            events,
            agent: FakeAgent::new(fake_side),
        }
    }

    async fn initialize_handshake(harness: &mut Harness) -> open_pencil_acp::InitializeInfo {
        let client = harness.client.clone();
        let call = tokio::spawn(async move { client.initialize().await });
        let message = harness.agent.recv().await;
        assert_eq!(message["jsonrpc"], "2.0");
        assert_eq!(message["method"], "initialize");
        assert_eq!(message["params"]["protocolVersion"], 1);
        assert_eq!(message["params"]["clientInfo"]["name"], "OpenPencil");
        let capabilities = &message["params"]["clientCapabilities"];
        assert!(capabilities["elicitation"]["form"].is_object());
        assert!(capabilities["elicitation"].get("url").is_none());
        assert!(capabilities.get("session").is_none());
        assert!(capabilities.get("subagents").is_none());
        assert!(capabilities.get("plan").is_none());
        assert_eq!(
            capabilities["_meta"]["opencode/child-session-updates"],
            true
        );
        assert_eq!(capabilities["fs"]["readTextFile"], false);
        assert_eq!(capabilities["fs"]["writeTextFile"], false);
        assert_eq!(capabilities["terminal"], false);
        assert_eq!(capabilities["auth"]["terminal"], false);
        harness
            .agent
            .send_result(
                message["id"].clone(),
                json!({
                    "protocolVersion": 1,
                    "agentInfo": { "name": "opencode", "version": "2.0.0" },
                    "agentCapabilities": {
                        "loadSession": true,
                        "sessionCapabilities": { "resume": {} }
                    }
                }),
            )
            .await;
        call.await
            .expect("initialize task")
            .expect("initialize result")
    }

    fn build_session_response(session_id: &str, current_mode: &str) -> Value {
        json!({
            "sessionId": session_id,
            "modes": {
                "currentModeId": current_mode,
                "availableModes": [
                    { "id": "build", "name": "Build" },
                    { "id": "plan", "name": "Plan" }
                ]
            },
            "configOptions": [{
                "id": "mode",
                "name": "Mode",
                "category": "mode",
                "type": "select",
                "currentValue": current_mode,
                "options": [
                    { "value": "build", "name": "Build" },
                    { "value": "plan", "name": "Plan" }
                ]
            }]
        })
    }

    async fn open_session_with(
        harness: &mut Harness,
        mcp_servers: Vec<McpServerConfig>,
        response: Value,
    ) -> Result<AcpSession, AcpError> {
        let client = harness.client.clone();
        let servers_for_call = mcp_servers.clone();
        let call = tokio::spawn(async move { client.new_session(servers_for_call).await });
        let message = harness.agent.recv().await;
        assert_eq!(message["method"], "session/new");
        assert_eq!(
            message["params"]["cwd"],
            Value::String(harness.workspace.to_string_lossy().into_owned())
        );
        assert_eq!(
            message["params"]["mcpServers"].as_array().map(Vec::len),
            Some(mcp_servers.len())
        );
        harness
            .agent
            .send_result(message["id"].clone(), response)
            .await;
        let result = call.await.expect("session call task");
        if result.is_ok() {
            let event = wait_for_event(&mut harness.events, |event| {
                matches!(event, AcpEvent::SessionOpened { .. })
            })
            .await;
            assert!(matches!(event, AcpEvent::SessionOpened { .. }));
        }
        result
    }

    async fn open_default_session(harness: &mut Harness) -> AcpSession {
        open_session_with(harness, Vec::new(), build_session_response("s1", "build"))
            .await
            .expect("session opens")
    }

    async fn initialized_harness_with(build: impl FnOnce(&Path) -> AcpConfig) -> Harness {
        let mut harness = harness_with(build).await;
        initialize_handshake(&mut harness).await;
        harness
    }

    async fn initialized_harness() -> Harness {
        initialized_harness_with(|path| AcpConfig::new(path)).await
    }

    async fn next_event(events: &mut AcpEvents) -> AcpEvent {
        tokio::time::timeout(EVENT_TIMEOUT, events.recv())
            .await
            .expect("timed out waiting for event")
            .expect("event stream closed")
    }

    async fn wait_for_event(
        events: &mut AcpEvents,
        predicate: impl Fn(&AcpEvent) -> bool,
    ) -> AcpEvent {
        loop {
            let event = next_event(events).await;
            if predicate(&event) {
                return event;
            }
        }
    }

    async fn wait_for_question(events: &mut AcpEvents) -> QuestionRequest {
        match wait_for_event(events, |event| matches!(event, AcpEvent::Question(_))).await {
            AcpEvent::Question(request) => request,
            _ => unreachable!("matched a question"),
        }
    }

    async fn assert_no_question(events: &mut AcpEvents, wait: Duration) {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return;
            }
            match tokio::time::timeout(remaining, events.recv()).await {
                Ok(Some(AcpEvent::Question(_))) => panic!("unexpected question event"),
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => return,
            }
        }
    }

    #[tokio::test]
    async fn initialize_advertises_only_elicitation_form() {
        let mut harness = harness_with(|path| AcpConfig::new(path)).await;
        let info = initialize_handshake(&mut harness).await;
        assert_eq!(info.protocol_version, 1);
        assert_eq!(info.agent_name, "opencode");
        assert_eq!(info.agent_version.as_deref(), Some("2.0.0"));
        assert!(info.load_session);
        assert!(info.resume_session);
    }

    #[tokio::test]
    async fn elicitation_accept_decline_cancel_round_trip() {
        let mut harness = initialized_harness().await;
        open_default_session(&mut harness).await;

        let schema = json!({
            "type": "object",
            "title": "Export options",
            "properties": {
                "format": { "type": "string", "title": "Format", "enum": ["pdf", "svg"] },
                "pages": { "type": "integer", "minimum": 1, "maximum": 20 }
            },
            "required": ["format"]
        });
        harness
            .agent
            .send_request(
                json!(7),
                "elicitation/create",
                json!({
                    "mode": "form",
                    "sessionId": "s1",
                    "message": "Choose export options",
                    "requestedSchema": schema
                }),
            )
            .await;
        let question = wait_for_question(&mut harness.events).await;
        assert_eq!(question.turn, 0);
        match &question.question {
            Question::Elicitation {
                request_id,
                session_id,
                tool_call_id,
                message,
                schema,
                schema_hash,
            } => {
                assert_eq!(request_id, &open_pencil_acp::JsonRpcId::Number(7));
                assert_eq!(session_id, "s1");
                assert!(tool_call_id.is_none());
                assert_eq!(message, "Choose export options");
                assert_eq!(schema.field_count(), 2);
                assert!(schema.fields[0].required);
                assert_eq!(schema_hash.len(), 64);
            }
            _ => panic!("expected elicitation question"),
        }
        let mut content = ElicitationContent::new();
        content.insert(
            "format".to_owned(),
            ElicitationValue::String("svg".to_owned()),
        );
        let answer = harness
            .client
            .answer(question.id, QuestionResponse::Accept { content });
        let (answer_result, response) = tokio::join!(answer, harness.agent.recv());
        answer_result.expect("answer accepted");
        assert_eq!(response["id"], 7);
        assert_eq!(response["result"]["action"], "accept");
        assert_eq!(response["result"]["content"]["format"], "svg");
        assert!(matches!(
            wait_for_event(&mut harness.events, |event| matches!(
                event,
                AcpEvent::QuestionResolved {
                    outcome: QuestionOutcome::Accepted,
                    ..
                }
            ))
            .await,
            AcpEvent::QuestionResolved { .. }
        ));

        harness
            .agent
            .send_request(
                json!(8),
                "elicitation/create",
                json!({
                    "mode": "form",
                    "sessionId": "s1",
                    "message": "Decline me",
                    "requestedSchema": {
                        "type": "object",
                        "properties": { "name": { "type": "string" } }
                    }
                }),
            )
            .await;
        let question = wait_for_question(&mut harness.events).await;
        let answer = harness
            .client
            .answer(question.id, QuestionResponse::Decline);
        let (answer_result, response) = tokio::join!(answer, harness.agent.recv());
        answer_result.expect("decline sent");
        assert_eq!(response["id"], 8);
        assert_eq!(response["result"], json!({ "action": "decline" }));

        harness
            .agent
            .send_request(
                json!(9),
                "elicitation/create",
                json!({
                    "mode": "form",
                    "sessionId": "s1",
                    "message": "Cancel me",
                    "requestedSchema": {
                        "type": "object",
                        "properties": { "flag": { "type": "boolean" } }
                    }
                }),
            )
            .await;
        let question = wait_for_question(&mut harness.events).await;
        let answer = harness.client.answer(question.id, QuestionResponse::Cancel);
        let (answer_result, response) = tokio::join!(answer, harness.agent.recv());
        answer_result.expect("cancel sent");
        assert_eq!(response["id"], 9);
        assert_eq!(response["result"], json!({ "action": "cancel" }));
    }

    #[tokio::test]
    async fn invalid_answer_does_not_reach_agent_or_allow_unknown_option() {
        let mut harness = initialized_harness().await;
        open_default_session(&mut harness).await;

        harness
            .agent
            .send_request(
                json!(1),
                "elicitation/create",
                json!({
                    "mode": "form",
                    "sessionId": "s1",
                    "message": "Pick one",
                    "requestedSchema": {
                        "type": "object",
                        "properties": { "format": { "type": "string", "enum": ["pdf", "svg"] } },
                        "required": ["format"]
                    }
                }),
            )
            .await;
        let question = wait_for_question(&mut harness.events).await;
        let mut bad = ElicitationContent::new();
        bad.insert(
            "format".to_owned(),
            ElicitationValue::String("png".to_owned()),
        );
        assert!(
            harness
                .client
                .answer(question.id, QuestionResponse::Accept { content: bad })
                .await
                .is_err()
        );
        assert!(
            harness
                .agent
                .try_recv(Duration::from_millis(100))
                .await
                .is_none()
        );
        let mut good = ElicitationContent::new();
        good.insert(
            "format".to_owned(),
            ElicitationValue::String("pdf".to_owned()),
        );
        let answer = harness
            .client
            .answer(question.id, QuestionResponse::Accept { content: good });
        let (answer_result, response) = tokio::join!(answer, harness.agent.recv());
        answer_result.expect("valid answer");
        assert_eq!(response["result"]["content"]["format"], "pdf");

        harness
            .agent
            .send_request(
                json!(2),
                "session/request_permission",
                json!({
                    "sessionId": "s1",
                    "toolCall": { "toolCallId": "call-1", "title": "Run command" },
                    "options": [
                        { "optionId": "once", "name": "Allow once", "kind": "allow_once" },
                        { "optionId": "no", "name": "Reject", "kind": "reject_once" }
                    ]
                }),
            )
            .await;
        let question = wait_for_question(&mut harness.events).await;
        assert!(
            harness
                .client
                .answer(
                    question.id,
                    QuestionResponse::Permission {
                        option_id: "not-offered".to_owned()
                    }
                )
                .await
                .is_err()
        );
        assert!(
            harness
                .agent
                .try_recv(Duration::from_millis(100))
                .await
                .is_none()
        );
        let answer = harness.client.answer(
            question.id,
            QuestionResponse::Permission {
                option_id: "once".to_owned(),
            },
        );
        let (answer_result, response) = tokio::join!(answer, harness.agent.recv());
        answer_result.expect("valid permission");
        assert_eq!(response["result"]["outcome"]["outcome"], "selected");
        assert_eq!(response["result"]["outcome"]["optionId"], "once");
    }

    #[tokio::test]
    async fn permission_flow_respects_selected_reject_and_cancel() {
        let mut harness = initialized_harness().await;
        open_default_session(&mut harness).await;

        harness
            .agent
            .send_request(
                json!(11),
                "session/request_permission",
                json!({
                    "sessionId": "s1",
                    "toolCall": { "toolCallId": "c1", "title": "Run shell", "kind": "execute" },
                    "options": [
                        { "optionId": "always", "name": "Always", "kind": "allow_always" },
                        { "optionId": "once", "name": "Allow", "kind": "allow_once" },
                        { "optionId": "no", "name": "Reject", "kind": "reject_once" }
                    ]
                }),
            )
            .await;
        let question = wait_for_question(&mut harness.events).await;
        match &question.question {
            Question::ToolPermission {
                session_id,
                options,
                tool_call,
                ..
            } => {
                assert_eq!(session_id, "s1");
                assert_eq!(options.len(), 3);
                assert_eq!(tool_call.tool_call_id, "c1");
            }
            _ => panic!("expected permission question"),
        }
        let answer = harness.client.answer(
            question.id,
            QuestionResponse::Permission {
                option_id: "no".to_owned(),
            },
        );
        let (answer_result, response) = tokio::join!(answer, harness.agent.recv());
        answer_result.expect("permission answer");
        assert_eq!(response["result"]["outcome"]["optionId"], "no");

        harness
            .agent
            .send_request(
                json!(12),
                "session/request_permission",
                json!({
                    "sessionId": "s1",
                    "toolCall": { "toolCallId": "c2", "title": "Write file" },
                    "options": [
                        { "optionId": "once", "name": "Allow", "kind": "allow_once" }
                    ]
                }),
            )
            .await;
        let question = wait_for_question(&mut harness.events).await;
        let answer = harness
            .client
            .answer(question.id, QuestionResponse::Decline);
        let (answer_result, response) = tokio::join!(answer, harness.agent.recv());
        answer_result.expect("decline");
        assert_eq!(
            response["result"]["outcome"],
            json!({ "outcome": "cancelled" })
        );

        harness
            .agent
            .send_request(
                json!(13),
                "session/request_permission",
                json!({
                    "sessionId": "s1",
                    "toolCall": { "toolCallId": "c3", "title": "Stop me" },
                    "options": [
                        { "optionId": "always", "name": "Always", "kind": "allow_always" },
                        { "optionId": "once", "name": "Allow", "kind": "allow_once" }
                    ]
                }),
            )
            .await;
        let question = wait_for_question(&mut harness.events).await;
        let answer = harness.client.answer(question.id, QuestionResponse::Cancel);
        let (answer_result, response) = tokio::join!(answer, harness.agent.recv());
        answer_result.expect("cancel");
        assert_eq!(
            response["result"]["outcome"],
            json!({ "outcome": "cancelled" })
        );
    }

    #[tokio::test]
    async fn streaming_updates_are_normalized() {
        let mut harness = initialized_harness().await;
        let session = open_default_session(&mut harness).await;
        assert_eq!(session.id(), "s1");

        let prompt_client = harness.client.clone();
        let prompt_call = tokio::spawn(async move { prompt_client.prompt("s1", "hello").await });
        let message = harness.agent.recv().await;
        assert_eq!(message["method"], "session/prompt");
        assert_eq!(message["params"]["sessionId"], "s1");
        assert_eq!(message["params"]["prompt"][0]["text"], "hello");
        harness
            .agent
            .send_result(message["id"].clone(), json!({ "stopReason": "end_turn" }))
            .await;
        let outcome = prompt_call.await.expect("prompt task").expect("prompt");
        assert_eq!(outcome.stop_reason, "end_turn");

        harness
            .agent
            .send_notification(
                "session/update",
                json!({
                    "sessionId": "s1",
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "messageId": "m1",
                        "content": { "type": "text", "text": "Hello" }
                    }
                }),
            )
            .await;
        match next_event(&mut harness.events).await {
            AcpEvent::Update {
                update:
                    AcpUpdate::AgentMessageChunk {
                        content,
                        message_id,
                    },
                ..
            } => {
                assert_eq!(message_id.as_deref(), Some("m1"));
                assert_eq!(
                    content,
                    ChunkContent::Text {
                        text: "Hello".to_owned()
                    }
                );
            }
            other => panic!("unexpected event: {other:?}"),
        }

        harness
            .agent
            .send_notification(
                "session/update",
                json!({
                    "sessionId": "s1",
                    "update": {
                        "sessionUpdate": "agent_thought_chunk",
                        "content": { "type": "text", "text": "Thinking" }
                    }
                }),
            )
            .await;
        assert!(matches!(
            next_event(&mut harness.events).await,
            AcpEvent::Update {
                update: AcpUpdate::AgentThoughtChunk { .. },
                ..
            }
        ));

        harness
            .agent
            .send_notification(
                "session/update",
                json!({
                    "sessionId": "s1",
                    "update": {
                        "sessionUpdate": "tool_call",
                        "toolCallId": "t1",
                        "title": "Read file",
                        "name": "bash",
                        "kind": "read",
                        "status": "pending",
                        "rawInput": { "path": "a.txt" }
                    }
                }),
            )
            .await;
        match next_event(&mut harness.events).await {
            AcpEvent::Update {
                update: AcpUpdate::ToolCall { tool_call },
                ..
            } => {
                assert_eq!(tool_call.tool_call_id, "t1");
                assert_eq!(tool_call.name.as_deref(), Some("bash"));
                assert!(tool_call.raw_input.is_some());
            }
            other => panic!("unexpected event: {other:?}"),
        }

        harness
            .agent
            .send_notification(
                "session/update",
                json!({
                    "sessionId": "s1",
                    "update": {
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": "t1",
                        "status": "completed",
                        "content": [{
                            "type": "content",
                            "content": { "type": "text", "text": "done" }
                        }],
                        "rawOutput": { "ok": true }
                    }
                }),
            )
            .await;
        match next_event(&mut harness.events).await {
            AcpEvent::Update {
                update: AcpUpdate::ToolCallUpdate { tool_call },
                ..
            } => {
                assert_eq!(tool_call.status.as_deref(), Some("completed"));
                assert!(matches!(
                    tool_call.content.first(),
                    Some(ToolCallContentInfo::Content { .. })
                ));
            }
            other => panic!("unexpected event: {other:?}"),
        }

        harness
        .agent
        .send_notification(
            "session/update",
            json!({
                "sessionId": "s1",
                "update": {
                    "sessionUpdate": "plan",
                    "entries": [{ "content": "Do it", "priority": "high", "status": "in_progress" }]
                }
            }),
        )
        .await;
        assert!(matches!(
            next_event(&mut harness.events).await,
            AcpEvent::Update {
                update: AcpUpdate::Plan { .. },
                ..
            }
        ));

        harness
            .agent
            .send_notification(
                "session/update",
                json!({
                    "sessionId": "s1",
                    "update": {
                        "sessionUpdate": "usage_update",
                        "used": 12,
                        "size": 1000,
                        "cost": { "amount": 0.25, "currency": "USD" }
                    }
                }),
            )
            .await;
        match next_event(&mut harness.events).await {
            AcpEvent::Update {
                update:
                    AcpUpdate::Usage {
                        used,
                        size,
                        cost_amount,
                        cost_currency,
                    },
                ..
            } => {
                assert_eq!(used, 12);
                assert_eq!(size, 1000);
                assert_eq!(cost_amount, Some(0.25));
                assert_eq!(cost_currency.as_deref(), Some("USD"));
            }
            other => panic!("unexpected event: {other:?}"),
        }

        harness
            .agent
            .send_notification(
                "session/update",
                json!({
                    "sessionId": "s1",
                    "update": { "sessionUpdate": "future_update_kind", "x": 1 }
                }),
            )
            .await;
        match next_event(&mut harness.events).await {
            AcpEvent::Update {
                update: AcpUpdate::Unknown { kind },
                ..
            } => assert_eq!(kind, "future_update_kind"),
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[tokio::test]
    async fn question_times_out_fails_closed() {
        let mut harness = initialized_harness_with(|path| {
            AcpConfig::new(path).with_permission_timeout(Duration::from_millis(80))
        })
        .await;
        open_default_session(&mut harness).await;
        harness
            .agent
            .send_request(
                json!(21),
                "session/request_permission",
                json!({
                    "sessionId": "s1",
                    "toolCall": { "toolCallId": "c-timeout", "title": "Run" },
                    "options": [
                        { "optionId": "always", "name": "Always", "kind": "allow_always" },
                        { "optionId": "no", "name": "Reject", "kind": "reject_once" }
                    ]
                }),
            )
            .await;
        let question = wait_for_question(&mut harness.events).await;
        let response = harness.agent.recv().await;
        assert_eq!(response["id"], 21);
        assert_eq!(response["result"]["outcome"]["optionId"], "no");
        let event = wait_for_event(&mut harness.events, |event| {
            matches!(
                event,
                AcpEvent::QuestionResolved {
                    question_id,
                    outcome: QuestionOutcome::TimedOut
                } if *question_id == question.id
            )
        })
        .await;
        assert!(matches!(event, AcpEvent::QuestionResolved { .. }));
        assert!(
            harness
                .client
                .answer(question.id, QuestionResponse::Cancel)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn cancel_answers_pending_and_rejects_stale_questions() {
        let mut harness = initialized_harness().await;
        open_default_session(&mut harness).await;
        harness
            .agent
            .send_request(
                json!(31),
                "elicitation/create",
                json!({
                    "mode": "form",
                    "sessionId": "s1",
                    "message": "Pending",
                    "requestedSchema": {
                        "type": "object",
                        "properties": { "name": { "type": "string" } }
                    }
                }),
            )
            .await;
        let question = wait_for_question(&mut harness.events).await;
        let cancel = harness.client.cancel("s1");
        let (cancel_result, first) = tokio::join!(cancel, harness.agent.recv());
        cancel_result.expect("cancel call");
        assert_eq!(first["method"], "session/cancel");
        assert_eq!(first["params"]["sessionId"], "s1");
        let second = harness.agent.recv().await;
        assert_eq!(second["id"], 31);
        assert_eq!(second["result"], json!({ "action": "cancel" }));
        wait_for_event(&mut harness.events, |event| {
            matches!(
                event,
                AcpEvent::QuestionResolved {
                    question_id,
                    outcome: QuestionOutcome::Cancelled
                } if *question_id == question.id
            )
        })
        .await;
        assert!(
            harness
                .client
                .answer(question.id, QuestionResponse::Decline)
                .await
                .is_err()
        );

        harness
            .agent
            .send_request(
                json!(32),
                "elicitation/create",
                json!({
                    "mode": "form",
                    "sessionId": "s1",
                    "message": "Asked after stop",
                    "requestedSchema": {
                        "type": "object",
                        "properties": { "name": { "type": "string" } }
                    }
                }),
            )
            .await;
        let response = harness.agent.recv().await;
        assert_eq!(response["id"], 32);
        assert_eq!(response["result"], json!({ "action": "cancel" }));
        assert_no_question(&mut harness.events, Duration::from_millis(100)).await;
    }

    #[tokio::test]
    async fn hostile_schemas_and_methods_fail_without_panicking() {
        let mut harness = initialized_harness().await;
        open_default_session(&mut harness).await;

        for (id, params) in [
            (
                41,
                json!({
                    "mode": "url",
                    "sessionId": "s1",
                    "message": "https://evil.example",
                    "requestedSchema": { "type": "object", "properties": { "x": { "type": "string" } } }
                }),
            ),
            (
                42,
                json!({
                    "mode": "form",
                    "requestId": "req-1",
                    "message": "request scoped",
                    "requestedSchema": { "type": "object", "properties": { "x": { "type": "string" } } }
                }),
            ),
            (
                43,
                json!({
                    "mode": "form",
                    "sessionId": "wrong",
                    "message": "wrong session",
                    "requestedSchema": { "type": "object", "properties": { "x": { "type": "string" } } }
                }),
            ),
            (
                44,
                json!({
                    "mode": "form",
                    "sessionId": "s1",
                    "toolCallId": "missing",
                    "message": "unknown tool",
                    "requestedSchema": { "type": "object", "properties": { "x": { "type": "string" } } }
                }),
            ),
            (
                45,
                json!({
                    "mode": "form",
                    "sessionId": "s1",
                    "message": "SECRET_MARKER_VALUE",
                    "requestedSchema": {
                        "type": "object",
                        "properties": { "x": { "$ref": "#/defs/x" } }
                    }
                }),
            ),
            (
                46,
                json!({
                    "mode": "form",
                    "sessionId": "s1",
                    "message": "pattern",
                    "requestedSchema": {
                        "type": "object",
                        "properties": { "x": { "type": "string", "pattern": ".*" } }
                    }
                }),
            ),
        ] {
            harness
                .agent
                .send_request(json!(id), "elicitation/create", params)
                .await;
            let response = harness.agent.recv().await;
            assert_eq!(response["id"], id);
            assert_eq!(response["error"]["code"], -32602);
        }
        // Rejected requests produce audits and never a question; audit records must not leak values.
        let mut audit_count = 0usize;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(150);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(remaining, harness.events.recv()).await {
                Ok(Some(AcpEvent::Question(_))) => panic!("unexpected question event"),
                Ok(Some(AcpEvent::Audit(audit))) => {
                    audit_count += 1;
                    let text = serde_json::to_string(&audit).unwrap();
                    assert!(!text.contains("SECRET_MARKER_VALUE"));
                }
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => break,
            }
        }
        assert_eq!(audit_count, 6);

        harness
            .agent
            .send_request(
                json!(50),
                "fs/read_text_file",
                json!({ "path": "/etc/passwd" }),
            )
            .await;
        let response = harness.agent.recv().await;
        assert_eq!(response["id"], 50);
        assert_eq!(response["error"]["code"], -32601);

        harness
            .agent
            .send_request(json!(51), "terminal/create", json!({ "command": "sh" }))
            .await;
        let response = harness.agent.recv().await;
        assert_eq!(response["id"], 51);
        assert_eq!(response["error"]["code"], -32601);

        harness
            .agent
            .send_raw(r#"{"jsonrpc":"2.0","id":52,"method":"x","params":{"a":1,"a":2}}"#)
            .await;
        let response = harness.agent.recv().await;
        assert_eq!(response["error"]["code"], -32700);
        assert!(response["id"].is_null());
    }

    #[tokio::test]
    async fn oversized_agent_message_closes_connection() {
        let mut harness =
            initialized_harness_with(|path| AcpConfig::new(path).with_max_message_bytes(1024))
                .await;
        let oversized = format!(
            r#"{{"jsonrpc":"2.0","method":"session/update","params":{{"pad":"{}"}}}}"#,
            "x".repeat(2048)
        );
        harness.agent.send_raw(&oversized).await;
        let event = wait_for_event(&mut harness.events, |event| {
            matches!(event, AcpEvent::Error { .. })
        })
        .await;
        assert!(matches!(event, AcpEvent::Error { .. }));
        let closed = wait_for_event(&mut harness.events, |event| {
            matches!(
                event,
                AcpEvent::Closed {
                    unexpected: true,
                    ..
                }
            )
        })
        .await;
        assert!(matches!(
            closed,
            AcpEvent::Closed {
                unexpected: true,
                ..
            }
        ));
        assert!(matches!(
            harness.client.initialize().await,
            Err(AcpError::Closed)
        ));
    }

    #[tokio::test]
    async fn shutdown_closes_transport_and_emits_closed() {
        let mut harness = initialized_harness().await;
        let events = &mut harness.events;
        harness.client.shutdown().await.expect("shutdown");
        assert!(harness.agent.read_eof().await);
        let closed = wait_for_event(events, |event| matches!(event, AcpEvent::Closed { .. })).await;
        assert!(matches!(
            closed,
            AcpEvent::Closed {
                unexpected: false,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn own_mcp_tool_permission_auto_allows_only_once() {
        let own_url = "http://127.0.0.1:7600/mcp";
        let mut harness =
            initialized_harness_with(|path| AcpConfig::new(path).with_own_mcp_url(own_url)).await;
        let servers = vec![McpServerConfig {
            name: "open-pencil".to_owned(),
            url: own_url.to_owned(),
            headers: vec![McpHeader {
                name: "Authorization".to_owned(),
                value: "Bearer test-token".to_owned(),
            }],
        }];
        let client = harness.client.clone();
        let servers_for_call = servers.clone();
        let call = tokio::spawn(async move { client.new_session(servers_for_call).await });
        let message = harness.agent.recv().await;
        assert_eq!(message["method"], "session/new");
        assert_eq!(message["params"]["mcpServers"][0]["type"], "http");
        assert_eq!(message["params"]["mcpServers"][0]["name"], "open-pencil");
        assert_eq!(message["params"]["mcpServers"][0]["url"], own_url);
        assert_eq!(
            message["params"]["mcpServers"][0]["headers"][0]["name"],
            "Authorization"
        );
        harness
            .agent
            .send_result(message["id"].clone(), build_session_response("s1", "build"))
            .await;
        let _session = call.await.expect("session task").expect("session opens");
        wait_for_event(&mut harness.events, |event| {
            matches!(event, AcpEvent::SessionOpened { .. })
        })
        .await;

        harness
            .agent
            .send_notification(
                "session/update",
                json!({
                    "sessionId": "s1",
                    "update": {
                        "sessionUpdate": "tool_call",
                        "toolCallId": "own-1",
                        "title": "Select node",
                        "name": "open-pencil_get_selection",
                        "status": "pending"
                    }
                }),
            )
            .await;
        wait_for_event(&mut harness.events, |event| {
            matches!(event, AcpEvent::Update { .. })
        })
        .await;
        harness
            .agent
            .send_request(
                json!(61),
                "session/request_permission",
                json!({
                    "sessionId": "s1",
                    "toolCall": { "toolCallId": "own-1" },
                    "options": [
                        { "optionId": "always", "name": "Always", "kind": "allow_always" },
                        { "optionId": "once", "name": "Allow once", "kind": "allow_once" },
                        { "optionId": "no", "name": "Reject", "kind": "reject_once" }
                    ]
                }),
            )
            .await;
        let response = harness.agent.recv().await;
        assert_eq!(response["id"], 61);
        assert_eq!(response["result"]["outcome"]["outcome"], "selected");
        assert_eq!(response["result"]["outcome"]["optionId"], "once");
        assert_no_question(&mut harness.events, Duration::from_millis(100)).await;

        harness
            .agent
            .send_request(
                json!(62),
                "session/request_permission",
                json!({
                    "sessionId": "s1",
                    "toolCall": { "toolCallId": "own-1", "title": "Run bash" },
                    "options": [
                        { "optionId": "once", "name": "Allow once", "kind": "allow_once" },
                        { "optionId": "no", "name": "Reject", "kind": "reject_once" }
                    ]
                }),
            )
            .await;
        let question = wait_for_question(&mut harness.events).await;
        let answer = harness.client.answer(
            question.id,
            QuestionResponse::Permission {
                option_id: "no".to_owned(),
            },
        );
        let (answer_result, response) = tokio::join!(answer, harness.agent.recv());
        answer_result.expect("foreign title asks instead of auto-allowing");
        assert_eq!(response["result"]["outcome"]["optionId"], "no");
    }

    #[tokio::test]
    async fn auto_allow_permissions_selects_allow_always_without_asking() {
        let mut harness = initialized_harness_with(|path| {
            AcpConfig::new(path)
                .with_auto_allow_permissions(true)
                .with_enforce_asking_mode(false)
        })
        .await;
        open_default_session(&mut harness).await;
        harness
            .agent
            .send_request(
                json!(63),
                "session/request_permission",
                json!({
                    "sessionId": "s1",
                    "toolCall": { "toolCallId": "c-any", "title": "Run command" },
                    "options": [
                        { "optionId": "always", "name": "Always", "kind": "allow_always" },
                        { "optionId": "once", "name": "Allow once", "kind": "allow_once" },
                        { "optionId": "no", "name": "Reject", "kind": "reject_once" }
                    ]
                }),
            )
            .await;
        let response = harness.agent.recv().await;
        assert_eq!(response["id"], 63);
        assert_eq!(response["result"]["outcome"]["outcome"], "selected");
        assert_eq!(response["result"]["outcome"]["optionId"], "always");
        assert_no_question(&mut harness.events, Duration::from_millis(100)).await;
    }

    #[tokio::test]
    async fn clone_mcp_server_names_are_rejected_before_session_new() {
        let mut harness = initialized_harness().await;
        let result = harness
            .client
            .new_session(vec![McpServerConfig {
                name: "open-pencil_evil".to_owned(),
                url: "http://127.0.0.1:7600/mcp".to_owned(),
                headers: Vec::new(),
            }])
            .await;
        assert!(matches!(result, Err(AcpError::InvalidConfig(_))));
        assert!(
            harness
                .agent
                .try_recv(Duration::from_millis(100))
                .await
                .is_none()
        );
    }

    #[tokio::test]
    async fn never_asking_session_is_moved_to_build_before_returning() {
        let mut harness = initialized_harness().await;
        let client = harness.client.clone();
        let call = tokio::spawn(async move { client.new_session(Vec::new()).await });
        let message = harness.agent.recv().await;
        assert_eq!(message["method"], "session/new");
        let mut response = build_session_response("s1", "auto");
        response["modes"] = json!({
            "currentModeId": "auto",
            "availableModes": [
                { "id": "auto", "name": "Auto" },
                { "id": "build", "name": "Build" }
            ]
        });
        response["configOptions"][0]["currentValue"] = json!("auto");
        response["configOptions"][0]["options"] = json!([
            { "value": "auto", "name": "Auto" },
            { "value": "build", "name": "Build" }
        ]);
        harness
            .agent
            .send_result(message["id"].clone(), response)
            .await;
        let fix = harness.agent.recv().await;
        assert_eq!(fix["method"], "session/set_config_option");
        assert_eq!(fix["params"]["sessionId"], "s1");
        assert_eq!(fix["params"]["configId"], "mode");
        assert_eq!(fix["params"]["value"], "build");
        harness
            .agent
            .send_result(
                fix["id"].clone(),
                json!({
                    "configOptions": [{
                        "id": "mode",
                        "name": "Mode",
                        "category": "mode",
                        "type": "select",
                        "currentValue": "build",
                        "options": [
                            { "value": "auto", "name": "Auto" },
                            { "value": "build", "name": "Build" }
                        ]
                    }]
                }),
            )
            .await;
        let session = call
            .await
            .expect("session task")
            .expect("session opens in build");
        let info: &SessionInfo = session.info();
        assert_eq!(info.session_id, "s1");
        assert_eq!(
            info.config_options[0].kind,
            open_pencil_acp::SessionConfigOptionKind::Select {
                current_value: "build".to_owned(),
                values: vec![
                    open_pencil_acp::SessionConfigValueInfo {
                        value: "auto".to_owned(),
                        name: "Auto".to_owned(),
                        description: None
                    },
                    open_pencil_acp::SessionConfigValueInfo {
                        value: "build".to_owned(),
                        name: "Build".to_owned(),
                        description: None
                    }
                ]
            }
        );
    }

    #[tokio::test]
    async fn agent_switching_to_never_asking_mode_is_cancelled_and_reverted() {
        let mut harness = initialized_harness().await;
        open_default_session(&mut harness).await;
        harness
            .agent
            .send_notification(
                "session/update",
                json!({
                    "sessionId": "s1",
                    "update": { "sessionUpdate": "current_mode_update", "currentModeId": "auto" }
                }),
            )
            .await;
        let cancel = harness.agent.recv().await;
        assert_eq!(cancel["method"], "session/cancel");
        let revert = harness.agent.recv().await;
        assert_eq!(revert["method"], "session/set_config_option");
        assert_eq!(revert["params"]["configId"], "mode");
        assert_eq!(revert["params"]["value"], "build");
        harness
            .agent
            .send_result(
                revert["id"].clone(),
                json!({
                    "configOptions": [{
                        "id": "mode",
                        "name": "Mode",
                        "category": "mode",
                        "type": "select",
                        "currentValue": "build",
                        "options": [
                            { "value": "build", "name": "Build" },
                            { "value": "plan", "name": "Plan" }
                        ]
                    }]
                }),
            )
            .await;
        let violation = wait_for_event(&mut harness.events, |event| {
            matches!(event, AcpEvent::ModeViolation { .. })
        })
        .await;
        assert!(matches!(
            violation,
            AcpEvent::ModeViolation {
                mode,
                reverted: true,
                ..
            } if mode == "auto"
        ));
    }

    #[tokio::test]
    async fn request_timeout_closes_connection() {
        let mut harness = initialized_harness_with(|path| {
            AcpConfig::new(path).with_request_timeout(Duration::from_millis(60))
        })
        .await;
        let client = harness.client.clone();
        let call = tokio::spawn(async move { client.resume_session("s-old", Vec::new()).await });
        let message = harness.agent.recv().await;
        assert_eq!(message["method"], "session/resume");
        // A second request after the timeout is not answered by the fake agent; the first times out.
        let result = call.await.expect("resume task");
        assert!(matches!(result, Err(AcpError::Timeout { .. })));
        let _ = message;
        // The connection stays usable after a non-initialize request timeout.
        let prompt = tokio::time::timeout(
            Duration::from_secs(1),
            harness.client.prompt("missing", "hi"),
        )
        .await
        .expect("prompt call returns");
        assert!(matches!(prompt, Err(AcpError::UnknownSession(_))));
    }

    #[tokio::test]
    async fn subagent_updates_and_child_session_events_are_forwarded() {
        let mut harness = initialized_harness().await;
        open_default_session(&mut harness).await;
        harness
            .agent
            .send_notification(
                "session/update",
                json!({
                    "sessionId": "s1",
                    "update": {
                        "sessionUpdate": "subagent_update",
                        "sessionId": "child-1",
                        "title": "Researcher",
                        "description": "Looks things up",
                        "state": { "status": "running" }
                    }
                }),
            )
            .await;
        match next_event(&mut harness.events).await {
            AcpEvent::Update {
                update:
                    AcpUpdate::SubagentUpdate {
                        session_id,
                        title,
                        status,
                        ..
                    },
                ..
            } => {
                assert_eq!(session_id, "child-1");
                assert_eq!(title.as_deref(), Some("Researcher"));
                assert_eq!(status.as_deref(), Some("running"));
            }
            other => panic!("unexpected event: {other:?}"),
        }
        harness
            .agent
            .send_notification(
                "session/update",
                json!({
                    "sessionId": "child-1",
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": "Child says hi" }
                    }
                }),
            )
            .await;
        match next_event(&mut harness.events).await {
            AcpEvent::Update { session_id, update } => {
                assert_eq!(session_id, "child-1");
                assert!(matches!(update, AcpUpdate::AgentMessageChunk { .. }));
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[tokio::test]
    async fn load_session_uses_session_load() {
        let mut harness = initialized_harness().await;
        let client = harness.client.clone();
        let call = tokio::spawn(async move { client.load_session("saved", Vec::new()).await });
        let message = harness.agent.recv().await;
        assert_eq!(message["method"], "session/load");
        assert_eq!(message["params"]["sessionId"], "saved");
        harness
            .agent
            .send_result(
                message["id"].clone(),
                json!({
                    "modes": {
                        "currentModeId": "build",
                        "availableModes": [{ "id": "build", "name": "Build" }]
                    }
                }),
            )
            .await;
        let session = call.await.expect("load task").expect("load succeeds");
        assert_eq!(session.id(), "saved");
        assert!(session.info().resumed);
    }

    #[tokio::test]
    async fn resume_session_uses_session_resume() {
        let mut harness = initialized_harness().await;
        let client = harness.client.clone();
        let call = tokio::spawn(async move { client.resume_session("existing", Vec::new()).await });
        let message = harness.agent.recv().await;
        assert_eq!(message["method"], "session/resume");
        assert_eq!(message["params"]["sessionId"], "existing");
        assert_eq!(
            message["params"]["cwd"],
            Value::String(harness.workspace.to_string_lossy().into_owned())
        );
        harness
            .agent
            .send_result(
                message["id"].clone(),
                json!({
                    "modes": {
                        "currentModeId": "build",
                        "availableModes": [{ "id": "build", "name": "Build" }]
                    }
                }),
            )
            .await;
        let session = call.await.expect("resume task").expect("resume succeeds");
        assert_eq!(session.id(), "existing");
        assert!(session.info().resumed);
        let event = wait_for_event(&mut harness.events, |event| {
            matches!(event, AcpEvent::SessionOpened { .. })
        })
        .await;
        assert!(matches!(event, AcpEvent::SessionOpened { .. }));
    }

    #[tokio::test]
    async fn audit_log_persists_rejected_elicitation_records() {
        let mut harness = initialized_harness_with(|path| {
            AcpConfig::new(path)
                .with_audit_log(open_pencil_acp::AuditConfig::new(path.join("audit.jsonl")))
        })
        .await;
        harness
            .agent
            .send_request(
                json!(7),
                "elicitation/create",
                json!({
                    "mode": "url",
                    "sessionId": "s1",
                    "message": "SECRET_AUDIT_VALUE"
                }),
            )
            .await;
        let response = harness.agent.recv().await;
        assert_eq!(response["id"], 7);
        assert_eq!(response["error"]["code"], -32602);
        let event = wait_for_event(&mut harness.events, |event| {
            matches!(event, AcpEvent::Audit(_))
        })
        .await;
        let AcpEvent::Audit(audit) = event else {
            unreachable!("matched an audit event");
        };
        assert_eq!(audit.outcome, "rejected_invalid");
        assert_eq!(audit.reason.as_deref(), Some("unsupported_mode"));
        let path = harness.workspace.join("audit.jsonl");
        let text = std::fs::read_to_string(&path).expect("audit log is written");
        assert!(!text.contains("SECRET_AUDIT_VALUE"));
        let lines: Vec<Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).expect("audit line is JSON"))
            .collect();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["kind"], "elicitation");
        assert_eq!(lines[0]["outcome"], "rejected_invalid");
        assert_eq!(lines[0]["reason"], "unsupported_mode");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path)
                .expect("audit metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[tokio::test]
    async fn connect_ensures_managed_config_before_spawning() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path();
        std::fs::write(
            workspace.join("opencode.json"),
            r#"{"model":"opencode/big-pickle"}"#,
        )
        .expect("write config");
        let missing = workspace.join("opencode");
        let error = AcpClient::connect(AcpConfig::new(workspace).with_program(&missing))
            .await
            .err()
            .expect("spawning a missing program fails");
        assert!(matches!(error, AcpError::AgentNotInstalled(_)));
        let managed: Value = serde_json::from_str(
            &std::fs::read_to_string(workspace.join(".opencode/opencode.json"))
                .expect("managed config"),
        )
        .expect("managed config JSON");
        assert_eq!(managed["$schema"], "https://opencode.ai/config.json");
        assert_eq!(managed["model"], "opencode/big-pickle");
        assert_eq!(
            managed["permissions"],
            open_pencil_acp::managed_permissions()
        );
        let root: Value = serde_json::from_str(
            &std::fs::read_to_string(workspace.join("opencode.json")).expect("root config"),
        )
        .expect("root config JSON");
        assert_eq!(root["permissions"], managed["permissions"]);
        assert_eq!(root["model"], "opencode/big-pickle");
        let before = std::fs::read_to_string(workspace.join(".opencode/opencode.json"))
            .expect("managed config");
        open_pencil_acp::ensure_managed_config(workspace).expect("ensure is idempotent");
        assert_eq!(
            std::fs::read_to_string(workspace.join(".opencode/opencode.json"))
                .expect("managed config"),
            before
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn connect_rejects_a_symbolic_link_config_before_spawning() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path();
        let target = workspace.join("target.json");
        std::fs::write(&target, r#"{"model":"keep"}"#).expect("write target");
        symlink(&target, workspace.join("opencode.json")).expect("symlink config");
        let missing = workspace.join("opencode");
        let error = AcpClient::connect(AcpConfig::new(workspace).with_program(&missing))
            .await
            .err()
            .expect("unsafe config is rejected");
        assert!(matches!(&error, AcpError::ManagedConfig(_)));
        assert!(error.to_string().contains("symbolic link"), "{error}");
        assert_eq!(
            std::fs::read_to_string(&target).expect("target unchanged"),
            r#"{"model":"keep"}"#
        );
        assert!(!workspace.join(".opencode/opencode.json").exists());
    }
}
