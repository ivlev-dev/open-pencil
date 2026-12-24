//! `MCP` server tests.

use std::io::Cursor;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use open_pencil_protocol::{
    MCP_PROTOCOL_VERSION, PARSE_ERROR, REQUEST_CANCELLED, SERVER_NOT_INITIALIZED,
};
use open_pencil_tools::{
    FileAccess, TOOL_ACCESS_DENIED, ToolCategory, ToolContext, ToolDef, ToolError, ToolHandler,
    ToolInfo, ToolPolicy,
};
use serde_json::{Value, json};

use crate::{FileConsentDecision, McpConfig, McpServer};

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
fn resources_and_prompts_round_trip() {
    let root = tempfile::tempdir().unwrap();
    let mut server = server_with_root(root.path());
    let init = initialize(&mut server);
    assert!(init["result"]["capabilities"]["resources"].is_object());
    assert!(init["result"]["capabilities"]["prompts"].is_object());

    let resources = send(
        &mut server,
        json!({"jsonrpc": "2.0", "id": 10, "method": "resources/list"}),
    );
    let items = resources["result"]["resources"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert!(
        items
            .iter()
            .any(|item| item["uri"] == "openpencil://document/info")
    );
    assert!(
        items
            .iter()
            .any(|item| item["uri"] == "openpencil://document/tree")
    );
    assert!(items.iter().any(|item| item["uri"] == "openpencil://tools"));

    let info = send(
        &mut server,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "resources/read",
            "params": {"uri": "openpencil://document/info"}
        }),
    );
    let info_text = info["result"]["contents"][0]["text"].as_str().unwrap();
    let info_json: Value = serde_json::from_str(info_text).unwrap();
    assert_eq!(info_json["page_count"], 1);

    let tools = send(
        &mut server,
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "resources/read",
            "params": {"uri": "openpencil://tools"}
        }),
    );
    let tools_text = tools["result"]["contents"][0]["text"].as_str().unwrap();
    let tools_json: Value = serde_json::from_str(tools_text).unwrap();
    assert!(tools_json["tools"].as_array().unwrap().len() >= 15);

    let missing = send(
        &mut server,
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "resources/read",
            "params": {"uri": "openpencil://missing"}
        }),
    );
    assert_eq!(
        missing["error"]["code"],
        open_pencil_protocol::RESOURCE_NOT_FOUND
    );

    let prompts = send(
        &mut server,
        json!({"jsonrpc": "2.0", "id": 14, "method": "prompts/list"}),
    );
    assert_eq!(prompts["result"]["prompts"].as_array().unwrap().len(), 2);
    let inspect = send(
        &mut server,
        json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "prompts/get",
            "params": {"name": "inspect-document", "arguments": {"focus": "n1(g1)"}}
        }),
    );
    assert!(
        inspect["result"]["messages"][0]["content"]["text"]
            .as_str()
            .unwrap()
            .contains("n1(g1)")
    );
    let edit = send(
        &mut server,
        json!({
            "jsonrpc": "2.0",
            "id": 16,
            "method": "prompts/get",
            "params": {
                "name": "edit-node",
                "arguments": {"node_id": "n1(g1)", "change": "rename"}
            }
        }),
    );
    assert!(
        edit["result"]["messages"][0]["content"]["text"]
            .as_str()
            .unwrap()
            .contains("get_node")
    );
    let bad = send(
        &mut server,
        json!({
            "jsonrpc": "2.0",
            "id": 17,
            "method": "prompts/get",
            "params": {"name": "edit-node", "arguments": {"node_id": "n1"}}
        }),
    );
    assert_eq!(bad["error"]["code"], open_pencil_protocol::INVALID_PARAMS);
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
fn executor_routes_tool_calls_and_unknown_tools() {
    let root = tempfile::tempdir().unwrap();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let seen = calls.clone();
    let executor = Arc::new(move |name: &str, arguments: &Value| {
        seen.lock()
            .unwrap()
            .push((name.to_owned(), arguments.clone()));
        Ok(json!({"routed": name}))
    });
    let mut server =
        McpServer::with_executor(McpConfig::new().with_root(root.path()), executor).unwrap();
    initialize(&mut server);
    let response = call_tool(&mut server, 1, "document_info", json!({}));
    assert_eq!(text_of(&response), json!({"routed": "document_info"}));
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "document_info");
    assert_eq!(calls[0].1, json!({}));
    let missing = call_tool(&mut server, 2, "missing_tool", json!({}));
    assert_eq!(missing["error"]["code"], -32602);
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

fn slow_tool(_context: &mut ToolContext, _arguments: &Value) -> Result<Value, ToolError> {
    thread::sleep(Duration::from_millis(80));
    Ok(json!({"slow": true}))
}

