#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use open_pencil_protocol::{
        INVALID_REQUEST, IPC_DISCOVERY_FILE_NAME, IpcClient, IpcDiscovery, IpcError, IpcHandler,
        IpcRequest, IpcResponse, IpcServer, IpcServerConfig, PARSE_ERROR, PROTOCOL_VERSION,
        UNAUTHORIZED,
    };
    use serde_json::json;

    #[derive(Clone)]
    struct FakeHandler {
        seen: Arc<Mutex<Vec<IpcRequest>>>,
    }

    impl FakeHandler {
        fn new() -> Self {
            Self {
                seen: Arc::new(Mutex::new(Vec::new())),
            }
        }
    }

    impl IpcHandler for FakeHandler {
        fn handle(&self, request: IpcRequest) -> IpcResponse {
            self.seen.lock().unwrap().push(request.clone());
            match request {
                IpcRequest::DocumentInfo => IpcResponse::Result {
                    result: json!({"name": "demo", "kind": "design"}),
                },
                IpcRequest::Tree { page, depth } => IpcResponse::Result {
                    result: json!({"page": page, "depth": depth}),
                },
                IpcRequest::Selection => IpcResponse::Result {
                    result: json!({"ids": ["n1"]}),
                },
                IpcRequest::SelectNodes { ids } => IpcResponse::Result {
                    result: json!({"ids": ids}),
                },
                IpcRequest::SetTool { index } => IpcResponse::Result {
                    result: json!({"index": index}),
                },
                IpcRequest::ToolCall { name, arguments } => IpcResponse::Result {
                    result: json!({"name": name, "arguments": arguments}),
                },
                IpcRequest::Undo => IpcResponse::Result {
                    result: json!({"undone": true}),
                },
                IpcRequest::Redo => IpcResponse::Result {
                    result: json!({"redone": true}),
                },
                IpcRequest::Save => IpcResponse::Result {
                    result: json!({"saved": true}),
                },
                IpcRequest::Export { format, path, page } => IpcResponse::Result {
                    result: json!({"format": format, "path": path, "page": page}),
                },
                IpcRequest::OpenDocument { path } => IpcResponse::Result {
                    result: json!({"path": path}),
                },
                IpcRequest::Ping => IpcResponse::Pong {
                    protocol_version: PROTOCOL_VERSION,
                },
            }
        }
    }

    fn server_with_discovery(dir: &tempfile::TempDir, handler: FakeHandler) -> IpcServer {
        let discovery = dir.path().join(IPC_DISCOVERY_FILE_NAME);
        IpcServer::bind_with(
            IpcServerConfig::default().with_discovery_path(discovery),
            handler,
        )
        .unwrap()
    }

    fn send_raw(addr: SocketAddr, line: &str) -> Option<IpcResponse> {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.write_all(line.as_bytes()).unwrap();
        stream.write_all(b"\n").unwrap();
        stream.flush().unwrap();
        let mut reader = BufReader::new(stream);
        let mut response = String::new();
        reader.read_line(&mut response).unwrap();
        if response.is_empty() {
            return None;
        }
        Some(serde_json::from_str(&response).unwrap())
    }

    #[test]
    fn ping_works_without_token_and_other_requests_require_auth() {
        let dir = tempfile::tempdir().unwrap();
        let server = server_with_discovery(&dir, FakeHandler::new());
        let addr = server.address();

        let mut anonymous = IpcClient::connect(addr, None).unwrap();
        assert_eq!(
            anonymous.send(&IpcRequest::Ping).unwrap(),
            IpcResponse::Pong {
                protocol_version: PROTOCOL_VERSION
            }
        );
        assert_eq!(
            anonymous.send(&IpcRequest::DocumentInfo).unwrap(),
            IpcResponse::Error {
                code: UNAUTHORIZED,
                message: "unauthorized: missing or invalid IPC token".to_owned(),
            }
        );

        let mut wrong = IpcClient::connect(addr, Some("wrong-token")).unwrap();
        assert_eq!(
            wrong.send(&IpcRequest::DocumentInfo).unwrap(),
            IpcResponse::Error {
                code: UNAUTHORIZED,
                message: "unauthorized: missing or invalid IPC token".to_owned(),
            }
        );

        let mut authorized = IpcClient::connect(addr, Some(server.token())).unwrap();
        assert_eq!(
            authorized.send(&IpcRequest::DocumentInfo).unwrap(),
            IpcResponse::Result {
                result: json!({"name": "demo", "kind": "design"}),
            }
        );
    }

    #[test]
    fn server_dispatches_authenticated_requests_to_handler() {
        let dir = tempfile::tempdir().unwrap();
        let handler = FakeHandler::new();
        let seen = handler.seen.clone();
        let server = server_with_discovery(&dir, handler);
        let mut client = IpcClient::connect(server.address(), Some(server.token())).unwrap();

        let cases = [
            (
                IpcRequest::DocumentInfo,
                json!({"name": "demo", "kind": "design"}),
            ),
            (
                IpcRequest::Tree {
                    page: Some("Page 1".to_owned()),
                    depth: Some(2),
                },
                json!({"page": "Page 1", "depth": 2}),
            ),
            (IpcRequest::Selection, json!({"ids": ["n1"]})),
            (
                IpcRequest::SelectNodes {
                    ids: vec!["n2".to_owned(), "n3".to_owned()],
                },
                json!({"ids": ["n2", "n3"]}),
            ),
            (IpcRequest::SetTool { index: 4 }, json!({"index": 4})),
            (
                IpcRequest::ToolCall {
                    name: "get_tree".to_owned(),
                    arguments: json!({"depth": 1}),
                },
                json!({"name": "get_tree", "arguments": {"depth": 1}}),
            ),
            (IpcRequest::Undo, json!({"undone": true})),
            (IpcRequest::Redo, json!({"redone": true})),
            (IpcRequest::Save, json!({"saved": true})),
            (
                IpcRequest::Export {
                    format: "svg".to_owned(),
                    path: Some("out.svg".to_owned()),
                    page: Some("0".to_owned()),
                },
                json!({"format": "svg", "path": "out.svg", "page": "0"}),
            ),
            (
                IpcRequest::OpenDocument {
                    path: "design.fig".to_owned(),
                },
                json!({"path": "design.fig"}),
            ),
        ];
        for (request, expected) in &cases {
            assert_eq!(
                client.send(request).unwrap(),
                IpcResponse::Result {
                    result: expected.clone()
                }
            );
        }
        let recorded = seen.lock().unwrap().clone();
        let expected_requests: Vec<IpcRequest> =
            cases.iter().map(|(request, _)| request.clone()).collect();
        assert_eq!(recorded, expected_requests);
    }

    #[test]
    fn server_reports_malformed_oversized_and_invalid_requests() {
        let server = IpcServer::bind_with(
            IpcServerConfig::default()
                .with_max_message_bytes(256)
                .without_discovery(),
            FakeHandler::new(),
        )
        .unwrap();
        let addr = server.address();

        let malformed = send_raw(addr, "not json").unwrap();
        match malformed {
            IpcResponse::Error { code, message } => {
                assert_eq!(code, PARSE_ERROR);
                assert!(!message.is_empty());
            }
            other => panic!("unexpected response: {other:?}"),
        }

        let invalid = send_raw(addr, r#"{"request":{"type":"missing"}}"#).unwrap();
        match invalid {
            IpcResponse::Error { code, .. } => assert_eq!(code, INVALID_REQUEST),
            other => panic!("unexpected response: {other:?}"),
        }

        let mut client = IpcClient::connect(addr, Some(server.token())).unwrap();
        let oversized = client
            .send(&IpcRequest::Tree {
                page: Some("x".repeat(512)),
                depth: None,
            })
            .unwrap();
        match oversized {
            IpcResponse::Error { code, message } => {
                assert_eq!(code, PARSE_ERROR);
                assert!(message.contains("256-byte limit"));
            }
            other => panic!("unexpected response: {other:?}"),
        }
    }

    #[test]
    fn server_rejects_non_utf8_and_deep_nesting() {
        let server = IpcServer::bind_with(
            IpcServerConfig::default().without_discovery(),
            FakeHandler::new(),
        )
        .unwrap();
        let addr = server.address();

        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.write_all(&[0xff, b'\n']).unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let response: IpcResponse = serde_json::from_str(&line).unwrap();
        match response {
            IpcResponse::Error { code, .. } => assert_eq!(code, PARSE_ERROR),
            other => panic!("unexpected response: {other:?}"),
        }

        let mut deep = String::from("{\"request\":");
        deep.push_str(&"[".repeat(70));
        deep.push_str(&"]".repeat(70));
        deep.push('}');
        let response = send_raw(addr, &deep).unwrap();
        match response {
            IpcResponse::Error { code, message } => {
                assert_eq!(code, PARSE_ERROR);
                assert!(message.contains("depth"));
            }
            other => panic!("unexpected response: {other:?}"),
        }
    }

    #[test]
    fn discovery_file_is_private_and_describes_endpoint() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(IPC_DISCOVERY_FILE_NAME);
        let mut server = server_with_discovery(&dir, FakeHandler::new());
        let address = server.address();
        let token = server.token().to_owned();

        let discovery = IpcDiscovery::load(&path).unwrap().unwrap();
        assert_eq!(discovery.address, address);
        assert_eq!(discovery.token, token);
        assert_eq!(discovery.protocol_version, PROTOCOL_VERSION);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert_eq!(server.discovery_path(), Some(path.as_path()));

        server.shutdown();
        assert!(!path.exists());
        assert!(IpcDiscovery::load(&path).unwrap().is_none());
    }

    #[test]
    fn shutdown_closes_listener_and_connections() {
        let mut server = IpcServer::bind_with(
            IpcServerConfig::default().without_discovery(),
            FakeHandler::new(),
        )
        .unwrap();
        let addr = server.address();
        let token = server.token().to_owned();
        let mut client = IpcClient::connect(addr, Some(&token)).unwrap();
        assert_eq!(
            client.send(&IpcRequest::Ping).unwrap(),
            IpcResponse::Pong {
                protocol_version: PROTOCOL_VERSION
            }
        );

        server.shutdown();
        assert!(client.send(&IpcRequest::Ping).is_err());
        assert!(IpcClient::connect(addr, Some(&token)).is_err());
    }

    #[test]
    fn client_times_out_on_silent_server() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 64];
            let _ = stream.read(&mut buffer);
            std::thread::sleep(Duration::from_millis(400));
        });
        let config = open_pencil_protocol::IpcClientConfig {
            connect_timeout: Duration::from_secs(1),
            read_timeout: Duration::from_millis(100),
            write_timeout: Duration::from_secs(1),
            max_message_bytes: 1024,
        };
        let mut client = IpcClient::connect_with_config(addr, None, config).unwrap();
        let error = client.send(&IpcRequest::Ping).unwrap_err();
        assert!(matches!(error, IpcError::Timeout | IpcError::Io(_)));
        handle.join().unwrap();
    }

    #[test]
    fn discovery_json_is_parsed_from_expected_shape() {
        let value = serde_json::from_value::<IpcDiscovery>(json!({
            "address": "127.0.0.1:4242",
            "token": "abc",
        }))
        .unwrap();
        assert_eq!(value.protocol_version, PROTOCOL_VERSION);
        assert_eq!(value.address.to_string(), "127.0.0.1:4242");
    }
}
