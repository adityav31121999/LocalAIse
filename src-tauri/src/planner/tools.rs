//! Built-in agent tools for the planner.
//!
//! Each call opens the planner for the turn's personal space, does one small
//! transaction and closes it again. No connection is held across turns.

use async_trait::async_trait;
use serde_json::{json, Value};

use super::{JobInput, PlannerDb};
use crate::harness::tool::{ToolContext, ToolDefinition, ToolMeta};
use crate::sandbox::confirm::ActionKind;
use crate::tools::ToolResult;
use crate::util::time;

pub const TOOL_IDS: [&str; 4] = [
    "planner_today_summary",
    "planner_log_routine",
    "planner_add_reminder",
    "planner_upsert_job",
];

fn db_error(tool: &'static str, error: impl std::fmt::Display) -> ToolResult {
    ToolResult::err(tool, format!("planner: {error}"))
}

pub struct TodaySummaryTool;

#[async_trait]
impl ToolDefinition for TodaySummaryTool {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: "planner_today_summary",
            description: "Returns today's active routines, their logged status, due reminders and job follow-ups. Use it for a morning briefing or any question about the day's plan.",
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
            id: "planner_log_routine",
            description: "Records how one routine went today (or on a given date): done, skipped or partial, with an optional note.",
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
            id: "planner_add_reminder",
            description: "Adds a reminder with a due time (ISO-8601, e.g. 2026-12-22T18:00:00Z). The desktop app notifies when it is due.",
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
            id: "planner_upsert_job",
            description: "Creates or updates one job application in the tracker (company, role, status, follow-up date, notes). Omit id to create.",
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
