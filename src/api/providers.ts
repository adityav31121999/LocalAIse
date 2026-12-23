/** API provider settings. The key is write-only from the UI's point of view:
 * it goes to the OS keychain and only a `hasKey` flag ever comes back. */

import { delay, invoke, isTauri } from "./index";
import type { ApiProvider } from "../types";

export type ProviderDraft = Omit<ApiProvider, "hasKey">;

/** Browser-only stand-in so `npm run dev` has something to show. */
let mockProviders: ApiProvider[] = [];

export async function listApiProviders(): Promise<ApiProvider[]> {
  if (isTauri) return invoke<ApiProvider[]>("list_api_providers");
  await delay(80);
  return mockProviders.map((provider) => ({ ...provider }));
}

/** Adds or updates a provider. Omit `apiKey` to keep the stored key. */
export async function saveApiProvider(
  config: ProviderDraft,
  apiKey?: string,
): Promise<ApiProvider> {
  if (!isTauri) {
    await delay(80);
    const existing = mockProviders.find((provider) => provider.id === config.id);
    const saved: ApiProvider = {
      ...config,
      id: config.id || `mock-provider-${mockProviders.length + 1}`,
      hasKey: Boolean(apiKey?.trim()) || Boolean(existing?.hasKey),
    };
    mockProviders = [
      ...mockProviders.filter((provider) => provider.id !== saved.id),
      saved,
    ];
    return saved;
  }
  return invoke<ApiProvider>("save_api_provider", {
    config,
    apiKey: apiKey?.trim() ? apiKey : null,
  });
}

export async function deleteApiProvider(providerId: string): Promise<void> {
  if (!isTauri) {
    mockProviders = mockProviders.filter((provider) => provider.id !== providerId);
    return;
  }
  await invoke<void>("delete_api_provider", { providerId });
}

export async function testApiProvider(providerId: string): Promise<string> {
  if (!isTauri) {
    await delay(200);
    return `ok (mock, ${providerId})`;
  }
  return invoke<string>("test_api_provider", { providerId });
}

/** Tests the unsaved form values. A blank key keeps the stored key for `config.id`. */
export async function testApiProviderConfig(
  config: ProviderDraft,
  apiKey?: string,
): Promise<string> {
  if (!isTauri) {
    await delay(200);
    return `ok (mock, ${config.model || "model"})`;
  }
  return invoke<string>("test_api_provider_config", {
    config,
    apiKey: apiKey?.trim() ? apiKey : null,
  });
}

/** Removes the stored key but keeps the provider entry. */
export async function clearApiProviderKey(providerId: string): Promise<void> {
  if (!isTauri) {
    mockProviders = mockProviders.map((provider) =>
      provider.id === providerId ? { ...provider, hasKey: false } : provider,
    );
    return;
  }
  await invoke<void>("clear_api_provider_key", { providerId });
}

/** Lists the models the provider serves (GET /v1/models). */
export async function listApiProviderModels(
  config: ProviderDraft,
  apiKey?: string,
): Promise<string[]> {
  if (!isTauri) {
    await delay(200);
    return ["mock-model-small", "mock-model-large"];
  }
  return invoke<string[]>("list_api_provider_models", {
    config,
    apiKey: apiKey?.trim() ? apiKey : null,
  });
}

export async function providerKeyStatus(providerId: string): Promise<boolean> {
  if (!isTauri) {
    return mockProviders.some((provider) => provider.id === providerId && provider.hasKey);
  }
  return invoke<boolean>("provider_key_status", { providerId });
}
