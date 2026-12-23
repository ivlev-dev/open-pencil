#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::process::{Command, Output};

    use open_pencil_protocol::{
        INVALID_PARAMS, IPC_ADDR_ENV, IPC_DISCOVERY_PATH_ENV, IPC_TOKEN_ENV, IpcRequest,
        IpcResponse, IpcServer, IpcServerConfig, PROTOCOL_VERSION, UNAUTHORIZED,
    };
    use serde_json::{Value, json};

    fn bin() -> &'static str {
        env!("CARGO_BIN_EXE_open-pencil")
    }

    fn run(args: &[&str], envs: &[(&str, &str)]) -> Output {
        let mut command = Command::new(bin());
        command.args(args);
        command.env_remove(IPC_ADDR_ENV);
        command.env_remove(IPC_TOKEN_ENV);
        command.env(IPC_DISCOVERY_PATH_ENV, "/nonexistent/open-pencil-ipc.json");
        for (key, value) in envs {
            command.env(key, value);
        }
        command.output().expect("open-pencil binary runs")
    }

    fn stdout_text(output: &Output) -> String {
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn stderr_text(output: &Output) -> String {
        String::from_utf8_lossy(&output.stderr).into_owned()
    }

    fn stderr_json(output: &Output) -> Value {
        serde_json::from_str(stderr_text(output).trim())
            .unwrap_or_else(|error| panic!("stderr is not JSON ({error}): {}", stderr_text(output)))
    }

    fn fake_response(request: IpcRequest) -> IpcResponse {
        match request {
            IpcRequest::DocumentInfo => IpcResponse::Result {
                result: json!({
                    "name": "demo",
                    "version": 1,
                    "open_document": "design.fig",
                }),
            },
            IpcRequest::Tree { page, depth } => IpcResponse::Result {
                result: json!({
                    "page": page,
                    "depth": depth,
                    "tree": {
                        "id": "0:0",
                        "name": "Page 1",
                        "kind": "canvas",
                        "children": [
                            {"id": "1:1", "name": "Box", "kind": "rectangle", "children": []}
                        ],
                    },
                }),
            },
            IpcRequest::Selection => IpcResponse::Result {
                result: json!({"ids": ["n1", "n2"]}),
            },
            IpcRequest::SelectNodes { ids } => IpcResponse::Result {
                result: json!({"ids": ids}),
            },
            IpcRequest::ToolCall { name, arguments } => {
                if name == "fail" {
                    IpcResponse::Error {
                        code: INVALID_PARAMS,
                        message: "tool failed: fail".to_owned(),
                    }
                } else {
                    IpcResponse::Result {
                        result: json!({"name": name, "arguments": arguments}),
                    }
                }
            }
            IpcRequest::Undo => IpcResponse::Result {
                result: json!({"undone": true}),
            },
            IpcRequest::Redo => IpcResponse::Result {
                result: json!({"redone": true}),
            },
            IpcRequest::Save => IpcResponse::Result {
                result: json!({"saved": true}),
            },
            other => IpcResponse::Error {
                code: INVALID_PARAMS,
                message: format!("unexpected request: {other:?}"),
            },
        }
    }

    fn start_server(dir: &tempfile::TempDir) -> (IpcServer, String, String, String) {
        let discovery = dir.path().join("ipc.json");
        let server = IpcServer::bind_with(
            IpcServerConfig::default().with_discovery_path(&discovery),
            |request| match request {
                IpcRequest::Ping => IpcResponse::Pong {
                    protocol_version: PROTOCOL_VERSION,
                },
                other => fake_response(other),
            },
        )
        .unwrap();
        let addr = server.address().to_string();
        let token = server.token().to_owned();
        (
            server,
            addr,
            token,
            discovery.to_string_lossy().into_owned(),
        )
    }

    #[test]
    fn remote_ping_info_and_tree_support_text_json_env_and_flags() {
        let dir = tempfile::tempdir().unwrap();
        let (_server, addr, token, discovery) = start_server(&dir);

        let ping = run(&["remote", "ping", "--addr", &addr], &[]);
        assert!(ping.status.success(), "stderr: {}", stderr_text(&ping));
        assert!(stderr_text(&ping).is_empty());
        assert!(stdout_text(&ping).contains("pong"));
        assert!(stdout_text(&ping).contains("protocol_version 1"));

        let ping_json = run(&["remote", "--addr", &addr, "ping", "--json"], &[]);
        assert!(
            ping_json.status.success(),
            "stderr: {}",
            stderr_text(&ping_json)
        );
        let value: Value = serde_json::from_str(&stdout_text(&ping_json)).unwrap();
        assert_eq!(value, json!({"protocol_version": PROTOCOL_VERSION}));

        let info_json = run(
            &["remote", "info", "--json"],
            &[
                (IPC_ADDR_ENV, addr.as_str()),
                (IPC_TOKEN_ENV, token.as_str()),
            ],
        );
        assert!(
            info_json.status.success(),
            "stderr: {}",
            stderr_text(&info_json)
        );
        assert!(stderr_text(&info_json).is_empty());
        let value: Value = serde_json::from_str(&stdout_text(&info_json)).unwrap();
        assert_eq!(value["name"], "demo");
        assert_eq!(value["version"], 1);
        assert!(value.get("type").is_none());

        let info_text = run(
            &["remote", "info"],
            &[
                (IPC_ADDR_ENV, addr.as_str()),
                (IPC_TOKEN_ENV, token.as_str()),
            ],
        );
        assert!(
            info_text.status.success(),
            "stderr: {}",
            stderr_text(&info_text)
        );
        let text = stdout_text(&info_text);
        assert!(text.contains("name: demo"));
        assert!(text.contains("version: 1"));

        let tree_json = run(
            &[
                "remote", "--addr", &addr, "--token", &token, "tree", "--page", "Page 1",
                "--depth", "2", "--json",
            ],
            &[],
        );
        assert!(
            tree_json.status.success(),
            "stderr: {}",
            stderr_text(&tree_json)
        );
        let value: Value = serde_json::from_str(&stdout_text(&tree_json)).unwrap();
        assert_eq!(value["page"], "Page 1");
        assert_eq!(value["depth"], 2);
        assert_eq!(value["tree"]["name"], "Page 1");

        let tree_text = run(
            &["remote", "tree", "--page", "Page 1", "--depth", "2"],
            &[
                (IPC_ADDR_ENV, addr.as_str()),
                (IPC_TOKEN_ENV, token.as_str()),
            ],
        );
        assert!(
            tree_text.status.success(),
            "stderr: {}",
            stderr_text(&tree_text)
        );
        let text = stdout_text(&tree_text);
        assert!(text.contains("Page 1 [canvas] 0:0"));
        assert!(text.contains("  Box [rectangle] 1:1"));

        let discovery_info = run(
            &["remote", "info", "--json"],
            &[(IPC_DISCOVERY_PATH_ENV, discovery.as_str())],
        );
        assert!(
            discovery_info.status.success(),
            "stderr: {}",
            stderr_text(&discovery_info)
        );
        let value: Value = serde_json::from_str(&stdout_text(&discovery_info)).unwrap();
        assert_eq!(value["name"], "demo");
    }

    #[test]
    fn remote_selection_select_tool_history_and_save() {
        let dir = tempfile::tempdir().unwrap();
        let (_server, addr, token, _discovery) = start_server(&dir);
        let envs = [
            (IPC_ADDR_ENV, addr.as_str()),
            (IPC_TOKEN_ENV, token.as_str()),
        ];

        let selection = run(&["remote", "selection"], &envs);
        assert!(
            selection.status.success(),
            "stderr: {}",
            stderr_text(&selection)
        );
        assert!(stdout_text(&selection).contains("n1"));
        assert!(stdout_text(&selection).contains("n2"));

        let selection_json = run(&["remote", "selection", "--json"], &envs);
        assert!(
            selection_json.status.success(),
            "stderr: {}",
            stderr_text(&selection_json)
        );
        let value: Value = serde_json::from_str(&stdout_text(&selection_json)).unwrap();
        assert_eq!(value, json!({"ids": ["n1", "n2"]}));

        let select_json = run(&["remote", "select", "n3", "n4", "--json"], &envs);
        assert!(
            select_json.status.success(),
            "stderr: {}",
            stderr_text(&select_json)
        );
        let value: Value = serde_json::from_str(&stdout_text(&select_json)).unwrap();
        assert_eq!(value, json!({"ids": ["n3", "n4"]}));

        let select_text = run(&["remote", "select", "n5"], &envs);
        assert!(
            select_text.status.success(),
            "stderr: {}",
            stderr_text(&select_text)
        );
        assert_eq!(stdout_text(&select_text).trim(), "n5");

        let tool_json = run(
            &[
                "remote",
                "tool",
                "get_tree",
                "--args",
                r#"{"depth":1}"#,
                "--json",
            ],
            &envs,
        );
        assert!(
            tool_json.status.success(),
            "stderr: {}",
            stderr_text(&tool_json)
        );
        let value: Value = serde_json::from_str(&stdout_text(&tool_json)).unwrap();
        assert_eq!(value["name"], "get_tree");
        assert_eq!(value["arguments"]["depth"], 1);

        let tool_text = run(
            &["remote", "tool", "get_tree", "--args", r#"{"depth":2}"#],
            &envs,
        );
        assert!(
            tool_text.status.success(),
            "stderr: {}",
            stderr_text(&tool_text)
        );
        let value: Value = serde_json::from_str(&stdout_text(&tool_text)).unwrap();
        assert_eq!(value["arguments"]["depth"], 2);

        for (action, field) in [("undo", "undone"), ("redo", "redone"), ("save", "saved")] {
            let output = run(&["remote", action, "--json"], &envs);
            assert!(
                output.status.success(),
                "{action} stderr: {}",
                stderr_text(&output)
            );
            let value: Value = serde_json::from_str(&stdout_text(&output)).unwrap();
            assert_eq!(value[field], true);
        }

        let failed_tool = run(&["remote", "tool", "fail", "--json"], &envs);
        assert_eq!(failed_tool.status.code(), Some(2));
        assert!(stdout_text(&failed_tool).is_empty());
        let error = stderr_json(&failed_tool);
        assert_eq!(error["jsonrpc"], "2.0");
        assert_eq!(error["error"]["code"], INVALID_PARAMS);
        assert!(
            error["error"]["message"]
                .as_str()
                .unwrap()
                .contains("tool failed")
        );

        let invalid_json = run(
            &["remote", "tool", "get_tree", "--args", "{bad", "--json"],
            &envs,
        );
        assert_eq!(invalid_json.status.code(), Some(2));
        let error = stderr_json(&invalid_json);
        assert_eq!(error["error"]["code"], -32700);
    }

    #[test]
    fn remote_reports_unauthorized_and_missing_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let (_server, addr, _token, _discovery) = start_server(&dir);

        let unauthorized = run(
            &["remote", "info", "--addr", &addr, "--token", "wrong"],
            &[],
        );
        assert_eq!(unauthorized.status.code(), Some(2));
        assert!(stdout_text(&unauthorized).is_empty());
        let error = stderr_json(&unauthorized);
        assert_eq!(error["error"]["code"], UNAUTHORIZED);
        assert!(
            error["error"]["message"]
                .as_str()
                .unwrap()
                .contains("unauthorized")
        );

        let env_ping = run(&["remote", "ping"], &[(IPC_ADDR_ENV, addr.as_str())]);
        assert!(
            env_ping.status.success(),
            "stderr: {}",
            stderr_text(&env_ping)
        );
        assert!(stdout_text(&env_ping).contains("pong"));

        let env_unauthorized = run(&["remote", "info"], &[(IPC_ADDR_ENV, addr.as_str())]);
        assert_eq!(env_unauthorized.status.code(), Some(2));
        let error = stderr_json(&env_unauthorized);
        assert_eq!(error["error"]["code"], UNAUTHORIZED);

        let missing = run(&["remote", "info", "--json"], &[]);
        assert_eq!(missing.status.code(), Some(2));
        assert!(stdout_text(&missing).is_empty());
        let error = stderr_json(&missing);
        assert_eq!(error["jsonrpc"], "2.0");
        assert!(
            error["error"]["message"]
                .as_str()
                .unwrap()
                .contains("not configured")
        );

        let bad_discovery = dir.path().join("bad-discovery.json");
        std::fs::write(&bad_discovery, "not json").unwrap();
        let bad = run(
            &["remote", "info", "--json"],
            &[(
                IPC_DISCOVERY_PATH_ENV,
                bad_discovery.to_string_lossy().as_ref(),
            )],
        );
        assert_eq!(bad.status.code(), Some(2));
        let error = stderr_json(&bad);
        assert!(
            error["error"]["message"]
                .as_str()
                .unwrap()
                .contains("discovery")
        );
    }

    #[test]
    fn remote_reports_unavailable_server_and_invalid_response() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let closed_addr = listener.local_addr().unwrap();
        drop(listener);
        let unavailable = run(
            &[
                "remote",
                "ping",
                "--addr",
                &closed_addr.to_string(),
                "--token",
                "x",
            ],
            &[],
        );
        assert_eq!(unavailable.status.code(), Some(2));
        assert!(stdout_text(&unavailable).is_empty());
        let error = stderr_json(&unavailable);
        assert_eq!(error["jsonrpc"], "2.0");
        assert!(
            error["error"]["message"]
                .as_str()
                .unwrap()
                .contains("cannot connect")
        );

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            reader.read_line(&mut line).unwrap();
            stream.write_all(b"not json\n").unwrap();
            stream.flush().unwrap();
            let mut drain = [0u8; 1];
            let _ = stream.read(&mut drain);
        });
        let invalid = run(
            &[
                "remote",
                "ping",
                "--addr",
                &addr.to_string(),
                "--token",
                "x",
            ],
            &[],
        );
        assert_eq!(invalid.status.code(), Some(2));
        assert!(stdout_text(&invalid).is_empty());
        let error = stderr_json(&invalid);
        assert_eq!(error["error"]["code"], -32700);
        assert!(
            error["error"]["message"]
                .as_str()
                .unwrap()
                .contains("remote")
        );
        handle.join().unwrap();
    }
}
