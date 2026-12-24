//! Provider capability & adapter boundary (T3 Code pattern).
//!
//! Decouples the agent harness loop from `llama-server` so local inference
//! and future external OpenAI-compatible or CLI/ACP providers share a uniform
//! capability contract.

use async_trait::async_trait;
use serde::Serialize;
use serde_json::Value;

use crate::error::AppResult;
use crate::runtime::client::{
    self, ChatMessage, Endpoint, SamplingParams, StreamedCompletion, StreamedToolCompletion,
};
use crate::runtime::Serving;

/// Declares what a provider adapter supports so the harness and UI never
/// branch on provider names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCapabilities {
    pub streaming: bool,
    pub native_tools: bool,
    pub reasoning_trace: bool,
    pub approvals: bool,
    pub subagents: bool,
    pub checkpoints: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderDescriptor {
    pub id: String,
    pub name: String,
    pub capabilities: ProviderCapabilities,
}

/// Uniform interface for model-turn execution across providers.
#[async_trait]
pub trait ProviderAdapter: Send + Sync {
    fn id(&self) -> &'static str;

    fn capabilities(&self) -> ProviderCapabilities;

    /// One plain chat call, with no tools offered.
    #[allow(clippy::too_many_arguments)]
    async fn complete(
        &self,
        messages: &[ChatMessage],
        reuse_cache: bool,
        allow_empty: bool,
        sampling: SamplingParams,
        should_stop: &(dyn Fn() -> bool + Send + Sync),
        on_delta: &mut (dyn for<'b> FnMut(&'b str) + Send),
        on_reasoning: &mut (dyn for<'b> FnMut(&'b str) + Send),
    ) -> AppResult<StreamedCompletion>;

    async fn complete_with_tools(
        &self,
        messages: &[Value],
        tools: &Value,
        sampling: SamplingParams,
        should_stop: &(dyn Fn() -> bool + Send + Sync),
        on_delta: &mut (dyn for<'b> FnMut(&'b str) + Send),
        on_reasoning: &mut (dyn for<'b> FnMut(&'b str) + Send),
    ) -> AppResult<StreamedToolCompletion>;
}

/// A remote OpenAI-compatible provider, resolved for one project turn.
#[derive(Debug, Clone)]
pub struct ApiTarget {
    pub provider_id: String,
    pub label: String,
    pub base_url: String,
    pub model: String,
    /// Never serialized: read from the OS keychain at resolve time.
    pub api_key: String,
    pub allow_private_ip: bool,
    pub use_max_completion_tokens: bool,
    /// Price per 1M input/output tokens, for research cost accounting.
    pub input_cost_per_m: f64,
    pub output_cost_per_m: f64,
}

/// Where one turn's model calls go: the supervised local server, or an API.
#[derive(Debug, Clone)]
pub enum InferenceTarget {
    Local(Serving),
    Remote(ApiTarget),
}

impl InferenceTarget {
    /// The low-level endpoint shared by the local and remote clients.
    pub fn endpoint(&self) -> Endpoint {
        match self {
            Self::Local(serving) => Endpoint::local(serving),
            Self::Remote(api) => {
                Endpoint::remote(&api.base_url, &api.api_key, api.use_max_completion_tokens)
            }
        }
    }

    pub fn is_remote(&self) -> bool {
        matches!(self, Self::Remote(_))
    }

    /// The local server, when this turn runs on it. Used by the GPU→CPU
    /// recovery path, which only makes sense for a local launch.
    pub fn local_serving(&self) -> Option<&Serving> {
        match self {
            Self::Local(serving) => Some(serving),
            Self::Remote(_) => None,
        }
    }

    /// Waits for the local server to answer. A remote provider has no startup
    /// handshake, so this is a no-op there.
    pub async fn wait_ready(&self) -> AppResult<()> {
        match self {
            Self::Local(serving) => client::wait_until_ready(serving).await,
            Self::Remote(_) => Ok(()),
        }
    }

    /// The model name sent to the endpoint.
    pub fn model_label(&self, local_label: &str) -> String {
        match self {
            Self::Local(_) => local_label.to_string(),
            Self::Remote(api) => api.model.clone(),
        }
    }
}

/// Adapter for any OpenAI-compatible HTTP endpoint, local or remote.
pub struct OpenAiCompatAdapter<'a> {
    endpoint: &'a Endpoint,
    model_label: &'a str,
}

impl<'a> OpenAiCompatAdapter<'a> {
    pub fn new(endpoint: &'a Endpoint, model_label: &'a str) -> Self {
        Self {
            endpoint,
            model_label,
        }
    }

    pub fn descriptor() -> ProviderDescriptor {
        ProviderDescriptor {
            id: "openai-compatible".to_string(),
            name: "OpenAI-compatible endpoint".to_string(),
            capabilities: ProviderCapabilities {
                streaming: true,
                native_tools: true,
                reasoning_trace: true,
                approvals: true,
                subagents: true,
                checkpoints: true,
            },
        }
    }
}