fn register_test_tool(server: &mut McpServer, name: &'static str, handler: ToolHandler) {
    let info = ToolInfo {
        name,
        description: "test tool",
        category: ToolCategory::Meta,
        policy: ToolPolicy::read_only(),
        input_schema: json!({"type": "object", "additionalProperties": false}),
        output_schema: json!({"type": "object"}),
    };
    assert!(server.registry_mut().register(ToolDef { info, handler }));
}

fn progress_notifications(notifications: &[String]) -> Vec<Value> {
    notifications
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|value| value["method"] == "notifications/progress")
        .collect()
}

#[test]
fn tools_call_emits_progress_notifications_with_periodic_ticks() {
    let root = tempfile::tempdir().unwrap();
    let config = McpConfig::new()
        .with_root(root.path())
        .with_progress_interval(Duration::from_millis(10));
    let mut server = McpServer::new(config).unwrap();
    register_test_tool(&mut server, "slow_tool", slow_tool);
    initialize(&mut server);

    let response = send(
        &mut server,
        json!({
            "jsonrpc": "2.0",
            "id": 30,
            "method": "tools/call",
            "params": {
                "name": "slow_tool",
                "arguments": {},
                "_meta": {"progressToken": "tok-1"}
            }
        }),
    );
    assert!(response["result"].is_object());
    let notifications = progress_notifications(&server.take_notifications());
    assert!(notifications.len() >= 3);
    assert_eq!(notifications[0]["params"]["progressToken"], "tok-1");
    assert_eq!(notifications[0]["params"]["progress"], 0.0);
    assert_eq!(notifications[0]["params"]["total"], 1.0);
    assert_eq!(notifications.last().unwrap()["params"]["progress"], 1.0);
    assert!(
        notifications.last().unwrap()["params"]["message"]
            .as_str()
            .unwrap()
            .contains("completed")
    );
    let mut previous = -1.0;
    for notification in &notifications {
        assert_eq!(notification["jsonrpc"], "2.0");
        let progress = notification["params"]["progress"].as_f64().unwrap();
        assert!(progress >= previous);
        previous = progress;
    }

    let numeric = send(
        &mut server,
        json!({
            "jsonrpc": "2.0",
            "id": 31,
            "method": "tools/call",
            "params": {
                "name": "document_info",
                "arguments": {},
                "_meta": {"progressToken": 77}
            }
        }),
    );
    assert!(numeric["result"].is_object());
    let notifications = progress_notifications(&server.take_notifications());
    assert_eq!(notifications.len(), 2);
    assert_eq!(notifications[0]["params"]["progressToken"], 77);
    assert_eq!(notifications[1]["params"]["progress"], 1.0);
}

#[test]
fn serve_writes_progress_notifications_as_ndjson_protocol_lines() {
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
                "arguments": {"kind": "rectangle", "name": "ProgressBox", "width": 10.0, "height": 10.0},
                "_meta": {"progressToken": 9}
            }
        })
        .to_string(),
    ]
    .join("\n");
    let mut reader = Cursor::new(input.into_bytes());
    let mut output = Vec::new();
    server.serve(&mut reader, &mut output).unwrap();
    let text = String::from_utf8(output).unwrap();
    let lines: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0]["id"], 1);
    assert_eq!(lines[1]["method"], "notifications/progress");
    assert_eq!(lines[1]["params"]["progressToken"], 9);
    assert_eq!(lines[1]["params"]["progress"], 0.0);
    assert_eq!(lines[2]["method"], "notifications/progress");
    assert_eq!(lines[2]["params"]["progress"], 1.0);
    assert_eq!(lines[3]["id"], 2);
    assert!(lines[3]["result"]["content"].is_array());
}

#[test]
fn cancellation_notifications_cancel_pre_request_and_queued_requests() {
    let root = tempfile::tempdir().unwrap();
    let mut server = server_with_root(root.path());
    register_test_tool(&mut server, "slow_tool", slow_tool);
    initialize(&mut server);

    assert_eq!(
        server.handle_message(
            r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":30,"reason":"stop"}}"#
        ),
        None
    );
    let cancelled = send(
        &mut server,
        json!({"jsonrpc": "2.0", "id": 30, "method": "ping"}),
    );
    assert_eq!(cancelled["error"]["code"], REQUEST_CANCELLED);

    assert_eq!(
        server.handle_message(
            r#"{"jsonrpc":"2.0","method":"$/cancelRequest","params":{"id":"cancel-me"}}"#
        ),
        None
    );
    let cancelled = send(
        &mut server,
        json!({"jsonrpc": "2.0", "id": "cancel-me", "method": "ping"}),
    );
    assert_eq!(cancelled["error"]["code"], REQUEST_CANCELLED);

    let input = [
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": "slow_tool", "arguments": {}}
        })
        .to_string(),
        json!({"jsonrpc": "2.0", "id": 3, "method": "ping"}).to_string(),
        json!({
            "jsonrpc": "2.0",
            "method": "notifications/cancelled",
            "params": {"requestId": 3}
        })
        .to_string(),
    ]
    .join("\n");
    let mut reader = Cursor::new(input.into_bytes());
    let mut output = Vec::new();
    server.serve(&mut reader, &mut output).unwrap();
    let text = String::from_utf8(output).unwrap();
    let lines: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["id"], 2);
    assert!(lines[0]["result"]["content"].is_array());
    assert_eq!(lines[1]["id"], 3);
    assert_eq!(lines[1]["error"]["code"], REQUEST_CANCELLED);
}

