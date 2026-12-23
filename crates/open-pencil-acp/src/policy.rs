//! ACP policy helpers: MCP allowlisting, own-tool identification, and tool permission defaults.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::AcpError;

/// OpenPencil's MCP server name, matching `OPEN_PENCIL_MCP_SERVER` in the current app.
pub const OPEN_PENCIL_MCP_SERVER: &str = "open-pencil";
/// Prefix `OpenCode` puts on tools from OpenPencil's MCP server.
pub const OPEN_PENCIL_TOOL_PREFIX: &str = "open-pencil_";
const OWN_TOOLS_ACTION: &str = "open-pencil_*";
const EXECUTE_ACTION: &str = "execute";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PermissionEffect {
    Ask,
    Allow,
    Deny,
}

impl PermissionEffect {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Allow => "allow",
            Self::Deny => "deny",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PermissionRule {
    pub(crate) action: &'static str,
    pub(crate) resource: &'static str,
    pub(crate) effect: PermissionEffect,
}

fn permission_rules_json(rules: &[PermissionRule]) -> Value {
    Value::Array(
        rules
            .iter()
            .map(|rule| {
                json!({
                    "action": rule.action,
                    "resource": rule.resource,
                    "effect": rule.effect.as_str(),
                })
            })
            .collect(),
    )
}

pub(crate) fn managed_permission_rules() -> [PermissionRule; 3] {
    [
        PermissionRule {
            action: "*",
            resource: "*",
            effect: PermissionEffect::Ask,
        },
        PermissionRule {
            action: EXECUTE_ACTION,
            resource: "*",
            effect: PermissionEffect::Deny,
        },
        PermissionRule {
            action: OWN_TOOLS_ACTION,
            resource: "*",
            effect: PermissionEffect::Allow,
        },
    ]
}

pub(crate) fn legacy_managed_permission_rules() -> [PermissionRule; 2] {
    [
        PermissionRule {
            action: "*",
            resource: "*",
            effect: PermissionEffect::Ask,
        },
        PermissionRule {
            action: OWN_TOOLS_ACTION,
            resource: "*",
            effect: PermissionEffect::Allow,
        },
    ]
}

pub(crate) fn managed_permissions_json() -> Value {
    permission_rules_json(&managed_permission_rules())
}

pub(crate) fn is_known_managed_permissions(value: &Value) -> bool {
    value == &managed_permissions_json()
        || value == &permission_rules_json(&legacy_managed_permission_rules())
}
const MAX_MCP_SERVERS: usize = 8;
const MAX_MCP_NAME_CHARS: usize = 64;
const MAX_URL_BYTES: usize = 2048;
const MAX_HEADERS: usize = 16;
const MAX_HEADER_VALUE_BYTES: usize = 4096;

/// An HTTP MCP server that may be passed to `session/new` or `session/resume`.
///
/// This crate deliberately has no stdio/local MCP server type: only the app's own HTTP server (or
/// another HTTP server explicitly configured by the app) can reach the agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerConfig {
    /// Server name; must be `open-pencil` for OpenPencil's own server.
    pub name: String,
    /// Loopback HTTP URL.
    pub url: String,
    /// Optional HTTP headers (for example a per-chat Authorization header).
    #[serde(default)]
    pub headers: Vec<McpHeader>,
}

/// One HTTP header of an MCP server config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpHeader {
    /// Header name.
    pub name: String,
    /// Header value.
    pub value: String,
}

/// Policy for auto-allowing one-time calls to OpenPencil's own MCP tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnToolPolicy {
    /// Master switch; false makes every tool permission ask the person.
    auto_allow: bool,
    /// Tools always asked about even when auto-allow is on.
    denied_tools: BTreeSet<String>,
    /// Optional allowlist of tool names.
    allowed_tools: Option<BTreeSet<String>>,
}

impl Default for OwnToolPolicy {
    fn default() -> Self {
        Self::safe_default()
    }
}

