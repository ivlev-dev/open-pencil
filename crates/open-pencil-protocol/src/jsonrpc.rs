//! JSON-RPC 2.0 message types and bounded parsing for `MCP` and IPC transports.

use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use thiserror::Error;

/// The only JSON-RPC protocol version understood here.
pub const JSONRPC_VERSION: &str = "2.0";

/// Standard JSON-RPC parse error code.
pub const PARSE_ERROR: i64 = -32700;
/// Standard JSON-RPC invalid request code.
pub const INVALID_REQUEST: i64 = -32600;
/// Standard JSON-RPC method not found code.
pub const METHOD_NOT_FOUND: i64 = -32601;
/// Standard JSON-RPC invalid params code.
pub const INVALID_PARAMS: i64 = -32602;
/// Standard JSON-RPC internal error code.
pub const INTERNAL_ERROR: i64 = -32603;
/// Server error range start used for tool execution failures.
pub const SERVER_ERROR: i64 = -32000;
/// Server error code used when a session is not initialized.
pub const SERVER_NOT_INITIALIZED: i64 = -32002;
/// Server error code used when HTTP bearer authentication fails.
pub const UNAUTHORIZED: i64 = -32001;
/// Server error code used when a pending request is cancelled.
pub const REQUEST_CANCELLED: i64 = -32800;

/// Maximum default byte length of an id string.
pub const DEFAULT_MAX_ID_BYTES: usize = 256;
/// Maximum default byte length of a method name.
pub const DEFAULT_MAX_METHOD_BYTES: usize = 128;
/// Maximum default JSON nesting depth accepted from a peer.
pub const DEFAULT_MAX_DEPTH: usize = 64;

/// Limits applied while parsing untrusted JSON messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonLimits {
    /// Maximum UTF-8 bytes of one message.
    pub max_message_bytes: usize,
    /// Maximum nesting depth of arrays and objects.
    pub max_depth: usize,
    /// Maximum byte length of a string request id.
    pub max_id_bytes: usize,
    /// Maximum byte length of a method name.
    pub max_method_bytes: usize,
}

impl Default for JsonLimits {
    fn default() -> Self {
        Self {
            max_message_bytes: crate::framing::DEFAULT_MAX_MESSAGE_BYTES,
            max_depth: DEFAULT_MAX_DEPTH,
            max_id_bytes: DEFAULT_MAX_ID_BYTES,
            max_method_bytes: DEFAULT_MAX_METHOD_BYTES,
        }
    }
}

/// JSON-RPC request identifier: an integer, a string, or `null`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RequestId {
    /// Integer identifier.
    Number(i64),
    /// String identifier.
    String(String),
    /// `null` identifier, used for errors whose request could not be parsed.
    Null,
}

impl RequestId {
    /// Returns whether this is the `null` identifier.
    #[must_use]
    pub const fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }
}

impl From<i64> for RequestId {
    fn from(value: i64) -> Self {
        Self::Number(value)
    }
}

impl From<String> for RequestId {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<&str> for RequestId {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl Serialize for RequestId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Number(value) => serializer.serialize_i64(*value),
            Self::String(value) => serializer.serialize_str(value),
            Self::Null => serializer.serialize_unit(),
        }
    }
}

impl<'de> Deserialize<'de> for RequestId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct IdVisitor;

        impl serde::de::Visitor<'_> for IdVisitor {
            type Value = RequestId;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a string, integer, or null JSON-RPC id")
            }

            fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Self::Value, E> {
                Ok(RequestId::Number(value))
            }

            fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Self::Value, E> {
                i64::try_from(value)
                    .map(RequestId::Number)
                    .map_err(|_| E::custom("JSON-RPC id is out of range"))
            }

            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(RequestId::String(value.to_owned()))
            }

            fn visit_string<E: serde::de::Error>(self, value: String) -> Result<Self::Value, E> {
                Ok(RequestId::String(value))
            }

            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(RequestId::Null)
            }

            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(RequestId::Null)
            }
        }

        deserializer.deserialize_any(IdVisitor)
    }
}

/// JSON-RPC request expecting a response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    /// Protocol version, always `2.0`.
    pub jsonrpc: String,
    /// Request identifier.
    pub id: RequestId,
    /// Method name.
    pub method: String,
    /// Optional parameters object or array.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// JSON-RPC notification that receives no response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcNotification {
    /// Protocol version, always `2.0`.
    pub jsonrpc: String,
    /// Method name.
    pub method: String,
    /// Optional parameters object or array.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// JSON-RPC error object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcError {
    /// Numeric error code.
    pub code: i64,
    /// Bounded human-readable message.
    pub message: String,
    /// Optional structured details.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl JsonRpcError {
    /// Creates an error without structured data.
    #[must_use]
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    /// Creates an error with structured data.
    #[must_use]
    pub fn with_data(code: i64, message: impl Into<String>, data: Value) -> Self {
        Self {
            code,
            message: message.into(),
            data: Some(data),
        }
    }
}

