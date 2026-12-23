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
    /// Price per 1M input/output tokens, 0 when the user did not set one.
    pub input_cost_per_m: f64,
    pub output_cost_per_m: f64,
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
            input_cost_per_m: config.input_cost_per_m,
            output_cost_per_m: config.output_cost_per_m,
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

/// Removes one provider's key from the keychain, keeping the provider entry.
#[tauri::command]
pub fn clear_api_provider_key(provider_id: String) -> AppResult<()> {
    secrets::delete_api_key(&provider_id)
}

/// One tiny completion against a provider, so the user knows the URL, model
/// and key agree. The key is used here and never returned.
async fn probe(
    base_url: &str,
    model: &str,
    allow_private_ip: bool,
    use_max_completion_tokens: bool,
    api_key: &str,
) -> AppResult<String> {
    let base_url = base_url.trim().trim_end_matches('/');
    let model = model.trim();
    if base_url.is_empty() || model.is_empty() {
        return Err(AppError::msg("Base URL and model are required."));
    }
    policy::check_inference_endpoint(base_url, allow_private_ip)?;
    policy::check_inference_endpoint_resolved(base_url, allow_private_ip).await?;

    let endpoint = Endpoint::remote(base_url, api_key, use_max_completion_tokens);
    let messages = vec![client::message("user", "Reply with the single word: ok")];
    let sampling = SamplingParams {
        max_tokens: Some(16),
        ..Default::default()
    };
    let answer = client::complete_at(&endpoint, model, &messages, sampling).await?;
    Ok(answer.trim().chars().take(200).collect())
}

/// Tests a saved provider.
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
    let api_key = secrets::get_api_key(&config.id)?
        .ok_or_else(|| AppError::msg("No API key is stored for this provider."))?;
    probe(
        &config.base_url,
        &config.model,
        config.allow_private_ip,
        config.use_max_completion_tokens,
        &api_key,
    )
    .await
}

/// The key for a provider draft: the one typed in the form, or the stored one.
fn provider_key(config: &ApiProviderConfig, api_key: Option<&str>) -> AppResult<String> {
    match api_key.map(str::trim).filter(|key| !key.is_empty()) {
        Some(key) => Ok(key.to_string()),
        None if !config.id.trim().is_empty() => secrets::get_api_key(&config.id)?
            .ok_or_else(|| AppError::msg("No API key is stored for this provider.")),
        None => Err(AppError::msg("Enter an API key first.")),
    }
}

/// Tests the values currently in the settings form, before saving them.
/// A blank key falls back to the key already stored for `config.id`.
#[tauri::command]
pub async fn test_api_provider_config(
    config: ApiProviderConfig,
    api_key: Option<String>,
) -> AppResult<String> {
    let api_key = provider_key(&config, api_key.as_deref())?;
    probe(
        &config.base_url,
        &config.model,
        config.allow_private_ip,
        config.use_max_completion_tokens,
        &api_key,
    )
    .await
}

/// Lists the models the provider serves, so the settings page can offer a
/// picker instead of requiring an exact model name. The key is resolved the
/// same way as `test_api_provider_config` and never returned.
#[tauri::command]
pub async fn list_api_provider_models(
    config: ApiProviderConfig,
    api_key: Option<String>,
) -> AppResult<Vec<String>> {
    let api_key = provider_key(&config, api_key.as_deref())?;
    let base_url = config.base_url.trim().trim_end_matches('/');
    if base_url.is_empty() {
        return Err(AppError::msg("Base URL is required."));
    }
    policy::check_inference_endpoint(base_url, config.allow_private_ip)?;
    policy::check_inference_endpoint_resolved(base_url, config.allow_private_ip).await?;
    let endpoint = Endpoint::remote(base_url, &api_key, config.use_max_completion_tokens);
    client::list_models_at(&endpoint).await
}
