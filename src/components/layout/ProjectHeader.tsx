import { useEffect, useRef, useState } from "react";
import {
  ChevronDownIcon,
  ChevronLeftIcon,
  ChevronRightIcon,
  CopyIcon,
  FolderIcon,
} from "../ui/icons";
import { templateBadgeClass, templateLabel } from "../../util/format";
import { listApiProviders } from "../../api/providers";
import { plannerListReminders } from "../../api/planner";
import { useProjectStore } from "../../state/projectStore";
import type {
  ApiProvider,
  InferenceMode,
  Project,
  WorkspaceTab,
} from "../../types";

interface ProjectHeaderProps {
  project: Project;
  tab: WorkspaceTab;
  onTabChange(tab: WorkspaceTab): void;
  onBack(): void;
}

const TABS: { id: WorkspaceTab; label: string }[] = [
  { id: "chat", label: "Workspace" },
  { id: "files", label: "Files" },
  { id: "analysis", label: "Analysis" },
  { id: "research", label: "Research" },
  { id: "journal", label: "Journal" },
  { id: "planner", label: "Planner" },
  { id: "activity", label: "Activity" },
];

/**
 * One compact bar for the whole project: the window-level navigation lives in
 * the rail, this row only owns the project crumb and its scoped views.
 */
export function ProjectHeader({
  project,
  tab,
  onTabChange,
  onBack,
}: ProjectHeaderProps) {
  const [crumbOpen, setCrumbOpen] = useState(false);
  const [copied, setCopied] = useState(false);
  const [providers, setProviders] = useState<ApiProvider[]>([]);
  const crumbRef = useRef<HTMLDivElement>(null);
  const setInference = useProjectStore((state) => state.setInference);
  const [missedCount, setMissedCount] = useState(0);

  // Poll the planner lightly so a missed reminder is visible on the tab.
  useEffect(() => {
    let alive = true;
    const refresh = () => {
      const now = Date.now();
      void plannerListReminders()
        .then((list) => {
          if (!alive) return;
          setMissedCount(list.filter((r) => !r.fired && Date.parse(r.dueAt) < now).length);
        })
        .catch(() => {
          if (alive) setMissedCount(0);
        });
    };
    refresh();
    const timer = window.setInterval(refresh, 60_000);
    window.addEventListener("planner:updated", refresh);
    window.addEventListener("focus", refresh);
    return () => {
      alive = false;
      window.clearInterval(timer);
      window.removeEventListener("planner:updated", refresh);
      window.removeEventListener("focus", refresh);
    };
  }, [project.path]);

  // The provider list feeds both the menu picker and the header badge's
  // model label, so load it for the project rather than only on menu open.
  useEffect(() => {
    let alive = true;
    void listApiProviders()
      .then((list) => {
        if (alive) setProviders(list);
      })
      .catch(() => {
        if (alive) setProviders([]);
      });
    return () => {
      alive = false;
    };
  }, [crumbOpen, project.id]);

  const changeMode = (mode: InferenceMode) => {
    const providerId =
      mode === "api"
        ? project.inference.providerId ?? providers[0]?.id ?? null
        : project.inference.providerId;
    void setInference({
      mode,
      providerId,
      allowPersonalDiaryOverApi: project.inference.allowPersonalDiaryOverApi ?? false,
    });
  };

  useEffect(() => {
    if (!crumbOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      if (!crumbRef.current?.contains(event.target as Node)) setCrumbOpen(false);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setCrumbOpen(false);
    };
    window.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [crumbOpen]);

  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1600);
    return () => window.clearTimeout(timer);
  }, [copied]);

  const copyPath = async () => {
    try {
      await navigator.clipboard.writeText(project.path);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  };

  return (
    <header className="project-header">
      <div className="project-header__crumbs">
        <button
          type="button"
          className="icon-btn icon-btn--sm"
          onClick={onBack}
          title="All work directories"
        >
          <ChevronLeftIcon size={16} />
          <span className="sr-only">Back to work directories</span>
        </button>

        <span className="crumb__root">Workspace</span>
        <ChevronRightIcon size={12} className="crumb__sep" />

        <div className="crumb" ref={crumbRef}>
          <button
            type="button"
            className="crumb__pill"
            aria-expanded={crumbOpen}
            aria-haspopup="menu"
            onClick={() => setCrumbOpen((open) => !open)}
            title={project.path}
          >
            <FolderIcon size={13} />
            <span className="truncate">{project.name}</span>
            <ChevronDownIcon size={12} className="crumb__caret" />
          </button>

          {crumbOpen && (
            <div className="crumb__menu" role="menu">
              <div className="crumb__menu-head">
                <span className="truncate">{project.name}</span>
                <span className={templateBadgeClass(project.template)}>
                  {templateLabel(project.template)}
                </span>
              </div>
              <div className="crumb__menu-path mono" title={project.path}>
                {project.path}
              </div>
              <div className="crumb__menu-meta">
                <span>{project.sourceCount} sources</span>
                <span>·</span>
                <span>{project.model}</span>
              </div>
              <div className="crumb__menu-actions">
                <button type="button" role="menuitem" onClick={() => void copyPath()}>
                  <CopyIcon size={13} />
                  {copied ? "Path copied" : "Copy path"}
                </button>
              </div>
              <div className="crumb__menu-meta">Inference backend</div>
              <div className="crumb__menu-actions">
                <select
                  className="text-input"
                  value={project.inference.mode}
                  onChange={(event) => changeMode(event.target.value as InferenceMode)}
                  aria-label="Inference backend"
                >
                  <option value="local">Local</option>
                  <option value="api" disabled={providers.length === 0}>
                    API
                  </option>
                  <option value="local-only">Local only</option>
                </select>
                {project.inference.mode === "api" && (
                  <select
                    className="text-input"
                    value={project.inference.providerId ?? ""}
                    onChange={(event) =>
                      void setInference({
                        mode: "api",
                        providerId: event.target.value || null,
                        allowPersonalDiaryOverApi: project.inference.allowPersonalDiaryOverApi ?? false,
                      })
                    }
                    aria-label="API provider"
                  >
                    <option value="">Choose provider…</option>
                    {providers.map((provider) => (
                      <option key={provider.id} value={provider.id}>
                        {provider.label} ({provider.model})
                      </option>
                    ))}
                  </select>
                )}
                {project.inference.mode === "api" &&
                  (providers.length === 0 ? (
                    <span className="crumb__menu-meta">
                      No API provider configured. Open Settings → API Backend.
                    </span>
                  ) : !project.inference.providerId ? (
                    <span className="crumb__menu-meta">Choose a provider for this project.</span>
                  ) : null)}
                {project.inference.mode === "api" && (
                  <label className="perf__check">
                    <input
                      type="checkbox"
                      checked={project.inference.allowPersonalDiaryOverApi ?? false}
                      onChange={(event) =>
                        void setInference({
                          mode: "api",
                          providerId: project.inference.providerId,
                          allowPersonalDiaryOverApi: event.target.checked,
                        })
                      }
                    />
                    <span>Allow personal diary over API</span>
                  </label>
                )}
              </div>
            </div>
          )}
        </div>

        <span
          className={`badge ${
            project.inference.mode === "api"
              ? "badge--attention"
              : project.inference.mode === "local-only"
                ? "badge--local"
                : "badge--general"
          }`}
          title="Inference backend for this project"
        >
          {project.inference.mode === "api"
            ? `API: ${
                providers.find((provider) => provider.id === project.inference.providerId)?.model ??
                "API"
              }`
            : project.inference.mode === "local-only"
              ? "Local only"
              : "Local"}
        </span>
      </div>

      <nav className="tabs" role="tablist" aria-label="Project views">
        <div className="tabs__scroll">
          {TABS.map((item) => (
            <button
              key={item.id}
              type="button"
              role="tab"
              className="tab"
              aria-selected={tab === item.id}
              onClick={() => onTabChange(item.id)}
            >
              {item.label}
              {item.id === "planner" && missedCount > 0 && (
                <span
                  className="badge badge--attention"
                  style={{ marginLeft: 6 }}
                  title={`${missedCount} missed reminder${missedCount === 1 ? "" : "s"}`}
                >
                  {missedCount}
                </span>
              )}
            </button>
          ))}
        </div>
      </nav>

      <span className="project-header__spacer" />


    </header>
  );
}