/// Builds the structured `data` payload for a tool failure.
#[must_use]
pub fn tool_error_data(tool: &str, kind: &str, code: i64, details: Option<Value>) -> Value {
    let mut data = serde_json::Map::new();
    data.insert("tool".to_owned(), Value::String(tool.to_owned()));
    data.insert("kind".to_owned(), Value::String(kind.to_owned()));
    data.insert("code".to_owned(), Value::from(code));
    if let Some(details) = details {
        data.insert("details".to_owned(), details);
    }
    Value::Object(data)
}

/// Maps a tool failure to a JSON-RPC error with structured `data`.
#[must_use]
pub fn tool_error_to_jsonrpc(
    tool: &str,
    kind: &str,
    code: i64,
    message: impl Into<String>,
    details: Option<Value>,
) -> JsonRpcError {
    JsonRpcError::with_data(code, message, tool_error_data(tool, kind, code, details))
}

/// JSON-RPC response carrying either a result or an error.
#[derive(Debug, Clone, PartialEq)]
pub struct JsonRpcResponse {
    /// Request identifier, or [`RequestId::Null`] for unparseable requests.
    pub id: RequestId,
    /// Successful result payload.
    pub result: Option<Value>,
    /// Error payload when the request failed.
    pub error: Option<JsonRpcError>,
}

impl JsonRpcResponse {
    /// Creates a successful response.
    #[must_use]
    pub fn success(id: RequestId, result: Value) -> Self {
        Self {
            id,
            result: Some(result),
            error: None,
        }
    }

    /// Creates an error response.
    #[must_use]
    pub fn error(id: RequestId, error: JsonRpcError) -> Self {
        Self {
            id,
            result: None,
            error: Some(error),
        }
    }

    /// Creates a successful response for a result that serializes to JSON.
    pub fn success_serializable<T: Serialize>(
        id: RequestId,
        result: &T,
    ) -> Result<Self, serde_json::Error> {
        Ok(Self::success(id, serde_json::to_value(result)?))
    }
}

impl Serialize for JsonRpcResponse {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("JsonRpcResponse", 4)?;
        state.serialize_field("jsonrpc", JSONRPC_VERSION)?;
        state.serialize_field("id", &self.id)?;
        if let Some(error) = &self.error {
            state.serialize_field("error", error)?;
        } else if let Some(result) = &self.result {
            state.serialize_field("result", result)?;
        } else {
            state.serialize_field("result", &Value::Null)?;
        }
        state.end()
    }
}

impl<'de> Deserialize<'de> for JsonRpcResponse {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct RawResponse {
            jsonrpc: String,
            id: RequestId,
            #[serde(default)]
            result: Option<Value>,
            #[serde(default)]
            error: Option<JsonRpcError>,
        }

        let raw = RawResponse::deserialize(deserializer)?;
        if raw.jsonrpc != JSONRPC_VERSION {
            return Err(serde::de::Error::custom("jsonrpc must be \"2.0\""));
        }
        if raw.result.is_some() == raw.error.is_some() {
            return Err(serde::de::Error::custom(
                "response must carry exactly one of result or error",
            ));
        }
        Ok(Self {
            id: raw.id,
            result: raw.result,
            error: raw.error,
        })
    }
}

/// One parsed JSON-RPC message.
#[derive(Debug, Clone, PartialEq)]
pub enum JsonRpcMessage {
    /// Request expecting a response.
    Request(JsonRpcRequest),
    /// Notification expecting no response.
    Notification(JsonRpcNotification),
    /// Response to a peer request.
    Response(JsonRpcResponse),
}

/// Parse failure carrying the JSON-RPC error response to send back.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{message}")]
pub struct JsonRpcParseError {
    /// Request id to use in the error response when known.
    pub id: RequestId,
    /// JSON-RPC error code.
    pub code: i64,
    /// Bounded error message.
    pub message: String,
}

impl JsonRpcParseError {
    /// Creates a parse error with a `null` id.
    #[must_use]
    pub fn parse(message: impl Into<String>) -> Self {
        Self {
            id: RequestId::Null,
            code: PARSE_ERROR,
            message: message.into(),
        }
    }

