//! Built-in agent tools for the planner.
//!
//! Each call opens the planner for the turn's personal space, does one small
//! transaction and closes it again. No connection is held across turns.

use std::io::Write;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use serde_json::{json, Value};

use super::{JobInput, PlannerDb};
use crate::harness::tool::{ToolContext, ToolDefinition, ToolMeta};
use crate::sandbox::confirm::ActionKind;
use crate::sandbox::paths;
use crate::tools::ToolResult;
use crate::util::time;

pub const TOOL_IDS: [&str; 4] = [
    "planner_today_summary",
    "planner_log_routine",
    "planner_add_reminder",
    "planner_upsert_job",
];

fn db_error(tool: impl Into<String>, error: impl std::fmt::Display) -> ToolResult {
    ToolResult::err(tool, format!("planner: {error}"))
}

pub struct TodaySummaryTool;

#[async_trait]
impl ToolDefinition for TodaySummaryTool {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: "planner_today_summary".into(),
            description: "Returns today's active routines, their logged status, due reminders and job follow-ups. Use it for a morning briefing or any question about the day's plan.".into(),
            parameters_schema: json!({ "type": "object", "properties": {} }),
            action_kind: ActionKind::Read,
            requires_internet: false,
        }
    }

    async fn execute(&self, _args: &Value, ctx: &ToolContext<'_>) -> ToolResult {
        let db = match PlannerDb::open(ctx.personal_space) {
            Ok(db) => db,
            Err(error) => return db_error(self.meta().id, error),
        };
        let summary = match db.today_summary(&time::today_key(), &time::now_iso()) {
            Ok(summary) => summary,
            Err(error) => return db_error(self.meta().id, error),
        };
        match serde_json::to_string_pretty(&summary) {
            Ok(text) => ToolResult::ok(self.meta().id, text),
            Err(error) => db_error(self.meta().id, error),
        }
    }
}

pub struct LogRoutineTool;

#[async_trait]
impl ToolDefinition for LogRoutineTool {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: "planner_log_routine".into(),
            description: "Records how one routine went today (or on a given date): done, skipped or partial, with an optional note.".into(),
            parameters_schema: json!({
                "type": "object",
                "properties": {
                    "routine_id": { "type": "string", "description": "The routine's id, as listed by planner_today_summary" },
                    "status": { "type": "string", "description": "done, skipped or partial (default done)" },
                    "note": { "type": "string", "description": "Optional short note" },
                    "date": { "type": "string", "description": "YYYY-MM-DD; defaults to today" }
                },
                "required": ["routine_id"]
            }),
            action_kind: ActionKind::Modify,
            requires_internet: false,
        }
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext<'_>) -> ToolResult {
        let routine_id = args["routine_id"].as_str().unwrap_or("");
        let status = args["status"].as_str().unwrap_or("done");
        let note = args["note"].as_str().unwrap_or("");
        let date = args["date"]
            .as_str()
            .filter(|date| !date.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(time::today_key);

        let db = match PlannerDb::open(ctx.personal_space) {
            Ok(db) => db,
            Err(error) => return db_error(self.meta().id, error),
        };
        match db.log_routine(routine_id, &date, status, note) {
            Ok(()) => ToolResult::ok(
                self.meta().id,
                format!("Logged {routine_id} as {status} on {date}."),
            ),
            Err(error) => db_error(self.meta().id, error),
        }
    }
}

pub struct AddReminderTool;

#[async_trait]
impl ToolDefinition for AddReminderTool {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: "planner_add_reminder".into(),
            description: "Adds a reminder with a due time (ISO-8601, e.g. 2026-12-22T18:00:00Z). The desktop app notifies when it is due.".into(),
            parameters_schema: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "What to remember" },
                    "due_at": { "type": "string", "description": "Due time in ISO-8601" },
                    "recurrence": { "type": "string", "description": "Optional rule such as daily or weekly" }
                },
                "required": ["title", "due_at"]
            }),
            action_kind: ActionKind::Modify,
            requires_internet: false,
        }
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext<'_>) -> ToolResult {
        let title = args["title"].as_str().unwrap_or("");
        let due_at = args["due_at"].as_str().unwrap_or("");
        let recurrence = args["recurrence"].as_str();
        let project = ctx.project_root.to_string_lossy().to_string();

        let db = match PlannerDb::open(ctx.personal_space) {
            Ok(db) => db,
            Err(error) => return db_error(self.meta().id, error),
        };
        match db.add_reminder(title, due_at, recurrence, Some(&project)) {
            Ok(reminder) => ToolResult::ok(
                self.meta().id,
                format!("Reminder {} due {}.", reminder.title, reminder.due_at),
            ),
            Err(error) => db_error(self.meta().id, error),
        }
    }
}

pub struct UpsertJobTool;

#[async_trait]
impl ToolDefinition for UpsertJobTool {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: "planner_upsert_job".into(),
            description: "Creates or updates one job application in the tracker (company, role, status, follow-up date, notes). Omit id to create.".into(),
            parameters_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "company": { "type": "string" },
                    "role": { "type": "string" },
                    "portal": { "type": "string" },
                    "status": { "type": "string", "description": "applied, interview, offer, rejected, accepted, withdrawn" },
                    "applied_date": { "type": "string", "description": "YYYY-MM-DD" },
                    "follow_up_date": { "type": "string", "description": "YYYY-MM-DD" },
                    "resume_path": { "type": "string" },
                    "notes": { "type": "string" }
                },
                "required": ["company", "role"]
            }),
            action_kind: ActionKind::Modify,
            requires_internet: false,
        }
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext<'_>) -> ToolResult {
        let mut job: JobInput = match serde_json::from_value(args.clone()) {
            Ok(job) => job,
            Err(error) => return ToolResult::err(self.meta().id, format!("bad job fields: {error}")),
        };
        if job.project_path.is_none() {
            job.project_path = Some(ctx.project_root.to_string_lossy().to_string());
        }
        let db = match PlannerDb::open(ctx.personal_space) {
            Ok(db) => db,
            Err(error) => return db_error(self.meta().id, error),
        };
        match db.upsert_job(&job) {
            Ok(job) => ToolResult::ok(
                self.meta().id,
                format!("Saved {} at {} ({}).", job.role, job.company, job.status),
            ),
            Err(error) => db_error(self.meta().id, error),
        }
    }
}

