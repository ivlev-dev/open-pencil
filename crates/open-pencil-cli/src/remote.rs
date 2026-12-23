//! Remote control commands for a running OpenPencil app.

use std::io::Write;

use open_pencil_protocol::{
    IPC_ADDR_ENV, IPC_TOKEN_ENV, IpcClient, IpcDiscovery, IpcError, IpcRequest, IpcResponse,
    PARSE_ERROR,
};
use serde_json::{Value, json};

use crate::cli::{RemoteAction, RemoteArgs};
use crate::commands::{print_json, print_line, write_tree};
use crate::error::CliError;

struct RemoteTarget {
    addr: String,
    token: Option<String>,
}

/// Runs `remote`.
pub fn remote(args: &RemoteArgs) -> Result<(), CliError> {
    let request = build_request(&args.action)?;
    let target = resolve_target(args)?;
    let mut client = IpcClient::connect(target.addr.as_str(), target.token.as_deref())
        .map_err(|error| ipc_error(&error))?;
    let response = client.send(&request).map_err(|error| ipc_error(&error))?;
    render_response(args, &response)
}

fn build_request(action: &RemoteAction) -> Result<IpcRequest, CliError> {
    Ok(match action {
        RemoteAction::Ping => IpcRequest::Ping,
        RemoteAction::Info => IpcRequest::DocumentInfo,
        RemoteAction::Tree { page, depth } => IpcRequest::Tree {
            page: page.clone(),
            depth: *depth,
        },
        RemoteAction::Selection => IpcRequest::Selection,
        RemoteAction::Select { ids } => IpcRequest::SelectNodes { ids: ids.clone() },
        RemoteAction::Tool { name, args } => {
            let arguments: Value = serde_json::from_str(args).map_err(|error| {
                CliError::rpc(PARSE_ERROR, format!("invalid JSON arguments: {error}"))
            })?;
            IpcRequest::ToolCall {
                name: name.clone(),
                arguments,
            }
        }
        RemoteAction::Undo => IpcRequest::Undo,
        RemoteAction::Redo => IpcRequest::Redo,
        RemoteAction::Save => IpcRequest::Save,
    })
}

fn resolve_target(args: &RemoteArgs) -> Result<RemoteTarget, CliError> {
    let mut addr = args
        .addr
        .clone()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| env_value(IPC_ADDR_ENV));
    let mut token = args
        .token
        .clone()
        .filter(|value| !value.is_empty())
        .or_else(|| env_value(IPC_TOKEN_ENV));
    if (addr.is_none() || token.is_none())
        && let Some(discovery) = load_discovery()?
    {
        let discovery_addr = discovery.address.to_string();
        if addr.is_none() {
            addr = Some(discovery_addr.clone());
            if token.is_none() {
                token = Some(discovery.token);
            }
        } else if token.is_none() && addr.as_deref() == Some(discovery_addr.as_str()) {
            token = Some(discovery.token);
        }
    }
    let addr = addr.ok_or_else(|| {
        CliError::rpc(
            open_pencil_protocol::INVALID_REQUEST,
            format!(
                "remote IPC address is not configured; pass --addr or set {IPC_ADDR_ENV} (or make sure the app discovery file exists)"
            ),
        )
    })?;
    Ok(RemoteTarget { addr, token })
}

fn env_value(name: &str) -> Option<String> {
    match std::env::var(name) {
        Ok(value) if !value.is_empty() => Some(value),
        _ => None,
    }
}

fn load_discovery() -> Result<Option<IpcDiscovery>, CliError> {
    IpcDiscovery::read_default().map_err(|error| ipc_error(&error))
}

fn ipc_error(error: &IpcError) -> CliError {
    CliError::rpc(error.code(), format!("remote: {error}"))
}

fn render_response(args: &RemoteArgs, response: &IpcResponse) -> Result<(), CliError> {
    match response {
        IpcResponse::Pong { protocol_version } => {
            if args.json {
                print_json(&json!({"protocol_version": protocol_version}))
            } else {
                print_line(&format!("pong (protocol_version {protocol_version})"))
            }
        }
        IpcResponse::Result { result } => {
            if args.json {
                print_json(result)
            } else {
                print_remote_result(&args.action, result)
            }
        }
        IpcResponse::Error { code, message } => {
            Err(CliError::rpc(*code, format!("remote: {message}")))
        }
    }
}

fn print_remote_result(action: &RemoteAction, result: &Value) -> Result<(), CliError> {
    match action {
        RemoteAction::Tree { .. } => match result.get("tree") {
            Some(tree) => {
                let stdout = std::io::stdout();
                let mut out = stdout.lock();
                write_tree(&mut out, tree, 0)
            }
            None => print_json(result),
        },
        RemoteAction::Selection | RemoteAction::Select { .. } => print_selection(result),
        RemoteAction::Info => print_info(result),
        _ => print_json(result),
    }
}

fn print_selection(result: &Value) -> Result<(), CliError> {
    let items = match result {
        Value::Array(items) => Some(items),
        Value::Object(map) => map
            .get("ids")
            .or_else(|| map.get("selection"))
            .or_else(|| map.get("selected"))
            .and_then(Value::as_array),
        _ => None,
    };
    let Some(items) = items else {
        return print_json(result);
    };
    if items.is_empty() {
        return print_line("(empty selection)");
    }
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for item in items {
        match item {
            Value::String(id) => {
                writeln!(out, "{id}").map_err(|error| CliError::io("write stdout", &error))?;
            }
            other => {
                writeln!(out, "{other}").map_err(|error| CliError::io("write stdout", &error))?;
            }
        }
    }
    Ok(())
}

fn print_info(result: &Value) -> Result<(), CliError> {
    let Value::Object(map) = result else {
        return print_json(result);
    };
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for (key, value) in map {
        let rendered = match value {
            Value::String(text) => text.clone(),
            other => serde_json::to_string(other)
                .map_err(|error| CliError::Serialization(error.to_string()))?,
        };
        writeln!(out, "{key}: {rendered}").map_err(|error| CliError::io("write stdout", &error))?;
    }
    Ok(())
}
