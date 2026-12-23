//! MCP (Model Context Protocol) client bridge for stdio and HTTP servers.
//!
//! Reads optional `<project_root>/.LocalAIse/mcp.json`, but only for servers
//! the project opted into (`project.json` → `mcp.enabled` + `mcp.servers`).
//! Stdio servers run as one persistent child per server ([`McpPool`]) with
//! an explicit environment allowlist (`env_clear()` + per-server values,
//! `keychain:` references resolved at spawn). Children are stopped on app
//! exit via the pool's shutdown.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command as TokioCommand};
use tokio::sync::Mutex as AsyncMutex;

use super::registry::ToolRegistry;
use super::tool::{ToolContext, ToolDefinition, ToolMeta};
use crate::projects::layout::ProjectMcpSettings;
use crate::runtime::secrets;
use crate::sandbox::confirm::ActionKind;
use crate::tools::ToolResult;

const RPC_TIMEOUT: Duration = Duration::from_secs(30);
const KEYCHAIN_PREFIX: &str = "keychain:";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerConfig {
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    pub url: Option<String>,
    pub bearer_token: Option<String>,
    #[serde(default)]
    pub requires_internet: bool,
    /// Raw tool names that only read: mapped to `ActionKind::Read`.
    #[serde(default)]
    pub read_only_tools: Vec<String>,
    /// Per-tool action kind override: `read` / `create` / `modify` /
    /// `delete` / `network`. Wins over `readOnlyTools` legacy fallback.
    #[serde(default)]
    pub tool_kinds: HashMap<String, String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConfigFile {
    #[serde(default)]
    pub servers: HashMap<String, McpServerConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct McpToolInfo {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default = "default_schema")]
    input_schema: Value,
}

fn default_schema() -> Value {
    json!({ "type": "object", "properties": {} })
}

/// One-line status of an MCP server, for the UI / `mcp_status` command.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerStatus {
    pub name: String,
    pub opted_in: bool,
    pub requires_internet: bool,
    pub running: bool,
    pub detail: String,
}

/// The allowlisted variables every MCP child may inherit. Everything else
/// from the parent environment (tokens, home-blobs, …) stays out.
const ENV_ALLOWLIST: &[&str] = &[
    "PATH",
    "SYSTEMROOT",
    "SystemDrive",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "HOME",
    "TMPDIR",
    "LANG",
    "LC_ALL",
    "SSL_CERT_FILE",
];

/// Builds the child environment: allowlist from `get_var`, `PYTHONUTF8` on
/// Windows, `WORKSPACE_ROOT`, then per-server values with `keychain:`
/// references resolved through `get_secret`. A missing secret is an error —
/// the server must not start half-configured.
fn build_child_env(
    server: &McpServerConfig,
    project_root: &Path,
    get_var: impl Fn(&str) -> Option<String>,
    get_secret: impl Fn(&str) -> Result<Option<String>, String>,
) -> Result<HashMap<String, String>, String> {
    let mut env: HashMap<String, String> = HashMap::new();
    for name in ENV_ALLOWLIST {
        if let Some(value) = get_var(name) {
            env.insert(name.to_string(), value);
        }
    }
    if cfg!(windows) {
        env.insert("PYTHONUTF8".to_string(), "1".to_string());
        env.entry("PYTHONIOENCODING".to_string()).or_insert_with(|| "utf-8".to_string());
    }
    env.insert(
        "WORKSPACE_ROOT".to_string(),
        project_root.to_string_lossy().into_owned(),
    );
    for (key, value) in &server.env {
        match value.strip_prefix(KEYCHAIN_PREFIX) {
            Some(secret_name) => {
                let secret = get_secret(secret_name)?
                    .ok_or_else(|| format!("keychain secret '{secret_name}' is not stored"))?;
                env.insert(key.clone(), secret);
            }
            None => {
                env.insert(key.clone(), value.clone());
            }
        }
    }
    Ok(env)
}

fn resolve_bearer(token: &str) -> Result<String, String> {
    match token.strip_prefix(KEYCHAIN_PREFIX) {
        Some(name) => secrets::get_secret(name)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("keychain secret '{name}' is not stored")),
        None => Ok(token.to_string()),
    }
}

fn parse_action_kind(raw: &str) -> Option<ActionKind> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "read" => Some(ActionKind::Read),
        "create" => Some(ActionKind::Create),
        "modify" => Some(ActionKind::Modify),
        "delete" => Some(ActionKind::Delete),
        "network" => Some(ActionKind::Network),
        _ => None,
    }
}

