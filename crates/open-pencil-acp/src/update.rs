//! Lenient but bounded parsing of untrusted ACP session payloads into normalized events.

use serde_json::{Map, Value};

use crate::event::{AcpUpdate, AvailableCommandInfo, PlanEntryInfo};
use crate::question::{
    ChunkContent, SessionConfigOptionInfo, SessionConfigOptionKind, SessionConfigValueInfo,
    SessionInfo, SessionModeInfo, SessionModesInfo, ToolCallContentInfo, ToolCallInfo,
    ToolCallLocationInfo,
};

const MAX_PLAN_ENTRIES: usize = 256;
const MAX_AVAILABLE_COMMANDS: usize = 256;
const MAX_CONFIG_OPTIONS: usize = 64;
const MAX_CONFIG_VALUES: usize = 256;
const MAX_MODES: usize = 64;
const MAX_TOOL_CONTENT_ITEMS: usize = 64;
const MAX_TOOL_LOCATIONS: usize = 64;
const TOOL_JSON_LIMIT: usize = 64 * 1024;

pub(crate) fn clip_chars(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        value.to_owned()
    } else {
        value.chars().take(max_chars).collect()
    }
}

fn required_str<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing string field `{key}`"))
}

fn optional_str(object: &Map<String, Value>, key: &str) -> Option<String> {
    object.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn field_object<'a>(
    object: &'a Map<String, Value>,
    key: &str,
) -> Result<&'a Map<String, Value>, String> {
    object
        .get(key)
        .and_then(Value::as_object)
        .ok_or_else(|| format!("missing object field `{key}`"))
}

/// Parses `session/update` notification params into a session id and normalized update.
pub(crate) fn parse_session_notification(params: &Value) -> Result<(String, AcpUpdate), String> {
    let object = params
        .as_object()
        .ok_or_else(|| "session/update params must be an object".to_owned())?;
    let session_id = required_str(object, "sessionId")?;
    if session_id.is_empty() || session_id.len() > 256 {
        return Err("invalid sessionId".to_owned());
    }
    let update = field_object(object, "update")?;
    let parsed = parse_update(update)?;
    Ok((session_id.to_owned(), parsed))
}