    /// Creates an invalid-request error.
    #[must_use]
    pub fn invalid(message: impl Into<String>) -> Self {
        Self {
            id: RequestId::Null,
            code: INVALID_REQUEST,
            message: message.into(),
        }
    }

    /// Converts this failure into a JSON-RPC error response.
    #[must_use]
    pub fn into_response(self) -> JsonRpcResponse {
        JsonRpcResponse::error(self.id, JsonRpcError::new(self.code, self.message))
    }
}

/// Parses one JSON text with byte, depth, and node budgets.
pub fn parse_json_bounded(text: &str, limits: &JsonLimits) -> Result<Value, JsonRpcParseError> {
    if text.len() > limits.max_message_bytes {
        return Err(JsonRpcParseError::parse(format!(
            "message exceeds the {}-byte limit",
            limits.max_message_bytes
        )));
    }
    let value: Value = serde_json::from_str(text)
        .map_err(|error| JsonRpcParseError::parse(bounded_message(&error.to_string())))?;
    if !value_within_depth(&value, 1, limits.max_depth) {
        return Err(JsonRpcParseError::parse(format!(
            "JSON nesting exceeds the depth limit of {}",
            limits.max_depth
        )));
    }
    Ok(value)
}

/// Parses one JSON-RPC message from text with strict shape and size validation.
pub fn parse_message(text: &str, limits: &JsonLimits) -> Result<JsonRpcMessage, JsonRpcParseError> {
    let value = parse_json_bounded(text, limits)?;
    parse_message_value(value, limits)
}

/// Parses an already-decoded JSON value as a JSON-RPC message.
pub fn parse_message_value(
    value: Value,
    limits: &JsonLimits,
) -> Result<JsonRpcMessage, JsonRpcParseError> {
    let Value::Object(mut object) = value else {
        return Err(JsonRpcParseError::invalid(
            "JSON-RPC message must be an object",
        ));
    };
    let id =
        match object.remove("id") {
            Some(raw_id) => Some(parse_request_id_value(raw_id, limits).map_err(|message| {
                JsonRpcParseError {
                    id: RequestId::Null,
                    code: INVALID_REQUEST,
                    message,
                }
            })?),
            None => None,
        };
    match object.remove("jsonrpc") {
        Some(Value::String(version)) if version == JSONRPC_VERSION => {}
        Some(_) => {
            return Err(JsonRpcParseError {
                id: id.unwrap_or(RequestId::Null),
                code: INVALID_REQUEST,
                message: "jsonrpc must be \"2.0\"".to_owned(),
            });
        }
        None => {
            return Err(JsonRpcParseError {
                id: id.unwrap_or(RequestId::Null),
                code: INVALID_REQUEST,
                message: "missing jsonrpc field".to_owned(),
            });
        }
    }
    let method = match object.remove("method") {
        Some(Value::String(method)) => {
            if let Err(message) =
                validate_non_empty_bounded("method", &method, limits.max_method_bytes)
            {
                return Err(JsonRpcParseError {
                    id: id.unwrap_or(RequestId::Null),
                    code: INVALID_REQUEST,
                    message,
                });
            }
            Some(method)
        }
        Some(_) => {
            return Err(JsonRpcParseError {
                id: id.unwrap_or(RequestId::Null),
                code: INVALID_REQUEST,
                message: "method must be a string".to_owned(),
            });
        }
        None => None,
    };
    let params = match object.remove("params") {
        None | Some(Value::Null) => None,
        Some(value @ (Value::Object(_) | Value::Array(_))) => Some(value),
        Some(_) => {
            return Err(JsonRpcParseError {
                id: id.unwrap_or(RequestId::Null),
                code: INVALID_REQUEST,
                message: "params must be an object or array".to_owned(),
            });
        }
    };
    if let Some(method) = method {
        return match id {
            Some(id) => Ok(JsonRpcMessage::Request(JsonRpcRequest {
                jsonrpc: JSONRPC_VERSION.to_owned(),
                id,
                method,
                params,
            })),
            None => Ok(JsonRpcMessage::Notification(JsonRpcNotification {
                jsonrpc: JSONRPC_VERSION.to_owned(),
                method,
                params,
            })),
        };
    }
    let Some(id) = id else {
        return Err(JsonRpcParseError::invalid(
            "JSON-RPC message requires a method or response id",
        ));
    };
    let has_result = object.contains_key("result");
    let has_error = object.contains_key("error");
    if has_result == has_error {
        return Err(JsonRpcParseError {
            id,
            code: INVALID_REQUEST,
            message: "response must carry exactly one of result or error".to_owned(),
        });
    }
    if has_result {
        return Ok(JsonRpcMessage::Response(JsonRpcResponse {
            id,
            result: object.remove("result"),
            error: None,
        }));
    }
    let error_value = object.remove("error").unwrap_or(Value::Null);
    let error: JsonRpcError =
        serde_json::from_value(error_value).map_err(|error| JsonRpcParseError {
            id: id.clone(),
            code: INVALID_REQUEST,
            message: bounded_message(&format!("invalid error object: {error}")),
        })?;
    Ok(JsonRpcMessage::Response(JsonRpcResponse::error(id, error)))
}