/// Per-tool action kind: explicit `toolKinds` first, then `readOnlyTools`,
/// then the legacy fallback (network servers → Network, else Modify).
pub fn resolve_action_kind(server: &McpServerConfig, raw_tool_name: &str) -> ActionKind {
    if let Some(kind) = server.tool_kinds.get(raw_tool_name).and_then(|v| parse_action_kind(v)) {
        return kind;
    }
    if server.read_only_tools.iter().any(|t| t == raw_tool_name) {
        return ActionKind::Read;
    }
    if server.requires_internet {
        ActionKind::Network
    } else {
        ActionKind::Modify
    }
}

/// Loads `<project_root>/.LocalAIse/mcp.json` and registers discovered tools
/// into `registry`. Only servers named in the project's MCP opt-in
/// (`mcp.enabled` + `mcp.servers`) are considered; network servers also
/// need `mcp.allowNetworkServers`. Failures are logged and skipped.
pub async fn register_project_mcp_tools(
    project_root: &Path,
    internet_enabled: bool,
    settings: &ProjectMcpSettings,
    registry: &mut ToolRegistry,
) {
    if !settings.enabled {
        return;
    }
    let cfg_path = project_root.join(".LocalAIse").join("mcp.json");
    let Ok(raw) = std::fs::read_to_string(cfg_path) else {
        return;
    };
    let Ok(cfg) = serde_json::from_str::<McpConfigFile>(&raw) else {
        log::warn!("[mcp] failed to parse .LocalAIse/mcp.json");
        return;
    };

    for (server_name, server_cfg) in cfg.servers {
        if !settings.servers.iter().any(|s| s == &server_name) {
            log::info!("[mcp] skipping server '{}' (not opted in for this project)", server_name);
            continue;
        }
        if server_cfg.requires_internet && !(internet_enabled && settings.allow_network_servers) {
            log::info!("[mcp] skipping server '{}' (internet/network servers not allowed)", server_name);
            continue;
        }
        match discover_tools(project_root, &server_name, &server_cfg).await {
            Ok(tools) => {
                for tool in tools {
                    let full_id = format!(
                        "mcp_{}_{}",
                        sanitize(&server_name),
                        sanitize(&tool.name)
                    );
                    registry.register(Arc::new(McpToolDefinition {
                        id: full_id,
                        description: tool.description,
                        parameters_schema: tool.input_schema,
                        raw_tool_name: tool.name,
                        server_name: server_name.clone(),
                        server: server_cfg.clone(),
                        pool: McpPool::global(),
                    }));
                }
            }
            Err(err) => {
                log::warn!("[mcp] failed to list tools from '{}': {}", server_name, err);
            }
        }
    }
}

/// Server statuses for one project: opt-in, network need, liveness.
pub fn server_statuses(project_root: &Path, settings: &ProjectMcpSettings) -> Vec<McpServerStatus> {
    let cfg_path = project_root.join(".LocalAIse").join("mcp.json");
    let Ok(raw) = std::fs::read_to_string(cfg_path) else {
        return Vec::new();
    };
    let Ok(cfg) = serde_json::from_str::<McpConfigFile>(&raw) else {
        return Vec::new();
    };
    let pool = McpPool::global();
    cfg.servers
        .into_iter()
        .map(|(name, server_cfg)| {
            let opted_in = settings.enabled && settings.servers.iter().any(|s| s == &name);
            let running = pool.is_running(&name);
            McpServerStatus {
                detail: if !opted_in {
                    "not enabled for this project".to_string()
                } else if running {
                    "running".to_string()
                } else {
                    "configured; starts on first use".to_string()
                },
                requires_internet: server_cfg.requires_internet,
                opted_in,
                running,
                name,
            }
        })
        .collect()
}

fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect()
}

async fn discover_tools(
    project_root: &Path,
    server_name: &str,
    server: &McpServerConfig,
) -> Result<Vec<McpToolInfo>, String> {
    let resp = rpc_call_map(project_root, server_name, server, &json!({}), "tools/list").await?;
    let tools_val = resp
        .get("result")
        .and_then(|r| r.get("tools"))
        .cloned()
        .unwrap_or_else(|| json!([]));
    serde_json::from_value::<Vec<McpToolInfo>>(tools_val)
        .map_err(|e| format!("invalid tools/list response: {e}"))
}