#[test]
fn file_consent_allows_once_by_default_and_caches_session_grants() {
    let root = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let config = McpConfig::new()
        .with_root(root.path())
        .with_file_consent_callback({
            let calls = Arc::clone(&calls);
            let requests = Arc::clone(&requests);
            move |request| {
                calls.fetch_add(1, Ordering::SeqCst);
                requests.lock().unwrap().push(request.clone());
                FileConsentDecision::AllowOnce
            }
        });
    let mut server = McpServer::new(config).unwrap();
    initialize(&mut server);
    let created = call_tool(
        &mut server,
        1,
        "create_node",
        json!({"kind": "rectangle", "name": "ConsentBox", "width": 20.0, "height": 20.0}),
    );
    assert!(created["result"].is_object());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    for (id, output) in [(2, "a.png"), (3, "b.png")] {
        let exported = call_tool(&mut server, id, "export_png", json!({"output": output}));
        assert!(exported["result"].is_object());
        assert!(root.path().join(output).exists());
    }
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let recorded = requests.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[0].tool, "export_png");
    assert_eq!(recorded[0].access, FileAccess::Write);
    assert_eq!(recorded[0].paths, vec!["a.png".to_owned()]);
    assert_eq!(recorded[1].paths, vec!["b.png".to_owned()]);

    let session_calls = Arc::new(AtomicUsize::new(0));
    let session_config = McpConfig::new()
        .with_root(root.path())
        .with_file_consent_callback({
            let session_calls = Arc::clone(&session_calls);
            move |_| {
                session_calls.fetch_add(1, Ordering::SeqCst);
                FileConsentDecision::AllowSession
            }
        });
    let mut session_server = McpServer::new(session_config).unwrap();
    initialize(&mut session_server);
    call_tool(
        &mut session_server,
        1,
        "create_node",
        json!({"kind": "rectangle", "name": "SessionBox", "width": 20.0, "height": 20.0}),
    );
    for id in [2, 3] {
        let exported = call_tool(
            &mut session_server,
            id,
            "export_png",
            json!({"output": "same.png"}),
        );
        assert!(exported["result"].is_object());
    }
    assert_eq!(session_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn file_consent_deny_and_timeout_return_access_denied() {
    let root = tempfile::tempdir().unwrap();
    let mut denied = McpServer::new(
        McpConfig::new()
            .with_root(root.path())
            .with_file_consent_deny_all(),
    )
    .unwrap();
    initialize(&mut denied);
    let response = call_tool(
        &mut denied,
        1,
        "export_png",
        json!({"output": "denied.png"}),
    );
    assert_eq!(response["error"]["code"], TOOL_ACCESS_DENIED);
    assert_eq!(response["error"]["data"]["reason"], "denied");
    assert_eq!(response["error"]["data"]["access"], "write");
    assert_eq!(response["error"]["data"]["tool"], "export_png");
    assert_eq!(response["error"]["data"]["paths"], json!(["denied.png"]));
    assert!(!root.path().join("denied.png").exists());

    let read = call_tool(
        &mut denied,
        2,
        "import_document",
        json!({"path": "missing.fig"}),
    );
    assert_eq!(read["error"]["code"], TOOL_ACCESS_DENIED);
    assert_eq!(read["error"]["data"]["reason"], "denied");
    assert_eq!(read["error"]["data"]["access"], "read");

    let mut timed_out = McpServer::new(
        McpConfig::new()
            .with_root(root.path())
            .with_consent_timeout(Duration::from_millis(20))
            .with_file_consent_callback(|_| {
                thread::sleep(Duration::from_millis(100));
                FileConsentDecision::AllowOnce
            }),
    )
    .unwrap();
    initialize(&mut timed_out);
    let response = call_tool(
        &mut timed_out,
        3,
        "export_png",
        json!({"output": "timeout.png"}),
    );
    assert_eq!(response["error"]["code"], TOOL_ACCESS_DENIED);
    assert_eq!(response["error"]["data"]["reason"], "timeout");
    assert_eq!(response["error"]["data"]["tool"], "export_png");
    assert!(!root.path().join("timeout.png").exists());
}
