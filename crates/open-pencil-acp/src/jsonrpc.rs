//! Minimal, strict JSON-RPC 2.0 framing used over ACP's newline-delimited stdio transport.
//!
//! The ACP SDK's v1 schema types are used for request/response payloads where helpful, but the
//! transport and dispatch layer is implemented here so line-size limits, duplicate-key rejection,
//! strict ids, and unknown-method handling are under our control.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

/// Maximum nesting depth accepted by the strict JSON parser.
pub const MAX_JSON_DEPTH: usize = 64;
/// Maximum UTF-8 bytes of a JSON-RPC id string.
pub const MAX_ID_BYTES: usize = 256;
/// Maximum error message retained from the agent.
pub const MAX_ERROR_MESSAGE_CHARS: usize = 512;

/// JSON-RPC request id, restricted to a string or an integer.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum JsonRpcId {
    /// Integer id.
    Number(i64),
    /// String id.
    String(String),
}

impl JsonRpcId {
    /// Parses a JSON value as a valid id, rejecting floats, null, and oversized strings.
    pub(crate) fn parse(value: &Value) -> Result<Self, String> {
        match value {
            Value::String(text) => {
                if text.is_empty() || text.len() > MAX_ID_BYTES {
                    Err("id string is empty or too long".to_owned())
                } else {
                    Ok(Self::String(text.clone()))
                }
            }
            Value::Number(number) => Self::parse_number(number),
            _ => Err("id must be a string or integer".to_owned()),
        }
    }

    fn parse_owned(value: Value) -> Result<Self, String> {
        match value {
            Value::String(text) => {
                if text.is_empty() || text.len() > MAX_ID_BYTES {
                    Err("id string is empty or too long".to_owned())
                } else {
                    Ok(Self::String(text))
                }
            }
            Value::Number(number) => Self::parse_number(&number),
            _ => Err("id must be a string or integer".to_owned()),
        }
    }

    fn parse_number(number: &serde_json::Number) -> Result<Self, String> {
        if let Some(value) = number.as_i64() {
            Ok(Self::Number(value))
        } else if let Some(value) = number.as_u64() {
            i64::try_from(value)
                .map(Self::Number)
                .map_err(|_| "id number is out of range".to_owned())
        } else {
            Err("id number must be an integer".to_owned())
        }
    }
}

impl Serialize for JsonRpcId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Number(value) => serializer.serialize_i64(*value),
            Self::String(value) => serializer.serialize_str(value),
        }
    }
}

impl<'de> Deserialize<'de> for JsonRpcId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::parse(&value).map_err(serde::de::Error::custom)
    }
}

impl fmt::Display for JsonRpcId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(value) => write!(formatter, "{value}"),
            Self::String(value) => write!(formatter, "{value}"),
        }
    }
}

/// One parsed JSON-RPC message received from the agent.
#[derive(Debug)]
pub(crate) enum RpcMessage {
    /// Request expecting a response.
    Request {
        /// Request id.
        id: JsonRpcId,
        /// Method name.
        method: String,
        /// Params value (object or null).
        params: Value,
    },
    /// Notification without an id.
    Notification {
        /// Method name.
        method: String,
        /// Params value (object or null).
        params: Value,
    },
    /// Successful response.
    Response {
        /// Response id.
        id: JsonRpcId,
        /// Result value.
        result: Value,
    },
    /// Error response.
    Error {
        /// Response id.
        id: JsonRpcId,
        /// Error code.
        code: i64,
        /// Bounded error message.
        message: String,
    },
}

/// A JSON-RPC request/response parse failure.
#[derive(Debug)]
pub(crate) struct RpcParseError {
    /// Id to answer on, when it could be parsed.
    pub id: Option<JsonRpcId>,
    /// JSON-RPC error code.
    pub code: i64,
    /// Static or bounded message.
    pub message: String,
}

impl RpcParseError {
    fn invalid_request(message: impl Into<String>) -> Self {
        Self {
            id: None,
            code: -32600,
            message: message.into(),
        }
    }
}