/// Sends one JSON-RPC request (stdio pool or HTTP) and returns the full
/// response envelope.
async fn rpc_call_map(
    project_root: &Path,
    server_name: &str,
    server: &McpServerConfig,
    params: &Value,
    method: &str,
) -> Result<Value, String> {
    if let Some(url) = &server.url {
        return http_rpc(server, url, method, params).await;
    }
    let client = McpPool::global()
        .client_for(server_name, server, project_root)
        .await?;
    client.request(method, params.clone()).await
}

async fn http_rpc(
    server: &McpServerConfig,
    url: &str,
    method: &str,
    params: &Value,
) -> Result<Value, String> {
    // HTTP servers need the initialize handshake first; do it best-effort.
    if method != "initialize" {
        let _ = http_rpc_once(server, url, "initialize", &json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "localaise", "version": "0.1.3" }
        }))
        .await;
    }
    http_rpc_once(server, url, method, params).await
}

async fn http_rpc_once(
    server: &McpServerConfig,
    url: &str,
    method: &str,
    params: &Value,
) -> Result<Value, String> {
    let payload = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params,
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let mut req = client.post(url).json(&payload);
    if let Some(token) = &server.bearer_token {
        req = req.bearer_auth(resolve_bearer(token)?);
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let body: Value = resp.json().await.map_err(|e| e.to_string())?;
    if let Some(err) = body.get("error") {
        return Err(err.to_string());
    }
    Ok(body)
}

// ---------------------------------------------------------------------------
// Persistent stdio pool
// ---------------------------------------------------------------------------

/// One pooled child process per server name.
pub struct McpPool {
    clients: Mutex<HashMap<String, Arc<StdioClient>>>,
}

impl McpPool {
    pub fn global() -> Arc<McpPool> {
        static POOL: OnceLock<Arc<McpPool>> = OnceLock::new();
        Arc::clone(POOL.get_or_init(|| Arc::new(McpPool { clients: Mutex::new(HashMap::new()) })))
    }

    pub fn is_running(&self, server_name: &str) -> bool {
        self.clients
            .lock()
            .ok()
            .and_then(|map| map.get(server_name).cloned())
            .map(|client| client.is_alive())
            .unwrap_or(false)
    }

    /// Stops every pooled child. Called on app exit (`RunEvent::Exit`).
    pub async fn shutdown(&self) {
        let clients: Vec<Arc<StdioClient>> = self
            .clients
            .lock()
            .map(|mut map| map.drain().map(|(_, c)| c).collect())
            .unwrap_or_default();
        for client in clients {
            client.stop().await;
        }
    }

    /// Drops one server's child so the next call respawns it.
    pub async fn restart(&self, server_name: &str) {
        let client = self
            .clients
            .lock()
            .ok()
            .and_then(|mut map| map.remove(server_name));
        if let Some(client) = client {
            client.stop().await;
        }
    }

    async fn client_for(
        &self,
        server_name: &str,
        server: &McpServerConfig,
        project_root: &Path,
    ) -> Result<Arc<StdioClient>, String> {
        {
            let map = self.clients.lock().map_err(|_| "mcp pool busy".to_string())?;
            if let Some(existing) = map.get(server_name) {
                if existing.is_alive() {
                    return Ok(Arc::clone(existing));
                }
            }
        }
        let client = StdioClient::spawn(server, project_root).await?;
        let mut map = self.clients.lock().map_err(|_| "mcp pool busy".to_string())?;
        map.insert(server_name.to_string(), Arc::clone(&client));
        Ok(client)
    }
}

struct StdioClient {
    stdin: Arc<AsyncMutex<ChildStdin>>,
    stdout: Arc<AsyncMutex<BufReader<ChildStdout>>>,
    child: Arc<AsyncMutex<Option<Child>>>,
    next_id: AtomicU64,
}

impl StdioClient {
    async fn spawn(server: &McpServerConfig, project_root: &Path) -> Result<Arc<Self>, String> {
        let cmd = server
            .command
            .as_deref()
            .ok_or_else(|| "MCP server config missing both 'command' and 'url'".to_string())?;
        let env = build_child_env(server, project_root, |name| std::env::var(name).ok(), |name| {
            secrets::get_secret(name).map_err(|e| e.to_string())
        })?;
        let mut child = TokioCommand::new(cmd)
            .args(&server.args)
            .env_clear()
            .envs(&env)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("failed to spawn '{cmd}': {e}"))?;
        let stdin = child.stdin.take().ok_or("missing child stdin")?;
        let stdout = child.stdout.take().ok_or("missing child stdout")?;
        let client = Arc::new(Self {
            stdin: Arc::new(AsyncMutex::new(stdin)),
            stdout: Arc::new(AsyncMutex::new(BufReader::new(stdout))),
            child: Arc::new(AsyncMutex::new(Some(child))),
            next_id: AtomicU64::new(1),
        });
        client
            .request(
                "initialize",
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": { "name": "localaise", "version": "0.1.3" }
                }),
            )
            .await?;
        client.notify("notifications/initialized").await?;
        Ok(client)
    }

    fn is_alive(&self) -> bool {
        let Ok(mut guard) = self.child.try_lock() else {
            return true; // locked elsewhere; assume alive
        };
        match guard.as_mut() {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => false,
        }
    }

    async fn stop(&self) {
        let child = self.child.lock().await.take();
        if let Some(mut child) = child {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
    }

    async fn notify(&self, method: &str) -> Result<(), String> {
        let line = json!({ "jsonrpc": "2.0", "method": method }).to_string();
        let mut stdin = self.stdin.lock().await;
        stdin.write_all(line.as_bytes()).await.map_err(|e| e.to_string())?;
        stdin.write_all(b"\n").await.map_err(|e| e.to_string())?;
        stdin.flush().await.map_err(|e| e.to_string())?;
        Ok(())
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let line = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        })
        .to_string();

        let stdin = Arc::clone(&self.stdin);
        let stdout = Arc::clone(&self.stdout);
        let exchange = async move {
            {
                let mut stdin = stdin.lock().await;
                stdin.write_all(line.as_bytes()).await.map_err(|e| e.to_string())?;
                stdin.write_all(b"\n").await.map_err(|e| e.to_string())?;
                stdin.flush().await.map_err(|e| e.to_string())?;
            }
            let mut reader = stdout.lock().await;
            loop {
                let mut buf = String::new();
                let n = reader.read_line(&mut buf).await.map_err(|e| e.to_string())?;
                if n == 0 {
                    return Err("MCP server closed its stdout".to_string());
                }
                let body: Value = serde_json::from_str(buf.trim())
                    .map_err(|e| format!("invalid JSON-RPC response: {e}"))?;
                // Skip notifications / unrelated ids until ours arrives.
                match body.get("id").and_then(Value::as_u64) {
                    Some(response_id) if response_id == id => {
                        if let Some(err) = body.get("error") {
                            return Err(err.to_string());
                        }
                        return Ok(body);
                    }
                    _ => continue,
                }
            }
        };
        tokio::time::timeout(RPC_TIMEOUT, exchange)
            .await
            .map_err(|_| format!("MCP '{method}' timed out after {RPC_TIMEOUT:?}"))?
    }
}