/// Parses a JSON value as a valid request identifier.
pub fn parse_request_id(value: &Value, limits: &JsonLimits) -> Result<RequestId, String> {
    match value {
        Value::String(text) => {
            validate_non_empty_bounded("id", text, limits.max_id_bytes)?;
            Ok(RequestId::String(text.clone()))
        }
        other => parse_request_id_ref_number(other),
    }
}

fn parse_request_id_value(value: Value, limits: &JsonLimits) -> Result<RequestId, String> {
    match value {
        Value::String(text) => {
            validate_non_empty_bounded("id", &text, limits.max_id_bytes)?;
            Ok(RequestId::String(text))
        }
        other => parse_request_id_ref_number(&other),
    }
}

fn parse_request_id_ref_number(value: &Value) -> Result<RequestId, String> {
    match value {
        Value::Number(number) => {
            if let Some(value) = number.as_i64() {
                Ok(RequestId::Number(value))
            } else if let Some(value) = number.as_u64() {
                i64::try_from(value)
                    .map(RequestId::Number)
                    .map_err(|_| "id number is out of range".to_owned())
            } else {
                Err("id number must be an integer".to_owned())
            }
        }
        Value::Null => Ok(RequestId::Null),
        _ => Err("id must be a string, integer, or null".to_owned()),
    }
}

fn validate_non_empty_bounded(field: &str, value: &str, max_bytes: usize) -> Result<(), String> {
    if value.is_empty() {
        return Err(format!("{field} must not be empty"));
    }
    if value.len() > max_bytes {
        return Err(format!("{field} exceeds the {max_bytes}-byte limit"));
    }
    Ok(())
}

fn bounded_message(message: &str) -> String {
    const MAX_CHARS: usize = 512;
    if message.chars().count() <= MAX_CHARS {
        return message.to_owned();
    }
    message.chars().take(MAX_CHARS).collect()
}

