//! `MCP` server tests.

use std::io::Cursor;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use open_pencil_protocol::{MCP_PROTOCOL_VERSION, PARSE_ERROR, SERVER_NOT_INITIALIZED};
use open_pencil_tools::TOOL_ACCESS_DENIED;
use serde_json::{Value, json};

use crate::{McpConfig, McpServer};

const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

fn fixture_path(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn server_with_root(root: &Path) -> McpServer {
    McpServer::new(McpConfig::new().with_root(root)).unwrap()
}

fn send(server: &mut McpServer, message: Value) -> Value {
    let text = message.to_string();
    drop(message);
    let response = server
        .handle_message(&text)
        .unwrap_or_else(|| panic!("expected response for {text}"));
    serde_json::from_str(&response).unwrap()
}

fn initialize(server: &mut McpServer) -> Value {
    let response = send(
        server,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "0.1"}
            }
        }),
    );
    assert_eq!(response["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(
        server.handle_message(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
        None
    );
    response
}

fn call_tool(server: &mut McpServer, id: i64, name: &str, arguments: Value) -> Value {
    let mut params = serde_json::Map::new();
    params.insert("name".to_owned(), Value::String(name.to_owned()));
    params.insert("arguments".to_owned(), arguments);
    send(
        server,
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": Value::Object(params)
        }),
    )
}

fn text_of(response: &Value) -> Value {
    let text = response["result"]["content"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "text")
        .and_then(|item| item["text"].as_str())
        .unwrap();
    serde_json::from_str(text).unwrap()
}

#[test]
fn initialize_handshake_and_tools_listing() {
    let root = tempfile::tempdir().unwrap();
    let mut server = server_with_root(root.path());
    assert!(!server.is_initialized());

    let before = send(
        &mut server,
        json!({"jsonrpc": "2.0", "id": 9, "method": "tools/list"}),
    );
    assert_eq!(before["error"]["code"], SERVER_NOT_INITIALIZED);

    let init = initialize(&mut server);
    assert_eq!(init["jsonrpc"], "2.0");
    assert_eq!(init["id"], 1);
    assert_eq!(init["result"]["serverInfo"]["name"], "open-pencil");
    assert!(init["result"]["capabilities"]["tools"].is_object());
    assert!(server.is_initialized());
    assert_eq!(server.client_protocol_version(), Some("2024-11-05"));

    let ping = send(
        &mut server,
        json!({"jsonrpc": "2.0", "id": "p", "method": "ping"}),
    );
    assert_eq!(ping["result"], json!({}));

    let listed = send(
        &mut server,
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    );
    let tools = listed["result"]["tools"].as_array().unwrap();
    assert!(tools.len() >= 15);
    let mut names = Vec::new();
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        names.push(name.to_owned());
        assert!(!tool["description"].as_str().unwrap().is_empty());
        assert_eq!(tool["inputSchema"]["type"], "object");
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        assert!(tool["inputSchema"]["properties"].is_object());
        assert_eq!(tool["outputSchema"]["type"], "object");
        assert!(tool["annotations"]["readOnlyHint"].is_boolean());
    }
    assert!(names.contains(&"create_node".to_owned()));
    assert!(names.contains(&"render_png".to_owned()));
    assert!(names.contains(&"export_document".to_owned()));

    let unsupported = send(
        &mut server,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "initialize",
            "params": {"protocolVersion": "2099-01-01"}
        }),
    );
    assert_eq!(
        unsupported["result"]["protocolVersion"],
        MCP_PROTOCOL_VERSION
    );

    let mut custom = McpServer::new(
        McpConfig::new()
            .with_root(root.path())
            .without_tool("render_png"),
    )
    .unwrap();
    initialize(&mut custom);
    let listed = send(
        &mut custom,
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list"}),
    );
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert!(!names.contains(&"render_png"));
    let denied = call_tool(&mut custom, 5, "render_png", json!({}));
    assert_eq!(denied["error"]["code"], -32602);
}