/// Maps a `tools/call` envelope onto a [`ToolResult`]. A well-formed
/// JSON-RPC response can still be a tool failure (`result.isError: true`,
/// which is how the mail server reports auth/extension/size errors) — that
/// must surface as an error, not a success, or the model and the activity
/// log will treat a failed call as having worked.
fn tool_result_from_response(tool_id: &str, resp: &Value) -> ToolResult {
    let result = resp.get("result");
    let text = result
        .and_then(|r| r.get("content"))
        .and_then(Value::as_array)
        .map(|parts| {
            parts
                .iter()
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| result.map(Value::to_string).unwrap_or_else(|| resp.to_string()));
    let is_error = result
        .and_then(|r| r.get("isError"))
        .and_then(Value::as_bool)
        == Some(true);
    if is_error {
        ToolResult::err(tool_id, text)
    } else {
        ToolResult::ok(tool_id, text)
    }
}

struct McpToolDefinition {
    id: String,
    description: String,
    parameters_schema: Value,
    raw_tool_name: String,
    server_name: String,
    server: McpServerConfig,
    pool: Arc<McpPool>,
}

#[async_trait]
impl ToolDefinition for McpToolDefinition {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: self.id.clone().into(),
            description: self.description.clone().into(),
            parameters_schema: self.parameters_schema.clone(),
            action_kind: resolve_action_kind(&self.server, &self.raw_tool_name),
            requires_internet: self.server.requires_internet,
        }
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext<'_>) -> ToolResult {
        let params = json!({ "name": self.raw_tool_name, "arguments": args });
        let result = if self.server.url.is_some() {
            rpc_call_map(ctx.project_root, &self.server_name, &self.server, &params, "tools/call").await
        } else {
            match self.pool.client_for(&self.server_name, &self.server, ctx.project_root).await {
                Ok(client) => client.request("tools/call", params).await,
                Err(err) => Err(err),
            }
        };
        match result {
            Ok(resp) => tool_result_from_response(&self.id, &resp),
            Err(err) => ToolResult::err(self.id.clone(), format!("MCP call failed: {err}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mcp_config_file() {
        let raw = r#"{
            "servers": {
                "notes": { "command": "npx", "args": ["-y", "notes-mcp"] },
                "webapi": { "url": "https://example.com/mcp", "requiresInternet": true }
            }
        }"#;
        let parsed: McpConfigFile = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.servers.len(), 2);
        assert!(!parsed.servers["notes"].requires_internet);
        assert!(parsed.servers["webapi"].requires_internet);
    }

    #[test]
    fn child_env_is_allowlisted_and_resolves_keychain_refs() {
        let mut server = McpServerConfig {
            command: Some("python".into()),
            args: Vec::new(),
            env: HashMap::from([
                ("MAIL_PASSWORD".to_string(), "keychain:gmail-imap-password".to_string()),
                ("PLAIN".to_string(), "visible".to_string()),
            ]),
            url: None,
            bearer_token: None,
            requires_internet: true,
            read_only_tools: Vec::new(),
            tool_kinds: HashMap::new(),
        };
        let env = build_child_env(
            &server,
            Path::new("/proj"),
            |name| match name {
                "PATH" => Some("/bin".into()),
                "SECRET_TOKEN" => Some("must-not-leak".into()),
                _ => None,
            },
            |name| {
                assert_eq!(name, "gmail-imap-password");
                Ok(Some("app-password".into()))
            },
        )
        .unwrap();
        assert_eq!(env["PATH"], "/bin");
        assert!(!env.contains_key("SECRET_TOKEN"), "parent env must not leak");
        assert_eq!(env["MAIL_PASSWORD"], "app-password");
        assert_eq!(env["PLAIN"], "visible");
        assert_eq!(env["WORKSPACE_ROOT"], "/proj");
        server.env.clear();
    }

    #[test]
    fn missing_keychain_secret_fails_spawn_env() {
        let server = McpServerConfig {
            command: Some("python".into()),
            args: Vec::new(),
            env: HashMap::from([("MAIL_PASSWORD".to_string(), "keychain:absent".to_string())]),
            url: None,
            bearer_token: None,
            requires_internet: true,
            read_only_tools: Vec::new(),
            tool_kinds: HashMap::new(),
        };
        let err = build_child_env(&server, Path::new("/p"), |_| None, |_| Ok(None))
            .unwrap_err();
        assert!(err.contains("absent"));
    }

    #[test]
    fn tool_level_is_error_becomes_tool_result_err() {
        let resp = json!({
            "jsonrpc": "2.0", "id": 3,
            "result": {
                "content": [{ "type": "text", "text": "Error: Extension '.exe' is blocked." }],
                "isError": true
            }
        });
        let result = tool_result_from_response("mcp_mail_mail_download_attachment", &resp);
        assert!(result.error.is_some());
        assert!(result.content().contains("blocked"));

        let ok_resp = json!({
            "jsonrpc": "2.0", "id": 4,
            "result": { "content": [{ "type": "text", "text": "done" }], "isError": false }
        });
        let ok = tool_result_from_response("mcp_mail_mail_search", &ok_resp);
        assert!(ok.error.is_none());
        assert_eq!(ok.content(), "done");

        // No isError field (older servers): treated as success, as before.
        let legacy = json!({ "result": { "content": [{ "type": "text", "text": "hi" }] } });
        assert!(tool_result_from_response("t", &legacy).error.is_none());
    }

    #[test]
    fn per_tool_kinds_and_read_only_win_over_legacy_fallback() {
        let server: McpServerConfig = serde_json::from_value(json!({
            "command": "python",
            "requiresInternet": true,
            "readOnlyTools": ["mail_search"],
            "toolKinds": {
                "mail_create_draft": "create",
                "mail_download_attachment": "modify"
            }
        }))
        .unwrap();
        assert_eq!(resolve_action_kind(&server, "mail_search"), ActionKind::Read);
        assert_eq!(resolve_action_kind(&server, "mail_create_draft"), ActionKind::Create);
        assert_eq!(resolve_action_kind(&server, "mail_download_attachment"), ActionKind::Modify);
        // Unclassified tool on a network server keeps the legacy Network kind.
        assert_eq!(resolve_action_kind(&server, "other"), ActionKind::Network);
    }
}
