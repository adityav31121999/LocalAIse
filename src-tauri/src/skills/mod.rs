//! Progressive `SKILL.md` playbooks.
//!
//! Only each skill's name and one-line description go into the system prompt.
//! The full playbook is loaded when the model calls `load_skill`, or when a
//! file with a matching extension is opened. Project skills override the
//! bundled defaults by name, so one shop's project can carry its own rules.

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::harness::tool::{ToolContext, ToolDefinition, ToolMeta};
use crate::sandbox::confirm::ActionKind;
use crate::tools::ToolResult;

/// Skills compiled into the app so a fresh install has the defaults without
/// depending on a resource path.
const DEFAULT_SKILLS: &[&str] = &[
    include_str!("../../../resources/skills/notetaking-routine/SKILL.md"),
    include_str!("../../../resources/skills/gmail-jobs/SKILL.md"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub extensions: Vec<String>,
    pub mcp_servers: Vec<String>,
    /// The Markdown body after the frontmatter.
    pub body: String,
}

#[derive(Debug, Clone, Default)]
pub struct SkillRegistry {
    skills: Vec<Skill>,
}

impl SkillRegistry {
    /// Bundled defaults, then `<project>/skills/<name>/SKILL.md` overrides.
    pub fn for_project(project_root: &Path) -> Self {
        let mut skills: Vec<Skill> = DEFAULT_SKILLS.iter().filter_map(|raw| parse(raw)).collect();

        let project_dir = project_root.join("skills");
        if let Ok(entries) = std::fs::read_dir(&project_dir) {
            for entry in entries.flatten() {
                let file = entry.path().join("SKILL.md");
                let Ok(raw) = std::fs::read_to_string(&file) else {
                    continue;
                };
                let Some(skill) = parse(&raw) else {
                    continue;
                };
                match skills.iter_mut().find(|existing| existing.name == skill.name) {
                    Some(existing) => *existing = skill,
                    None => skills.push(skill),
                }
            }
        }

        Self { skills }
    }

    pub fn get(&self, name: &str) -> Option<&Skill> {
        self.skills.iter().find(|skill| skill.name == name)
    }

    pub fn matching_extension(&self, extension: &str) -> Option<&Skill> {
        let extension = extension.trim_start_matches('.').to_ascii_lowercase();
        self.skills.iter().find(|skill| {
            skill
                .extensions
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(&extension))
        })
    }

    /// The compact block the system prompt carries: names and descriptions only.
    pub fn summary(&self) -> String {
        if self.skills.is_empty() {
            return String::new();
        }
        let mut text = String::from("AVAILABLE SKILLS (call load_skill for the full playbook):\n");
        for skill in &self.skills {
            text.push_str(&format!("- {}: {}\n", skill.name, skill.description));
        }
        text
    }

    /// Full playbooks for skills matching any of these extensions, injected
    /// when the user attaches a file the skill covers. De-duplicated by name.
    pub fn bodies_for_extensions<'a>(&self, extensions: impl Iterator<Item = &'a str>) -> String {
        let mut seen: Vec<&str> = Vec::new();
        let mut text = String::new();
        for extension in extensions {
            let Some(skill) = self.matching_extension(extension) else {
                continue;
            };
            if seen.contains(&skill.name.as_str()) {
                continue;
            }
            seen.push(&skill.name);
            text.push_str(&format!("\n\nSKILL PLAYBOOK ({}):\n{}", skill.name, skill.body));
        }
        text
    }
}