/// Strict `YYYY-MM-DD`, so a model cannot smuggle a path through the date.
fn valid_date(date: &str) -> bool {
    let bytes = date.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
}

/// Which diary a dated page belongs to, and the root every path must stay in.
///
/// On an API backend the global personal diary is kept inside the project:
/// only the project's own `diary/` is used, because the personal diary does
/// not live inside the project and the user did not opt in to sending it out.
/// A project can opt in explicitly (`allow_personal_diary_over_api`).
fn diary_location(
    use_personal: bool,
    project_root: &Path,
    personal_space: &Path,
    date: &str,
) -> Result<(PathBuf, PathBuf), String> {
    if !valid_date(date) {
        return Err("date must be YYYY-MM-DD".to_string());
    }
    if use_personal {
        let root = personal_space.to_path_buf();
        let file = root.join("diary").join(format!("{date}.md"));
        Ok((root, file))
    } else {
        let root = project_root.to_path_buf();
        let file = root.join(crate::projects::layout::DIARY_DIR).join(format!("{date}.md"));
        Ok((root, file))
    }
}

/// The personal diary is used locally, or on an API backend only when the
/// project explicitly opted in.
fn use_personal_diary(ctx: &ToolContext<'_>) -> bool {
    let remote = ctx.endpoint.map(|endpoint| endpoint.remote).unwrap_or(false);
    !remote || ctx.allow_personal_diary_over_api
}

pub struct DiaryReadDateTool;

#[async_trait]
impl ToolDefinition for DiaryReadDateTool {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: "diary_read_date".into(),
            description: "Reads the diary page for one date (YYYY-MM-DD). On an API backend it reads only the project's own diary/, never the personal one.".into(),
            parameters_schema: json!({
                "type": "object",
                "properties": { "date": { "type": "string", "description": "YYYY-MM-DD" } },
                "required": ["date"]
            }),
            action_kind: ActionKind::Read,
            requires_internet: false,
        }
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext<'_>) -> ToolResult {
        let date = args["date"].as_str().unwrap_or("");
        let (root, file) = match diary_location(use_personal_diary(ctx), ctx.project_root, ctx.personal_space, date) {
            Ok(pair) => pair,
            Err(error) => return ToolResult::err(self.meta().id, error),
        };
        let path = match paths::ensure_within(&root, &file) {
            Ok(path) => path,
            Err(error) => return ToolResult::err(self.meta().id, error.to_string()),
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => ToolResult::ok(self.meta().id, text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                ToolResult::ok(self.meta().id, format!("No diary page for {date}."))
            }
            Err(error) => ToolResult::err(self.meta().id, error.to_string()),
        }
    }
}

pub struct DiaryAppendTool;

#[async_trait]
impl ToolDefinition for DiaryAppendTool {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: "diary_append".into(),
            description: "Appends text to the diary page for one date (YYYY-MM-DD). On an API backend it writes only the project's own diary/, never the personal one.".into(),
            parameters_schema: json!({
                "type": "object",
                "properties": {
                    "date": { "type": "string", "description": "YYYY-MM-DD" },
                    "content": { "type": "string", "description": "Text to append" }
                },
                "required": ["date", "content"]
            }),
            action_kind: ActionKind::Modify,
            requires_internet: false,
        }
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext<'_>) -> ToolResult {
        let date = args["date"].as_str().unwrap_or("");
        let content = args["content"].as_str().unwrap_or("");
        if content.trim().is_empty() {
            return ToolResult::err(self.meta().id, "content is empty");
        }
        let (root, file) = match diary_location(use_personal_diary(ctx), ctx.project_root, ctx.personal_space, date) {
            Ok(pair) => pair,
            Err(error) => return ToolResult::err(self.meta().id, error),
        };
        let path = match paths::ensure_within(&root, &file) {
            Ok(path) => path,
            Err(error) => return ToolResult::err(self.meta().id, error.to_string()),
        };
        if let Some(parent) = path.parent() {
            if let Err(error) = std::fs::create_dir_all(parent) {
                return ToolResult::err(self.meta().id, error.to_string());
            }
        }
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut handle| writeln!(handle, "{content}"));
        match written {
            Ok(()) => ToolResult::ok(self.meta().id, format!("Appended to {}.", path.display())),
            Err(error) => ToolResult::err(self.meta().id, error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_mode_never_reads_the_personal_diary() {
        let project = Path::new("/project");
        let personal = Path::new("/personal");

        // API mode without the opt-in: stay inside the project.
        let (root, file) = diary_location(false, project, personal, "2026-12-23").unwrap();
        assert_eq!(root, project);
        assert!(file.starts_with(project));

        // Local mode (or an opted-in API project): the personal diary.
        let (root, file) = diary_location(true, project, personal, "2026-12-23").unwrap();
        assert_eq!(root, personal);
        assert!(file.starts_with(personal));
    }

    #[test]
    fn a_bad_date_is_refused() {
        assert!(diary_location(true, Path::new("."), Path::new("."), "../secret").is_err());
        assert!(diary_location(true, Path::new("."), Path::new("."), "2026-13-99x").is_err());
    }
}
