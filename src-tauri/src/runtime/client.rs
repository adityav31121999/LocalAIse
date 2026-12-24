//! Talks to the llama-server instance the supervisor started.
//!
//! The server listens on a random localhost port with a per-session API key, so
//! every request here stays on this machine. There is no fallback: when the
//! server is not answering, the caller gets an error instead of a canned reply.

use std::time::Duration;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::runtime::Serving;

/// A cold model can take a while to load before it serves its first request.
const READY_TIMEOUT: Duration = Duration::from_secs(180);
/// Generous, because a small machine generating a long answer is still working.
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(900);
const POLL_INTERVAL: Duration = Duration::from_millis(400);

/// One turn of the conversation, in the OpenAI chat shape llama-server speaks.
#[derive(Debug, Clone, Serialize)]
pub struct ChatMessage {
    pub role: &'static str,
    pub content: String,
}

/// Where one chat request goes and how it authenticates.
///
/// The local llama-server and a remote OpenAI-compatible provider speak the
/// same chat-completions dialect, so the SSE parsing and the turn bookkeeping
/// are shared. Only the URL, the credential and a handful of llama.cpp-only
/// request fields differ, and they are decided here.
#[derive(Debug, Clone)]
pub struct Endpoint {
    /// Origin plus any API prefix, without a trailing slash, e.g.
    /// `http://127.0.0.1:8080` or `https://api.openai.com/v1`.
    pub base_url: String,
    /// The per-session llama-server token, or the provider's API key.
    pub api_key: String,
    /// True for a remote provider; false for the supervised local server.
    pub remote: bool,
    /// Remote reasoning models (OpenAI o-series and friends) may reject
    /// `max_tokens` and only accept `max_completion_tokens`.
    pub use_max_completion_tokens: bool,
}

impl Endpoint {
    pub fn local(serving: &Serving) -> Self {
        Self {
            base_url: format!("http://127.0.0.1:{}", serving.port),
            api_key: serving.token.clone(),
            remote: false,
            use_max_completion_tokens: false,
        }
    }

    pub fn remote(base_url: &str, api_key: &str, use_max_completion_tokens: bool) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key: api_key.to_string(),
            remote: true,
            use_max_completion_tokens,
        }
    }

    /// The chat-completions URL, tolerating a base that already ends in `/v1`.
    fn chat_url(&self) -> String {
        if self.base_url.ends_with("/v1") {
            format!("{}/chat/completions", self.base_url)
        } else {
            format!("{}/v1/chat/completions", self.base_url)
        }
    }

    /// The model-list URL, with the same `/v1` tolerance as `chat_url`.
    fn models_url(&self) -> String {
        if self.base_url.ends_with("/v1") {
            format!("{}/models", self.base_url)
        } else {
            format!("{}/v1/models", self.base_url)
        }
    }

    /// Splits a token cap into the two spellings providers use.
    fn max_tokens_fields(&self, limit: Option<u32>) -> (Option<u32>, Option<u32>) {
        if self.remote && self.use_max_completion_tokens {
            (None, limit)
        } else {
            (limit, None)
        }
    }
}


pub fn message(role: &'static str, content: impl Into<String>) -> ChatMessage {
    ChatMessage {
        role,
        content: content.into(),
    }
}

/// Sampling parameters for LLM inference.
#[derive(Debug, Clone, Serialize)]
pub struct SamplingParams {
    pub temperature: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_k: Option<i32>,
    /// Maximum number of tokens to generate. `None` lets the server decide.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    /// OAI reasoning effort: "none" disables reasoning for models with thinking enabled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    /// Chat template kwargs passed to llama-server (e.g. {"enable_thinking": false}).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_template_kwargs: Option<serde_json::Value>,
}

impl Default for SamplingParams {
    fn default() -> Self {
        Self {
            temperature: 0.2,
            top_p: None,
            top_k: None,
            max_tokens: None,
            reasoning_effort: None,
            chat_template_kwargs: None,
        }
    }
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: &'a [ChatMessage],
    stream: bool,
    temperature: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_k: Option<i32>,
    /// `false` starts a chat with no KV-cache reuse at all; `None` lets
    /// llama-server reuse the longest matching prompt prefix.
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_prompt: Option<bool>,
    /// Ask the server to close the stream with the turn's token counts.
    /// Omitted when a provider rejects the field.
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_options: Option<StreamOptions>,
    /// Maximum tokens the model may generate in this turn.
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u32>,
    /// The same cap in the spelling some remote providers require.
    #[serde(skip_serializing_if = "Option::is_none")]
    max_completion_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat_template_kwargs: Option<&'a serde_json::Value>,
}

#[derive(Serialize, Clone, Copy)]
struct StreamOptions {
    include_usage: bool,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<Choice>,
    #[serde(default)]
    usage: Option<Usage>,
}

#[derive(Deserialize)]
struct Choice {
    message: ReplyMessage,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct ReplyMessage {
    content: Option<String>,
}

fn client(timeout: Duration) -> AppResult<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(timeout)
        // Inference is local; a proxy would only get in the way.
        .no_proxy()
        .build()
        .map_err(|error| AppError::msg(format!("could not prepare the local request: {error}")))
}

/// An HTTP client for one endpoint: local inference bypasses proxies, a
/// remote provider uses the system proxy like any other web request.
fn client_for(endpoint: &Endpoint, timeout: Duration) -> AppResult<reqwest::Client> {
    let builder = reqwest::Client::builder().timeout(timeout);
    let builder = if endpoint.remote {
        builder
    } else {
        builder.no_proxy()
    };
    builder
        // Inference requests never follow redirects: a 302 to a metadata
        // address would bypass the pre-flight endpoint policy check.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| AppError::msg(format!("could not prepare the request: {error}")))
}

