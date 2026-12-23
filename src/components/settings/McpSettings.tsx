/** Trial-gate MCP row: store the Gmail app password in the keychain and
 * opt the active project into MCP (mail). Deliberately minimal — full MCP
 * server management waits until after the trial week. */

import { useEffect, useState } from "react";
import { getMcpSettings, saveSecret, secretStatus, setMcpSettings } from "../../api/mcp";
import { useProjectStore } from "../../state/projectStore";
import type { ProjectMcpSettings } from "../../types";

const MAIL_SECRET_KEY = "gmail-imap-password";

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export function McpSettings() {
  const activeProjectId = useProjectStore((state) => state.activeProjectId);
  const [password, setPassword] = useState("");
  const [hasPassword, setHasPassword] = useState(false);
  const [settings, setSettings] = useState<ProjectMcpSettings>({
    enabled: false,
    servers: ["mail"],
    allowNetworkServers: false,
  });
  const [serversText, setServersText] = useState("mail");
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const stored = await secretStatus(MAIL_SECRET_KEY);
        if (!cancelled) setHasPassword(stored);
        if (activeProjectId) {
          const projectSettings = await getMcpSettings(activeProjectId);
          if (!cancelled) {
            setSettings(projectSettings);
            setServersText(projectSettings.servers.join(", ") || "mail");
          }
        }
      } catch (e) {
        if (!cancelled) setError(message(e));
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [activeProjectId]);

  const savePassword = async () => {
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      await saveSecret(MAIL_SECRET_KEY, password);
      setPassword("");
      setHasPassword(await secretStatus(MAIL_SECRET_KEY));
      setStatus("Gmail app password stored in the system keychain.");
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy(false);
    }
  };

  const saveOptIn = async () => {
    if (!activeProjectId) {
      setError("Open a project first — MCP opt-in is per project.");
      return;
    }
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      const servers = serversText
        .split(",")
        .map((name) => name.trim())
        .filter(Boolean);
      const saved = await setMcpSettings(activeProjectId, { ...settings, servers });
      setSettings(saved);
      setServersText(saved.servers.join(", "));
      setStatus("MCP opt-in saved to project.json.");
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="field" aria-labelledby="field-mcp-mail">
      <h2 className="field__label" id="field-mcp-mail">
        Email &amp; MCP (trial)
      </h2>
      <p className="field__hint">
        Paste a Gmail <strong>App Password</strong>; it is stored in the OS keychain under{" "}
        <span className="mono">{MAIL_SECRET_KEY}</span> and never shown again. Then opt the active
        project into the <span className="mono">mail</span> MCP server. Mail is draft-only, and
        attachments land in <span className="mono">quarantine/</span>, never indexed.
      </p>

      <div className="field__row">
        <label>
          Gmail app password {hasPassword && "(one is stored — saving replaces it)"}
          <input
            className="text-input"
            type="password"
            value={password}
            autoComplete="off"
            placeholder={hasPassword ? "••••••••••" : ""}
            onChange={(e) => setPassword(e.target.value)}
          />
        </label>
      </div>
      <div className="field__actions">
        <button
          type="button"
          className="btn btn--secondary"
          onClick={savePassword}
          disabled={busy || !password.trim()}
        >
          Save app password
        </button>
      </div>

      <div className="field__row">
        <label>
          Allowed MCP servers (comma-separated)
          <input
            className="text-input"
            value={serversText}
            placeholder="mail"
            disabled={!activeProjectId}
            onChange={(e) => setServersText(e.target.value)}
          />
        </label>
      </div>
      <label className="perf__check">
        <input
          type="checkbox"
          checked={settings.enabled}
          disabled={!activeProjectId}
          onChange={(e) => setSettings((current) => ({ ...current, enabled: e.target.checked }))}
        />
        <span>Enable MCP for this project</span>
      </label>
      <label className="perf__check">
        <input
          type="checkbox"
          checked={settings.allowNetworkServers}
          disabled={!activeProjectId}
          onChange={(e) =>
            setSettings((current) => ({ ...current, allowNetworkServers: e.target.checked }))
          }
        />
        <span>Allow network servers (mail needs this, plus the project internet toggle)</span>
      </label>
      <div className="field__actions">
        <button
          type="button"
          className="btn btn--primary"
          onClick={saveOptIn}
          disabled={busy || !activeProjectId}
        >
          Save MCP opt-in
        </button>
        {!activeProjectId && <span className="field__hint">Open a project to enable MCP for it.</span>}
      </div>

      {status && (
        <section className="field field--compact">
          <div className="status-card status-card--info">{status}</div>
        </section>
      )}
      {error && (
        <section className="field field--error field--compact">
          <div className="error-card">
            <div className="error-card__head">
              <span className="error-card__title">Email &amp; MCP</span>
            </div>
            <p className="error-card__message">{error}</p>
          </div>
        </section>
      )}
    </section>
  );
}
