//! Starting the local runtime for the commands that talk to a model.
//!
//! Chat and research both need the same thing: the model the app loads, the
//! llama-server build that will serve it, the profile with its device
//! resolved, and — when images are attached — the multimodal projector.
//! The projector is not loaded at server startup; it is passed in by the
//! caller only when a turn needs it. The work lives here so the two
//! commands cannot drift apart.

use std::path::{Path, PathBuf};

use crate::config::app_config::{ApiProviderConfig, ProjectRecord, Settings};
use crate::error::{AppError, AppResult};
use crate::harness::provider::{ApiTarget, InferenceTarget};
use crate::models::registry as models;
use crate::models::shape::read_shape;
use crate::network::policy;
use crate::projects::layout::InferenceMode;
use crate::runtime::backend;
use crate::runtime::profile::InferenceProfile;
use crate::runtime::secrets;
use crate::runtime::supervisor::LaunchRequest;
use crate::runtime::Serving;
use crate::AppState;

/// Everything the supervisor needs to start the server.
pub struct RuntimeSetup {
    /// The GGUF the runtime loads.
    pub model: PathBuf,
    /// The llama-server build that will be started.
    pub server: PathBuf,
    /// The saved profile with its device already resolved — `Auto` never
    /// reaches the argument builder.
    pub profile: InferenceProfile,
}

/// Resolves what the runtime will run for the saved profile.
///
/// The device is resolved here rather than in the supervisor: the app has to
/// know whether the run lands on the GPU or the CPU before the server starts,
/// and the settings page has to show the same answer.
///
/// The profile is the one in effect for this model in this project — a
/// project's own settings win over the model's, and both win over the
/// app-wide default.
///
/// The multimodal projector is deliberately not resolved here: it is loaded
/// only when a chat turn actually attaches an image.
pub fn resolve(
    state: &AppState,
    settings: &Settings,
) -> AppResult<RuntimeSetup> {
    let model = models::selected(&state.dirs, settings).ok_or(AppError::NoModelSelected)?;
    let profile = settings.performance.clone();

    // The model shape decides how many layers fit on the GPU, so it is only
    // read when the device is not already pinned to the CPU.
    let shape = if profile.device.is_cpu() {
        None
    } else {
        Some(read_shape(&model).shape)
    };

    // One lock covers both questions — what the build can do and what will
    // run — so the probe and the plan cannot disagree about the binary.
    let plan = {
        let mut cache = state
            .capabilities
            .lock()
            .map_err(|_| AppError::msg("the local runtime is busy; try again"))?;
        backend::plan(&state.dirs, settings, &profile, shape.as_ref(), &mut cache)
    }
    .map_err(AppError::msg)?;

    Ok(RuntimeSetup {
        model,
        server: plan.server,
        profile: plan.profile,
    })
}

/// Resolves the runtime and starts the server, reusing a healthy one.
///
/// `projector` is passed through to the supervisor: when it is `Some`, the
/// server is started (or restarted) with `--mmproj`; when `None`, the server
/// runs without a multimodal projector. The caller decides based on whether
/// the current turn attaches an image.
pub fn ensure(
    state: &AppState,
    settings: &Settings,
    projector: Option<&Path>,
) -> AppResult<Serving> {
    let setup = resolve(state, settings)?;

    let mut supervisor = state.supervisor()?;
    match supervisor.ensure(&LaunchRequest {
        model: setup.model.as_path(),
        projector,
        server: setup.server.as_path(),
        profile: &setup.profile,
        backend: settings.gpu_backend.as_deref(),
    }) {
        Ok(serving) => Ok(serving),
        Err(error) => {
            supervisor.mark_failed(error.to_string());
            Err(error)
        }
    }
}

/// Resolves where one project turn should run.
///
/// `Api` mode reads the provider from the global settings and its key from
/// the OS keychain. `Local` and `LocalOnly` start the local server; a
/// `LocalOnly` project therefore can never be handed a remote target, even
/// when a provider is configured. There is deliberately no fallback from a
/// failed local launch to an API.
pub fn resolve_inference(
    state: &AppState,
    settings: &Settings,
    project: &ProjectRecord,
    projector: Option<&Path>,
) -> AppResult<InferenceTarget> {
    match project.inference.mode {
        InferenceMode::Api => {
            let config = api_provider(settings, project.inference.provider_id.as_deref())?;
            policy::check_inference_endpoint(&config.base_url, config.allow_private_ip)?;
            let api_key = secrets::get_api_key(&config.id)?.ok_or_else(|| {
                AppError::msg("No API key is stored for this provider. Add one in Settings.")
            })?;
            Ok(InferenceTarget::Remote(ApiTarget {
                provider_id: config.id.clone(),
                label: config.label.clone(),
                base_url: config.base_url.clone(),
                model: config.model.clone(),
                api_key,
                allow_private_ip: config.allow_private_ip,
                use_max_completion_tokens: config.use_max_completion_tokens,
                input_cost_per_m: config.input_cost_per_m,
                output_cost_per_m: config.output_cost_per_m,
            }))
        }
        InferenceMode::Local | InferenceMode::LocalOnly => {
            ensure(state, settings, projector).map(InferenceTarget::Local)
        }
    }
}

/// Re-checks a resolved target just before a request is made.
///
/// `resolve_inference` validates the URL as written; this also resolves the
/// hostname, so a public-looking name that points at a private or metadata
/// address is refused before any API key is sent. A local target needs no
/// check.
pub async fn verify_inference_target(target: &InferenceTarget) -> AppResult<()> {
    if let InferenceTarget::Remote(api) = target {
        policy::check_inference_endpoint_resolved(&api.base_url, api.allow_private_ip).await?;
    }
    Ok(())
}

/// Finds the provider a project points at. The errors are deliberately
/// explicit: there is no fallback to the local runtime from here.
fn api_provider<'a>(
    settings: &'a Settings,
    provider_id: Option<&str>,
) -> AppResult<&'a ApiProviderConfig> {
    let provider_id = provider_id.ok_or_else(|| {
        AppError::msg("This project uses an API backend but no provider is selected.")
    })?;
    settings
        .api_providers
        .iter()
        .find(|provider| provider.id == provider_id)
        .ok_or_else(|| {
            AppError::msg(
                "The selected API provider no longer exists. Pick another one in the project menu.",
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings_with(id: &str) -> Settings {
        let mut settings = Settings::default();
        settings.api_providers.push(ApiProviderConfig {
            id: id.to_string(),
            label: "Test".to_string(),
            base_url: "https://api.example.com".to_string(),
            model: "model".to_string(),
            ..Default::default()
        });
        settings
    }

    #[test]
    fn a_missing_provider_is_an_error_not_a_local_fallback() {
        assert!(api_provider(&Settings::default(), Some("gone")).is_err());
        assert!(api_provider(&Settings::default(), None).is_err());
    }

    #[test]
    fn a_known_provider_resolves() {
        let settings = settings_with("prov-1");
        assert_eq!(api_provider(&settings, Some("prov-1")).unwrap().id, "prov-1");
    }
}
