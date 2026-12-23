use crate::research::llm::{LlmClient, LlmMessage, LlmParams, LlmResponse};
use crate::research::error::{ResearchError, ResearchResult};
use crate::runtime::client::{self, Endpoint, SamplingParams as RuntimeSamplingParams};
use async_trait::async_trait;

/// Adapter that implements `LlmClient` using the existing runtime client.
pub struct RuntimeLlmClient {
    endpoint: Endpoint,
    model_label: String,
    input_cost_per_m: f64,
    output_cost_per_m: f64,
}

impl RuntimeLlmClient {
    pub fn new(endpoint: Endpoint, model_label: String) -> Self {
        Self {
            endpoint,
            model_label,
            input_cost_per_m: 0.0,
            output_cost_per_m: 0.0,
        }
    }

    /// Sets the provider's prices so research cost budgets reflect real spend.
    pub fn with_costs(mut self, input_cost_per_m: f64, output_cost_per_m: f64) -> Self {
        self.input_cost_per_m = input_cost_per_m;
        self.output_cost_per_m = output_cost_per_m;
        self
    }
}

#[async_trait]
impl LlmClient for RuntimeLlmClient {
    async fn complete(&self, messages: Vec<LlmMessage>, params: LlmParams) -> ResearchResult<LlmResponse> {
        let runtime_messages: Vec<client::ChatMessage> = messages
            .into_iter()
            .map(|m| {
                let role = match m.role.as_str() {
                    "system" => "system",
                    "user" => "user",
                    "assistant" => "assistant",
                    _ => "user",
                };
                client::message(role, m.content)
            })
            .collect();

        let runtime_params = RuntimeSamplingParams {
            temperature: params.temperature.unwrap_or(0.2),
            top_p: params.top_p,
            top_k: None,
            max_tokens: params.max_tokens,
            reasoning_effort: None,
            chat_template_kwargs: params.json_schema.map(|s| serde_json::json!({
                "grammar": format!("json\n{}", serde_json::to_string(&s).unwrap_or_default())
            })),
        };

        // Use complete_with_usage to get token counts
        let (content, usage) = client::complete_with_usage_at(&self.endpoint, &self.model_label, &runtime_messages, runtime_params).await
            .map_err(|e| ResearchError::Llm(e.to_string()))?;

        Ok(LlmResponse {
            content,
            prompt_tokens: usage.prompt_tokens,
            completion_tokens: usage.completion_tokens,
        })
    }

    fn model_id(&self) -> &str {
        &self.model_label
    }

    fn input_cost_per_m(&self) -> f64 {
        self.input_cost_per_m
    }

    fn output_cost_per_m(&self) -> f64 {
        self.output_cost_per_m
    }
}

/// Convert our LlmParams to runtime SamplingParams (for non-structured output).
pub fn to_runtime_params(params: LlmParams) -> RuntimeSamplingParams {
    RuntimeSamplingParams {
        temperature: params.temperature.unwrap_or(0.2),
        top_p: params.top_p,
        top_k: None,
        max_tokens: params.max_tokens,
        reasoning_effort: None,
        chat_template_kwargs: None,
    }
}