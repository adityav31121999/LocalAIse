//! API provider settings: the visible half of an OpenAI-compatible backend.
//!
//! A provider's API key never crosses this boundary. It is written to and read
//! from the OS keychain by `runtime::secrets`, and the UI only receives a
//! `hasKey` flag.

use serde::Serialize;
use tauri::State;

use crate::config::app_config::ApiProviderConfig;
use crate::error::{AppError, AppResult};
use crate::network::policy;
use crate::runtime::client::{self, Endpoint, SamplingParams};
use crate::runtime::secrets;
use crate::AppState;

/// What the settings page and the inference badge may see.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderView {
    pub id: String,
    pub label: String,
    pub base_url: String,
    pub model: String,
    pub allow_private_ip: bool,
    pub use_max_completion_tokens: bool,
    pub has_key: bool,
}

impl ProviderView {
    fn from_config(config: &ApiProviderConfig) -> Self {
        Self {
            id: config.id.clone(),
            label: config.label.clone(),
            base_url: config.base_url.clone(),
            model: config.model.clone(),
            allow_private_ip: config.allow_private_ip,
            use_max_completion_tokens: config.use_max_completion_tokens,
            has_key: secrets::has_api_key(&config.id),
        }
    }
}

#[tauri::command]
pub fn list_api_providers(state: State<'_, AppState>) -> AppResult<Vec<ProviderView>> {
    let providers = state.registry()?.settings.api_providers.clone();
    Ok(providers.iter().map(ProviderView::from_config).collect())
}

/// Adds or updates a provider. `apiKey` is optional: leaving it out keeps the
/// key already stored in the keychain.
#[tauri::command]
pub fn save_api_provider(
    state: State<'_, AppState>,
    config: ApiProviderConfig,
    api_key: Option<String>,
) -> AppResult<ProviderView> {
    let mut config = config;
    config.label = config.label.trim().to_string();
    config.base_url = config.base_url.trim().trim_end_matches('/').to_string();
    config.model = config.model.trim().to_string();

    if config.label.is_empty() || config.base_url.is_empty() || config.model.is_empty() {
        return Err(AppError::msg("Label, base URL and model are required."));
    }
    policy::check_inference_endpoint(&config.base_url, config.allow_private_ip)?;

    if config.id.trim().is_empty() {
        config.id = format!(
            "prov-{}",
            crate::util::hash::short_id(&format!("{}|{}", config.base_url, config.model))
        );
    }

    if let Some(key) = api_key.as_deref().map(str::trim).filter(|key| !key.is_empty()) {
        secrets::set_api_key(&config.id, key)?;
    }

    {
        let mut registry = state.registry()?;
        match registry
            .settings
            .api_providers
            .iter_mut()
            .find(|existing| existing.id == config.id)
        {
            Some(existing) => *existing = config.clone(),
            None => registry.settings.api_providers.push(config.clone()),
        }
        registry.save(&state.dirs.state_file)?;
    }

    Ok(ProviderView::from_config(&config))
}

#[tauri::command]
pub fn delete_api_provider(state: State<'_, AppState>, provider_id: String) -> AppResult<()> {
    {
        let mut registry = state.registry()?;
        registry
            .settings
            .api_providers
            .retain(|provider| provider.id != provider_id);
        registry.save(&state.dirs.state_file)?;
    }
    secrets::delete_api_key(&provider_id)
}

/// True when a key is stored. The key itself never leaves the backend.
#[tauri::command]
pub fn provider_key_status(provider_id: String) -> bool {
    secrets::has_api_key(&provider_id)
}

/// Sends one tiny completion so the user knows the URL, model and key agree.
#[tauri::command]
pub async fn test_api_provider(
    state: State<'_, AppState>,
    provider_id: String,
) -> AppResult<String> {
    let config = {
        let registry = state.registry()?;
        registry
            .settings
            .api_providers
            .iter()
            .find(|provider| provider.id == provider_id)
            .cloned()
            .ok_or_else(|| AppError::msg("That API provider no longer exists."))?
    };
    policy::check_inference_endpoint(&config.base_url, config.allow_private_ip)?;
    let api_key = secrets::get_api_key(&config.id)?
        .ok_or_else(|| AppError::msg("No API key is stored for this provider."))?;

    let endpoint = Endpoint::remote(
        &config.base_url,
        &api_key,
        config.use_max_completion_tokens,
    );
    let messages = vec![client::message("user", "Reply with the single word: ok")];
    let sampling = SamplingParams {
        max_tokens: Some(16),
        ..Default::default()
    };
    let answer = client::complete_at(&endpoint, &config.model, &messages, sampling).await?;
    Ok(answer.trim().chars().take(200).collect())
}