#[test]
fn tools_call_create_read_render_export_and_history() {
    let root = tempfile::tempdir().unwrap();
    let mut server = server_with_root(root.path());
    initialize(&mut server);

    let created = call_tool(
        &mut server,
        10,
        "create_node",
        json!({
            "kind": "rectangle",
            "name": "Box",
            "width": 80.0,
            "height": 60.0,
            "fill": "#ff0000"
        }),
    );
    assert_eq!(created["result"]["isError"], Value::Null);
    let node = text_of(&created);
    let node_id = node["id"].as_str().unwrap().to_owned();
    assert_eq!(node["name"], "Box");

    let fetched = call_tool(&mut server, 11, "get_node", json!({"id": node_id}));
    let fetched_node = text_of(&fetched);
    assert_eq!(fetched_node["kind"], "rectangle");
    assert_eq!(fetched_node["fills"][0]["kind"]["solid"]["r"], 1.0);

    let found = call_tool(&mut server, 12, "find_nodes", json!({"query": "box"}));
    let found_value = text_of(&found);
    assert_eq!(found_value["count"], 1);
    assert_eq!(found_value["matches"][0]["id"], node_id);

    let rendered = call_tool(&mut server, 13, "render_png", json!({"scale": 1.0}));
    let content = rendered["result"]["content"].as_array().unwrap();
    let image = content
        .iter()
        .find(|item| item["type"] == "image")
        .expect("render returns an image content item");
    assert_eq!(image["mimeType"], "image/png");
    let png = STANDARD.decode(image["data"].as_str().unwrap()).unwrap();
    assert!(png.starts_with(&PNG_SIGNATURE));
    let metadata = content
        .iter()
        .find(|item| item["type"] == "text")
        .expect("render returns text metadata");
    let metadata_value: Value = serde_json::from_str(metadata["text"].as_str().unwrap()).unwrap();
    assert_eq!(metadata_value["width"], 80);
    assert_eq!(metadata_value["height"], 60);
    assert!(metadata_value.get("image").is_none());
    assert_eq!(rendered["result"]["structuredContent"]["width"], 80);

    let exported_png = call_tool(&mut server, 14, "export_png", json!({"output": "out.png"}));
    let exported_png_value = text_of(&exported_png);
    assert_eq!(exported_png_value["width"], 80);
    let png_file = std::fs::read(root.path().join("out.png")).unwrap();
    assert!(png_file.starts_with(&PNG_SIGNATURE));

    let exported = call_tool(
        &mut server,
        15,
        "export_document",
        json!({"path": "out.fig"}),
    );
    let exported_value = text_of(&exported);
    assert_eq!(exported_value["format"], "fig");
    assert!(root.path().join("out.fig").exists());
    assert_eq!(
        std::fs::metadata(root.path().join("out.fig"))
            .unwrap()
            .len(),
        exported_value["bytes"].as_u64().unwrap()
    );

    let updated = call_tool(
        &mut server,
        16,
        "update_node",
        json!({"id": node_id, "opacity": 0.25, "text": "ignored"}),
    );
    assert!(updated["error"].is_object());

    let updated = call_tool(
        &mut server,
        17,
        "update_node",
        json!({"id": node_id, "opacity": 0.25, "fill": "#00ff00"}),
    );
    assert_eq!(text_of(&updated)["opacity"], 0.25);
    let undone = call_tool(&mut server, 18, "undo", json!({}));
    assert_eq!(text_of(&undone)["changed"], true);
    let restored = call_tool(&mut server, 19, "get_node", json!({"id": node_id}));
    assert_eq!(text_of(&restored)["opacity"], 1.0);
    let redone = call_tool(&mut server, 20, "redo", json!({}));
    assert_eq!(text_of(&redone)["changed"], true);

    let imported = call_tool(
        &mut server,
        21,
        "import_document",
        json!({"path": "out.fig"}),
    );
    assert_eq!(text_of(&imported)["kind"], "design");
}