/// True when a provider's error text complains about `stream_options`, so the
/// caller can retry without it instead of failing the whole turn.
fn mentions_stream_options(detail: &str) -> bool {
    let lower = detail.to_ascii_lowercase();
    lower.contains("stream_options") || lower.contains("include_usage")
}

/// One readable line for a failed request. OpenAI-compatible providers wrap
/// the reason in `{"error":{"message": …}}`; anything else falls back to the
/// raw body, with the status kept so 401/404/429 stay recognizable.
fn error_detail(status: reqwest::StatusCode, body: &str) -> String {
    let body = body.trim();
    let message = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|value| {
            value
                .get("error")
                .and_then(|error| error.get("message"))
                .and_then(|message| message.as_str())
                .map(str::trim)
                .filter(|message| !message.is_empty())
                .map(str::to_string)
        });
    match message {
        Some(message) => format!("{status}: {message}"),
        None if body.is_empty() => status.to_string(),
        None => format!("{status}: {body}"),
    }
}

/// Approximate timings for a remote provider, which reports token usage but
/// never llama-server's timing block. Wall-clock time covers the whole call
/// (prompt + generation), so the speed is a lower bound, not a precise rate.
fn remote_timings(started: std::time::Instant, usage: Option<Usage>) -> Timings {
    let usage = usage.unwrap_or_default();
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    let seconds = elapsed_ms / 1000.0;
    Timings {
        prompt_n: usage.prompt_tokens,
        prompt_ms: 0.0,
        predicted_n: usage.completion_tokens,
        predicted_ms: elapsed_ms,
        prompt_per_second: 0.0,
        predicted_per_second: if seconds > 0.0 {
            usage.completion_tokens as f64 / seconds
        } else {
            0.0
        },
    }
}

fn endpoint(serving: &Serving, path: &str) -> String {
    format!("http://127.0.0.1:{}{path}", serving.port)
}

/// Reads the model ids out of an OpenAI-compatible `/v1/models` answer.
/// Entries are normally objects with an `id`; a bare string list is accepted
/// too because some local servers return that.
fn parse_model_ids(value: &serde_json::Value) -> Vec<String> {
    value
        .get("data")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            entry
                .get("id")
                .and_then(serde_json::Value::as_str)
                .or_else(|| entry.as_str())
        })
        .map(str::to_string)
        .collect()
}

/// Lists the models an OpenAI-compatible provider serves. Used by the
/// settings page to fill the model picker instead of asking the user to type
/// an exact model name.
pub async fn list_models_at(endpoint: &Endpoint) -> AppResult<Vec<String>> {
    let http = client_for(endpoint, Duration::from_secs(30))?;
    let url = endpoint.models_url();
    let response = http
        .get(&url)
        .bearer_auth(&endpoint.api_key)
        .send()
        .await
        .map_err(|error| AppError::msg(format!("the provider did not answer {url}: {error}")))?;

    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(AppError::ServerRejected(error_detail(status, &body)));
    }
    let value: serde_json::Value = serde_json::from_str(&body)
        .map_err(|error| AppError::ServerRejected(format!("could not read the model list: {error}")))?;
    let mut ids = parse_model_ids(&value);
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Err(AppError::ServerRejected(
            "the provider returned no models".to_string(),
        ));
    }
    Ok(ids)
}

/// Waits until llama-server reports itself healthy, or gives up.
pub async fn wait_until_ready(serving: &Serving) -> AppResult<()> {
    wait_until_ready_with_check(serving, || true).await
}