fn parse_update(update: &Map<String, Value>) -> Result<AcpUpdate, String> {
    let kind = required_str(update, "sessionUpdate")?;
    match kind {
        "user_message_chunk" | "agent_message_chunk" | "agent_thought_chunk" => {
            let content = field_object(update, "content").map(parse_content_block)?;
            let message_id = optional_str(update, "messageId").map(|id| clip_chars(&id, 128));
            Ok(match kind {
                "user_message_chunk" => AcpUpdate::UserMessageChunk {
                    message_id,
                    content,
                },
                "agent_message_chunk" => AcpUpdate::AgentMessageChunk {
                    message_id,
                    content,
                },
                _ => AcpUpdate::AgentThoughtChunk {
                    message_id,
                    content,
                },
            })
        }
        "tool_call" => Ok(AcpUpdate::ToolCall {
            tool_call: parse_tool_call_info(update)?,
        }),
        "tool_call_update" => Ok(AcpUpdate::ToolCallUpdate {
            tool_call: parse_tool_call_info(update)?,
        }),
        "plan" => {
            let entries = update
                .get("entries")
                .and_then(Value::as_array)
                .ok_or_else(|| "plan entries must be an array".to_owned())?;
            if entries.len() > MAX_PLAN_ENTRIES {
                return Err("plan has too many entries".to_owned());
            }
            let mut parsed = Vec::with_capacity(entries.len());
            for entry in entries {
                let entry = entry
                    .as_object()
                    .ok_or_else(|| "plan entry must be an object".to_owned())?;
                parsed.push(PlanEntryInfo {
                    content: required_str(entry, "content")?.to_owned(),
                    priority: optional_str(entry, "priority").map(|value| clip_chars(&value, 32)),
                    status: optional_str(entry, "status").map(|value| clip_chars(&value, 32)),
                });
            }
            Ok(AcpUpdate::Plan { entries: parsed })
        }
        "usage_update" => {
            let used = update
                .get("used")
                .and_then(Value::as_u64)
                .ok_or_else(|| "usage used must be a non-negative integer".to_owned())?;
            let size = update
                .get("size")
                .and_then(Value::as_u64)
                .ok_or_else(|| "usage size must be a non-negative integer".to_owned())?;
            let (cost_amount, cost_currency) = match update.get("cost") {
                Some(Value::Object(cost)) => {
                    let amount = cost
                        .get("amount")
                        .and_then(Value::as_f64)
                        .filter(|value| value.is_finite());
                    let currency = cost
                        .get("currency")
                        .and_then(Value::as_str)
                        .map(|value| clip_chars(value, 16));
                    (amount, currency)
                }
                _ => (None, None),
            };
            Ok(AcpUpdate::Usage {
                used,
                size,
                cost_amount,
                cost_currency,
            })
        }
        "current_mode_update" => Ok(AcpUpdate::CurrentModeUpdate {
            mode_id: clip_chars(required_str(update, "currentModeId")?, 128),
        }),
        "config_option_update" => {
            let options = update
                .get("configOptions")
                .and_then(Value::as_array)
                .ok_or_else(|| "configOptions must be an array".to_owned())?;
            Ok(AcpUpdate::ConfigOptionUpdate {
                config_options: parse_config_options(options)?,
            })
        }
        "session_info_update" => Ok(AcpUpdate::SessionInfoUpdate {
            title: optional_str(update, "title").map(|title| clip_chars(&title, 512)),
        }),
        "available_commands_update" => {
            let commands = update
                .get("availableCommands")
                .and_then(Value::as_array)
                .ok_or_else(|| "availableCommands must be an array".to_owned())?;
            if commands.len() > MAX_AVAILABLE_COMMANDS {
                return Err("too many available commands".to_owned());
            }
            let mut parsed = Vec::with_capacity(commands.len());
            for command in commands {
                let command = command
                    .as_object()
                    .ok_or_else(|| "command must be an object".to_owned())?;
                parsed.push(AvailableCommandInfo {
                    name: clip_chars(required_str(command, "name")?, 128),
                    description: clip_chars(required_str(command, "description")?, 1024),
                });
            }
            Ok(AcpUpdate::AvailableCommands { commands: parsed })
        }
        "subagent_update" => {
            let session_id = clip_chars(required_str(update, "sessionId")?, 256);
            let title = optional_str(update, "title").map(|value| clip_chars(&value, 512));
            let description =
                optional_str(update, "description").map(|value| clip_chars(&value, 2048));
            let status = update
                .get("state")
                .and_then(Value::as_object)
                .and_then(|state| state.get("status"))
                .and_then(Value::as_str)
                .map(|value| clip_chars(value, 32));
            Ok(AcpUpdate::SubagentUpdate {
                session_id,
                title,
                description,
                status,
            })
        }
        other => Ok(AcpUpdate::Unknown {
            kind: clip_chars(other, 64),
        }),
    }
}

fn parse_content_block(object: &Map<String, Value>) -> ChunkContent {
    let kind = object.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "text" => ChunkContent::Text {
            text: object
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        },
        "image" => ChunkContent::Image {
            data: object
                .get("data")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            mime_type: object
                .get("mimeType")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        },
        "audio" => ChunkContent::Audio {
            data: object
                .get("data")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            mime_type: object
                .get("mimeType")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        },
        "resource_link" => ChunkContent::ResourceLink {
            uri: object
                .get("uri")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            name: optional_str(object, "name").map(|value| clip_chars(&value, 512)),
            mime_type: optional_str(object, "mimeType").map(|value| clip_chars(&value, 128)),
        },
        "resource" => {
            let resource = object
                .get("resource")
                .and_then(Value::as_object)
                .unwrap_or(object);
            ChunkContent::Resource {
                uri: optional_str(resource, "uri").map(|value| clip_chars(&value, 2048)),
                text: optional_str(resource, "text"),
            }
        }
        other => ChunkContent::Other {
            kind: clip_chars(other, 64),
        },
    }
}