#[test]
fn errors_for_unknown_tool_bad_arguments_bad_json_and_paths() {
    let root = tempfile::tempdir().unwrap();
    let mut server = server_with_root(root.path());

    let parse_error = server.handle_message("{not valid json").unwrap();
    let parse_error: Value = serde_json::from_str(&parse_error).unwrap();
    assert_eq!(parse_error["error"]["code"], PARSE_ERROR);
    assert_eq!(parse_error["id"], Value::Null);

    let not_object = server.handle_message("[1,2]").unwrap();
    let not_object: Value = serde_json::from_str(&not_object).unwrap();
    assert_eq!(not_object["error"]["code"], -32600);

    initialize(&mut server);

    let method = send(
        &mut server,
        json!({"jsonrpc": "2.0", "id": 1, "method": "no/such/method"}),
    );
    assert_eq!(method["error"]["code"], -32601);

    let unknown_tool = call_tool(&mut server, 2, "not_a_tool", json!({}));
    assert_eq!(unknown_tool["error"]["code"], -32602);
    assert!(
        unknown_tool["error"]["message"]
            .as_str()
            .unwrap()
            .contains("unknown tool")
    );

    let extra_arg = call_tool(
        &mut server,
        3,
        "create_node",
        json!({"kind": "rectangle", "unexpected": true}),
    );
    assert_eq!(extra_arg["error"]["code"], -32602);
    assert!(
        extra_arg["error"]["message"]
            .as_str()
            .unwrap()
            .contains("invalid arguments")
    );

    let missing_arg = call_tool(&mut server, 4, "create_node", json!({}));
    assert_eq!(missing_arg["error"]["code"], -32602);

    let wrong_type = send(
        &mut server,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {"name": "document_info", "arguments": [1, 2, 3]}
        }),
    );
    assert_eq!(wrong_type["error"]["code"], -32602);

    let missing_params = send(
        &mut server,
        json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call"}),
    );
    assert_eq!(missing_params["error"]["code"], -32602);

    let traversal = call_tool(
        &mut server,
        7,
        "export_png",
        json!({"output": "../escape.png"}),
    );
    assert_eq!(traversal["error"]["code"], TOOL_ACCESS_DENIED);
    assert!(!root.path().join("../escape.png").exists());

    let outside = tempfile::tempdir().unwrap();
    let absolute = outside.path().join("escape.png");
    let escape = call_tool(
        &mut server,
        8,
        "export_png",
        json!({"output": absolute.to_string_lossy()}),
    );
    assert_eq!(escape["error"]["code"], TOOL_ACCESS_DENIED);
    assert!(!absolute.exists());

    let notification =
        server.handle_message(r#"{"jsonrpc":"2.0","method":"notifications/unknown","params":{}}"#);
    assert_eq!(notification, None);
}

#[test]
fn framing_size_depth_and_response_limits() {
    let root = tempfile::tempdir().unwrap();
    let config = McpConfig::new()
        .with_root(root.path())
        .with_max_message_bytes(64)
        .with_max_depth(4);
    let mut server = McpServer::new(config).unwrap();
    let oversized = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"params\":{{\"x\":\"{}\"}}}}\n",
        "a".repeat(200)
    );
    let input = format!("{oversized}{{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}}\n\n");
    let mut reader = Cursor::new(input.into_bytes());
    let mut output = Vec::new();
    server.serve(&mut reader, &mut output).unwrap();
    let text = String::from_utf8(output).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2);
    let first: Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(first["error"]["code"], PARSE_ERROR);
    assert_eq!(first["id"], Value::Null);
    assert!(
        first["error"]["message"]
            .as_str()
            .unwrap()
            .contains("limit")
    );
    let second: Value = serde_json::from_str(lines[1]).unwrap();
    assert_eq!(second["id"], 2);
    assert_eq!(second["result"], json!({}));

    let mut tiny_response = McpServer::new(
        McpConfig::new()
            .with_root(root.path())
            .with_max_response_bytes(32),
    )
    .unwrap();
    let response = send(
        &mut tiny_response,
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "initialize",
            "params": {"protocolVersion": "2025-06-18"}
        }),
    );
    assert_eq!(response["id"], 7);
    assert!(response["error"]["code"].is_i64());

    let mut shallow =
        McpServer::new(McpConfig::new().with_root(root.path()).with_max_depth(2)).unwrap();
    let deep = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "ping",
        "params": {"a": {"b": {"c": {"d": 1}}}}
    });
    let deep_response = shallow.handle_message(&deep.to_string()).unwrap();
    let deep_response: Value = serde_json::from_str(&deep_response).unwrap();
    assert_eq!(deep_response["error"]["code"], PARSE_ERROR);
}

