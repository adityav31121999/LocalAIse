import { create } from "zustand";
import * as projectsApi from "../api/projects";
import type { ChatMode, Project, ProjectInference, ProjectTemplate, SourceFile } from "../types";

import { useNavStore } from "./navStore";

type LoadStatus = "idle" | "loading" | "ready" | "error";

interface ProjectState {
  projects: Project[];
  sources: SourceFile[];
  activeProjectId: string | null;
  status: LoadStatus;
  error: string | null;

  loadProjects(): Promise<void>;
  openProject(projectId: string): Promise<void>;
  closeProject(): void;
  setInternet(enabled: boolean): Promise<void>;
  setProjectInternet(projectId: string, enabled: boolean): Promise<void>;
  setSystemPrompt(prompt: string | null): Promise<void>;
  setChatMode(mode: ChatMode): Promise<void>;
  setDiary(enabled: boolean): Promise<void>;
  setInference(inference: ProjectInference): Promise<void>;
  createFolder(name: string): Promise<boolean>;
  addFolder(): Promise<void>;
  createProject(template: ProjectTemplate): Promise<void>;
  renameProject(projectId: string, name: string): Promise<boolean>;
  removeProject(projectId: string, deleteFiles: boolean): Promise<boolean>;
  reindexSources(): Promise<void>;
}

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function replaceProject(projects: Project[], project: Project): Project[] {
  return projects.map((item) => (item.id === project.id ? project : item));
}

function newestFirst(projects: Project[], project: Project): Project[] {
  return [project, ...projects.filter((item) => item.id !== project.id)];
}

export const useProjectStore = create<ProjectState>()((set, get) => ({
  projects: [],
  sources: [],
  activeProjectId: null,
  status: "idle",
  error: null,

  loadProjects: async () => {
    set({ status: "loading", error: null });
    try {
      set({ projects: await projectsApi.listProjects(), status: "ready" });
    } catch (error) {
      set({ status: "error", error: message(error) });
    }
  },

  openProject: async (projectId) => {
    useNavStore.getState().setActiveProjectTab("chat");
    useNavStore.getState().showHome();
    set({ activeProjectId: projectId, sources: [], error: null });
    try {
      const [project, sources] = await Promise.all([
        projectsApi.openProject(projectId),
        projectsApi.listSources(projectId),
      ]);
      set((state) => ({ projects: replaceProject(state.projects, project), sources }));
    } catch (error) {
      set({ error: message(error) });
    }
  },

  closeProject: () => {
    useNavStore.getState().setActiveProjectTab("chat");
    set({ activeProjectId: null, sources: [] });
  },

  setInternet: async (enabled) => {
    const projectId = get().activeProjectId;
    if (!projectId) return;
    try {
      const project = await projectsApi.setProjectInternet(projectId, enabled);
      set((state) => ({ projects: replaceProject(state.projects, project) }));
    } catch (error) {
      set({ error: message(error) });
    }
  },

  /** Sets the network policy of one project by id (the home dashboard). */
  setProjectInternet: async (projectId, enabled) => {
    try {
      const project = await projectsApi.setProjectInternet(projectId, enabled);
      set((state) => ({ projects: replaceProject(state.projects, project), error: null }));
    } catch (error) {
      set({ error: message(error) });
    }
  },

  setSystemPrompt: async (prompt) => {
    const projectId = get().activeProjectId;
    if (!projectId) return;
    try {
      const project = await projectsApi.setProjectSystemPrompt(projectId, prompt);
      set((state) => ({ projects: replaceProject(state.projects, project) }));
    } catch (error) {
      set({ error: message(error) });
    }
  },

  /** Switches this project's chat between the plain chat assistant and the
   * tool-using agent. The project record the core returns stays the truth. */
  setChatMode: async (mode) => {
    const projectId = get().activeProjectId;
    if (!projectId) return;
    try {
      const project = await projectsApi.setProjectChatMode(projectId, mode);
      set((state) => ({ projects: replaceProject(state.projects, project), error: null }));
    } catch (error) {
      set({ error: message(error) });
    }
  },

  /** Turns this project's own diary/ folder on or off. Pages are never deleted. */
  setDiary: async (enabled) => {
    const projectId = get().activeProjectId;
    if (!projectId) return;
    try {
      const project = await projectsApi.setProjectDiary(projectId, enabled);
      set((state) => ({ projects: replaceProject(state.projects, project), error: null }));
    } catch (error) {
      set({ error: message(error) });
    }
  },

  /** Chooses this project's inference backend. `local-only` blocks API use. */
  setInference: async (inference) => {
    const projectId = get().activeProjectId;
    if (!projectId) return;
    try {
      const project = await projectsApi.setProjectInference(projectId, inference);
      set((state) => ({ projects: replaceProject(state.projects, project), error: null }));
    } catch (error) {
      set({ error: message(error) });
    }
  },

  /** Creates a folder in the project directory; resolves false on failure. */
  createFolder: async (name) => {
    const projectId = get().activeProjectId;
    if (!projectId) return false;
    try {
      const project = await projectsApi.createProjectFolder(projectId, name);
      set((state) => ({ projects: replaceProject(state.projects, project), error: null }));
      return true;
    } catch (error) {
      set({ error: message(error) });
      return false;
    }
  },

  addFolder: async () => {
    try {
      const project = await projectsApi.addProjectFolder();
      if (!project) return;
      set((state) => ({ projects: newestFirst(state.projects, project), error: null }));
      await get().openProject(project.id);
    } catch (error) {
      set({ error: message(error) });
    }
  },

  createProject: async (template) => {
    try {
      const project = await projectsApi.createProject(template);
      if (!project) return;
      set((state) => ({ projects: newestFirst(state.projects, project), error: null }));
      await get().openProject(project.id);
    } catch (error) {
      set({ error: message(error) });
    }
  },

  renameProject: async (projectId, name) => {
    try {
      const project = await projectsApi.renameProject(projectId, name);
      set((state) => ({ projects: replaceProject(state.projects, project), error: null }));
      return true;
    } catch (error) {
      set({ error: message(error) });
      return false;
    }
  },

  removeProject: async (projectId, deleteFiles) => {
    try {
      await projectsApi.removeProject(projectId, deleteFiles);
      set((state) => ({
        projects: state.projects.filter((project) => project.id !== projectId),
        activeProjectId:
          state.activeProjectId === projectId ? null : state.activeProjectId,
        sources: state.activeProjectId === projectId ? [] : state.sources,
        error: null,
      }));
      return true;
    } catch (error) {
      set({ error: message(error) });
      return false;
    }
  },

  reindexSources: async () => {
    const projectId = get().activeProjectId;
    if (!projectId) return;
    try {
      const updatedSources = await projectsApi.reindexSources(projectId);
      set({ sources: updatedSources });
    } catch (error) {
      set({ error: message(error) });
    }
  },
}));

export function selectActiveProject(state: ProjectState): Project | null {
  return state.projects.find((project) => project.id === state.activeProjectId) ?? null;
}