pub(crate) fn parse_tool_call_info(object: &Map<String, Value>) -> Result<ToolCallInfo, String> {
    let tool_call_id = required_str(object, "toolCallId")?;
    if tool_call_id.is_empty() || tool_call_id.len() > 256 {
        return Err("invalid toolCallId".to_owned());
    }
    let title = optional_str(object, "title").map(|value| clip_chars(&value, 2048));
    let name = optional_str(object, "name").map(|value| clip_chars(&value, 512));
    let kind = optional_str(object, "kind").map(|value| clip_chars(&value, 64));
    let status = optional_str(object, "status").map(|value| clip_chars(&value, 32));

    let mut content = Vec::new();
    if let Some(Value::Array(items)) = object.get("content") {
        if items.len() > MAX_TOOL_CONTENT_ITEMS {
            return Err("tool call has too many content items".to_owned());
        }
        for item in items {
            let Some(item) = item.as_object() else {
                return Err("tool call content item must be an object".to_owned());
            };
            content.push(parse_tool_call_content(item));
        }
    }

    let mut locations = Vec::new();
    if let Some(Value::Array(items)) = object.get("locations") {
        if items.len() > MAX_TOOL_LOCATIONS {
            return Err("tool call has too many locations".to_owned());
        }
        for item in items {
            let Some(item) = item.as_object() else {
                return Err("tool call location must be an object".to_owned());
            };
            let path = optional_str(item, "path").map(|value| clip_chars(&value, 2048));
            if let Some(path) = path {
                let line = item
                    .get("line")
                    .and_then(Value::as_u64)
                    .and_then(|line| u32::try_from(line).ok());
                locations.push(ToolCallLocationInfo { path, line });
            }
        }
    }

    let (raw_input, raw_input_truncated) = bounded_json(object.get("rawInput"))?;
    let (raw_output, raw_output_truncated) = bounded_json(object.get("rawOutput"))?;

    Ok(ToolCallInfo {
        tool_call_id: tool_call_id.to_owned(),
        title,
        name,
        kind,
        status,
        content,
        locations,
        raw_input,
        raw_input_truncated,
        raw_output,
        raw_output_truncated,
    })
}

fn parse_tool_call_content(object: &Map<String, Value>) -> ToolCallContentInfo {
    let kind = object.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "content" => match object.get("content").and_then(Value::as_object) {
            Some(content) => ToolCallContentInfo::Content {
                content: parse_content_block(content),
            },
            None => ToolCallContentInfo::Other {
                kind: "content".to_owned(),
            },
        },
        "diff" => ToolCallContentInfo::Diff {
            path: object
                .get("path")
                .and_then(Value::as_str)
                .map_or_else(String::new, |value| clip_chars(value, 2048)),
            old_text: optional_str(object, "oldText").map(|value| clip_chars(&value, 64 * 1024)),
            new_text: object
                .get("newText")
                .and_then(Value::as_str)
                .map_or_else(String::new, |value| clip_chars(value, 64 * 1024)),
        },
        "terminal" => ToolCallContentInfo::Terminal {
            terminal_id: optional_str(object, "terminalId")
                .map_or_else(String::new, |value| clip_chars(&value, 128)),
        },
        "session" => ToolCallContentInfo::Session {
            session_id: optional_str(object, "sessionId")
                .map_or_else(String::new, |value| clip_chars(&value, 256)),
        },
        other => ToolCallContentInfo::Other {
            kind: clip_chars(other, 64),
        },
    }
}

fn bounded_json(value: Option<&Value>) -> Result<(Option<Value>, bool), String> {
    match value {
        None | Some(Value::Null) => Ok((None, false)),
        Some(value) => {
            let encoded = serde_json::to_vec(value)
                .map_err(|error| format!("could not measure tool JSON: {error}"))?;
            if encoded.len() > TOOL_JSON_LIMIT {
                Ok((None, true))
            } else {
                Ok((Some(value.clone()), false))
            }
        }
    }
}