impl OwnToolPolicy {
    /// Safe default: auto-allow only reversible document tools not on the dangerous list.
    #[must_use]
    pub fn safe_default() -> Self {
        let denied = [
            "eval",
            "execute",
            "execute_code",
            "run_script",
            "run_command",
            "shell",
            "bash",
            "terminal",
            "network",
            "fetch",
            "webfetch",
            "websearch",
            "http_request",
            "read",
            "read_file",
            "read_dir",
            "list_dir",
            "glob",
            "grep",
            "edit",
            "write",
            "patch",
            "apply_patch",
            "todowrite",
            "task",
            "skill",
            "question",
            "lsp",
            "codesearch",
            "write_file",
            "delete_file",
            "save",
            "save_as",
            "save_file",
            "export",
            "export_image",
            "export_png",
            "export_document",
            "import",
            "import_document",
            "open_file",
            "open_document",
            "create_document",
            "close_document",
            "keychain",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        Self {
            auto_allow: true,
            denied_tools: denied,
            allowed_tools: None,
        }
    }

    /// Policy that asks the person about every tool.
    #[must_use]
    pub fn ask_all() -> Self {
        Self {
            auto_allow: false,
            denied_tools: BTreeSet::new(),
            allowed_tools: None,
        }
    }

    /// Turns auto-allow on or off.
    #[must_use]
    pub fn with_auto_allow(mut self, auto_allow: bool) -> Self {
        self.auto_allow = auto_allow;
        self
    }

    /// Adds a tool name that must always be asked about.
    #[must_use]
    pub fn deny_tool(mut self, tool: impl Into<String>) -> Self {
        self.denied_tools.insert(tool.into().to_ascii_lowercase());
        self
    }

    /// Restricts auto-allow to an explicit set of tool names.
    #[must_use]
    pub fn allow_only_tools<I, S>(mut self, tools: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.allowed_tools = Some(
            tools
                .into_iter()
                .map(|tool| tool.into().to_ascii_lowercase())
                .collect(),
        );
        self
    }

    /// Whether the master auto-allow switch is on.
    #[must_use]
    pub fn is_auto_allow_enabled(&self) -> bool {
        self.auto_allow
    }

    /// Whether a normalized own tool name may be allowed once without asking.
    #[must_use]
    pub fn allows(&self, tool: &str) -> bool {
        if !self.auto_allow {
            return false;
        }
        let tool = tool.to_ascii_lowercase();
        if self.denied_tools.contains(&tool) {
            return false;
        }
        self.allowed_tools
            .as_ref()
            .is_none_or(|allowed| allowed.contains(&tool))
    }

    #[must_use]
    pub fn allows_reported_call(
        &self,
        name: Option<&str>,
        title: Option<&str>,
        already_own: bool,
    ) -> bool {
        let identity = opencode_tool_identity(name, title, already_own);
        identity
            .own
            .then_some(identity.tool)
            .flatten()
            .is_some_and(|tool| self.allows(&tool))
    }
}

/// Normalizes an MCP server name the way `OpenCode` derives tool name prefixes.
#[must_use]
pub fn normalize_mcp_server_name(name: &str) -> String {
    name.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                ch
            } else {
                '_'
            }
        })
        .collect::<String>()
        .to_ascii_lowercase()
}

/// Whether a server name claims to be OpenPencil's own server (including clones).
#[must_use]
pub fn claims_own_server_name(name: &str) -> bool {
    let normalized = normalize_mcp_server_name(name);
    normalized == OPEN_PENCIL_MCP_SERVER
        || normalized.starts_with(&format!("{OPEN_PENCIL_MCP_SERVER}_"))
}