#[test]
fn serve_handles_full_session_and_writes_only_protocol_lines() {
    let root = tempfile::tempdir().unwrap();
    let mut server = server_with_root(root.path());
    let input = [
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {"protocolVersion": "2025-06-18", "capabilities": {}}
        })
        .to_string(),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string(),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "create_node",
                "arguments": {"kind": "ellipse", "name": "Dot", "width": 10.0, "height": 10.0}
            }
        })
        .to_string(),
        json!({"jsonrpc": "2.0", "id": 3, "method": "ping"}).to_string(),
    ]
    .join("\n");
    let mut reader = Cursor::new(input.into_bytes());
    let mut output = Vec::new();
    server.serve(&mut reader, &mut output).unwrap();
    let text = String::from_utf8(output).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3);
    for line in &lines {
        let value: Value = serde_json::from_str(line).unwrap();
        assert_eq!(value["jsonrpc"], "2.0");
        assert!(value.get("result").is_some() || value.get("error").is_some());
    }
    let created: Value = serde_json::from_str(lines[1]).unwrap();
    assert_eq!(created["id"], 2);
    let ping: Value = serde_json::from_str(lines[2]).unwrap();
    assert_eq!(ping["result"], json!({}));
}

#[test]
fn cached_tools_list_matches_registry_and_preserves_ids() {
    let root = tempfile::tempdir().unwrap();
    let mut server = server_with_root(root.path());
    initialize(&mut server);
    let request = json!({"jsonrpc": "2.0", "id": "id\"with\\escapes", "method": "tools/list"});
    let text = request.to_string();
    let first = server.handle_message(&text).unwrap();
    let second = server.handle_message(&text).unwrap();
    assert_eq!(first, second);
    let parsed: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(parsed["id"], "id\"with\\escapes");
    let tools = parsed["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), server.registry().len());
    let names: Vec<&str> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert_eq!(
        names,
        server
            .registry()
            .tools()
            .iter()
            .map(|def| def.info.name)
            .collect::<Vec<_>>()
    );
}

#[test]
fn startup_document_and_root_errors() {
    let fixture = fixture_path("slots.fig");
    let root = fixture.parent().unwrap();
    let config = McpConfig::new().with_root(root).with_document("slots.fig");
    let mut server = McpServer::new(config).unwrap();
    initialize(&mut server);
    let info = call_tool(&mut server, 1, "document_info", json!({}));
    let value = text_of(&info);
    assert_eq!(value["kind"], "design");
    assert!(value["node_count"].as_u64().unwrap() > 1);

    let missing = McpServer::new(
        McpConfig::new()
            .with_root(root)
            .with_document("missing.fig"),
    );
    assert!(missing.is_err());

    let outside_root = tempfile::tempdir().unwrap();
    let outside = McpServer::new(
        McpConfig::new()
            .with_root(outside_root.path())
            .with_document(fixture),
    );
    assert!(outside.is_err());

    let bad_root = tempfile::tempdir().unwrap();
    let nonexistent = bad_root.path().join("missing");
    assert!(McpServer::new(McpConfig::new().with_root(nonexistent)).is_err());
}
