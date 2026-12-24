//! The layout of a project folder.
//!
//! A project directory is plain folders the user can open in any explorer:
//! `data/` holds the source files, `chats/` holds one JSON file per chat
//! session, `diary/` holds one Markdown page per day, `outputs/` receives the
//! assistant's exports (document summaries in `outputs/summary/`, deep-research
//! reports in `outputs/deep-research/`), and everything else is free space for
//! the user's own folders. All app-internal state lives under `.LocalAIse/`,
//! while the `project.json` manifest describing the directory sits at the
//! project root.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::AppResult;

pub const STATE_DIR: &str = ".LocalAIse";
pub const PROJECT_FILE: &str = "project.json";
pub const OUTPUTS_DIR: &str = "outputs";
pub const CHATS_DIR: &str = "chats";
pub const DATA_DIR: &str = "data";
/// Subfolder of `outputs/` holding AI-generated summaries of source documents.
pub const SUMMARY_DIR: &str = "summary";
/// Subfolder of `outputs/` holding deep-research reports.
pub const DEEP_RESEARCH_DIR: &str = "deep-research";
pub const DIARY_DIR: &str = "diary";
/// Untrusted downloads (e.g. mail attachments). Reserved so the scanner,
/// watcher and RAG never index inside it; the app never reads it back
/// automatically — the user approves a file before it is moved to `data/`.
pub const QUARANTINE_DIR: &str = "quarantine";
pub const ACTIVITY_FILE: &str = "activity.log";

/// Folder names the app manages. Users cannot create project folders with
/// these names, and the knowledge base never reads inside them.
pub const RESERVED_DIRS: [&str; 4] = [CHATS_DIR, DIARY_DIR, OUTPUTS_DIR, QUARANTINE_DIR];

/// How the assistant answers in this project's chat.
///
/// `Chat` is the plain assistant: it answers from the conversation and the
/// indexed sources, with no side effects. `Agent` may additionally use the
/// tools — reading and writing files in the folder, searching the index,
/// diary and calendar, and (when the internet toggle allows) the web.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[derive(Default)]
pub enum ChatMode {
    /// Simple assistant: answers only, never acts on the folder.
    #[default]
    Chat,
    /// Tool-using agent: can read, list and write files and search around.
    Agent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[derive(Default)]
pub enum ProjectTemplate {
    Budget,
    ContentWriting,
    Research,
    #[default]
    General,
}


/// The project's folder structure, recorded in `project.json`. The folder
/// names are defaults; only `chats`, `data` and `outputs` may differ from a
/// project that was created before this manifest existed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectFolders {
    /// One JSON file per saved chat session.
    pub chats: String,
    /// The user's source files; the knowledge base reads here first.
    pub data: String,
    /// One Markdown page per date, when the project keeps its own diary.
    pub diary: String,
    /// Files the assistant produces for the user. Summaries live in
    /// `outputs/summary/` and deep-research reports in `outputs/deep-research/`.
    pub outputs: String,
    /// Extra folders the user created from the project's sources panel.
    pub custom: Vec<String>,
}

impl Default for ProjectFolders {
    fn default() -> Self {
        Self {
            chats: CHATS_DIR.to_string(),
            data: DATA_DIR.to_string(),
            diary: DIARY_DIR.to_string(),
            outputs: OUTPUTS_DIR.to_string(),
            custom: Vec::new(),
        }
    }
}

/// Per-project chat configuration overrides.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectChatSettings {
    /// Maximum tool rounds the agent may run in one turn. Default: 6.
    #[serde(default = "default_max_tool_steps")]
    pub max_tool_steps: u32,
    /// How many previous turns to replay to the model. Default: 12.
    #[serde(default = "default_history_limit")]
    pub history_limit: usize,
    /// How many source chunks to retrieve for RAG context. Default: 4.
    #[serde(default = "default_retrieval_limit")]
    pub retrieval_limit: usize,
    /// A model that answers with nothing is an error by default; projects with
    /// edge models can accept the empty turn instead.
    #[serde(default)]
    pub allow_empty_answers: bool,
}

fn default_max_tool_steps() -> u32 { 6 }
fn default_history_limit() -> usize { 12 }
fn default_retrieval_limit() -> usize { 4 }