#[async_trait]
impl<'a> ProviderAdapter for OpenAiCompatAdapter<'a> {
    fn id(&self) -> &'static str {
        "openai-compatible"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        Self::descriptor().capabilities
    }

    async fn complete(
        &self,
        messages: &[ChatMessage],
        reuse_cache: bool,
        allow_empty: bool,
        sampling: SamplingParams,
        should_stop: &(dyn Fn() -> bool + Send + Sync),
        on_delta: &mut (dyn for<'b> FnMut(&'b str) + Send),
        on_reasoning: &mut (dyn for<'b> FnMut(&'b str) + Send),
    ) -> AppResult<StreamedCompletion> {
        client::complete_stream_at(
            self.endpoint,
            self.model_label,
            messages,
            reuse_cache,
            sampling,
            allow_empty,
            should_stop,
            |delta| on_delta(delta),
            |delta| on_reasoning(delta),
        )
        .await
    }

    async fn complete_with_tools(
        &self,
        messages: &[Value],
        tools: &Value,
        sampling: SamplingParams,
        should_stop: &(dyn Fn() -> bool + Send + Sync),
        on_delta: &mut (dyn for<'b> FnMut(&'b str) + Send),
        on_reasoning: &mut (dyn for<'b> FnMut(&'b str) + Send),
    ) -> AppResult<StreamedToolCompletion> {
        client::complete_stream_with_tools_at(
            self.endpoint,
            self.model_label,
            messages,
            tools,
            sampling,
            should_stop,
            |delta| on_delta(delta),
            |delta| on_reasoning(delta),
        )
        .await
    }
}

/// Default on-device provider backed by LocalAIse's supervised `llama-server`.
pub struct LlamaServerAdapter<'a> {
    serving: &'a Serving,
    model_label: &'a str,
}

impl<'a> LlamaServerAdapter<'a> {
    pub fn new(serving: &'a Serving, model_label: &'a str) -> Self {
        Self {
            serving,
            model_label,
        }
    }

    pub fn descriptor() -> ProviderDescriptor {
        ProviderDescriptor {
            id: "llama-server".to_string(),
            name: "Local llama-server (On-Device)".to_string(),
            capabilities: ProviderCapabilities {
                streaming: true,
                native_tools: true,
                reasoning_trace: true,
                approvals: true,
                subagents: true,
                checkpoints: true,
            },
        }
    }
}

#[async_trait]
impl<'a> ProviderAdapter for LlamaServerAdapter<'a> {
    fn id(&self) -> &'static str {
        "llama-server"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        Self::descriptor().capabilities
    }

    async fn complete(
        &self,
        messages: &[ChatMessage],
        reuse_cache: bool,
        allow_empty: bool,
        sampling: SamplingParams,
        should_stop: &(dyn Fn() -> bool + Send + Sync),
        on_delta: &mut (dyn for<'b> FnMut(&'b str) + Send),
        on_reasoning: &mut (dyn for<'b> FnMut(&'b str) + Send),
    ) -> AppResult<StreamedCompletion> {
        client::complete_stream(
            self.serving,
            self.model_label,
            messages,
            reuse_cache,
            sampling,
            allow_empty,
            should_stop,
            |delta| on_delta(delta),
            |delta| on_reasoning(delta),
        )
        .await
    }

    async fn complete_with_tools(
        &self,
        messages: &[Value],
        tools: &Value,
        sampling: SamplingParams,
        should_stop: &(dyn Fn() -> bool + Send + Sync),
        on_delta: &mut (dyn for<'b> FnMut(&'b str) + Send),
        on_reasoning: &mut (dyn for<'b> FnMut(&'b str) + Send),
    ) -> AppResult<StreamedToolCompletion> {
        client::complete_stream_with_tools(
            self.serving,
            self.model_label,
            messages,
            tools,
            sampling,
            should_stop,
            |delta| on_delta(delta),
            |delta| on_reasoning(delta),
        )
        .await
    }
}

/// Lists configured provider descriptors for the UI / diagnostics.
pub fn list_providers() -> Vec<ProviderDescriptor> {
    vec![
        LlamaServerAdapter::descriptor(),
        OpenAiCompatAdapter::descriptor(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llama_server_descriptor_exposes_full_local_capabilities() {
        let providers = list_providers();
        assert_eq!(providers.len(), 2);
        let local = providers
            .iter()
            .find(|provider| provider.id == "llama-server")
            .expect("the local provider is listed");
        assert!(local.capabilities.streaming);
        assert!(local.capabilities.native_tools);
        assert!(local.capabilities.reasoning_trace);
        assert!(local.capabilities.approvals);
        assert!(local.capabilities.subagents);
        assert!(local.capabilities.checkpoints);

        // The OpenAI-compatible adapter is the same contract for a remote API.
        let remote = providers
            .iter()
            .find(|provider| provider.id == "openai-compatible")
            .expect("the API provider is listed");
        assert!(remote.capabilities.streaming);
        assert!(remote.capabilities.native_tools);
        assert!(remote.capabilities.reasoning_trace);
    }

    #[test]
    fn the_model_name_follows_the_backend() {
        let local = InferenceTarget::Local(Serving {
            port: 1,
            token: "t".into(),
        });
        assert_eq!(local.model_label("local-8b.gguf"), "local-8b.gguf");
        assert!(!local.is_remote());
        assert!(local.local_serving().is_some());

        let remote = InferenceTarget::Remote(ApiTarget {
            provider_id: "p".into(),
            label: "P".into(),
            base_url: "https://api.example.com".into(),
            model: "gpt-x".into(),
            api_key: "k".into(),
            allow_private_ip: false,
            use_max_completion_tokens: false,
            input_cost_per_m: 0.0,
            output_cost_per_m: 0.0,
        });
        assert_eq!(remote.model_label("local-8b.gguf"), "gpt-x");
        assert!(remote.is_remote());
        assert!(remote.local_serving().is_none());
    }
}