/// Parses a session open response into normalized session info.
pub(crate) fn parse_session_info(
    value: &Value,
    session_id: String,
    resumed: bool,
) -> Result<SessionInfo, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "session response must be an object".to_owned())?;
    let modes = match object.get("modes") {
        None | Some(Value::Null) => None,
        Some(value) => Some(parse_modes(value)?),
    };
    let config_options = match object.get("configOptions") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(options)) => parse_config_options(options)?,
        Some(_) => return Err("configOptions must be an array".to_owned()),
    };
    Ok(SessionInfo {
        session_id,
        resumed,
        modes,
        config_options,
    })
}

fn parse_modes(value: &Value) -> Result<SessionModesInfo, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "modes must be an object".to_owned())?;
    let current_mode_id = clip_chars(required_str(object, "currentModeId")?, 128);
    let available: &[Value] = match object.get("availableModes") {
        Some(Value::Array(items)) => items.as_slice(),
        Some(Value::Null) | None => &[],
        Some(_) => return Err("availableModes must be an array".to_owned()),
    };
    if available.len() > MAX_MODES {
        return Err("too many modes".to_owned());
    }
    let mut available_modes = Vec::with_capacity(available.len());
    for item in available {
        let item = item
            .as_object()
            .ok_or_else(|| "mode must be an object".to_owned())?;
        available_modes.push(SessionModeInfo {
            id: clip_chars(required_str(item, "id")?, 128),
            name: clip_chars(required_str(item, "name")?, 512),
            description: optional_str(item, "description").map(|value| clip_chars(&value, 2048)),
        });
    }
    Ok(SessionModesInfo {
        current_mode_id,
        available_modes,
    })
}

pub(crate) fn parse_config_options(
    options: &[Value],
) -> Result<Vec<SessionConfigOptionInfo>, String> {
    if options.len() > MAX_CONFIG_OPTIONS {
        return Err("too many config options".to_owned());
    }
    let mut parsed = Vec::with_capacity(options.len());
    for option in options {
        let option = option
            .as_object()
            .ok_or_else(|| "config option must be an object".to_owned())?;
        let id = clip_chars(required_str(option, "id")?, 128);
        let name = clip_chars(required_str(option, "name")?, 512);
        let description = optional_str(option, "description").map(|value| clip_chars(&value, 2048));
        let category = optional_str(option, "category").map(|value| clip_chars(&value, 64));
        let kind_name = option.get("type").and_then(Value::as_str).unwrap_or("");
        let kind = match kind_name {
            "select" => {
                let current_value = clip_chars(required_str(option, "currentValue")?, 128);
                let values = match option.get("options") {
                    Some(Value::Array(items)) => parse_select_values(items)?,
                    _ => return Err("select option needs options array".to_owned()),
                };
                SessionConfigOptionKind::Select {
                    current_value,
                    values,
                }
            }
            "boolean" => {
                let current_value = option
                    .get("currentValue")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| "boolean option needs currentValue bool".to_owned())?;
                SessionConfigOptionKind::Boolean { current_value }
            }
            _ => SessionConfigOptionKind::Unknown,
        };
        parsed.push(SessionConfigOptionInfo {
            id,
            name,
            description,
            category,
            kind,
        });
    }
    Ok(parsed)
}

fn parse_select_values(items: &[Value]) -> Result<Vec<SessionConfigValueInfo>, String> {
    let mut values = Vec::new();
    for item in items {
        let item = item
            .as_object()
            .ok_or_else(|| "config value must be an object".to_owned())?;
        if let Some(Value::Array(group_items)) = item.get("options") {
            values.extend(parse_select_values(group_items)?);
        } else {
            values.push(SessionConfigValueInfo {
                value: clip_chars(required_str(item, "value")?, 128),
                name: clip_chars(required_str(item, "name")?, 512),
                description: optional_str(item, "description")
                    .map(|value| clip_chars(&value, 2048)),
            });
        }
        if values.len() > MAX_CONFIG_VALUES {
            return Err("too many config values".to_owned());
        }
    }
    Ok(values)
}
