//! MCP server management for the UI: list configured servers, show their
//! status, and restart a pooled child. Registration into the agent happens
//! in `harness::mcp` at turn start; these commands only report/control.

use tauri::State;

use crate::error::{AppError, AppResult};
use crate::harness::mcp::{self, McpServerStatus};
use crate::projects::layout::{ProjectFile, ProjectMcpSettings, ProjectPaths};
use crate::runtime::secrets;
use crate::AppState;

fn project_settings(state: &AppState, project_id: &str) -> AppResult<(std::path::PathBuf, ProjectMcpSettings)> {
    let registry = state.registry()?;
    let record = registry
        .find(project_id)
        .ok_or_else(|| AppError::UnknownProject(project_id.to_string()))?;
    let root = record.path.clone();
    let settings = ProjectPaths::new(&root)
        .read()
        .map(|file| file.mcp)
        .unwrap_or_default();
    Ok((root, settings))
}

/// Servers configured in `<project>/.LocalAIse/mcp.json` with opt-in and
/// liveness from the pool.
#[tauri::command]
pub fn list_mcp_servers(
    state: State<'_, AppState>,
    project_id: String,
) -> AppResult<Vec<McpServerStatus>> {
    let (root, settings) = project_settings(&state, &project_id)?;
    Ok(mcp::server_statuses(&root, &settings))
}

/// Alias for the settings/status view: same data, named for status polls.
#[tauri::command]
pub fn mcp_status(
    state: State<'_, AppState>,
    project_id: String,
) -> AppResult<Vec<McpServerStatus>> {
    list_mcp_servers(state, project_id)
}

/// Generic secret names (`gmail-imap-password`, …) may be stored from
/// Settings. Provider keys (`provider:<id>`) stay on the provider path.
fn validate_secret_key(key: &str) -> AppResult<String> {
    let key = key.trim();
    if key.is_empty()
        || key.starts_with("provider:")
        || !key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(AppError::msg(
            "Secret name must be letters, digits, '-', '_' or '.' (and not a provider key).",
        ));
    }
    Ok(key.to_string())
}

/// Stores a generic secret (e.g. the Gmail app password) in the OS keychain.
/// Write-only, like provider keys: the value never comes back to the UI.
#[tauri::command]
pub fn save_secret(key: String, value: String) -> AppResult<()> {
    let key = validate_secret_key(&key)?;
    secrets::set_secret(&key, &value)
}

/// True when a generic secret is stored under `key`.
#[tauri::command]
pub fn secret_status(key: String) -> AppResult<bool> {
    Ok(secrets::has_secret(&validate_secret_key(&key)?))
}

/// The project's MCP opt-in as stored in `project.json`.
#[tauri::command]
pub fn get_mcp_settings(
    state: State<'_, AppState>,
    project_id: String,
) -> AppResult<ProjectMcpSettings> {
    let (_, settings) = project_settings(&state, &project_id)?;
    Ok(settings)
}

/// Updates the project's MCP opt-in in `project.json`. Server names must be
/// plain identifiers matching keys of `.LocalAIse/mcp.json`.
#[tauri::command]
pub fn set_mcp_settings(
    state: State<'_, AppState>,
    project_id: String,
    settings: ProjectMcpSettings,
) -> AppResult<ProjectMcpSettings> {
    let mut deduped: Vec<String> = Vec::new();
    for name in &settings.servers {
        let name = name.trim();
        if name.is_empty()
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            return Err(AppError::msg(format!(
                "Invalid MCP server name '{name}': letters, digits, '-' and '_' only."
            )));
        }
        if !deduped.iter().any(|existing| existing == name) {
            deduped.push(name.to_string());
        }
    }
    let settings = ProjectMcpSettings { servers: deduped, ..settings };

    let (root, _) = project_settings(&state, &project_id)?;
    let paths = ProjectPaths::new(&root);
    let mut file = paths.read().unwrap_or_else(|| {
        let registry = state.registry().ok();
        match registry.and_then(|reg| reg.find(&project_id).cloned()) {
            Some(record) => ProjectFile::new(
                record.id,
                record.name,
                record.template,
                record.internet_enabled,
            ),
            None => ProjectFile::default(),
        }
    });
    file.mcp = settings.clone();
    paths.write(&file)?;
    Ok(settings)
}

/// Stops one pooled MCP child; it respawns on next use / next turn.
#[tauri::command]
pub async fn restart_mcp_server(
    state: State<'_, AppState>,
    server_name: String,
) -> AppResult<()> {
    let pool = std::sync::Arc::clone(&state.mcp_pool);
    pool.restart(&server_name).await;
    Ok(())
}
