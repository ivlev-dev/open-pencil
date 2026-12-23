#![no_main]

use std::cell::RefCell;

use libfuzzer_sys::fuzz_target;
use open_pencil_mcp::{McpConfig, McpServer};
use open_pencil_protocol::{
    CallToolResult, JsonLimits, ListToolsResult, ToolDefinition, parse_message,
};
use open_pencil_tools::ToolRegistry;
use serde_json::Value;

thread_local! {
    static SERVER: RefCell<McpServer> = RefCell::new(build_server());
}

fn build_server() -> McpServer {
    let mut config = McpConfig::new()
        .with_root(std::env::temp_dir())
        .with_max_message_bytes(64 * 1024)
        .with_max_response_bytes(256 * 1024)
        .with_max_depth(32);
    for name in ToolRegistry::builtin().names() {
        config = config.without_tool(name);
    }
    McpServer::new(config).expect("MCP server config is valid")
}

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        let _ = serde_json::from_value::<ToolDefinition>(value.clone());
        let _ = serde_json::from_value::<CallToolResult>(value.clone());
        let _ = serde_json::from_value::<ListToolsResult>(value);
    }
    let _ = parse_message(text, &JsonLimits::default());
    SERVER.with(|server| {
        let mut server = server.borrow_mut();
        let _ = server.handle_message(text);
    });
});
