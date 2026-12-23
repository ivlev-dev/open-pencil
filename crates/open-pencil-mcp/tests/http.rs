//! Loopback `HTTP` transport tests.

#[cfg(test)]
mod tests {
    use std::io::{ErrorKind, Read, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    use open_pencil_mcp::{FileConsentDecision, McpConfig, McpHttpServer};
    use open_pencil_protocol::{
        INVALID_REQUEST, MCP_PROTOCOL_VERSION, PARSE_ERROR, REQUEST_CANCELLED, UNAUTHORIZED,
    };
    use open_pencil_tools::TOOL_ACCESS_DENIED;
    use serde_json::{Value, json};
    use tempfile::TempDir;

    const IO_TIMEOUT: Duration = Duration::from_secs(5);

    struct TestResponse {
        status: u16,
        headers: String,
        body: String,
    }

    impl TestResponse {
        fn json(&self) -> Value {
            serde_json::from_str(&self.body).unwrap()
        }

        fn has_header(&self, expected: &str) -> bool {
            self.headers
                .to_ascii_lowercase()
                .contains(&expected.to_ascii_lowercase())
        }
    }

    fn start_server() -> (TempDir, McpHttpServer) {
        let root = tempfile::tempdir().unwrap();
        let server = McpHttpServer::bind(McpConfig::new().with_root(root.path())).unwrap();
        (root, server)
    }

    fn request(addr: SocketAddr, raw: &str) -> TestResponse {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream.set_read_timeout(Some(IO_TIMEOUT)).unwrap();
        stream.set_write_timeout(Some(IO_TIMEOUT)).unwrap();
        stream.write_all(raw.as_bytes()).unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        parse_response(&bytes)
    }

    fn parse_response(bytes: &[u8]) -> TestResponse {
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        let mut lines = head.split("\r\n");
        let status_line = lines.next().unwrap();
        let status: u16 = status_line.split(' ').nth(1).unwrap().parse().unwrap();
        let headers = lines.collect::<Vec<&str>>().join("\r\n");
        TestResponse {
            status,
            headers,
            body: body.to_owned(),
        }
    }

    fn post(
        addr: SocketAddr,
        target: &str,
        token: Option<&str>,
        content_type: &str,
        body: &str,
    ) -> TestResponse {
        let mut raw = format!("POST {target} HTTP/1.1\r\nHost: {addr}\r\n");
        if let Some(token) = token {
            raw.push_str(&format!("Authorization: Bearer {token}\r\n"));
        }
        raw.push_str(&format!(
            "Content-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ));
        request(addr, &raw)
    }

    fn mcp_post(addr: SocketAddr, token: &str, body: &str) -> TestResponse {
        post(addr, "/mcp", Some(token), "application/json", body)
    }

    fn rpc(addr: SocketAddr, token: &str, id: i64, method: &str, params: Option<Value>) -> Value {
        let message = match params {
            Some(params) => {
                json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
            }
            None => json!({"jsonrpc": "2.0", "id": id, "method": method}),
        };
        let response = mcp_post(addr, token, &message.to_string());
        assert_eq!(response.status, 200);
        response.json()
    }

    fn initialize(server: &McpHttpServer) -> Value {
        let addr = server.address();
        let token = server.token().to_owned();
        let response = rpc(
            addr,
            &token,
            1,
            "initialize",
            Some(json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "http-test", "version": "0.1"}
            })),
        );
        let notification = mcp_post(
            addr,
            &token,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        );
        assert_eq!(notification.status, 202);
        assert!(notification.body.is_empty());
        response
    }

    #[test]
    fn bind_reports_loopback_address_and_discovery_without_token() {
        let (_root, server) = start_server();
        let addr = server.address();
        assert!(addr.ip().is_loopback());
        assert_ne!(addr.port(), 0);
        assert_eq!(server.mcp_url(), format!("http://{addr}/mcp"));
        let token = server.token();
        assert_eq!(token.len(), 64);
        assert!(token.bytes().all(|byte| byte.is_ascii_hexdigit()));

        for path in ["/health", "/discovery"] {
            let response = request(
                addr,
                &format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"),
            );
            assert_eq!(response.status, 200);
            assert!(response.has_header("Content-Type: application/json"));
            let body = response.json();
            assert_eq!(body["name"], "open-pencil");
            assert_eq!(body["protocol_version"], MCP_PROTOCOL_VERSION);
            assert_eq!(body["mcp_url"], server.mcp_url());
            assert!(!response.body.contains(token));
        }

        let non_loopback: SocketAddr = "0.0.0.0:0".parse().unwrap();
        assert!(McpHttpServer::bind_addr(McpConfig::new(), non_loopback).is_err());
    }