/// Parses one already JSON-decoded message with strict field rules.
pub(crate) fn parse_rpc_message(value: Value) -> Result<RpcMessage, RpcParseError> {
    let Value::Object(mut object) = value else {
        return Err(RpcParseError::invalid_request(
            "JSON-RPC message must be an object",
        ));
    };
    let id = match object.remove("id") {
        Some(value) => match JsonRpcId::parse_owned(value) {
            Ok(id) => Some(id),
            Err(reason) => {
                return Err(RpcParseError {
                    id: None,
                    code: -32600,
                    message: reason,
                });
            }
        },
        None => None,
    };
    if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(RpcParseError {
            id,
            code: -32600,
            message: "jsonrpc must be `2.0`".to_owned(),
        });
    }
    let method = match object.remove("method") {
        Some(Value::String(method)) if !method.is_empty() && method.len() <= 128 => Some(method),
        Some(_) => {
            return Err(RpcParseError {
                id,
                code: -32600,
                message: "method must be a non-empty string".to_owned(),
            });
        }
        None => None,
    };
    match method {
        Some(method) => {
            let params = object.remove("params").unwrap_or(Value::Object(Map::new()));
            if !matches!(params, Value::Object(_) | Value::Null) {
                return Err(RpcParseError {
                    id,
                    code: -32602,
                    message: "params must be an object or null".to_owned(),
                });
            }
            match id {
                Some(id) => Ok(RpcMessage::Request { id, method, params }),
                None => Ok(RpcMessage::Notification { method, params }),
            }
        }
        None => {
            let id = id.ok_or_else(|| RpcParseError::invalid_request("response is missing id"))?;
            let result = object.remove("result");
            let error = object.remove("error");
            match (result, error) {
                (Some(result), None) => Ok(RpcMessage::Response { id, result }),
                (None, Some(Value::Object(error))) => {
                    let code =
                        error
                            .get("code")
                            .and_then(Value::as_i64)
                            .ok_or_else(|| RpcParseError {
                                id: Some(id.clone()),
                                code: -32600,
                                message: "error code must be an integer".to_owned(),
                            })?;
                    let raw_message = error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("agent error");
                    let message: String = raw_message
                        .chars()
                        .take(MAX_ERROR_MESSAGE_CHARS)
                        .map(|ch| if ch.is_control() { ' ' } else { ch })
                        .collect();
                    Ok(RpcMessage::Error { id, code, message })
                }
                _ => Err(RpcParseError {
                    id: Some(id),
                    code: -32600,
                    message: "response needs exactly result or error".to_owned(),
                }),
            }
        }
    }
}

#[derive(Serialize)]
struct RequestEnvelope<'a> {
    id: &'a JsonRpcId,
    jsonrpc: &'static str,
    method: &'a str,
    params: &'a Value,
}

#[derive(Serialize)]
struct NotificationEnvelope<'a> {
    jsonrpc: &'static str,
    method: &'a str,
    params: &'a Value,
}

#[derive(Serialize)]
struct SuccessEnvelope<'a> {
    id: &'a JsonRpcId,
    jsonrpc: &'static str,
    result: &'a Value,
}

#[derive(Serialize)]
struct ErrorBody<'a> {
    code: i64,
    message: &'a str,
}

#[derive(Serialize)]
struct ErrorEnvelope<'a> {
    error: ErrorBody<'a>,
    id: Option<&'a JsonRpcId>,
    jsonrpc: &'static str,
}

/// Serializes a JSON-RPC request line without newline.
pub(crate) fn request_line(
    id: &JsonRpcId,
    method: &str,
    params: &Value,
) -> Result<String, serde_json::Error> {
    serde_json::to_string(&RequestEnvelope {
        id,
        jsonrpc: "2.0",
        method,
        params,
    })
}

/// Serializes a JSON-RPC notification line without newline.
pub(crate) fn notification_line(method: &str, params: &Value) -> Result<String, serde_json::Error> {
    serde_json::to_string(&NotificationEnvelope {
        jsonrpc: "2.0",
        method,
        params,
    })
}

/// Serializes a JSON-RPC success response line without newline.
pub(crate) fn success_line(id: &JsonRpcId, result: &Value) -> Result<String, serde_json::Error> {
    serde_json::to_string(&SuccessEnvelope {
        id,
        jsonrpc: "2.0",
        result,
    })
}

/// Serializes a JSON-RPC error response line without newline.
pub(crate) fn error_line(
    id: Option<&JsonRpcId>,
    code: i64,
    message: &str,
) -> Result<String, serde_json::Error> {
    serde_json::to_string(&ErrorEnvelope {
        error: ErrorBody { code, message },
        id,
        jsonrpc: "2.0",
    })
}

struct CountingWriter {
    len: usize,
    limit: usize,
}