/// Parses one `SKILL.md`: YAML-ish frontmatter between `---` markers, then body.
pub fn parse(raw: &str) -> Option<Skill> {
    let rest = raw.trim_start().strip_prefix("---")?;
    let end = rest.find("\n---")?;
    let (head, tail) = rest.split_at(end);
    let body = tail.trim_start_matches("\n---").trim().to_string();

    let mut name = String::new();
    let mut description = String::new();
    let mut extensions = Vec::new();
    let mut mcp_servers = Vec::new();

    // Block lists (`key:\n  - item`) as well as inline (`key: a, b` / `[a]`).
    let mut list_key: Option<&str> = None;
    for line in head.lines() {
        let trimmed = line.trim();
        if let Some(item) = trimmed.strip_prefix("- ") {
            let item = item.trim().trim_matches(['"', '\'']);
            match list_key {
                Some("extensions") => extensions.push(item.to_string()),
                Some("mcp_servers") => mcp_servers.push(item.to_string()),
                _ => {}
            }
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            list_key = None;
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "name" => {
                name = value.trim_matches('"').to_string();
                list_key = None;
            }
            "description" => {
                description = value.trim_matches('"').to_string();
                list_key = None;
            }
            "extensions" => {
                extensions = split_list(value);
                list_key = Some("extensions");
            }
            "mcp_servers" | "mcpServers" => {
                mcp_servers = split_list(value);
                list_key = Some("mcp_servers");
            }
            _ => list_key = None,
        }
    }

    if name.is_empty() {
        return None;
    }
    Some(Skill {
        name,
        description,
        extensions,
        mcp_servers,
        body,
    })
}

fn split_list(value: &str) -> Vec<String> {
    value
        .trim_matches(['[', ']'])
        .split(',')
        .map(|item| item.trim().trim_matches(['"', '\'']).to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

/// The agent tool that expands one skill into its full playbook.
pub struct LoadSkillTool {
    registry: Arc<SkillRegistry>,
}

impl LoadSkillTool {
    pub fn new(registry: Arc<SkillRegistry>) -> Self {
        Self { registry }
    }
}

#[async_trait]
impl ToolDefinition for LoadSkillTool {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: "load_skill".into(),
            description: "Loads the full playbook of one skill by name. The system prompt lists each skill's name and one-line description; call this before doing a task a skill covers.".into(),
            parameters_schema: json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "Skill name, e.g. notetaking-routine" }
                },
                "required": ["name"]
            }),
            action_kind: ActionKind::Read,
            requires_internet: false,
        }
    }

    async fn execute(&self, args: &Value, _ctx: &ToolContext<'_>) -> ToolResult {
        let name = args["name"].as_str().unwrap_or("");
        match self.registry.get(name) {
            Some(skill) => ToolResult::ok(self.meta().id, skill.body.clone()),
            None => ToolResult::err(
                self.meta().id,
                format!("unknown skill '{name}'. Available: {}", self.registry.summary()),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter_is_parsed_and_extensions_split() {
        let raw = "---\nname: demo\ndescription: Does a thing\nextensions: xlsx, ods\nmcp_servers: office\n---\n# Body\nRule one.";
        let skill = parse(raw).unwrap();
        assert_eq!(skill.name, "demo");
        assert_eq!(skill.description, "Does a thing");
        assert_eq!(skill.extensions, vec!["xlsx", "ods"]);
        assert_eq!(skill.mcp_servers, vec!["office"]);
        assert!(skill.body.contains("Rule one."));
    }

    #[test]
    fn a_file_without_frontmatter_is_ignored() {
        assert!(parse("# just markdown").is_none());
    }

    #[test]
    fn a_project_skill_overrides_the_bundled_one() {
        let root = std::env::temp_dir().join(format!("LocalAIse-skills-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("skills").join("notetaking-routine");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            "---\nname: notetaking-routine\ndescription: Shop-specific rules\nextensions: md\n---\nOverride body",
        )
        .unwrap();

        let registry = SkillRegistry::for_project(&root);
        let skill = registry.get("notetaking-routine").unwrap();
        assert_eq!(skill.description, "Shop-specific rules");
        assert_eq!(registry.matching_extension(".md").unwrap().name, "notetaking-routine");
        assert!(registry.summary().contains("Shop-specific rules"));

        let _ = std::fs::remove_dir_all(&root);
    }
}