    #[test]
    fn auth_rejects_missing_and_wrong_token_and_accepts_bearer() {
        let (_root, server) = start_server();
        let addr = server.address();
        let token = server.token().to_owned();
        let initialize_body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {"protocolVersion": "2024-11-05"}
        })
        .to_string();

        let missing = post(addr, "/mcp", None, "application/json", &initialize_body);
        assert_eq!(missing.status, 401);
        assert!(missing.has_header("WWW-Authenticate: Bearer"));
        let error = missing.json();
        assert_eq!(error["error"]["code"], UNAUTHORIZED);
        assert_eq!(error["id"], Value::Null);

        let wrong = post(
            addr,
            "/mcp",
            Some("wrong-token"),
            "application/json",
            &initialize_body,
        );
        assert_eq!(wrong.status, 401);
        assert_eq!(wrong.json()["error"]["code"], UNAUTHORIZED);

        let accepted = post(
            addr,
            "/mcp",
            Some(&token),
            "application/json; charset=utf-8",
            &initialize_body,
        );
        assert_eq!(accepted.status, 200);
        assert!(accepted.has_header("Content-Type: application/json"));
        assert_eq!(accepted.json()["result"]["protocolVersion"], "2024-11-05");
    }

    #[test]
    fn http_serves_mcp_session_lifecycle() {
        let (_root, server) = start_server();
        let addr = server.address();
        let token = server.token().to_owned();
        let init = initialize(&server);
        assert_eq!(init["result"]["serverInfo"]["name"], "open-pencil");
        assert!(init["result"]["capabilities"]["tools"].is_object());
        assert!(init["result"]["capabilities"]["resources"].is_object());
        assert!(init["result"]["capabilities"]["prompts"].is_object());

        let listed = rpc(addr, &token, 2, "tools/list", None);
        let names: Vec<&str> = listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        assert!(names.contains(&"create_node"));
        assert!(names.contains(&"render_png"));

        let created = rpc(
            addr,
            &token,
            3,
            "tools/call",
            Some(json!({
                "name": "create_node",
                "arguments": {
                    "kind": "rectangle",
                    "name": "HttpBox",
                    "width": 40.0,
                    "height": 30.0
                }
            })),
        );
        assert_eq!(created["result"]["isError"], Value::Null);
        let text = created["result"]["content"][0]["text"].as_str().unwrap();
        let node: Value = serde_json::from_str(text).unwrap();
        assert_eq!(node["name"], "HttpBox");

        let resources = rpc(addr, &token, 4, "resources/list", None);
        assert_eq!(
            resources["result"]["resources"].as_array().unwrap().len(),
            3
        );
        let prompts = rpc(addr, &token, 5, "prompts/list", None);
        assert_eq!(prompts["result"]["prompts"].as_array().unwrap().len(), 2);

        let unknown_notification = mcp_post(
            addr,
            &token,
            r#"{"jsonrpc":"2.0","method":"notifications/progress","params":{}}"#,
        );
        assert_eq!(unknown_notification.status, 202);
        assert!(unknown_notification.body.is_empty());
    }

    #[test]
    fn http_rejects_malformed_and_oversized_requests() {
        let root = tempfile::tempdir().unwrap();
        let server = McpHttpServer::bind(
            McpConfig::new()
                .with_root(root.path())
                .with_max_message_bytes(128),
        )
        .unwrap();
        let addr = server.address();
        let token = server.token().to_owned();

        let invalid_json = mcp_post(addr, &token, "{not json");
        assert_eq!(invalid_json.status, 400);
        let error = invalid_json.json();
        assert_eq!(error["error"]["code"], PARSE_ERROR);
        assert_eq!(error["id"], Value::Null);

        let wrong_type = post(addr, "/mcp", Some(&token), "text/plain", "{}");
        assert_eq!(wrong_type.status, 415);
        assert_eq!(wrong_type.json()["error"]["code"], INVALID_REQUEST);

        let missing_length = request(
            addr,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n"
            ),
        );
        assert_eq!(missing_length.status, 400);
        assert_eq!(missing_length.json()["error"]["code"], INVALID_REQUEST);

        let invalid_length = request(
            addr,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: abc\r\nConnection: close\r\n\r\n"
            ),
        );
        assert_eq!(invalid_length.status, 400);
        assert_eq!(invalid_length.json()["error"]["code"], INVALID_REQUEST);

        let negative_length = request(
            addr,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: -5\r\nConnection: close\r\n\r\n"
            ),
        );
        assert_eq!(negative_length.status, 400);

        let oversize = request(
            addr,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: 1000\r\nConnection: close\r\n\r\n"
            ),
        );
        assert_eq!(oversize.status, 413);
        let error = oversize.json();
        assert_eq!(error["error"]["code"], PARSE_ERROR);
        assert!(
            error["error"]["message"]
                .as_str()
                .unwrap()
                .contains("limit")
        );

        let wrong_method = request(
            addr,
            &format!(
                "GET /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
            ),
        );
        assert_eq!(wrong_method.status, 405);
        assert!(wrong_method.has_header("Allow: POST"));

        let wrong_discovery_method = request(
            addr,
            &format!("POST /health HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"),
        );
        assert_eq!(wrong_discovery_method.status, 405);
        assert!(wrong_discovery_method.has_header("Allow: GET"));

        let not_found = request(
            addr,
            &format!("GET /nope HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"),
        );
        assert_eq!(not_found.status, 404);
        assert_eq!(not_found.json()["error"]["code"], INVALID_REQUEST);
    }

    #[test]
    fn shutdown_stops_listener_and_is_idempotent() {
        let (_root, mut server) = start_server();
        let addr = server.address();
        let health = request(
            addr,
            &format!("GET /health HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"),
        );
        assert_eq!(health.status, 200);

        server.shutdown();
        server.shutdown();
        assert!(TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_err());
    }

    enum SseEvent {
        Event { event: String, data: String },
        Comment(String),
    }

    #[derive(Debug)]
    enum SseReadError {
        Timeout,
        Closed,
    }

    struct SseClient {
        stream: TcpStream,
        buffer: Vec<u8>,
        status: u16,
        headers: String,
    }

    impl SseClient {
        fn connect(addr: SocketAddr, token: Option<&str>) -> Self {
            let mut stream = TcpStream::connect(addr).unwrap();
            stream.set_read_timeout(Some(IO_TIMEOUT)).unwrap();
            stream.set_write_timeout(Some(IO_TIMEOUT)).unwrap();
            let mut raw = format!(
                "GET /sse HTTP/1.1\r\nHost: {addr}\r\nAccept: text/event-stream\r\nConnection: keep-alive\r\n"
            );
            if let Some(token) = token {
                raw.push_str(&format!("Authorization: Bearer {token}\r\n"));
            }
            raw.push_str("\r\n");
            stream.write_all(raw.as_bytes()).unwrap();
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 4096];
            let header_end = loop {
                let count = stream.read(&mut chunk).unwrap_or(0);
                if count == 0 {
                    break None;
                }
                buffer.extend_from_slice(&chunk[..count]);
                if let Some(index) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
                    break Some(index);
                }
            };
            let index = header_end.expect("SSE response headers");
            let head = String::from_utf8(buffer[..index].to_vec()).unwrap();
            let rest = buffer[index + 4..].to_vec();
            let mut lines = head.split("\r\n");
            let status = lines
                .next()
                .unwrap()
                .split(' ')
                .nth(1)
                .unwrap()
                .parse()
                .unwrap();
            let headers = lines.collect::<Vec<&str>>().join("\r\n");
            Self {
                stream,
                buffer: rest,
                status,
                headers,
            }
        }

        fn next_event(&mut self, timeout: Duration) -> Result<SseEvent, SseReadError> {
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(index) = self.buffer.windows(2).position(|window| window == b"\n\n") {
                    let block = String::from_utf8(self.buffer[..index].to_vec()).unwrap();
                    self.buffer.drain(..index + 2);
                    return Ok(parse_sse_block(&block));
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(SseReadError::Timeout);
                }
                self.stream
                    .set_read_timeout(Some(remaining.min(Duration::from_millis(50))))
                    .unwrap();
                let mut chunk = [0u8; 4096];
                match self.stream.read(&mut chunk) {
                    Ok(0) => return Err(SseReadError::Closed),
                    Ok(count) => self.buffer.extend_from_slice(&chunk[..count]),
                    Err(error)
                        if matches!(
                            error.kind(),
                            ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
                        ) =>
                    {
                        if Instant::now() >= deadline {
                            return Err(SseReadError::Timeout);
                        }
                    }
                    Err(_) => return Err(SseReadError::Closed),
                }
            }
        }
    }

    fn parse_sse_block(block: &str) -> SseEvent {
        let mut event = String::from("message");
        let mut data_lines = Vec::new();
        let mut comment = None;
        for line in block.lines() {
            if let Some(rest) = line.strip_prefix(':') {
                comment = Some(rest.trim().to_owned());
            } else if let Some(value) = line.strip_prefix("event:") {
                event = value.trim().to_owned();
            } else if let Some(value) = line.strip_prefix("data:") {
                data_lines.push(value.strip_prefix(' ').unwrap_or(value).to_owned());
            }
        }
        if let Some(comment) = comment
            && data_lines.is_empty()
        {
            return SseEvent::Comment(comment);
        }
        SseEvent::Event {
            event,
            data: data_lines.join("\n"),
        }
    }

    fn parse_sse_body(body: &str) -> Vec<SseEvent> {
        body.split("\n\n")
            .filter(|block| !block.is_empty())
            .map(parse_sse_block)
            .collect()
    }

    #[test]
    fn discovery_reports_transports_and_sse_url() {
        let (_root, server) = start_server();
        let addr = server.address();
        let response = request(
            addr,
            &format!("GET /health HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"),
        );
        assert_eq!(response.status, 200);
        let body = response.json();
        assert_eq!(
            body["transports"],
            json!(["streamable-http", "sse", "websocket"])
        );
        assert_eq!(body["sse_url"], server.sse_url());
        assert_eq!(body["ws_url"], server.ws_url());
        assert_eq!(server.sse_url(), format!("http://{addr}/sse"));
        assert_eq!(server.ws_url(), format!("ws://{addr}/ws"));
    }

    #[test]
    fn http_streams_progress_notifications_on_accept_event_stream() {
        let (_root, server) = start_server();
        let addr = server.address();
        let token = server.token().to_owned();
        initialize(&server);
        let body = json!({
            "jsonrpc": "2.0",
            "id": 60,
            "method": "tools/call",
            "params": {
                "name": "create_node",
                "arguments": {
                    "kind": "rectangle",
                    "name": "ProgressBox",
                    "width": 25.0,
                    "height": 15.0
                },
                "_meta": {"progressToken": 42}
            }
        })
        .to_string();
        let raw = format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nAccept: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let response = request(addr, &raw);
        assert_eq!(response.status, 200);
        assert!(response.has_header("Content-Type: text/event-stream"));
        let events = parse_sse_body(&response.body);
        let mut notifications = Vec::new();
        let mut final_response = None;
        for event in events {
            let SseEvent::Event { event, data } = event else {
                continue;
            };
            assert_eq!(event, "message");
            let value: Value = serde_json::from_str(&data).unwrap();
            if value["method"] == "notifications/progress" {
                notifications.push(value);
            } else {
                final_response = Some(value);
            }
        }
        assert!(notifications.len() >= 2);
        assert_eq!(notifications[0]["params"]["progressToken"], 42);
        assert_eq!(notifications[0]["params"]["progress"], 0.0);
        assert_eq!(notifications.last().unwrap()["params"]["progress"], 1.0);
        let response = final_response.expect("final JSON-RPC response event");
        assert_eq!(response["id"], 60);
        assert!(response["result"]["content"].is_array());
    }

    #[test]
    fn sse_transport_handshake_heartbeat_post_events_and_close() {
        let root = tempfile::tempdir().unwrap();
        let mut server = McpHttpServer::bind(
            McpConfig::new()
                .with_root(root.path())
                .with_sse_heartbeat_interval(Duration::from_millis(25)),
        )
        .unwrap();
        let addr = server.address();
        let token = server.token().to_owned();
        initialize(&server);

        let missing_auth = request(
            addr,
            &format!("GET /sse HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"),
        );
        assert_eq!(missing_auth.status, 401);
        assert_eq!(missing_auth.json()["error"]["code"], UNAUTHORIZED);

        let mut client = SseClient::connect(addr, Some(&token));
        assert_eq!(client.status, 200);
        assert!(
            client
                .headers
                .to_ascii_lowercase()
                .contains("content-type: text/event-stream")
        );
        assert!(
            client
                .headers
                .to_ascii_lowercase()
                .contains("cache-control: no-cache")
        );
        let endpoint = loop {
            match client.next_event(Duration::from_secs(2)).unwrap() {
                SseEvent::Event { event, data } => {
                    assert_eq!(event, "endpoint");
                    break data;
                }
                SseEvent::Comment(_) => {}
            }
        };
        let session_id = endpoint
            .strip_prefix("/messages?sessionId=")
            .expect("endpoint event carries session URL")
            .to_owned();
        assert_eq!(session_id.len(), 32);
        assert!(session_id.bytes().all(|byte| byte.is_ascii_hexdigit()));

        let mut saw_heartbeat = false;
        while !saw_heartbeat {
            match client.next_event(Duration::from_secs(1)).unwrap() {
                SseEvent::Comment(text) if text.contains("heartbeat") => saw_heartbeat = true,
                SseEvent::Comment(_) => {}
                SseEvent::Event { .. } => panic!("unexpected event before POST /messages"),
            }
        }

        let message = json!({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "tools/call",
            "params": {
                "name": "create_node",
                "arguments": {
                    "kind": "rectangle",
                    "name": "SseBox",
                    "width": 15.0,
                    "height": 10.0
                },
                "_meta": {"progressToken": "sse-token"}
            }
        })
        .to_string();
        let posted = post(
            addr,
            &format!("/messages?sessionId={session_id}"),
            Some(&token),
            "application/json",
            &message,
        );
        assert_eq!(posted.status, 202);
        assert!(posted.body.is_empty());

        let missing_session = post(
            addr,
            "/messages",
            Some(&token),
            "application/json",
            &message,
        );
        assert_eq!(missing_session.status, 400);
        let unknown_session = post(
            addr,
            "/messages?sessionId=deadbeef",
            Some(&token),
            "application/json",
            &message,
        );
        assert_eq!(unknown_session.status, 404);
        let wrong_method = request(
            addr,
            &format!(
                "GET /messages HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
            ),
        );
        assert_eq!(wrong_method.status, 405);
        assert!(wrong_method.has_header("Allow: POST"));

        let mut progress = Vec::new();
        let response = loop {
            match client.next_event(Duration::from_secs(2)).unwrap() {
                SseEvent::Comment(_) => {}
                SseEvent::Event { event, data } => {
                    assert_eq!(event, "message");
                    let value: Value = serde_json::from_str(&data).unwrap();
                    if value["method"] == "notifications/progress" {
                        progress.push(value);
                        continue;
                    }
                    break value;
                }
            }
        };
        assert_eq!(response["id"], 99);
        let created: Value =
            serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(created["name"], "SseBox");
        assert!(progress.len() >= 2);
        assert_eq!(progress[0]["params"]["progressToken"], "sse-token");
        assert_eq!(progress[0]["params"]["progress"], 0.0);
        assert_eq!(progress.last().unwrap()["params"]["progress"], 1.0);

        server.shutdown();
        let deadline = Instant::now() + Duration::from_secs(1);
        let mut closed = false;
        while Instant::now() < deadline {
            match client.next_event(Duration::from_millis(50)) {
                Ok(_) => {}
                Err(SseReadError::Closed) => {
                    closed = true;
                    break;
                }
                Err(SseReadError::Timeout) => {}
            }
        }
        assert!(closed, "SSE stream must close on shutdown");
    }

    #[test]
    fn http_cancels_active_request_and_pre_cancelled_request() {
        let root = tempfile::tempdir().unwrap();
        let server = McpHttpServer::bind(
            McpConfig::new()
                .with_root(root.path())
                .with_file_consent_callback(|_| {
                    thread::sleep(Duration::from_millis(150));
                    FileConsentDecision::AllowOnce
                }),
        )
        .unwrap();
        let addr = server.address();
        let token = server.token().to_owned();
        initialize(&server);

        let body = json!({
            "jsonrpc": "2.0",
            "id": 40,
            "method": "tools/call",
            "params": {"name": "export_png", "arguments": {"output": "cancel.png"}}
        })
        .to_string();
        let call_addr = addr;
        let call_token = token.clone();
        let handle = thread::spawn(move || mcp_post(call_addr, &call_token, &body));
        thread::sleep(Duration::from_millis(30));
        let cancelled = mcp_post(
            addr,
            &token,
            r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":40,"reason":"stop"}}"#,
        );
        assert_eq!(cancelled.status, 202);
        let response = handle.join().unwrap();
        assert_eq!(response.status, 200);
        let body = response.json();
        assert_eq!(body["id"], 40);
        assert_eq!(body["error"]["code"], REQUEST_CANCELLED);
        assert!(!root.path().join("cancel.png").exists());

        let pre_cancel = mcp_post(
            addr,
            &token,
            r#"{"jsonrpc":"2.0","method":"$/cancelRequest","params":{"id":41}}"#,
        );
        assert_eq!(pre_cancel.status, 202);
        let ping = rpc(addr, &token, 41, "ping", None);
        assert_eq!(ping["error"]["code"], REQUEST_CANCELLED);

        let missing_auth = post(
            addr,
            "/messages?sessionId=deadbeef",
            None,
            "application/json",
            "{}",
        );
        assert_eq!(missing_auth.status, 401);
    }

    #[test]
    fn http_file_consent_denies_and_times_out() {
        let root = tempfile::tempdir().unwrap();
        let denied = McpHttpServer::bind(
            McpConfig::new()
                .with_root(root.path())
                .with_file_consent_callback(|_| FileConsentDecision::Deny),
        )
        .unwrap();
        initialize(&denied);
        let response = rpc(
            denied.address(),
            denied.token(),
            2,
            "tools/call",
            Some(json!({"name": "export_png", "arguments": {"output": "denied.png"}})),
        );
        assert_eq!(response["error"]["code"], TOOL_ACCESS_DENIED);
        assert_eq!(response["error"]["data"]["reason"], "denied");
        assert_eq!(response["error"]["data"]["access"], "write");
        assert!(!root.path().join("denied.png").exists());

        let timed_out = McpHttpServer::bind(
            McpConfig::new()
                .with_root(root.path())
                .with_consent_timeout(Duration::from_millis(20))
                .with_file_consent_callback(|_| {
                    thread::sleep(Duration::from_millis(120));
                    FileConsentDecision::AllowOnce
                }),
        )
        .unwrap();
        initialize(&timed_out);
        let response = rpc(
            timed_out.address(),
            timed_out.token(),
            2,
            "tools/call",
            Some(json!({"name": "export_png", "arguments": {"output": "timeout.png"}})),
        );
        assert_eq!(response["error"]["code"], TOOL_ACCESS_DENIED);
        assert_eq!(response["error"]["data"]["reason"], "timeout");
        assert!(!root.path().join("timeout.png").exists());
    }

    #[test]
    fn http_file_consent_allow_session_is_cached() {
        let root = tempfile::tempdir().unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let callback_calls = Arc::clone(&calls);
        let server = McpHttpServer::bind(
            McpConfig::new()
                .with_root(root.path())
                .with_file_consent_callback(move |_| {
                    callback_calls.fetch_add(1, Ordering::SeqCst);
                    FileConsentDecision::AllowSession
                }),
        )
        .unwrap();
        let addr = server.address();
        let token = server.token().to_owned();
        initialize(&server);
        let created = rpc(
            addr,
            &token,
            2,
            "tools/call",
            Some(json!({
                "name": "create_node",
                "arguments": {
                    "kind": "rectangle",
                    "name": "HttpConsentBox",
                    "width": 20.0,
                    "height": 20.0
                }
            })),
        );
        assert!(created["result"].is_object());
        for id in [3, 4] {
            let exported = rpc(
                addr,
                &token,
                id,
                "tools/call",
                Some(json!({
                    "name": "export_png",
                    "arguments": {"output": "ok.png"}
                })),
            );
            assert!(exported["result"].is_object());
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(root.path().join("ok.png").exists());
    }

    fn get(addr: SocketAddr, target: &str, token: Option<&str>) -> TestResponse {
        let mut raw = format!("GET {target} HTTP/1.1\r\nHost: {addr}\r\n");
        if let Some(token) = token {
            raw.push_str(&format!("Authorization: Bearer {token}\r\n"));
        }
        raw.push_str("Connection: close\r\n\r\n");
        request(addr, &raw)
    }

    fn wait_for_pending(addr: SocketAddr, token: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let response = get(addr, "/consent", Some(token));
            assert_eq!(response.status, 200);
            let body = response.json();
            let pending = body["pending"].as_array().unwrap();
            if let Some(first) = pending.first() {
                return first.clone();
            }
            assert!(
                Instant::now() < deadline,
                "pending consent request did not appear"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn resolve_consent(
        addr: SocketAddr,
        token: &str,
        request_id: &str,
        decision: &str,
    ) -> TestResponse {
        let body = json!({"request_id": request_id, "decision": decision}).to_string();
        post(addr, "/consent", Some(token), "application/json", &body)
    }

    #[derive(Debug)]
    struct WsServerFrame {
        opcode: u8,
        payload: Vec<u8>,
    }

    #[derive(Debug)]
    enum WsReadError {
        Timeout,
        Closed,
    }

    struct WsClient {
        stream: TcpStream,
        buffer: Vec<u8>,
        status: u16,
        headers: String,
    }

    impl WsClient {
        fn connect(addr: SocketAddr, token: Option<&str>) -> Self {
            let key = "dGhlIHNhbXBsZSBub25jZQ==";
            let mut raw = format!(
                "GET /ws HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\n"
            );
            if let Some(token) = token {
                raw.push_str(&format!("Authorization: Bearer {token}\r\n"));
            }
            raw.push_str("\r\n");
            let mut stream = TcpStream::connect(addr).unwrap();
            stream.set_read_timeout(Some(IO_TIMEOUT)).unwrap();
            stream.set_write_timeout(Some(IO_TIMEOUT)).unwrap();
            stream.write_all(raw.as_bytes()).unwrap();
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 4096];
            let header_end = loop {
                let count = stream.read(&mut chunk).unwrap_or(0);
                if count == 0 {
                    break None;
                }
                buffer.extend_from_slice(&chunk[..count]);
                if let Some(index) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
                    break Some(index);
                }
            };
            let index = header_end.expect("WebSocket response headers");
            let head = String::from_utf8(buffer[..index].to_vec()).unwrap();
            let rest = buffer[index + 4..].to_vec();
            let mut lines = head.split("\r\n");
            let status = lines
                .next()
                .unwrap()
                .split(' ')
                .nth(1)
                .unwrap()
                .parse()
                .unwrap();
            let headers = lines.collect::<Vec<&str>>().join("\r\n");
            Self {
                stream,
                buffer: rest,
                status,
                headers,
            }
        }

        fn send_frame(&mut self, opcode: u8, payload: &[u8], fin: bool) {
            let mask = [0x37u8, 0xfa, 0x21, 0x3d];
            let mut frame = Vec::new();
            frame.push((if fin { 0x80 } else { 0 }) | opcode);
            let len = payload.len();
            if len <= 125 {
                frame.push(0x80 | u8::try_from(len).unwrap());
            } else if len <= usize::from(u16::MAX) {
                frame.push(0x80 | 126);
                frame.extend_from_slice(&u16::try_from(len).unwrap().to_be_bytes());
            } else {
                frame.push(0x80 | 127);
                frame.extend_from_slice(&u64::try_from(len).unwrap().to_be_bytes());
            }
            frame.extend_from_slice(&mask);
            for (index, byte) in payload.iter().enumerate() {
                frame.push(byte ^ mask[index % 4]);
            }
            self.stream.write_all(&frame).unwrap();
            self.stream.flush().unwrap();
        }

        fn send_unmasked_text(&mut self, text: &str) {
            let payload = text.as_bytes();
            let mut frame = Vec::new();
            frame.push(0x81);
            frame.push(u8::try_from(payload.len()).unwrap());
            frame.extend_from_slice(payload);
            self.stream.write_all(&frame).unwrap();
            self.stream.flush().unwrap();
        }

        fn send_text(&mut self, text: &str) {
            self.send_frame(0x1, text.as_bytes(), true);
        }

        fn send_json(&mut self, value: &Value) {
            self.send_text(&value.to_string());
        }

        fn send_ping(&mut self, payload: &[u8]) {
            self.send_frame(0x9, payload, true);
        }

        fn send_close(&mut self) {
            self.send_frame(0x8, &1000u16.to_be_bytes(), true);
        }

        fn read_frame(&mut self, timeout: Duration) -> Result<WsServerFrame, WsReadError> {
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(frame) = parse_server_frame(&mut self.buffer) {
                    return Ok(frame);
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(WsReadError::Timeout);
                }
                self.stream
                    .set_read_timeout(Some(remaining.min(Duration::from_millis(50))))
                    .unwrap();
                let mut chunk = [0u8; 4096];
                match self.stream.read(&mut chunk) {
                    Ok(0) => return Err(WsReadError::Closed),
                    Ok(count) => self.buffer.extend_from_slice(&chunk[..count]),
                    Err(error)
                        if matches!(
                            error.kind(),
                            ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
                        ) =>
                    {
                        if Instant::now() >= deadline {
                            return Err(WsReadError::Timeout);
                        }
                    }
                    Err(_) => return Err(WsReadError::Closed),
                }
            }
        }

        fn read_text_json(&mut self, timeout: Duration) -> Value {
            loop {
                let frame = self.read_frame(timeout).expect("WebSocket frame");
                if frame.opcode == 0x1 {
                    return serde_json::from_slice(&frame.payload).unwrap();
                }
                if frame.opcode == 0xa {
                    continue;
                }
                panic!("unexpected opcode {}", frame.opcode);
            }
        }

        fn read_until_response(&mut self, id: i64) -> (Value, Vec<Value>) {
            let mut notifications = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                let value = self.read_text_json(remaining);
                if value["id"] == id {
                    return (value, notifications);
                }
                notifications.push(value);
            }
        }
    }

    fn parse_server_frame(buffer: &mut Vec<u8>) -> Option<WsServerFrame> {
        if buffer.len() < 2 {
            return None;
        }
        let first = buffer[0];
        let second = buffer[1];
        assert_eq!(second & 0x80, 0, "server frames must not be masked");
        let opcode = first & 0x0f;
        let length_code = second & 0x7f;
        let (header_len, payload_len) = if length_code <= 125 {
            (2usize, usize::from(length_code))
        } else if length_code == 126 {
            if buffer.len() < 4 {
                return None;
            }
            (
                4usize,
                usize::from(u16::from_be_bytes([buffer[2], buffer[3]])),
            )
        } else {
            if buffer.len() < 10 {
                return None;
            }
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(&buffer[2..10]);
            (10usize, usize::try_from(u64::from_be_bytes(bytes)).unwrap())
        };
        if buffer.len() < header_len + payload_len {
            return None;
        }
        let payload = buffer[header_len..header_len + payload_len].to_vec();
        buffer.drain(..header_len + payload_len);
        Some(WsServerFrame { opcode, payload })
    }

    #[test]
    fn ws_handshake_tools_list_progress_ping_fragmentation_and_close() {
        let (_root, server) = start_server();
        let addr = server.address();
        let token = server.token().to_owned();
        let mut client = WsClient::connect(addr, Some(&token));
        assert_eq!(client.status, 101);
        assert!(
            client
                .headers
                .to_ascii_lowercase()
                .contains("upgrade: websocket")
        );
        assert!(
            client
                .headers
                .to_ascii_lowercase()
                .contains("connection: upgrade")
        );
        assert!(
            client
                .headers
                .contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=")
        );

        client.send_json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "ws-test", "version": "0.1"}
            }
        }));
        let init = client.read_text_json(Duration::from_secs(2));
        assert_eq!(init["id"], 1);
        assert_eq!(init["result"]["protocolVersion"], "2024-11-05");

        client.send_text(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);

        let listed_message = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}).to_string();
        let split = listed_message.len() / 2;
        client.send_frame(0x1, &listed_message.as_bytes()[..split], false);
        client.send_frame(0x0, &listed_message.as_bytes()[split..], true);
        let (listed, _) = client.read_until_response(2);
        let names: Vec<&str> = listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        assert!(names.contains(&"create_node"));

        client.send_ping(b"pulse");
        let pong = client.read_frame(Duration::from_secs(2)).unwrap();
        assert_eq!(pong.opcode, 0xa);
        assert_eq!(pong.payload, b"pulse");

        client.send_json(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "create_node",
                "arguments": {
                    "kind": "rectangle",
                    "name": "WsBox",
                    "width": 20.0,
                    "height": 10.0
                },
                "_meta": {"progressToken": "ws-progress"}
            }
        }));
        let (created, notifications) = client.read_until_response(3);
        assert!(created["result"]["content"].is_array());
        let progress: Vec<&Value> = notifications
            .iter()
            .filter(|value| value["method"] == "notifications/progress")
            .collect();
        assert!(progress.len() >= 2);
        assert_eq!(progress[0]["params"]["progressToken"], "ws-progress");
        assert_eq!(progress[0]["params"]["progress"], 0.0);
        assert_eq!(progress.last().unwrap()["params"]["progress"], 1.0);

        client.send_close();
        let close = client.read_frame(Duration::from_secs(2)).unwrap();
        assert_eq!(close.opcode, 0x8);
        let code = u16::from_be_bytes([close.payload[0], close.payload[1]]);
        assert_eq!(code, 1000);
    }

    #[test]
    fn ws_rejects_bad_auth_method_handshake_and_oversized_frames() {
        let (_root, server) = start_server();
        let addr = server.address();
        let token = server.token().to_owned();

        let missing_auth = request(
            addr,
            &format!(
                "GET /ws HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nConnection: close\r\n\r\n"
            ),
        );
        assert_eq!(missing_auth.status, 401);
        assert_eq!(missing_auth.json()["error"]["code"], UNAUTHORIZED);

        let wrong_method = request(
            addr,
            &format!(
                "POST /ws HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
            ),
        );
        assert_eq!(wrong_method.status, 405);
        assert!(wrong_method.has_header("Allow: GET"));

        let missing_upgrade = request(
            addr,
            &format!(
                "GET /ws HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
            ),
        );
        assert_eq!(missing_upgrade.status, 400);
        assert_eq!(missing_upgrade.json()["error"]["code"], INVALID_REQUEST);

        let wrong_version = request(
            addr,
            &format!(
                "GET /ws HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 12\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nConnection: close\r\n\r\n"
            ),
        );
        assert_eq!(wrong_version.status, 426);

        let root = tempfile::tempdir().unwrap();
        let limited = McpHttpServer::bind(
            McpConfig::new()
                .with_root(root.path())
                .with_max_message_bytes(128),
        )
        .unwrap();
        let limited_addr = limited.address();
        let limited_token = limited.token().to_owned();
        let mut client = WsClient::connect(limited_addr, Some(&limited_token));
        let oversize = "x".repeat(256);
        client.send_text(&oversize);
        let close = client.read_frame(Duration::from_secs(2)).unwrap();
        assert_eq!(close.opcode, 0x8);
        let code = u16::from_be_bytes([close.payload[0], close.payload[1]]);
        assert_eq!(code, 1009);

        let mut unmasked = WsClient::connect(limited_addr, Some(&limited_token));
        unmasked.send_unmasked_text("{}");
        let close = unmasked.read_frame(Duration::from_secs(2)).unwrap();
        assert_eq!(close.opcode, 0x8);
        assert_eq!(
            u16::from_be_bytes([close.payload[0], close.payload[1]]),
            1002
        );
    }

    #[test]
    fn ws_closes_on_shutdown() {
        let (_root, mut server) = start_server();
        let addr = server.address();
        let token = server.token().to_owned();
        let mut client = WsClient::connect(addr, Some(&token));
        assert_eq!(client.status, 101);
        server.shutdown();
        let deadline = Instant::now() + Duration::from_secs(1);
        let mut closed = false;
        while Instant::now() < deadline {
            match client.read_frame(Duration::from_millis(100)) {
                Ok(frame) if frame.opcode == 0x8 => {
                    assert_eq!(
                        u16::from_be_bytes([frame.payload[0], frame.payload[1]]),
                        1000
                    );
                    closed = true;
                    break;
                }
                Ok(_) => {}
                Err(WsReadError::Closed) => {
                    closed = true;
                    break;
                }
                Err(WsReadError::Timeout) => {}
            }
        }
        assert!(closed, "WebSocket connection must close on shutdown");
    }

    #[test]
    fn http_consent_endpoint_broadcasts_sse_event_and_allows_once() {
        let root = tempfile::tempdir().unwrap();
        let server = McpHttpServer::bind(
            McpConfig::new()
                .with_root(root.path())
                .with_http_consent()
                .with_consent_timeout(Duration::from_secs(3)),
        )
        .unwrap();
        let addr = server.address();
        let token = server.token().to_owned();
        initialize(&server);

        let missing_auth = get(addr, "/consent", None);
        assert_eq!(missing_auth.status, 401);
        assert_eq!(missing_auth.json()["error"]["code"], UNAUTHORIZED);
        assert_eq!(get(addr, "/pending-consent", Some(&token)).status, 200);
        let wrong_method = request(
            addr,
            &format!(
                "DELETE /consent HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
            ),
        );
        assert_eq!(wrong_method.status, 405);
        assert!(wrong_method.has_header("Allow: GET, POST"));
        let pending_only_method = request(
            addr,
            &format!(
                "POST /pending-consent HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
            ),
        );
        assert_eq!(pending_only_method.status, 405);
        assert!(pending_only_method.has_header("Allow: GET"));

        let mut sse = SseClient::connect(addr, Some(&token));
        assert_eq!(sse.status, 200);
        let endpoint = loop {
            match sse.next_event(Duration::from_secs(2)).unwrap() {
                SseEvent::Event { event, data } => {
                    assert_eq!(event, "endpoint");
                    break data;
                }
                SseEvent::Comment(_) => {}
            }
        };
        assert!(endpoint.starts_with("/messages?sessionId="));

        let (done_tx, done_rx) = mpsc::channel();
        let call_addr = addr;
        let call_token = token.clone();
        let handle = thread::spawn(move || {
            let response = mcp_post(
                call_addr,
                &call_token,
                &json!({
                    "jsonrpc": "2.0",
                    "id": 70,
                    "method": "tools/call",
                    "params": {
                        "name": "export_png",
                        "arguments": {"output": "consented.png"}
                    }
                })
                .to_string(),
            );
            let _ = done_tx.send(response);
        });

        let mut consent_event = None;
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            match sse.next_event(Duration::from_millis(100)) {
                Ok(SseEvent::Event { event, data }) if event == "consent-request" => {
                    consent_event = Some(serde_json::from_str::<Value>(&data).unwrap());
                    break;
                }
                Ok(_) => {}
                Err(SseReadError::Timeout) => {}
                Err(SseReadError::Closed) => panic!("SSE closed before consent event"),
            }
        }
        let consent_event = consent_event.expect("consent-request SSE event");
        assert_eq!(consent_event["tool"], "export_png");
        assert_eq!(consent_event["access"], "write");
        assert_eq!(consent_event["paths"], json!(["consented.png"]));
        let request_id = consent_event["request_id"].as_str().unwrap().to_owned();
        assert_eq!(request_id.len(), 32);

        let pending = wait_for_pending(addr, &token);
        assert_eq!(pending["request_id"], request_id);
        assert_eq!(pending["tool"], "export_png");
        assert_eq!(pending["paths"], json!(["consented.png"]));
        assert!(
            done_rx.try_recv().is_err(),
            "tool call must block on consent"
        );

        let invalid_decision = resolve_consent(addr, &token, &request_id, "maybe");
        assert_eq!(invalid_decision.status, 400);
        let unknown = resolve_consent(addr, &token, "missing-id", "deny");
        assert_eq!(unknown.status, 404);
        let malformed = post(
            addr,
            "/consent",
            Some(&token),
            "application/json",
            "{not json",
        );
        assert_eq!(malformed.status, 400);

        let resolved = resolve_consent(addr, &token, &request_id, "allow_once");
        assert_eq!(resolved.status, 200);
        let resolved_body = resolved.json();
        assert_eq!(resolved_body["request_id"], request_id);
        assert_eq!(resolved_body["decision"], "allow_once");

        let response = done_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(response.status, 200);
        let body = response.json();
        assert_eq!(body["id"], 70);
        assert!(body["result"].is_object());
        assert!(root.path().join("consented.png").exists());
        handle.join().unwrap();
        let pending_after = get(addr, "/consent", Some(&token)).json();
        assert_eq!(pending_after["pending"], json!([]));
    }

    #[test]
    fn http_consent_allow_session_is_cached() {
        let root = tempfile::tempdir().unwrap();
        let server = McpHttpServer::bind(
            McpConfig::new()
                .with_root(root.path())
                .with_http_consent()
                .with_consent_timeout(Duration::from_secs(2)),
        )
        .unwrap();
        let addr = server.address();
        let token = server.token().to_owned();
        initialize(&server);

        let body = json!({
            "jsonrpc": "2.0",
            "id": 71,
            "method": "tools/call",
            "params": {"name": "export_png", "arguments": {"output": "session.png"}}
        })
        .to_string();
        let call_addr = addr;
        let call_token = token.clone();
        let handle = thread::spawn(move || mcp_post(call_addr, &call_token, &body));
        let pending = wait_for_pending(addr, &token);
        let request_id = pending["request_id"].as_str().unwrap();
        let resolved = resolve_consent(addr, &token, request_id, "allow_session");
        assert_eq!(resolved.status, 200);
        let first = handle.join().unwrap().json();
        assert!(first["result"].is_object());
        assert!(root.path().join("session.png").exists());

        let second = rpc(
            addr,
            &token,
            72,
            "tools/call",
            Some(json!({
                "name": "export_png",
                "arguments": {"output": "session.png"}
            })),
        );
        assert!(second["result"].is_object());
        let pending_after = get(addr, "/consent", Some(&token)).json();
        assert_eq!(pending_after["pending"], json!([]));
    }

    #[test]
    fn http_consent_deny_and_timeout_return_access_denied() {
        let root = tempfile::tempdir().unwrap();
        let denied = McpHttpServer::bind(
            McpConfig::new()
                .with_root(root.path())
                .with_http_consent()
                .with_consent_timeout(Duration::from_secs(2)),
        )
        .unwrap();
        let addr = denied.address();
        let token = denied.token().to_owned();
        initialize(&denied);
        let body = json!({
            "jsonrpc": "2.0",
            "id": 73,
            "method": "tools/call",
            "params": {"name": "export_png", "arguments": {"output": "denied.png"}}
        })
        .to_string();
        let call_addr = addr;
        let call_token = token.clone();
        let handle = thread::spawn(move || mcp_post(call_addr, &call_token, &body));
        let pending = wait_for_pending(addr, &token);
        let request_id = pending["request_id"].as_str().unwrap();
        let resolved = resolve_consent(addr, &token, request_id, "deny");
        assert_eq!(resolved.status, 200);
        let response = handle.join().unwrap().json();
        assert_eq!(response["error"]["code"], TOOL_ACCESS_DENIED);
        assert_eq!(response["error"]["data"]["reason"], "denied");
        assert!(!root.path().join("denied.png").exists());

        let timed_out = McpHttpServer::bind(
            McpConfig::new()
                .with_root(root.path())
                .with_http_consent()
                .with_consent_timeout(Duration::from_millis(60))
                .with_tool_timeout(Duration::from_secs(2)),
        )
        .unwrap();
        initialize(&timed_out);
        let response = rpc(
            timed_out.address(),
            timed_out.token(),
            74,
            "tools/call",
            Some(json!({
                "name": "export_png",
                "arguments": {"output": "timeout.png"}
            })),
        );
        assert_eq!(response["error"]["code"], TOOL_ACCESS_DENIED);
        assert_eq!(response["error"]["data"]["reason"], "timeout");
        assert!(!root.path().join("timeout.png").exists());
        let pending_after = get(timed_out.address(), "/consent", Some(timed_out.token())).json();
        assert_eq!(pending_after["pending"], json!([]));
    }

    #[test]
    fn ws_consent_request_event_blocks_and_resolves() {
        let root = tempfile::tempdir().unwrap();
        let server = McpHttpServer::bind(
            McpConfig::new()
                .with_root(root.path())
                .with_http_consent()
                .with_consent_timeout(Duration::from_secs(3)),
        )
        .unwrap();
        let addr = server.address();
        let token = server.token().to_owned();
        let mut client = WsClient::connect(addr, Some(&token));
        client.send_json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "ws-consent", "version": "0.1"}
            }
        }));
        let _ = client.read_text_json(Duration::from_secs(2));
        client.send_text(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        client.send_json(&json!({
            "jsonrpc": "2.0",
            "id": 80,
            "method": "tools/call",
            "params": {"name": "export_png", "arguments": {"output": "ws-consent.png"}}
        }));
        let notification = client.read_text_json(Duration::from_secs(2));
        assert_eq!(notification["method"], "notifications/consentRequest");
        assert_eq!(notification["params"]["tool"], "export_png");
        let request_id = notification["params"]["request_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let resolved = resolve_consent(addr, &token, &request_id, "allow_once");
        assert_eq!(resolved.status, 200);
        let (response, _) = client.read_until_response(80);
        assert!(response["result"].is_object());
        assert!(root.path().join("ws-consent.png").exists());
    }
}