/// Which backend a project may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InferenceMode {
    /// Use the local llama-server, or an API provider if the project picks one.
    #[default]
    Local,
    /// Use the configured OpenAI-compatible provider.
    Api,
    /// Never leave the machine, even if an API provider is configured.
    LocalOnly,
}

/// Per-project inference choice, stored in `project.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectInference {
    pub mode: InferenceMode,
    /// Which entry of the global provider list to use in `Api` mode.
    pub provider_id: Option<String>,
    /// In `Api` mode the diary tools normally stay inside the project. This
    /// opt-in lets them read/write the global personal diary as well.
    #[serde(default)]
    pub allow_personal_diary_over_api: bool,
}

/// Per-project MCP opt-in, stored in `project.json`. MCP servers are off
/// unless the user enables them here; `.LocalAIse/mcp.json` is only the
/// transport/config override for servers the project opted into.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectMcpSettings {
    /// Master switch. False (the default for every pre-Phase-2 project)
    /// means no MCP server is spawned for this project.
    pub enabled: bool,
    /// Server names (keys of `.LocalAIse/mcp.json`) this project allows.
    pub servers: Vec<String>,
    /// Allow servers that declare `requiresInternet`.
    pub allow_network_servers: bool,
}

/// Contents of `<project>/project.json` - the manifest that manages the whole
/// project directory.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectFile {
    pub id: String,
    pub name: String,
    pub template: ProjectTemplate,
    /// Per-project internet toggle. Off unless the user turns it on.
    pub internet_enabled: bool,
    /// Per-project chat system prompt. `None` keeps the built-in default.
    #[serde(default)]
    pub system_prompt: Option<String>,
    /// Per-project assistant mode: plain chat or the tool-using agent.
    #[serde(default)]
    pub chat_mode: ChatMode,
    /// The directory's folder layout (see `ProjectFolders`).
    #[serde(default)]
    pub folders: ProjectFolders,
    /// Whether the project keeps its own `diary/` of one page per day.
    #[serde(default)]
    pub diary_enabled: bool,
    /// Relative folders or single files (with `/` separators) the knowledge
    /// base may read. Empty means: everything outside the app's own folders.
    #[serde(default)]
    pub rag_paths: Vec<String>,
    /// Per-project chat settings (tool steps, history, retrieval limits).
    #[serde(default)]
    pub chat_settings: ProjectChatSettings,
    /// Which inference backend this project may use.
    #[serde(default)]
    pub inference: ProjectInference,
    /// MCP opt-in for this project. Absent in older manifests: disabled.
    #[serde(default)]
    pub mcp: ProjectMcpSettings,
}

impl ProjectFile {
    pub fn new(id: String, name: String, template: ProjectTemplate, internet_enabled: bool) -> Self {
        Self {
            id,
            name,
            template,
            internet_enabled,
            system_prompt: None,
            chat_mode: ChatMode::Chat,
            folders: ProjectFolders::default(),
            diary_enabled: false,
            rag_paths: Vec::new(),
            chat_settings: ProjectChatSettings::default(),
            inference: ProjectInference::default(),
            mcp: ProjectMcpSettings::default(),
        }
    }
}

pub struct ProjectPaths {
    root: PathBuf,
}

impl ProjectPaths {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn state_dir(&self) -> PathBuf {
        self.root.join(STATE_DIR)
    }

    /// The project manifest, kept at the project root so the directory is
    /// self-describing: `project.json` plus the folders it lists.
    pub fn project_file(&self) -> PathBuf {
        self.root.join(PROJECT_FILE)
    }

    /// Older projects kept the manifest inside `.LocalAIse/`; still readable.
    fn legacy_project_file(&self) -> PathBuf {
        self.state_dir().join(PROJECT_FILE)
    }

    pub fn activity_file(&self) -> PathBuf {
        self.state_dir().join(ACTIVITY_FILE)
    }

    pub fn outputs_dir(&self) -> PathBuf {
        self.root.join(OUTPUTS_DIR)
    }

    pub fn chats_dir(&self) -> PathBuf {
        self.root.join(CHATS_DIR)
    }