impl std::io::Write for CountingWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.len = self.len.saturating_add(bytes.len());
        if self.len > self.limit {
            return Err(std::io::Error::other("limit exceeded"));
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(crate) fn json_exceeds_limit(value: &Value, limit: usize) -> bool {
    let mut counter = CountingWriter { len: 0, limit };
    serde_json::to_writer(&mut counter, value).is_err() || counter.len > limit
}

/// A strict JSON parse failure.
#[derive(Debug)]
pub(crate) struct JsonParseError(pub String);

impl fmt::Display for JsonParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Parses untrusted JSON, rejecting duplicate object keys and excessive depth.
pub(crate) fn parse_json_strict(text: &str, max_depth: usize) -> Result<Value, JsonParseError> {
    let mut deserializer = serde_json::Deserializer::from_str(text);
    let seed = StrictSeed {
        depth: 0,
        max_depth,
    };
    let value = seed
        .deserialize_value(&mut deserializer)
        .map_err(|error| JsonParseError(error.to_string()))?;
    deserializer
        .end()
        .map_err(|error| JsonParseError(error.to_string()))?;
    Ok(value)
}

struct StrictSeed {
    depth: usize,
    max_depth: usize,
}

impl StrictSeed {
    fn deserialize_value<'de, D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Value, D::Error> {
        if self.depth > self.max_depth {
            return Err(serde::de::Error::custom(format!(
                "JSON exceeds maximum depth {}",
                self.max_depth
            )));
        }
        deserializer.deserialize_any(StrictVisitor {
            depth: self.depth,
            max_depth: self.max_depth,
        })
    }
}

impl<'de> serde::de::DeserializeSeed<'de> for StrictSeed {
    type Value = Value;

    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        self.deserialize_value(deserializer)
    }
}

struct StrictVisitor {
    depth: usize,
    max_depth: usize,
}

impl<'de> serde::de::Visitor<'de> for StrictVisitor {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_f64<E: serde::de::Error>(self, value: f64) -> Result<Value, E> {
        if value.is_finite() {
            Ok(serde_json::Number::from_f64(value)
                .map(Value::Number)
                .unwrap_or(Value::Null))
        } else {
            Err(E::custom("number must be finite"))
        }
    }

    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.to_owned()))
    }

    fn visit_string<E>(self, value: String) -> Result<Value, E> {
        Ok(Value::String(value))
    }

    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut access: A) -> Result<Value, A::Error> {
        let mut values = Vec::new();
        let child = StrictSeed {
            depth: self.depth + 1,
            max_depth: self.max_depth,
        };
        while let Some(value) = access.next_element_seed(StrictSeed {
            depth: child.depth,
            max_depth: child.max_depth,
        })? {
            values.push(value);
        }
        Ok(Value::Array(values))
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut access: A) -> Result<Value, A::Error> {
        let mut map = Map::new();
        while let Some(key) = access.next_key::<String>()? {
            let value = access.next_value_seed(StrictSeed {
                depth: self.depth + 1,
                max_depth: self.max_depth,
            })?;
            if map.insert(key, value).is_some() {
                return Err(serde::de::Error::custom("duplicate JSON object key"));
            }
        }
        Ok(Value::Object(map))
    }
}

/// An ACP JSON-RPC protocol error code.
pub(crate) const METHOD_NOT_FOUND: i64 = -32601;
/// Invalid request error code.
pub(crate) const INVALID_REQUEST: i64 = -32600;
/// Invalid params error code.
pub(crate) const INVALID_PARAMS: i64 = -32602;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn strict_json_rejects_duplicate_keys_and_deep_nesting() {
        assert!(parse_json_strict(r#"{"a":1,"a":2}"#, MAX_JSON_DEPTH).is_err());
        let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
        assert!(parse_json_strict(&deep, MAX_JSON_DEPTH).is_err());
        let value = parse_json_strict(r#"{"a":[1,true,"x"]}"#, MAX_JSON_DEPTH).unwrap();
        assert_eq!(value, json!({"a":[1,true,"x"]}));
    }

    #[test]
    fn counts_serialized_json_without_building_a_buffer() {
        let value = json!({"a": "b"});
        assert_eq!(serde_json::to_string(&value).unwrap().len(), 9);
        assert!(!json_exceeds_limit(&value, 9));
        assert!(json_exceeds_limit(&value, 8));
    }

    #[test]
    fn validates_ids_and_message_shapes() {
        let value = parse_json_strict(
            r#"{"jsonrpc":"2.0","id":7,"method":"initialize","params":{}}"#,
            MAX_JSON_DEPTH,
        )
        .unwrap();
        let message = parse_rpc_message(value).unwrap();
        assert!(matches!(
            message,
            RpcMessage::Request {
                id: JsonRpcId::Number(7),
                ..
            }
        ));

        for bad in [
            r#"{"jsonrpc":"1.0","id":1,"method":"x","params":{}}"#,
            r#"{"jsonrpc":"2.0","id":1.5,"method":"x","params":{}}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":1,"params":{}}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":"x","params":[]}"#,
        ] {
            let value = parse_json_strict(bad, MAX_JSON_DEPTH).unwrap();
            assert!(parse_rpc_message(value).is_err(), "{bad}");
        }
    }
}
