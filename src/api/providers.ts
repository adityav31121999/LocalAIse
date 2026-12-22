/** API provider settings. The key is write-only from the UI's point of view:
 * it goes to the OS keychain and only a `hasKey` flag ever comes back. */

import { delay, invoke, isTauri } from "./index";
import type { ApiProvider } from "../types";

export type ProviderDraft = Omit<ApiProvider, "hasKey">;

export async function listApiProviders(): Promise<ApiProvider[]> {
  if (isTauri) return invoke<ApiProvider[]>("list_api_providers");
  await delay(80);
  return [];
}

/** Adds or updates a provider. Omit `apiKey` to keep the stored key. */
export async function saveApiProvider(
  config: ProviderDraft,
  apiKey?: string,
): Promise<ApiProvider> {
  if (!isTauri) {
    await delay(80);
    return { ...config, id: config.id || "mock-provider", hasKey: Boolean(apiKey) };
  }
  return invoke<ApiProvider>("save_api_provider", {
    config,
    apiKey: apiKey?.trim() ? apiKey : null,
  });
}

export async function deleteApiProvider(providerId: string): Promise<void> {
  if (!isTauri) return;
  await invoke<void>("delete_api_provider", { providerId });
}

export async function testApiProvider(providerId: string): Promise<string> {
  if (!isTauri) {
    await delay(200);
    return "ok (mock)";
  }
  return invoke<string>("test_api_provider", { providerId });
}

export async function providerKeyStatus(providerId: string): Promise<boolean> {
  if (!isTauri) return false;
  return invoke<boolean>("provider_key_status", { providerId });
}
