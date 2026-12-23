#![no_main]

use libfuzzer_sys::fuzz_target;
use open_pencil_acp::{
    ElicitationContent, ElicitationValue, McpServerConfig, PermissionOptionKind, Question,
    QuestionRequest, QuestionResponse, classify_mode, redact_sensitive,
};
use serde_json::Value;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = PermissionOptionKind::parse(text);
        let _ = classify_mode(text);
    }
    let Ok(value) = serde_json::from_slice::<Value>(data) else {
        return;
    };
    let _ = serde_json::from_value::<QuestionRequest>(value.clone());
    let _ = serde_json::from_value::<Question>(value.clone());
    let _ = serde_json::from_value::<QuestionResponse>(value.clone());
    let _ = serde_json::from_value::<ElicitationValue>(value.clone());
    let _ = serde_json::from_value::<ElicitationContent>(value.clone());
    let _ = serde_json::from_value::<McpServerConfig>(value.clone());
    let _ = redact_sensitive(value);
});