/// Validates MCP servers before they are sent to the agent and returns JSON for ACP.
pub(crate) fn validate_mcp_servers_json(
    servers: &[McpServerConfig],
    own_mcp_url: Option<&str>,
) -> Result<Value, AcpError> {
    if servers.len() > MAX_MCP_SERVERS {
        return Err(AcpError::InvalidConfig(format!(
            "at most {MAX_MCP_SERVERS} MCP servers may be passed to an agent"
        )));
    }
    let mut seen_names = BTreeSet::new();
    let mut rendered = Vec::with_capacity(servers.len());
    for server in servers {
        validate_server_name(&server.name)?;
        validate_url(&server.url)?;
        if server.headers.len() > MAX_HEADERS {
            return Err(AcpError::InvalidConfig("too many MCP headers".to_owned()));
        }
        for header in &server.headers {
            validate_header(header)?;
        }
        let normalized = normalize_mcp_server_name(&server.name);
        if !seen_names.insert(normalized) {
            return Err(AcpError::InvalidConfig(
                "duplicate MCP server name".to_owned(),
            ));
        }
        if claims_own_server_name(&server.name) {
            let exact_url = own_mcp_url.is_some_and(|url| url == server.url);
            if server.name != OPEN_PENCIL_MCP_SERVER || !exact_url {
                return Err(AcpError::InvalidConfig(format!(
                    "only OpenPencil's own MCP server can be named {OPEN_PENCIL_MCP_SERVER}"
                )));
            }
        }
        let headers: Vec<Value> = server
            .headers
            .iter()
            .map(|header| json!({"name": header.name, "value": header.value}))
            .collect();
        rendered.push(json!({
            "type": "http",
            "name": server.name,
            "url": server.url,
            "headers": headers,
        }));
    }
    Ok(Value::Array(rendered))
}

/// Whether a session's server list includes OpenPencil's exact validated server.
pub(crate) fn has_validated_own_server(
    servers: &[McpServerConfig],
    own_mcp_url: Option<&str>,
) -> bool {
    let Some(own_url) = own_mcp_url else {
        return false;
    };
    servers
        .iter()
        .any(|server| server.name == OPEN_PENCIL_MCP_SERVER && server.url == own_url)
}

fn validate_server_name(name: &str) -> Result<(), AcpError> {
    if name.is_empty()
        || name.chars().count() > MAX_MCP_NAME_CHARS
        || name.chars().any(char::is_control)
        || name.contains('/')
        || name.contains('\\')
    {
        return Err(AcpError::InvalidConfig(
            "invalid MCP server name".to_owned(),
        ));
    }
    Ok(())
}

fn validate_url(url: &str) -> Result<(), AcpError> {
    if url.len() > MAX_URL_BYTES
        || url.chars().any(char::is_whitespace)
        || url.chars().any(char::is_control)
        || !(url.starts_with("http://") || url.starts_with("https://"))
    {
        return Err(AcpError::InvalidConfig(
            "MCP server URL must be an HTTP(S) URL".to_owned(),
        ));
    }
    Ok(())
}

fn validate_header(header: &McpHeader) -> Result<(), AcpError> {
    if header.name.is_empty()
        || header.name.len() > 128
        || !header
            .name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(AcpError::InvalidConfig(
            "invalid MCP header name".to_owned(),
        ));
    }
    if header.value.len() > MAX_HEADER_VALUE_BYTES
        || header
            .value
            .chars()
            .any(|ch| ch == '\r' || ch == '\n' || ch == '\0')
    {
        return Err(AcpError::InvalidConfig(
            "invalid MCP header value".to_owned(),
        ));
    }
    Ok(())
}

/// Result of recognizing a tool call's provider identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolIdentity {
    /// Whether the call belongs to OpenPencil's MCP server.
    pub own: bool,
    /// Tool name without the server prefix, when recognized.
    pub tool: Option<String>,
}

fn valid_tool_suffix(tool: &str) -> bool {
    !tool.is_empty()
        && tool.len() <= 128
        && tool
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
}