    pub fn data_dir(&self) -> PathBuf {
        self.root.join(DATA_DIR)
    }

    /// AI-generated document summaries: `outputs/summary/`.
    pub fn summary_dir(&self) -> PathBuf {
        self.outputs_dir().join(SUMMARY_DIR)
    }

    /// Deep-research reports: `outputs/deep-research/`.
    pub fn deep_research_dir(&self) -> PathBuf {
        self.outputs_dir().join(DEEP_RESEARCH_DIR)
    }

    pub fn diary_dir(&self) -> PathBuf {
        self.root.join(DIARY_DIR)
    }

    /// Where untrusted downloads land: `<root>/quarantine/`. Reserved, so
    /// nothing indexes it; files sit here until the user moves them.
    pub fn quarantine_dir(&self) -> PathBuf {
        self.root.join(QUARANTINE_DIR)
    }

    /// Creates the folder structure the manifest describes, without touching
    /// anything that already exists. New and re-registered projects both call
    /// this, so an older project gains the structure on next open.
    pub fn ensure_structure(&self, folders: &ProjectFolders, diary_enabled: bool) -> AppResult<()> {
        for name in [&folders.chats, &folders.data, &folders.outputs] {
            if !name.is_empty() {
                std::fs::create_dir_all(self.root.join(name))?;
            }
        }
        if !folders.outputs.is_empty() {
            let outputs = self.root.join(&folders.outputs);
            std::fs::create_dir_all(outputs.join(SUMMARY_DIR))?;
            std::fs::create_dir_all(outputs.join(DEEP_RESEARCH_DIR))?;
        }
        if !folders.chats.is_empty() {
            let chats_dir = self.root.join(&folders.chats);
            std::fs::create_dir_all(chats_dir.join("chat"))?;
            std::fs::create_dir_all(chats_dir.join("agent"))?;
        }
        if diary_enabled && !folders.diary.is_empty() {
            std::fs::create_dir_all(self.root.join(&folders.diary))?;
        }
        std::fs::create_dir_all(self.quarantine_dir())?;
        Ok(())
    }

    /// Reads the project manifest, falling back to the old `.LocalAIse/`
    /// location for projects created before the manifest moved to the root.
    pub fn read(&self) -> Option<ProjectFile> {
        if let Some(file) = self.read_file(self.project_file()) {
            return Some(file);
        }
        self.read_file(self.legacy_project_file())
    }

    fn read_file(&self, path: PathBuf) -> Option<ProjectFile> {
        let raw = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn write(&self, file: &ProjectFile) -> AppResult<()> {
        std::fs::create_dir_all(&self.root)?;
        std::fs::write(self.project_file(), serde_json::to_string_pretty(file)?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_without_inference_means_local() {
        // Every project.json written before this field existed must still open.
        let raw = r#"{"id":"p","name":"P","template":"general"}"#;
        let file: ProjectFile = serde_json::from_str(raw).unwrap();
        assert_eq!(file.inference.mode, InferenceMode::Local);
        assert_eq!(file.inference.provider_id, None);
    }

    #[test]
    fn quarantine_is_reserved() {
        assert!(RESERVED_DIRS.contains(&QUARANTINE_DIR));
        let paths = ProjectPaths::new("/tmp/proj");
        assert_eq!(paths.quarantine_dir(), Path::new("/tmp/proj").join("quarantine"));
    }

    #[test]
    fn a_manifest_without_mcp_settings_means_disabled() {
        let raw = r#"{"id":"p","name":"P","template":"general"}"#;
        let file: ProjectFile = serde_json::from_str(raw).unwrap();
        assert!(!file.mcp.enabled);
        assert!(file.mcp.servers.is_empty());
        assert!(!file.mcp.allow_network_servers);
    }

    #[test]
    fn local_only_round_trips() {
        let inference = ProjectInference {
            mode: InferenceMode::LocalOnly,
            provider_id: Some("prov-1".to_string()),
            allow_personal_diary_over_api: false,
        };
        let raw = serde_json::to_string(&inference).unwrap();
        let back: ProjectInference = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, inference);
        assert!(raw.contains("local-only"));
    }
}