fn value_within_depth(value: &Value, depth: usize, max_depth: usize) -> bool {
    if depth > max_depth {
        return false;
    }
    match value {
        Value::Array(items) => items
            .iter()
            .all(|item| value_within_depth(item, depth.saturating_add(1), max_depth)),
        Value::Object(map) => map
            .values()
            .all(|item| value_within_depth(item, depth.saturating_add(1), max_depth)),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn limits() -> JsonLimits {
        JsonLimits {
            max_message_bytes: 1024,
            max_depth: 8,
            ..JsonLimits::default()
        }
    }

    #[test]
    fn parses_request_notification_and_response() {
        let parsed = parse_message(
            r#"{"jsonrpc":"2.0","id":"a","method":"initialize","params":{"x":1}}"#,
            &limits(),
        )
        .unwrap();
        match parsed {
            JsonRpcMessage::Request(request) => {
                assert_eq!(request.id, RequestId::String("a".to_owned()));
                assert_eq!(request.method, "initialize");
            }
            other => panic!("expected request, got {other:?}"),
        }

        let parsed = parse_message(
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            &limits(),
        )
        .unwrap();
        assert!(matches!(parsed, JsonRpcMessage::Notification(_)));

        let response = JsonRpcResponse::success(RequestId::Number(1), json!({"ok": true}));
        let text = serde_json::to_string(&response).unwrap();
        let parsed = parse_message(&text, &limits()).unwrap();
        assert!(matches!(parsed, JsonRpcMessage::Response(_)));
    }

    #[test]
    fn accepts_string_integer_and_null_ids() {
        for id in [json!("x"), json!(7), json!(null)] {
            let message = json!({"jsonrpc": "2.0", "id": id, "method": "ping"});
            let parsed = parse_message(&message.to_string(), &limits()).unwrap();
            assert!(matches!(parsed, JsonRpcMessage::Request(_)));
        }
        let bad = json!({"jsonrpc": "2.0", "id": 1.5, "method": "ping"});
        assert_eq!(
            parse_message(&bad.to_string(), &limits()).unwrap_err().code,
            INVALID_REQUEST
        );
        let bad = json!({"jsonrpc": "2.0", "id": true, "method": "ping"});
        assert_eq!(
            parse_message(&bad.to_string(), &limits()).unwrap_err().code,
            INVALID_REQUEST
        );
    }

    #[test]
    fn rejects_garbage_without_panicking() {
        for text in ["", "{", "[]", "null", "42", "{\"jsonrpc\":\"1.0\"}"] {
            let error = parse_message(text, &limits()).unwrap_err();
            assert!(matches!(error.code, PARSE_ERROR | INVALID_REQUEST));
        }
    }

    #[test]
    fn enforces_size_and_depth_limits() {
        let oversized = format!(
            "{{\"jsonrpc\":\"2.0\",\"method\":\"{}\"}}",
            "x".repeat(2000)
        );
        assert_eq!(
            parse_message(&oversized, &limits()).unwrap_err().code,
            PARSE_ERROR
        );

        let nested = format!("{}0{}", "[".repeat(32), "]".repeat(32));
        let deep = json!({"jsonrpc": "2.0", "id": 1, "method": "ping", "params": {"x": serde_json::from_str::<Value>(&nested).unwrap_or(Value::Null)}});
        assert_eq!(
            parse_message(&deep.to_string(), &limits())
                .unwrap_err()
                .code,
            PARSE_ERROR
        );
    }

    #[test]
    fn response_round_trip_preserves_error() {
        let response = JsonRpcResponse::error(
            RequestId::Null,
            JsonRpcError::with_data(INVALID_PARAMS, "bad", json!({"field": "x"})),
        );
        let text = serde_json::to_string(&response).unwrap();
        let parsed: JsonRpcResponse = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed, response);
    }

    #[test]
    fn rejects_invalid_params_type() {
        let message = json!({"jsonrpc": "2.0", "id": 1, "method": "ping", "params": "x"});
        assert_eq!(
            parse_message(&message.to_string(), &limits())
                .unwrap_err()
                .code,
            INVALID_REQUEST
        );
    }

    #[test]
    fn tool_error_helper_serializes_and_parses_structured_data() {
        let error = tool_error_to_jsonrpc(
            "create_node",
            "invalid_input",
            INVALID_PARAMS,
            "invalid input: bad color",
            Some(json!({"message": "bad color"})),
        );
        assert_eq!(error.code, INVALID_PARAMS);
        assert_eq!(error.message, "invalid input: bad color");
        let data = error.data.as_ref().unwrap();
        assert_eq!(data["tool"], json!("create_node"));
        assert_eq!(data["kind"], json!("invalid_input"));
        assert_eq!(data["code"], json!(INVALID_PARAMS));
        assert_eq!(data["details"]["message"], json!("bad color"));

        let response = JsonRpcResponse::error(RequestId::Number(7), error.clone());
        let text = serde_json::to_string(&response).unwrap();
        let parsed = parse_message(&text, &limits()).unwrap();
        match parsed {
            JsonRpcMessage::Response(parsed) => {
                assert_eq!(parsed.id, RequestId::Number(7));
                assert_eq!(parsed.error, Some(error));
            }
            other => panic!("expected response, got {other:?}"),
        }

        let without_details =
            tool_error_to_jsonrpc("find_nodes", "timeout", SERVER_ERROR, "timed out", None);
        let data = without_details.data.as_ref().unwrap();
        assert!(data.get("details").is_none());
        assert_eq!(data["kind"], json!("timeout"));
    }

    #[test]
    fn enforces_exact_depth_boundary() {
        let limits = JsonLimits {
            max_depth: 2,
            ..JsonLimits::default()
        };
        assert!(
            parse_message(
                r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":{}}"#,
                &limits
            )
            .is_ok()
        );
        assert_eq!(
            parse_message(
                r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":{"a":1}}"#,
                &limits
            )
            .unwrap_err()
            .code,
            PARSE_ERROR
        );
        let zero_depth = JsonLimits {
            max_depth: 0,
            ..JsonLimits::default()
        };
        assert_eq!(
            parse_json_bounded("1", &zero_depth).unwrap_err().code,
            PARSE_ERROR
        );
    }

    #[test]
    fn request_id_deserialization_rejects_float() {
        assert!(serde_json::from_str::<RequestId>("1.5").is_err());
        assert!(serde_json::from_str::<RequestId>("1").is_ok());
        assert_eq!(
            serde_json::from_str::<RequestId>("\"a\"").unwrap(),
            RequestId::String("a".to_owned())
        );
        assert_eq!(
            serde_json::from_str::<RequestId>("null").unwrap(),
            RequestId::Null
        );
    }
}