/// Waits until llama-server reports itself healthy, failing immediately if `is_alive` returns false.
pub async fn wait_until_ready_with_check(
    serving: &Serving,
    is_alive: impl Fn() -> bool,
) -> AppResult<()> {
    let http = client(Duration::from_secs(5))?;
    let url = endpoint(serving, "/health");
    let deadline = tokio::time::Instant::now() + READY_TIMEOUT;

    loop {
        if !is_alive() {
            log::warn!("[client] wait_until_ready: process exited prematurely on port {}", serving.port);
            return Err(AppError::msg("llama-server process exited prematurely"));
        }

        if let Ok(response) = http.get(&url).bearer_auth(&serving.token).send().await {
            if response.status().is_success() {
                log::info!("[client] wait_until_ready: healthy on port {}", serving.port);
                return Ok(());
            }
        }

        if tokio::time::Instant::now() >= deadline {
            return Err(AppError::ServerNotReady);
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

/// Tokenizes `text` using the model's own tokenizer (embedded in the GGUF and
/// exposed by llama-server's `/tokenize` endpoint). Returns the token IDs so
/// callers can size chunks by real token counts instead of character estimates.
///
/// Large documents can produce tens of thousands of tokens; 60 seconds gives
/// slow machines enough headroom without blocking the response-timeout path.
pub async fn tokenize(serving: &Serving, text: &str) -> AppResult<Vec<u32>> {
    let http = client(Duration::from_secs(60))?;
    let response = http
        .post(endpoint(serving, "/tokenize"))
        .bearer_auth(&serving.token)
        .json(&serde_json::json!({ "content": text }))
        .send()
        .await
        .map_err(|error| AppError::msg(format!("llama-server did not answer /tokenize: {error}")))?;

    let status = response.status();
    if !status.is_success() {
        let detail = response.text().await.unwrap_or_default();
        let detail = detail.trim();
        return Err(AppError::ServerRejected(if detail.is_empty() {
            status.to_string()
        } else {
            detail.to_string()
        }));
    }

    let body: serde_json::Value = response
        .json()
        .await
        .map_err(|error| AppError::msg(format!("could not read /tokenize answer: {error}")))?;

    body.get("tokens")
        .and_then(|v| v.as_array())
        .ok_or_else(|| AppError::msg("/tokenize response missing token array"))?
        .iter()
        .map(|v| {
            v.as_u64()
                .ok_or_else(|| AppError::msg("/tokenize returned a non-integer token"))
                .map(|n| n as u32)
        })
        .collect::<AppResult<Vec<u32>>>()
}

/// Asks for one complete answer and returns its text.
pub async fn complete(
    serving: &Serving,
    model: &str,
    messages: &[ChatMessage],
    sampling: SamplingParams,
) -> AppResult<String> {
    complete_at(&Endpoint::local(serving), model, messages, sampling).await
}

/// [`complete`] against any endpoint, local or remote.
pub async fn complete_at(
    endpoint: &Endpoint,
    model: &str,
    messages: &[ChatMessage],
    sampling: SamplingParams,
) -> AppResult<String> {
    let http = client_for(endpoint, RESPONSE_TIMEOUT)?;
    let (max_tokens, max_completion_tokens) = endpoint.max_tokens_fields(sampling.max_tokens);

    let request = ChatRequest {
        model,
        messages,
        stream: false,
        temperature: sampling.temperature,
        top_p: sampling.top_p,
        // llama.cpp-only knobs are omitted for a remote provider.
        top_k: if endpoint.remote { None } else { sampling.top_k },
        cache_prompt: None,
        stream_options: None,
        max_tokens,
        max_completion_tokens,
        reasoning_effort: sampling.reasoning_effort.as_deref(),
        chat_template_kwargs: if endpoint.remote {
            None
        } else {
            sampling.chat_template_kwargs.as_ref()
        },
    };

    let post_url = endpoint.chat_url();
    log::info!("[client] complete: sending request to {} (model={})", post_url, model);

    let response = http
        .post(&post_url)
        .bearer_auth(&endpoint.api_key)
        .json(&request)
        .send()
        .await
        .map_err(|error| {
            log::error!("[client] complete_stream: post failed: {error}");
            AppError::msg(format!("llama-server did not answer: {error}"))
        })?;

    let status = response.status();
    log::info!("[client] complete_stream: response status {}", status);
    if !status.is_success() {
        let detail = response.text().await.unwrap_or_default();
        let detail = detail.trim();
        log::error!("[client] complete_stream: server rejected: status={}, detail={}", status, detail);
        return Err(AppError::ServerRejected(error_detail(status, detail)));
    }

    let parsed: ChatResponse = response
        .json()
        .await
        .map_err(|error| AppError::ServerRejected(format!("could not read the answer: {error}")))?;

    parsed
        .choices
        .into_iter()
        .next()
        .and_then(|choice| choice.message.content)
        .map(|content| if endpoint.remote { strip_thinking_markup(&content) } else { content })
        .filter(|content| !content.trim().is_empty())
        .ok_or_else(|| AppError::ServerRejected("the model returned an empty answer".to_string()))
}

/// Like [`complete`], but also returns token usage from the response.
pub async fn complete_with_usage(
    serving: &Serving,
    model: &str,
    messages: &[ChatMessage],
    sampling: SamplingParams,
) -> AppResult<(String, Usage)> {
    complete_with_usage_at(&Endpoint::local(serving), model, messages, sampling).await
}

/// [`complete_with_usage`] against any endpoint, local or remote.
pub async fn complete_with_usage_at(
    endpoint: &Endpoint,
    model: &str,
    messages: &[ChatMessage],
    sampling: SamplingParams,
) -> AppResult<(String, Usage)> {
    let http = client_for(endpoint, RESPONSE_TIMEOUT)?;
    let (max_tokens, max_completion_tokens) = endpoint.max_tokens_fields(sampling.max_tokens);

    let request = ChatRequest {
        model,
        messages,
        stream: false,
        temperature: sampling.temperature,
        top_p: sampling.top_p,
        top_k: if endpoint.remote { None } else { sampling.top_k },
        cache_prompt: None,
        stream_options: None,
        max_tokens,
        max_completion_tokens,
        reasoning_effort: sampling.reasoning_effort.as_deref(),
        chat_template_kwargs: if endpoint.remote {
            None
        } else {
            sampling.chat_template_kwargs.as_ref()
        },
    };

    let post_url = endpoint.chat_url();
    log::info!("[client] complete: sending request to {} (model={})", post_url, model);

    let response = http
        .post(&post_url)
        .bearer_auth(&endpoint.api_key)
        .json(&request)
        .send()
        .await
        .map_err(|error| {
            log::error!("[client] complete_stream: post failed: {error}");
            AppError::msg(format!("llama-server did not answer: {error}"))
        })?;

    let status = response.status();
    log::info!("[client] complete_stream: response status {}", status);
    if !status.is_success() {
        let detail = response.text().await.unwrap_or_default();
        let detail = detail.trim();
        log::error!("[client] complete_stream: server rejected: status={}, detail={}", status, detail);
        return Err(AppError::ServerRejected(error_detail(status, detail)));
    }

    let parsed: ChatResponse = response
        .json()
        .await
        .map_err(|error| AppError::ServerRejected(format!("could not read the answer: {error}")))?;

    let choice = parsed
        .choices
        .into_iter()
        .next()
        .ok_or_else(|| AppError::ServerRejected("the model returned no choices".to_string()))?;

    if let Some(reason) = &choice.finish_reason {
        if reason == "length" {
            log::warn!("[client] completion stopped due to token limit (finish_reason=length)");
        }
    }

    let content = choice
        .message
        .content
        .map(|content| if endpoint.remote { strip_thinking_markup(&content) } else { content })
        .filter(|content| !content.trim().is_empty())
        .ok_or_else(|| AppError::ServerRejected("the model returned an empty answer".to_string()))?;

    let usage = parsed.usage.unwrap_or_default();
    Ok((content, usage))
}

// Streaming response shapes (OpenAI "delta" chunks).
#[derive(Deserialize)]
struct StreamChunk {
    #[serde(default)]
    choices: Vec<StreamChoice>,
    /// The final chunk reports the turn's token counts when requested.
    #[serde(default)]
    usage: Option<Usage>,
    /// llama-server adds its own timing block next to the usage.
    #[serde(default)]
    timings: Option<Timings>,
}

/// Token counts reported by llama-server for one model call.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize)]
pub struct Usage {
    #[serde(default)]
    pub prompt_tokens: u32,
    #[serde(default)]
    pub completion_tokens: u32,
    #[serde(default)]
    pub total_tokens: u32,
}

impl Usage {
    /// Adds another call's counts, for a multi-call turn such as the agent's.
    pub fn add(&mut self, other: Usage) {
        self.prompt_tokens += other.prompt_tokens;
        self.completion_tokens += other.completion_tokens;
        self.total_tokens += other.total_tokens;
    }
}

/// llama-server's timing block: what one call actually spent.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize)]
pub struct Timings {
    #[serde(default)]
    pub prompt_n: u32,
    #[serde(default)]
    pub prompt_ms: f64,
    #[serde(default)]
    pub predicted_n: u32,
    #[serde(default)]
    pub predicted_ms: f64,
    #[serde(default)]
    pub prompt_per_second: f64,
    #[serde(default)]
    pub predicted_per_second: f64,
}

impl Timings {
    /// Adds another call's timings so a turn's speed means all of its tokens.
    pub fn add(&mut self, other: Timings) {
        self.prompt_n += other.prompt_n;
        self.prompt_ms += other.prompt_ms;
        self.predicted_n += other.predicted_n;
        self.predicted_ms += other.predicted_ms;
        if other.predicted_ms > 0.0 {
            self.predicted_per_second =
                self.predicted_n as f64 / (self.predicted_ms / 1000.0);
        }
        if other.prompt_ms > 0.0 {
            self.prompt_per_second = self.prompt_n as f64 / (self.prompt_ms / 1000.0);
        }
    }
}

#[derive(Deserialize)]
struct StreamChoice {
    delta: StreamDelta,
}

#[derive(Deserialize, Default)]
struct StreamDelta {
    content: Option<String>,
    /// llama-server exposes a model's reasoning trace here when thinking is on.
    reasoning_content: Option<String>,
    /// Some server builds spell the same field `reasoning`.
    reasoning: Option<String>,
    /// Others (or an OpenAI-compatible provider) use `thinking`.
    thinking: Option<String>,
    /// OpenRouter-style reasoning parts: an array of `{type, text}` objects.
    #[serde(default)]
    reasoning_details: Vec<ReasoningDetail>,
    /// Tool calls the model asks for, streamed argument fragment by fragment.
    #[serde(default)]
    tool_calls: Vec<ToolCallDelta>,
}

#[derive(Deserialize, Default)]
struct ReasoningDetail {
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    summary: Option<String>,
}

/// Pulls the reasoning text out of one delta, whichever spelling the provider
/// uses. Fields are taken so `content` and `tool_calls` can still be read
/// afterwards.
fn take_reasoning(delta: &mut StreamDelta) -> Option<String> {
    let direct = delta
        .reasoning_content
        .take()
        .or_else(|| delta.reasoning.take())
        .or_else(|| delta.thinking.take())
        .filter(|text| !text.is_empty());
    if direct.is_some() {
        return direct;
    }
    let joined: String = delta
        .reasoning_details
        .drain(..)
        .filter_map(|detail| detail.text.or(detail.summary))
        .collect();
    (!joined.is_empty()).then_some(joined)
}

/// Parses one SSE `data:` payload, if it is a stream chunk at all.
fn parse_stream_chunk(data: &str) -> Option<StreamChunk> {
    serde_json::from_str(data).ok()
}

/// Splits inline `<think>…</think>` markup (some providers embed reasoning in
/// `content` instead of a delta field) into visible text and reasoning,
/// across arbitrarily chunked deltas. A trailing partial tag is held back
/// until the next chunk decides it.
#[derive(Default)]
struct ThinkSplitter {
    buffer: String,
    in_thinking: bool,
}

const THINK_OPEN: [&str; 2] = ["<think>", "<thinking>"];
const THINK_CLOSE: [&str; 2] = ["</think>", "</thinking>"];

impl ThinkSplitter {
    fn feed(&mut self, text: &str) -> (String, String) {
        self.buffer.push_str(text);
        let mut visible = String::new();
        let mut reasoning = String::new();
        loop {
            if self.in_thinking {
                match find_tag(&self.buffer, &THINK_CLOSE) {
                    Some((start, end)) => {
                        reasoning.push_str(&self.buffer[..start]);
                        self.buffer.drain(..end);
                        self.in_thinking = false;
                    }
                    None => {
                        let hold = partial_tag_suffix(&self.buffer, &THINK_CLOSE);
                        let emit_up_to = self.buffer.len() - hold;
                        reasoning.push_str(&self.buffer[..emit_up_to]);
                        self.buffer.drain(..emit_up_to);
                        break;
                    }
                }
            } else {
                match find_tag(&self.buffer, &THINK_OPEN) {
                    Some((start, end)) => {
                        visible.push_str(&self.buffer[..start]);
                        self.buffer.drain(..end);
                        self.in_thinking = true;
                    }
                    None => {
                        let hold = partial_tag_suffix(&self.buffer, &THINK_OPEN);
                        let emit_up_to = self.buffer.len() - hold;
                        visible.push_str(&self.buffer[..emit_up_to]);
                        self.buffer.drain(..emit_up_to);
                        break;
                    }
                }
            }
        }
        (visible, reasoning)
    }

    fn flush(&mut self) -> (String, String) {
        let rest = std::mem::take(&mut self.buffer);
        if self.in_thinking {
            self.in_thinking = false;
            (String::new(), rest)
        } else {
            (rest, String::new())
        }
    }
}

fn find_tag(haystack: &str, tags: &[&str; 2]) -> Option<(usize, usize)> {
    tags.iter().filter_map(|tag| haystack.find(tag).map(|at| (at, at + tag.len()))).min_by_key(|(at, _)| *at)
}

/// Length of the longest suffix of `text` that could be the start of one of
/// the tags, so a tag split across deltas is never emitted half-way.
fn partial_tag_suffix(text: &str, tags: &[&str; 2]) -> usize {
    tags.iter()
        .flat_map(|tag| (1..tag.len()).map(move |len| (tag, len)))
        .filter(|(tag, len)| text.ends_with(&tag[..*len]))
        .map(|(_, len)| len)
        .max()
        .unwrap_or(0)
}

/// Removes inline thinking markup from a complete (non-streamed) answer.
fn strip_thinking_markup(content: &str) -> String {
    let mut splitter = ThinkSplitter::default();
    let (visible, _) = splitter.feed(content);
    let (tail, _) = splitter.flush();
    format!("{visible}{tail}").trim().to_string()
}

/// One streamed tool-call delta. The id and name arrive once, the arguments
/// arrive in pieces and are joined by index.
#[derive(Deserialize, Default)]
struct ToolCallDelta {
    index: Option<u32>,
    id: Option<String>,
    function: Option<FunctionDelta>,
}

#[derive(Deserialize, Default)]
struct FunctionDelta {
    name: Option<String>,
    arguments: Option<String>,
}

/// One tool call the model asked for, assembled from its deltas.
#[derive(Debug, Clone)]
pub struct ToolCallRequest {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// What a streamed tool-using turn produced: the visible answer, its thinking,
/// and the tool calls to run before the next turn.
pub struct StreamedToolCompletion {
    pub content: String,
    pub reasoning: String,
    pub tool_calls: Vec<ToolCallRequest>,
    /// Token counts for this model call, when the server reported them.
    pub usage: Option<Usage>,
    /// Generation speed for this model call, when the server reported it.
    pub timings: Option<Timings>,
}

/// What a streamed turn produced: the answer and, when available, its thinking.
pub struct StreamedCompletion {
    pub content: String,
    pub reasoning: String,
    /// Token counts for the turn, when the server reported them.
    pub usage: Option<Usage>,
    /// Generation speed for the turn, when the server reported it.
    pub timings: Option<Timings>,
}

/// Asks for a streamed answer and reports each delta to `on_delta` as it
/// arrives, and any reasoning deltas to `on_reasoning`. Returns the full text
/// once the stream ends.
///
/// Interprets the OpenAI-compatible `data:` lines llama-server emits. Empty
/// deltas (role announcements, keep-alives) are skipped, but they do keep the
/// connection warm while a cold CPU pipeline works.
///
/// `reuse_cache` is `false` for the first turn of a new chat, which tells
/// llama-server to build the answer from a completely fresh cache.
///
/// `allow_empty` controls whether an empty answer is treated as an error (default false).
/// When true, returns empty content instead of rejecting it.
#[allow(clippy::too_many_arguments)]
pub async fn complete_stream(
    serving: &Serving,
    model: &str,
    messages: &[ChatMessage],
    reuse_cache: bool,
    sampling: SamplingParams,
    allow_empty: bool,
    should_stop: impl Fn() -> bool,
    on_delta: impl FnMut(&str),
    on_reasoning: impl FnMut(&str),
) -> AppResult<StreamedCompletion> {
    complete_stream_at(
        &Endpoint::local(serving),
        model,
        messages,
        reuse_cache,
        sampling,
        allow_empty,
        should_stop,
        on_delta,
        on_reasoning,
    )
    .await
}

/// [`complete_stream`] against any endpoint, local or remote.
#[allow(clippy::too_many_arguments)]
pub async fn complete_stream_at(
    endpoint: &Endpoint,
    model: &str,
    messages: &[ChatMessage],
    reuse_cache: bool,
    sampling: SamplingParams,
    allow_empty: bool,
    should_stop: impl Fn() -> bool,
    mut on_delta: impl FnMut(&str),
    mut on_reasoning: impl FnMut(&str),
) -> AppResult<StreamedCompletion> {
    let started = std::time::Instant::now();
    let http = client_for(endpoint, RESPONSE_TIMEOUT)?;
    let (max_tokens, max_completion_tokens) = endpoint.max_tokens_fields(sampling.max_tokens);

    let mut request = ChatRequest {
        model,
        messages,
        stream: true,
        temperature: sampling.temperature,
        top_p: sampling.top_p,
        top_k: if endpoint.remote { None } else { sampling.top_k },
        cache_prompt: if endpoint.remote || reuse_cache {
            None
        } else {
            Some(false)
        },
        stream_options: Some(StreamOptions { include_usage: true }),
        max_tokens,
        max_completion_tokens,
        reasoning_effort: sampling.reasoning_effort.as_deref(),
        chat_template_kwargs: if endpoint.remote {
            None
        } else {
            sampling.chat_template_kwargs.as_ref()
        },
    };

    let post_url = endpoint.chat_url();
    log::info!("[client] complete_stream: sending request to {} (model={}, reuse_cache={})", post_url, model, reuse_cache);

    let response = loop {
        let response = http
            .post(&post_url)
            .bearer_auth(&endpoint.api_key)
            .json(&request)
            .send()
            .await
            .map_err(|error| {
                log::error!("[client] complete_stream: post failed: {error}");
                AppError::msg(format!("the model server did not answer: {error}"))
            })?;

        let status = response.status();
        log::info!("[client] complete_stream: response status {}", status);
        if status.is_success() {
            break response;
        }

        let detail = response.text().await.unwrap_or_default();
        let detail = detail.trim().to_string();
        // Some OpenAI-compatible providers reject stream_options outright;
        // retry once without it rather than failing the whole turn.
        if endpoint.remote
            && request.stream_options.is_some()
            && mentions_stream_options(&detail)
        {
            log::warn!("[client] provider rejected stream_options; retrying without token usage");
            request.stream_options = None;
            continue;
        }
        log::error!("[client] complete_stream: server rejected: status={}, detail={}", status, detail);
        return Err(AppError::ServerRejected(error_detail(status, &detail)));
    };

    let mut full = String::new();
    let mut reasoning = String::new();
    let mut usage: Option<Usage> = None;
    let mut timings: Option<Timings> = None;
    let mut buffer = String::new();
    let mut stream = response.bytes_stream();
    let mut think_splitter = ThinkSplitter::default();
    let mut done = false;
    let mut stopped = false;
    while !done {
        // The user's stop button sets this flag; keep whatever text already
        // reached the screen instead of waiting for the model to finish.
        if should_stop() {
            stopped = true;
            break;
        }
        let chunk = match stream.next().await {
            Some(chunk) => chunk,
            // Connection ended without a [DONE] marker; keep what we have.
            None => break,
        };
        let chunk = chunk
            .map_err(|error| AppError::msg(format!("llama-server stopped mid-answer: {error}")))?;
        buffer.push_str(&String::from_utf8_lossy(&chunk));

        // SSE events are \n-separated; process every complete line we have.
        while let Some(end) = buffer.find('\n') {
            let drained = buffer.drain(..=end).collect::<String>();
            let line = drained.trim();
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data == "[DONE]" {
                done = true;
                break;
            }
            if let Some(parsed) = parse_stream_chunk(data) {
                if parsed.usage.is_some() {
                    usage = parsed.usage;
                }
                if parsed.timings.is_some() {
                    timings = parsed.timings;
                }
                if let Some(mut delta) = parsed.choices.into_iter().next().map(|choice| choice.delta)
                {
                    if let Some(text) = take_reasoning(&mut delta) {
                        on_reasoning(&text);
                        reasoning.push_str(&text);
                    }
                    if let Some(text) = delta.content.filter(|text| !text.is_empty()) {
                        // Some providers embed reasoning as <think> markup in
                        // content; route it to the reasoning channel.
                        let (visible, inline_reasoning) = if endpoint.remote {
                            think_splitter.feed(&text)
                        } else {
                            (text, String::new())
                        };
                        if !inline_reasoning.is_empty() {
                            on_reasoning(&inline_reasoning);
                            reasoning.push_str(&inline_reasoning);
                        }
                        if !visible.is_empty() {
                            on_delta(&visible);
                            full.push_str(&visible);
                        }
                    }
                }
            }
        }
    }

    drop(stream);
    if endpoint.remote {
        let (visible, tail_reasoning) = think_splitter.flush();
        if !tail_reasoning.is_empty() {
            on_reasoning(&tail_reasoning);
            reasoning.push_str(&tail_reasoning);
        }
        if !visible.is_empty() {
            on_delta(&visible);
            full.push_str(&visible);
        }
    }
    if full.trim().is_empty() && !allow_empty && !stopped {
        return Err(AppError::ServerRejected(
            "the model returned an empty answer".to_string(),
        ));
    }
    if endpoint.remote {
        timings = Some(remote_timings(started, usage));
    }
    Ok(StreamedCompletion {
        content: full,
        reasoning,
        usage,
        timings,
    })
}

#[derive(Serialize)]
struct ToolChatRequest<'a> {
    model: &'a str,
    messages: &'a [serde_json::Value],
    tools: &'a serde_json::Value,
    stream: bool,
    temperature: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_k: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_options: Option<StreamOptions>,
    /// Maximum tokens the model may generate in this turn.
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u32>,
    /// The same cap in the spelling some remote providers require.
    #[serde(skip_serializing_if = "Option::is_none")]
    max_completion_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat_template_kwargs: Option<&'a serde_json::Value>,
}

/// Like [`complete_stream`], but offers the model a `tools` array and collects
/// the tool calls it asks for. Reasoning is streamed the same way as the plain
/// path, so the agent's thinking reaches the transcript too.
#[allow(clippy::too_many_arguments)]
pub async fn complete_stream_with_tools(
    serving: &Serving,
    model: &str,
    messages: &[serde_json::Value],
    tools: &serde_json::Value,
    sampling: SamplingParams,
    should_stop: impl Fn() -> bool,
    on_delta: impl FnMut(&str),
    on_reasoning: impl FnMut(&str),
) -> AppResult<StreamedToolCompletion> {
    complete_stream_with_tools_at(
        &Endpoint::local(serving),
        model,
        messages,
        tools,
        sampling,
        should_stop,
        on_delta,
        on_reasoning,
    )
    .await
}

/// [`complete_stream_with_tools`] against any endpoint, local or remote.
#[allow(clippy::too_many_arguments)]
pub async fn complete_stream_with_tools_at(
    endpoint: &Endpoint,
    model: &str,
    messages: &[serde_json::Value],
    tools: &serde_json::Value,
    sampling: SamplingParams,
    should_stop: impl Fn() -> bool,
    mut on_delta: impl FnMut(&str),
    mut on_reasoning: impl FnMut(&str),
) -> AppResult<StreamedToolCompletion> {
    let started = std::time::Instant::now();
    let http = client_for(endpoint, RESPONSE_TIMEOUT)?;
    let (max_tokens, max_completion_tokens) = endpoint.max_tokens_fields(sampling.max_tokens);

    let mut request = ToolChatRequest {
        model,
        messages,
        tools,
        stream: true,
        temperature: sampling.temperature,
        top_p: sampling.top_p,
        top_k: if endpoint.remote { None } else { sampling.top_k },
        stream_options: Some(StreamOptions { include_usage: true }),
        max_tokens,
        max_completion_tokens,
        reasoning_effort: sampling.reasoning_effort.as_deref(),
        chat_template_kwargs: if endpoint.remote {
            None
        } else {
            sampling.chat_template_kwargs.as_ref()
        },
    };

    let post_url = endpoint.chat_url();
    log::info!("[client] complete: sending request to {} (model={})", post_url, model);

    let response = loop {
        let response = http
            .post(&post_url)
            .bearer_auth(&endpoint.api_key)
            .json(&request)
            .send()
            .await
            .map_err(|error| {
                log::error!("[client] complete_stream: post failed: {error}");
                AppError::msg(format!("the model server did not answer: {error}"))
            })?;

        let status = response.status();
        log::info!("[client] complete_stream: response status {}", status);
        if status.is_success() {
            break response;
        }

        let detail = response.text().await.unwrap_or_default();
        let detail = detail.trim().to_string();
        // Some OpenAI-compatible providers reject stream_options outright;
        // retry once without it rather than failing the whole turn.
        if endpoint.remote
            && request.stream_options.is_some()
            && mentions_stream_options(&detail)
        {
            log::warn!("[client] provider rejected stream_options; retrying without token usage");
            request.stream_options = None;
            continue;
        }
        log::error!("[client] complete_stream: server rejected: status={}, detail={}", status, detail);
        return Err(AppError::ServerRejected(error_detail(status, &detail)));
    };

    let mut full = String::new();
    let mut reasoning = String::new();
    let mut usage: Option<Usage> = None;
    let mut timings: Option<Timings> = None;
    // Tool calls are assembled by their stream index; the argument fragments
    // arrive in order and are simply appended.
    let mut calls: std::collections::BTreeMap<u32, ToolCallRequest> =
        std::collections::BTreeMap::new();
    let mut buffer = String::new();
    let mut stream = response.bytes_stream();
    let mut think_splitter = ThinkSplitter::default();
    let mut done = false;
    let mut stopped = false;

    while !done {
        // A pause mid-thought keeps the partial reasoning and skips the tool
        // calls this model call was still assembling.
        if should_stop() {
            stopped = true;
            break;
        }
        let chunk = match stream.next().await {
            Some(chunk) => chunk,
            None => break,
        };
        let chunk = chunk
            .map_err(|error| AppError::msg(format!("llama-server stopped mid-answer: {error}")))?;
        buffer.push_str(&String::from_utf8_lossy(&chunk));

        while let Some(end) = buffer.find('\n') {
            let drained = buffer.drain(..=end).collect::<String>();
            let line = drained.trim();
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data == "[DONE]" {
                done = true;
                break;
            }
            let Some(parsed) = parse_stream_chunk(data) else {
                continue;
            };
            if parsed.usage.is_some() {
                usage = parsed.usage;
            }
            if parsed.timings.is_some() {
                timings = parsed.timings;
            }
            let Some(mut delta) = parsed.choices.into_iter().next().map(|choice| choice.delta) else {
                continue;
            };

            if let Some(text) = take_reasoning(&mut delta) {
                on_reasoning(&text);
                reasoning.push_str(&text);
            }
            if let Some(text) = delta.content.filter(|text| !text.is_empty()) {
                let (visible, inline_reasoning) = if endpoint.remote {
                    think_splitter.feed(&text)
                } else {
                    (text, String::new())
                };
                if !inline_reasoning.is_empty() {
                    on_reasoning(&inline_reasoning);
                    reasoning.push_str(&inline_reasoning);
                }
                if !visible.is_empty() {
                    on_delta(&visible);
                    full.push_str(&visible);
                }
            }

            for (position, partial) in delta.tool_calls.into_iter().enumerate() {
                let index = partial.index.unwrap_or(position as u32);
                let entry = calls.entry(index).or_insert_with(|| ToolCallRequest {
                    id: String::new(),
                    name: String::new(),
                    arguments: String::new(),
                });
                if let Some(id) = partial.id.filter(|id| !id.is_empty()) {
                    entry.id = id;
                }
                if let Some(function) = partial.function {
                    if let Some(name) = function.name.filter(|name| !name.is_empty()) {
                        entry.name.push_str(&name);
                    }
                    if let Some(arguments) = function.arguments {
                        entry.arguments.push_str(&arguments);
                    }
                }
            }
        }
    }

    drop(stream);
    if endpoint.remote {
        let (visible, tail_reasoning) = think_splitter.flush();
        if !tail_reasoning.is_empty() {
            on_reasoning(&tail_reasoning);
            reasoning.push_str(&tail_reasoning);
        }
        if !visible.is_empty() {
            on_delta(&visible);
            full.push_str(&visible);
        }
    }
    if full.trim().is_empty() && calls.is_empty() && !stopped {
        return Err(AppError::ServerRejected(
            "the model returned an empty answer".to_string(),
        ));
    }

    if endpoint.remote {
        timings = Some(remote_timings(started, usage));
    }
    Ok(StreamedToolCompletion {
        content: full,
        reasoning,
        tool_calls: calls.into_values().collect(),
        usage,
        timings,
    })
}

#[cfg(test)]
mod endpoint_tests {
    use super::*;

    #[test]
    fn chat_url_tolerates_a_v1_suffix() {
        assert_eq!(
            Endpoint::remote("https://api.openai.com/v1", "k", false).chat_url(),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            Endpoint::remote("https://openrouter.ai/api/v1/", "k", false).chat_url(),
            "https://openrouter.ai/api/v1/chat/completions"
        );
        assert_eq!(
            Endpoint::remote("http://192.168.1.5:8080", "k", true).chat_url(),
            "http://192.168.1.5:8080/v1/chat/completions"
        );
    }

    #[test]
    fn models_url_tolerates_a_v1_suffix() {
        assert_eq!(
            Endpoint::remote("https://api.openai.com/v1", "k", false).models_url(),
            "https://api.openai.com/v1/models"
        );
        assert_eq!(
            Endpoint::remote("http://127.0.0.1:1234", "k", false).models_url(),
            "http://127.0.0.1:1234/v1/models"
        );
    }

    #[test]
    fn model_ids_are_read_from_objects_or_strings() {
        let value = serde_json::json!({
            "data": [
                { "id": "gpt-4.1-mini", "object": "model" },
                { "id": "gpt-4.1" },
                "local-model"
            ]
        });
        assert_eq!(parse_model_ids(&value), vec!["gpt-4.1-mini", "gpt-4.1", "local-model"]);
        assert!(parse_model_ids(&serde_json::json!({ "data": [] })).is_empty());
    }

    #[test]
    fn max_tokens_spelling_follows_the_provider() {
        let local = Endpoint::local(&Serving {
            port: 1234,
            token: "t".into(),
        });
        assert_eq!(local.max_tokens_fields(Some(10)), (Some(10), None));

        let remote = Endpoint::remote("https://api.example.com", "k", true);
        assert_eq!(remote.max_tokens_fields(Some(10)), (None, Some(10)));
    }

    #[test]
    fn stream_option_errors_are_recognized_for_the_retry() {
        assert!(mentions_stream_options("Unsupported parameter: stream_options"));
        assert!(mentions_stream_options("include_usage is not supported"));
        assert!(!mentions_stream_options("invalid api key"));
    }

    #[test]
    fn provider_error_bodies_are_unwrapped() {
        let detail = error_detail(
            reqwest::StatusCode::UNAUTHORIZED,
            r#"{"error":{"message":"Incorrect API key provided"}}"#,
        );
        assert!(detail.contains("401"));
        assert!(detail.contains("Incorrect API key provided"));
        assert!(!detail.contains("error"));

        let plain = error_detail(reqwest::StatusCode::BAD_GATEWAY, "upstream exploded");
        assert_eq!(plain, "502 Bad Gateway: upstream exploded");
        assert_eq!(
            error_detail(reqwest::StatusCode::NOT_FOUND, "   "),
            "404 Not Found"
        );
    }

    #[test]
    fn reasoning_is_read_from_every_spelling() {
        let mut delta: StreamDelta =
            serde_json::from_str(r#"{"reasoning_content":"a","reasoning":"b"}"#).unwrap();
        assert_eq!(take_reasoning(&mut delta).as_deref(), Some("a"));

        let mut delta: StreamDelta = serde_json::from_str(r#"{"thinking":"hmm"}"#).unwrap();
        assert_eq!(take_reasoning(&mut delta).as_deref(), Some("hmm"));

        let mut delta: StreamDelta = serde_json::from_str(
            r#"{"reasoning_details":[{"type":"reasoning.text","text":"x"},{"summary":"y"}]}"#,
        )
        .unwrap();
        assert_eq!(take_reasoning(&mut delta).as_deref(), Some("xy"));

        let mut delta: StreamDelta = serde_json::from_str(r#"{"content":"answer"}"#).unwrap();
        assert_eq!(take_reasoning(&mut delta), None);
    }

    #[test]
    fn remote_timings_use_the_reported_completion_tokens() {
        let timings = remote_timings(
            std::time::Instant::now(),
            Some(Usage {
                prompt_tokens: 20,
                completion_tokens: 10,
                total_tokens: 30,
            }),
        );
        assert_eq!(timings.predicted_n, 10);
        assert_eq!(timings.prompt_n, 20);
        assert!(timings.predicted_ms >= 0.0);
    }

    #[test]
    fn null_content_deltas_and_usage_only_chunks_parse() {
        // While tool calls stream, content is null; the final usage chunk has
        // no choices at all. Both shapes must parse (pinned regression).
        let tool_chunk = parse_stream_chunk(
            r#"{"choices":[{"delta":{"content":null,"tool_calls":[{"index":0,"id":"c1","function":{"name":"read_file","arguments":"{}"}}]}}]}"#,
        )
        .expect("tool-call chunk parses");
        let delta = &tool_chunk.choices[0].delta;
        assert_eq!(delta.content, None);
        assert_eq!(delta.tool_calls.len(), 1);

        let usage_chunk = parse_stream_chunk(
            r#"{"choices":[],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}"#,
        )
        .expect("usage chunk parses");
        assert!(usage_chunk.choices.is_empty());
        assert_eq!(usage_chunk.usage.map(|usage| usage.total_tokens), Some(5));
    }

    #[test]
    fn inline_think_markup_is_split_across_deltas() {
        let mut splitter = ThinkSplitter::default();
        let (v1, r1) = splitter.feed("hello <thi");
        let (v2, r2) = splitter.feed("nk>secret</think> world");
        let (v3, r3) = splitter.flush();
        assert_eq!(format!("{v1}{v2}{v3}"), "hello  world");
        assert_eq!(format!("{r1}{r2}{r3}"), "secret");
        assert_eq!(strip_thinking_markup("<think>hidden</think>answer"), "answer");
        assert_eq!(strip_thinking_markup("plain answer"), "plain answer");
    }
}
