/** API backend settings: configure one OpenAI-compatible provider.
 *
 * The API key is write-only from here: it is stored in the OS keychain and
 * only a `hasKey` flag is ever read back. */

import { useEffect, useState } from "react";
import {
  clearApiProviderKey,
  deleteApiProvider,
  listApiProviderModels,
  listApiProviders,
  saveApiProvider,
  testApiProviderConfig,
} from "../../api/providers";
import type { ApiProvider } from "../../types";

interface Draft {
  id: string;
  label: string;
  baseUrl: string;
  model: string;
  allowPrivateIp: boolean;
  useMaxCompletionTokens: boolean;
  inputCostPerM: number;
  outputCostPerM: number;
}

const EMPTY: Draft = {
  id: "",
  label: "",
  baseUrl: "",
  model: "",
  allowPrivateIp: false,
  useMaxCompletionTokens: false,
  inputCostPerM: 0,
  outputCostPerM: 0,
};

/** Common OpenAI-compatible endpoints; the user can still type anything. */
const PRESETS: { label: string; baseUrl: string; model: string }[] = [
  { label: "OpenAI", baseUrl: "https://api.openai.com/v1", model: "gpt-4.1-mini" },
  { label: "OpenRouter", baseUrl: "https://openrouter.ai/api/v1", model: "openai/gpt-4o-mini" },
  { label: "LM Studio (local)", baseUrl: "http://127.0.0.1:1234/v1", model: "local-model" },
];

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export function ProviderSettings() {
  const [providers, setProviders] = useState<ApiProvider[]>([]);
  const [draft, setDraft] = useState<Draft>(EMPTY);
  const [apiKey, setApiKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [availableModels, setAvailableModels] = useState<string[]>([]);

  const reload = async () => {
    try {
      setProviders(await listApiProviders());
    } catch (e) {
      setError(message(e));
    }
  };

  useEffect(() => {
    void reload();
  }, []);

  const patch = (next: Partial<Draft>) => setDraft((current) => ({ ...current, ...next }));

  const edit = (provider: ApiProvider) => {
    setDraft({
      id: provider.id,
      label: provider.label,
      baseUrl: provider.baseUrl,
      model: provider.model,
      allowPrivateIp: provider.allowPrivateIp,
      useMaxCompletionTokens: provider.useMaxCompletionTokens,
      inputCostPerM: provider.inputCostPerM ?? 0,
      outputCostPerM: provider.outputCostPerM ?? 0,
    });
    setApiKey("");
    setAvailableModels([]);
    setStatus(null);
    setError(null);
  };

  const save = async () => {
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      const saved = await saveApiProvider(draft, apiKey || undefined);
      setDraft((current) => ({ ...current, id: saved.id }));
      setApiKey("");
      await reload();
      setStatus("Saved. The key is stored in the system keychain.");
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy(false);
    }
  };

  const test = async () => {
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      const answer = await testApiProviderConfig(draft, apiKey || undefined);
      setStatus(`Connection OK: ${answer}`);
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy(false);
    }
  };

  const fetchModels = async () => {
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      const models = await listApiProviderModels(draft, apiKey || undefined);
      setAvailableModels(models);
      if (!draft.model && models[0]) patch({ model: models[0] });
      setStatus(`Found ${models.length} model${models.length === 1 ? "" : "s"}.`);
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy(false);
    }
  };

  const clearKey = async (id: string) => {
    setBusy(true);
    setError(null);
    try {
      await clearApiProviderKey(id);
      await reload();
      setStatus("Stored key removed.");
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy(false);
    }
  };

  const remove = async (id: string) => {
    setBusy(true);
    setError(null);
    try {
      await deleteApiProvider(id);
      if (draft.id === id) setDraft(EMPTY);
      await reload();
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="updates-settings">
      <section className="field" aria-labelledby="field-api-backend">
        <h2 className="field__label" id="field-api-backend">
          API backend
        </h2>
        <p className="field__hint">
          Optional. A remote OpenAI-compatible model lets a weak laptop run the app
          without downloading a GGUF. The key never leaves the OS keychain, and a
          project set to <strong>Local only</strong> can never use it.
        </p>

        <div className="field__actions">
          {PRESETS.map((preset) => (
            <button
              key={preset.label}
              type="button"
              className="btn btn--ghost btn--sm"
              onClick={() => {
                setAvailableModels([]);
                patch({
                  label: draft.label || preset.label,
                  baseUrl: preset.baseUrl,
                  model: preset.model,
                });
              }}
            >
              {preset.label}
            </button>
          ))}
        </div>

        <div className="field__row">
          <label>
            Label
            <input
              className="text-input"
              value={draft.label}
              placeholder="OpenAI"
              onChange={(e) => patch({ label: e.target.value })}
            />
          </label>
        </div>
        <div className="field__row">
          <label>
            Base URL
            <input
              className="text-input"
              value={draft.baseUrl}
              placeholder="https://api.openai.com/v1"
              onChange={(e) => patch({ baseUrl: e.target.value })}
            />
          </label>
        </div>
        <div className="field__row">
          <label>
            Model
            <input
              className="text-input"
              value={draft.model}
              placeholder="gpt-4.1-mini"
              list="api-provider-models"
              onChange={(e) => patch({ model: e.target.value })}
            />
          </label>
          {availableModels.length > 0 && (
            <label>
              Available models
              <select
                className="text-input"
                value={availableModels.includes(draft.model) ? draft.model : ""}
                onChange={(e) => e.target.value && patch({ model: e.target.value })}
              >
                <option value="">Choose a model…</option>
                {availableModels.map((model) => (
                  <option key={model} value={model}>
                    {model}
                  </option>
                ))}
              </select>
            </label>
          )}
        </div>
        <datalist id="api-provider-models">
          {availableModels.map((model) => (
            <option key={model} value={model} />
          ))}
        </datalist>
        <div className="field__row">
          <label>
            API key {draft.id && "(leave blank to keep the stored key)"}
            <input
              className="text-input"
              type="password"
              value={apiKey}
              autoComplete="off"
              onChange={(e) => setApiKey(e.target.value)}
            />
          </label>
        </div>

        <label className="perf__check">
          <input
            type="checkbox"
            checked={draft.allowPrivateIp}
            onChange={(e) => patch({ allowPrivateIp: e.target.checked })}
          />
          <span>Allow a LAN address (for a llama-server on another machine)</span>
        </label>
        <label className="perf__check">
          <input
            type="checkbox"
            checked={draft.useMaxCompletionTokens}
            onChange={(e) => patch({ useMaxCompletionTokens: e.target.checked })}
          />
          <span>Send the token cap as max_completion_tokens (reasoning models)</span>
        </label>

        <div className="field__row">
          <label>
            Input price / 1M tokens (USD, optional)
            <input
              className="text-input"
              type="number"
              min={0}
              step={0.01}
              value={draft.inputCostPerM}
              onChange={(e) => patch({ inputCostPerM: Number(e.target.value) || 0 })}
            />
          </label>
          <label>
            Output price / 1M tokens (USD, optional)
            <input
              className="text-input"
              type="number"
              min={0}
              step={0.01}
              value={draft.outputCostPerM}
              onChange={(e) => patch({ outputCostPerM: Number(e.target.value) || 0 })}
            />
          </label>
        </div>

        <div className="field__actions">
          <button type="button" className="btn btn--primary" onClick={save} disabled={busy}>
            Save provider
          </button>
          <button type="button" className="btn btn--secondary" onClick={fetchModels} disabled={busy}>
            Fetch models
          </button>
          <button type="button" className="btn btn--secondary" onClick={test} disabled={busy}>
            Test connection
          </button>
        </div>
      </section>

      <section className="field" aria-labelledby="field-saved-providers">
        <h2 className="field__label" id="field-saved-providers">
          Saved providers
        </h2>
        {providers.length === 0 && <p className="field__hint">No API provider configured yet.</p>}
        {providers.map((provider) => (
          <div className="status-card status-card--info" key={provider.id}>
            <h3 className="status-card__title">
              {provider.label} · {provider.model}
            </h3>
            <div className="status-card__value mono">{provider.baseUrl}</div>
            <div className="status-card__value">
              {provider.hasKey ? "Key stored" : "No key stored"}
            </div>
            <div className="field__actions">
              <button type="button" className="btn btn--ghost btn--sm" onClick={() => edit(provider)}>
                Edit
              </button>
              {provider.hasKey && (
                <button
                  type="button"
                  className="btn btn--ghost btn--sm"
                  onClick={() => void clearKey(provider.id)}
                  disabled={busy}
                >
                  Clear key
                </button>
              )}
              <button
                type="button"
                className="btn btn--ghost btn--sm"
                onClick={() => void remove(provider.id)}
                disabled={busy}
              >
                Delete
              </button>
            </div>
          </div>
        ))}
      </section>

      {status && (
        <section className="field field--compact">
          <div className="status-card status-card--info">{status}</div>
        </section>
      )}
      {error && (
        <section className="field field--error field--compact">
          <div className="error-card">
            <div className="error-card__head">
              <span className="error-card__title">API backend</span>
            </div>
            <p className="error-card__message">{error}</p>
          </div>
        </section>
      )}
    </div>
  );
}