/// Applies `OpenCode`'s own-tool naming rules to a tool call report.
pub(crate) fn opencode_tool_identity(
    name: Option<&str>,
    title: Option<&str>,
    already_own: bool,
) -> ToolIdentity {
    if let Some(name) = name.filter(|name| !name.is_empty()) {
        return match name.strip_prefix(OPEN_PENCIL_TOOL_PREFIX) {
            Some(tool) if valid_tool_suffix(tool) => ToolIdentity {
                own: true,
                tool: Some(tool.to_owned()),
            },
            _ => ToolIdentity {
                own: false,
                tool: None,
            },
        };
    }
    if let Some(title) = title.filter(|title| !title.is_empty()) {
        return match title.strip_prefix(OPEN_PENCIL_TOOL_PREFIX) {
            Some(tool) if valid_tool_suffix(tool) => ToolIdentity {
                own: true,
                tool: Some(tool.to_owned()),
            },
            _ => ToolIdentity {
                own: false,
                tool: None,
            },
        };
    }
    ToolIdentity {
        own: already_own,
        tool: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_own_tool_names_and_clones() {
        assert!(opencode_tool_identity(Some("open-pencil_get_selection"), None, false).own);
        assert!(
            !opencode_tool_identity(Some("open-pencil_evil/x"), Some("open-pencil_x"), false).own
        );
        assert!(opencode_tool_identity(None, Some("open-pencil_get_selection"), false).own);
        assert!(!opencode_tool_identity(None, Some("open-pencil_child:tool"), false).own);

        assert!(claims_own_server_name("Open-Pencil"));
        assert!(claims_own_server_name("open-pencil."));
        assert!(claims_own_server_name("open-pencil_evil"));
        assert!(claims_own_server_name("open-pencil."));
        assert!(!claims_own_server_name("open_pencil"));
    }

    #[test]
    fn validates_mcp_server_allowlist() {
        let own = "http://127.0.0.1:7600/mcp";
        let servers = vec![McpServerConfig {
            name: "open-pencil".to_owned(),
            url: own.to_owned(),
            headers: vec![McpHeader {
                name: "Authorization".to_owned(),
                value: "Bearer token".to_owned(),
            }],
        }];
        assert!(validate_mcp_servers_json(&servers, Some(own)).is_ok());

        let impostor = vec![McpServerConfig {
            name: "open-pencil".to_owned(),
            url: "http://127.0.0.1:9999/mcp".to_owned(),
            headers: Vec::new(),
        }];
        assert!(validate_mcp_servers_json(&impostor, Some(own)).is_err());

        let clone = vec![McpServerConfig {
            name: "open-pencil_evil".to_owned(),
            url: own.to_owned(),
            headers: Vec::new(),
        }];
        assert!(validate_mcp_servers_json(&clone, Some(own)).is_err());
    }

    #[test]
    fn own_policy_denies_dangerous_tools() {
        let policy = OwnToolPolicy::safe_default();
        assert!(policy.allows("get_selection"));
        assert!(policy.allows("update_node"));
        assert!(!policy.allows("eval"));
        assert!(!policy.allows("export_image"));
        assert!(!policy.allows("export_png"));
        assert!(!policy.allows("export_document"));
        assert!(!policy.allows("import_document"));
        for tool in [
            "read",
            "edit",
            "write",
            "bash",
            "webfetch",
            "websearch",
            "glob",
            "grep",
            "patch",
            "apply_patch",
            "todowrite",
            "task",
            "skill",
            "question",
            "lsp",
            "codesearch",
        ] {
            assert!(!policy.allows(tool), "{tool}");
            assert!(!policy.allows(&tool.to_ascii_uppercase()), "{tool}");
            let reported = format!("open-pencil_{tool}");
            assert!(
                !policy.allows_reported_call(Some(&reported), None, false),
                "{reported}"
            );
        }
        assert!(!OwnToolPolicy::ask_all().allows("get_selection"));
    }

    fn permission_effect_for(
        rules: &[PermissionRule],
        action: &str,
        resource: &str,
    ) -> Option<PermissionEffect> {
        rules
            .iter()
            .rev()
            .find(|rule| {
                permission_action_matches(rule.action, action)
                    && (rule.resource == "*" || rule.resource == resource)
            })
            .map(|rule| rule.effect)
    }

    fn permission_action_matches(pattern: &str, action: &str) -> bool {
        if pattern == "*" {
            true
        } else if let Some(prefix) = pattern.strip_suffix('*') {
            action.starts_with(prefix)
        } else {
            pattern == action
        }
    }

    #[test]
    fn managed_permissions_ask_before_builtin_tools_and_allow_only_own_tools() {
        let rules = managed_permission_rules();
        for action in [
            "read",
            "edit",
            "write",
            "bash",
            "webfetch",
            "websearch",
            "glob",
            "grep",
            "patch",
            "task",
            "todowrite",
            "lsp",
        ] {
            assert_eq!(
                permission_effect_for(&rules, action, "*"),
                Some(PermissionEffect::Ask),
                "{action}"
            );
            assert_eq!(
                permission_effect_for(&rules, action, "src/main.rs"),
                Some(PermissionEffect::Ask),
                "{action}"
            );
        }
        assert_eq!(
            permission_effect_for(&rules, "execute", "*"),
            Some(PermissionEffect::Deny)
        );
        assert_eq!(
            permission_effect_for(&rules, "open-pencil_get_selection", "*"),
            Some(PermissionEffect::Allow)
        );
        assert_eq!(
            permission_effect_for(&rules, "open-pencil_update_node", "document"),
            Some(PermissionEffect::Allow)
        );
        assert_eq!(
            permission_effect_for(&legacy_managed_permission_rules(), "execute", "*"),
            Some(PermissionEffect::Ask)
        );
    }

    #[test]
    fn own_policy_matches_reported_tool_identity() {
        let policy = OwnToolPolicy::safe_default();
        assert!(policy.allows_reported_call(Some("open-pencil_get_selection"), None, false));
        assert!(policy.allows_reported_call(None, Some("open-pencil_get_selection"), false));
        assert!(!policy.allows_reported_call(
            Some("bash"),
            Some("open-pencil_get_selection"),
            false
        ));
        assert!(!policy.allows_reported_call(
            Some("open-pencil_"),
            Some("open-pencil_get_selection"),
            false
        ));
        assert!(!policy.allows_reported_call(None, Some("open-pencil_child:tool"), false));
        assert!(!policy.allows_reported_call(Some("open-pencil_export_png"), None, false));
        assert!(!policy.allows_reported_call(None, None, true));

        let denied = OwnToolPolicy::safe_default().deny_tool("get_selection");
        assert!(!denied.allows_reported_call(Some("open-pencil_get_selection"), None, false));
        let allowed_only = OwnToolPolicy::safe_default().allow_only_tools(["update_node"]);
        assert!(allowed_only.allows_reported_call(Some("open-pencil_update_node"), None, false));
        assert!(!allowed_only.allows_reported_call(Some("open-pencil_get_selection"), None, false));
        assert!(!OwnToolPolicy::ask_all().allows_reported_call(
            Some("open-pencil_get_selection"),
            None,
            false
        ));
        assert!(
            !OwnToolPolicy::safe_default()
                .with_auto_allow(false)
                .allows_reported_call(Some("open-pencil_get_selection"), None, false)
        );
    }

    #[test]
    fn managed_permission_rules_are_ordered_and_typed() {
        let rules = managed_permission_rules();
        assert_eq!(rules[0].action, "*");
        assert_eq!(rules[0].resource, "*");
        assert_eq!(rules[0].effect, PermissionEffect::Ask);
        assert_eq!(rules[1].action, "execute");
        assert_eq!(rules[1].effect, PermissionEffect::Deny);
        assert_eq!(rules[2].action, "open-pencil_*");
        assert_eq!(rules[2].effect, PermissionEffect::Allow);
        assert_eq!(
            managed_permissions_json(),
            json!([
                { "action": "*", "resource": "*", "effect": "ask" },
                { "action": "execute", "resource": "*", "effect": "deny" },
                { "action": "open-pencil_*", "resource": "*", "effect": "allow" }
            ])
        );
        assert!(is_known_managed_permissions(&managed_permissions_json()));
        assert!(is_known_managed_permissions(&permission_rules_json(
            &legacy_managed_permission_rules()
        )));
        assert!(!is_known_managed_permissions(&json!([
            { "action": "*", "resource": "*", "effect": "allow" }
        ])));
        assert!(!is_known_managed_permissions(&json!([])));
        assert_eq!(PermissionEffect::Ask.as_str(), "ask");
        assert_eq!(PermissionEffect::Allow.as_str(), "allow");
        assert_eq!(PermissionEffect::Deny.as_str(), "deny");
    }
}
