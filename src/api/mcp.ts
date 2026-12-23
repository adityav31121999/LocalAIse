/** MCP trial-gate surface: generic keychain secrets (write-only) and the
 * per-project MCP opt-in. Full server management UI waits until after the
 * trial week; this is only enough to run mail for real. */

import { delay, invoke, isTauri } from "./index";
import type { ProjectMcpSettings } from "../types";

/** Browser-only stand-ins. */
const mockSecrets = new Set<string>();
const mockSettings = new Map<string, ProjectMcpSettings>();

/** Stores a generic secret (e.g. `gmail-imap-password`) in the OS keychain. */
export async function saveSecret(key: string, value: string): Promise<void> {
  if (!isTauri) {
    await delay(80);
    mockSecrets.add(key);
    return;
  }
  await invoke<void>("save_secret", { key, value });
}

/** True when a generic secret is stored. The value never comes back. */
export async function secretStatus(key: string): Promise<boolean> {
  if (!isTauri) {
    await delay(40);
    return mockSecrets.has(key);
  }
  return invoke<boolean>("secret_status", { key });
}

export async function getMcpSettings(projectId: string): Promise<ProjectMcpSettings> {
  if (!isTauri) {
    await delay(60);
    return { ...(mockSettings.get(projectId) ?? { enabled: false, servers: [], allowNetworkServers: false }) };
  }
  return invoke<ProjectMcpSettings>("get_mcp_settings", { projectId });
}

export async function setMcpSettings(
  projectId: string,
  settings: ProjectMcpSettings,
): Promise<ProjectMcpSettings> {
  if (!isTauri) {
    await delay(80);
    mockSettings.set(projectId, settings);
    return settings;
  }
  return invoke<ProjectMcpSettings>("set_mcp_settings", { projectId, settings });
}
