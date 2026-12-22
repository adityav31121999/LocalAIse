//! The AI employee's planner: routines, reminders and job applications.
//!
//! Everything lives in one SQLite file inside the user's personal space
//! (`planner.db`, beside `calendar.ics`), so it survives a reinstall and can
//! be backed up like any other file the user owns. The connection uses the
//! rollback journal on purpose: WAL files corrupt easily when the folder sits
//! in OneDrive or Google Drive.

pub mod scheduler;
pub mod tools;

use std::path::Path;
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::error::AppResult;
use crate::util::{hash, time};

pub const PLANNER_FILE: &str = "planner.db";

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS routines (
    id            TEXT PRIMARY KEY,
    title         TEXT NOT NULL,
    schedule_rule TEXT NOT NULL DEFAULT 'daily',
    active        INTEGER NOT NULL DEFAULT 1,
    created_at    TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS routine_logs (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    routine_id TEXT NOT NULL,
    date       TEXT NOT NULL,
    status     TEXT NOT NULL,
    note       TEXT NOT NULL DEFAULT '',
    UNIQUE (routine_id, date)
);
CREATE TABLE IF NOT EXISTS reminders (
    id           TEXT PRIMARY KEY,
    title        TEXT NOT NULL,
    due_at       TEXT NOT NULL,
    recurrence   TEXT,
    fired        INTEGER NOT NULL DEFAULT 0,
    project_path TEXT
);
CREATE INDEX IF NOT EXISTS idx_reminders_due ON reminders (fired, due_at);
CREATE TABLE IF NOT EXISTS job_applications (
    id             TEXT PRIMARY KEY,
    company        TEXT NOT NULL,
    role           TEXT NOT NULL,
    portal         TEXT NOT NULL DEFAULT '',
    status         TEXT NOT NULL DEFAULT 'applied',
    applied_date   TEXT,
    follow_up_date TEXT,
    resume_path    TEXT,
    notes          TEXT NOT NULL DEFAULT '',
    project_path   TEXT
);
"#;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Routine {
    pub id: String,
    pub title: String,
    pub schedule_rule: String,
    pub active: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutineLog {
    pub routine_id: String,
    pub date: String,
    pub status: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reminder {
    pub id: String,
    pub title: String,
    pub due_at: String,
    pub recurrence: Option<String>,
    pub fired: bool,
    pub project_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobApplication {
    pub id: String,
    pub company: String,
    pub role: String,
    pub portal: String,
    pub status: String,
    pub applied_date: Option<String>,
    pub follow_up_date: Option<String>,
    pub resume_path: Option<String>,
    pub notes: String,
    pub project_path: Option<String>,
}

/// The fields a caller may set on a job application. `id` empty means create.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct JobInput {
    pub id: Option<String>,
    pub company: String,
    pub role: String,
    pub portal: String,
    pub status: String,
    pub applied_date: Option<String>,
    pub follow_up_date: Option<String>,
    pub resume_path: Option<String>,
    pub notes: String,
    pub project_path: Option<String>,
}

/// The morning-briefing payload: what is planned, what is due, what to chase.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodaySummary {
    pub date: String,
    pub routines: Vec<Routine>,
    pub routine_logs: Vec<RoutineLog>,
    pub due_reminders: Vec<Reminder>,
    pub follow_ups: Vec<JobApplication>,
}

pub struct PlannerDb {
    conn: Connection,
}

impl PlannerDb {
    /// Opens (and creates if needed) the planner inside `personal_space`.
    pub fn open(personal_space: &Path) -> AppResult<Self> {
        std::fs::create_dir_all(personal_space)?;
        let conn = Connection::open(personal_space.join(PLANNER_FILE))?;
        conn.busy_timeout(Duration::from_secs(5))?;
        // Rollback journal, not WAL: a cloud-synced personal folder would
        // otherwise leave -wal/-shm files that corrupt on sync.
        conn.execute_batch(
            "PRAGMA journal_mode=DELETE;
             PRAGMA synchronous=NORMAL;
             PRAGMA foreign_keys=ON;",
        )?;
        let db = Self { conn };
        db.conn.execute_batch(SCHEMA)?;
        Ok(db)
    }

    // ---- routines -----------------------------------------------------

    pub fn list_routines(&self) -> AppResult<Vec<Routine>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, schedule_rule, active, created_at FROM routines ORDER BY created_at",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(Routine {
                id: row.get(0)?,
                title: row.get(1)?,
                schedule_rule: row.get(2)?,
                active: row.get(3)?,
                created_at: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Creates a routine, or updates the one with the same id.
    pub fn upsert_routine(
        &self,
        id: Option<&str>,
        title: &str,
        schedule_rule: &str,
        active: bool,
    ) -> AppResult<Routine> {
        let title = title.trim();
        if title.is_empty() {
            return Err(crate::error::AppError::msg("a routine needs a title"));
        }
        let id = id
            .filter(|id| !id.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| hash::unique_id("rt"));
        let schedule_rule = schedule_rule.trim();
        let schedule_rule = if schedule_rule.is_empty() { "daily" } else { schedule_rule };
        let created_at = time::now_iso();
        self.conn.execute(
            "INSERT INTO routines (id, title, schedule_rule, active, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
                title = excluded.title,
                schedule_rule = excluded.schedule_rule,
                active = excluded.active",
            params![&id, title, schedule_rule, active, &created_at],
        )?;
        Ok(Routine {
            id,
            title: title.to_string(),
            schedule_rule: schedule_rule.to_string(),
            active,
            created_at,
        })
    }

    pub fn delete_routine(&self, id: &str) -> AppResult<()> {
        self.conn.execute("DELETE FROM routine_logs WHERE routine_id = ?1", params![id])?;
        self.conn.execute("DELETE FROM routines WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Records (or replaces) today's status for one routine.
    pub fn log_routine(&self, routine_id: &str, date: &str, status: &str, note: &str) -> AppResult<()> {
        let exists: Option<String> = self
            .conn
            .query_row("SELECT id FROM routines WHERE id = ?1", params![routine_id], |row| row.get(0))
            .optional()?;
        if exists.is_none() {
            return Err(crate::error::AppError::msg(format!(
                "no routine with id {routine_id}"
            )));
        }
        self.conn.execute(
            "INSERT INTO routine_logs (routine_id, date, status, note)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(routine_id, date) DO UPDATE SET
                status = excluded.status,
                note = excluded.note",
            params![routine_id, date, status, note],
        )?;
        Ok(())
    }

    pub fn routine_logs(&self, date: &str) -> AppResult<Vec<RoutineLog>> {
        let mut stmt = self.conn.prepare(
            "SELECT routine_id, date, status, note FROM routine_logs WHERE date = ?1 ORDER BY routine_id",
        )?;
        let rows = stmt.query_map(params![date], |row| {
            Ok(RoutineLog {
                routine_id: row.get(0)?,
                date: row.get(1)?,
                status: row.get(2)?,
                note: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // ---- reminders ----------------------------------------------------

    pub fn list_reminders(&self) -> AppResult<Vec<Reminder>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, due_at, recurrence, fired, project_path FROM reminders ORDER BY due_at",
        )?;
        let rows = stmt.query_map([], map_reminder)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn add_reminder(
        &self,
        title: &str,
        due_at: &str,
        recurrence: Option<&str>,
        project_path: Option<&str>,
    ) -> AppResult<Reminder> {
        let title = title.trim();
        let due_at = due_at.trim();
        if title.is_empty() || due_at.is_empty() {
            return Err(crate::error::AppError::msg(
                "a reminder needs a title and a due time",
            ));
        }
        let reminder = Reminder {
            id: hash::unique_id("rem"),
            title: title.to_string(),
            due_at: due_at.to_string(),
            recurrence: recurrence.map(str::to_string),
            fired: false,
            project_path: project_path.map(str::to_string),
        };
        self.conn.execute(
            "INSERT INTO reminders (id, title, due_at, recurrence, fired, project_path)
             VALUES (?1, ?2, ?3, ?4, 0, ?5)",
            params![
                &reminder.id,
                &reminder.title,
                &reminder.due_at,
                &reminder.recurrence,
                &reminder.project_path
            ],
        )?;
        Ok(reminder)
    }

    /// Unfired reminders that are due by `now`, or dated today.
    pub fn due_reminders(&self, now: &str, today: &str) -> AppResult<Vec<Reminder>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, due_at, recurrence, fired, project_path
             FROM reminders
             WHERE fired = 0 AND (due_at <= ?1 OR substr(due_at, 1, 10) = ?2)
             ORDER BY due_at",
        )?;
        let rows = stmt.query_map(params![now, today], map_reminder)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn mark_reminder_fired(&self, id: &str) -> AppResult<()> {
        self.conn.execute("UPDATE reminders SET fired = 1 WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Moves a recurring reminder to its next occurrence and keeps it unfired.
    pub fn reschedule_reminder(&self, id: &str, due_at: &str) -> AppResult<()> {
        self.conn.execute(
            "UPDATE reminders SET due_at = ?2, fired = 0 WHERE id = ?1",
            params![id, due_at],
        )?;
        Ok(())
    }

    pub fn delete_reminder(&self, id: &str) -> AppResult<()> {
        self.conn.execute("DELETE FROM reminders WHERE id = ?1", params![id])?;
        Ok(())
    }

    // ---- job applications --------------------------------------------

    pub fn list_jobs(&self) -> AppResult<Vec<JobApplication>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, company, role, portal, status, applied_date, follow_up_date,
                    resume_path, notes, project_path
             FROM job_applications ORDER BY COALESCE(follow_up_date, applied_date, '') DESC",
        )?;
        let rows = stmt.query_map([], map_job)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Creates or updates one application. Company and role are required.
    pub fn upsert_job(&self, job: &JobInput) -> AppResult<JobApplication> {
        let company = job.company.trim();
        let role = job.role.trim();
        if company.is_empty() || role.is_empty() {
            return Err(crate::error::AppError::msg(
                "a job application needs a company and a role",
            ));
        }
        let id = job
            .id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| hash::unique_id("job"));
        let status = if job.status.trim().is_empty() { "applied" } else { job.status.trim() };
        self.conn.execute(
            "INSERT INTO job_applications
                (id, company, role, portal, status, applied_date, follow_up_date,
                 resume_path, notes, project_path)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                company = excluded.company,
                role = excluded.role,
                portal = excluded.portal,
                status = excluded.status,
                applied_date = excluded.applied_date,
                follow_up_date = excluded.follow_up_date,
                resume_path = excluded.resume_path,
                notes = excluded.notes,
                project_path = excluded.project_path",
            params![
                &id,
                company,
                role,
                &job.portal,
                status,
                job.applied_date.as_deref(),
                job.follow_up_date.as_deref(),
                job.resume_path.as_deref(),
                &job.notes,
                job.project_path.as_deref()
            ],
        )?;
        Ok(JobApplication {
            id,
            company: company.to_string(),
            role: role.to_string(),
            portal: job.portal.clone(),
            status: status.to_string(),
            applied_date: job.applied_date.clone(),
            follow_up_date: job.follow_up_date.clone(),
            resume_path: job.resume_path.clone(),
            notes: job.notes.clone(),
            project_path: job.project_path.clone(),
        })
    }

    pub fn delete_job(&self, id: &str) -> AppResult<()> {
        self.conn.execute("DELETE FROM job_applications WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Everything the morning briefing shows for one day.
    pub fn today_summary(&self, today: &str, now: &str) -> AppResult<TodaySummary> {
        let routines = self
            .list_routines()?
            .into_iter()
            .filter(|routine| routine.active)
            .collect();
        let follow_ups = self
            .list_jobs()?
            .into_iter()
            .filter(|job| {
                job.follow_up_date
                    .as_deref()
                    .is_some_and(|date| date <= today)
                    && !matches!(job.status.as_str(), "rejected" | "accepted" | "withdrawn")
            })
            .collect();
        Ok(TodaySummary {
            date: today.to_string(),
            routines,
            routine_logs: self.routine_logs(today)?,
            due_reminders: self.due_reminders(now, today)?,
            follow_ups,
        })
    }
}

fn map_reminder(row: &rusqlite::Row<'_>) -> rusqlite::Result<Reminder> {
    Ok(Reminder {
        id: row.get(0)?,
        title: row.get(1)?,
        due_at: row.get(2)?,
        recurrence: row.get(3)?,
        fired: row.get(4)?,
        project_path: row.get(5)?,
    })
}

fn map_job(row: &rusqlite::Row<'_>) -> rusqlite::Result<JobApplication> {
    Ok(JobApplication {
        id: row.get(0)?,
        company: row.get(1)?,
        role: row.get(2)?,
        portal: row.get(3)?,
        status: row.get(4)?,
        applied_date: row.get(5)?,
        follow_up_date: row.get(6)?,
        resume_path: row.get(7)?,
        notes: row.get(8)?,
        project_path: row.get(9)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_space(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "LocalAIse-planner-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn routines_log_once_per_day_and_summarize() {
        let space = temp_space("routines");
        let db = PlannerDb::open(&space).unwrap();
        let routine = db.upsert_routine(None, "Morning walk", "daily", true).unwrap();

        db.log_routine(&routine.id, "2026-12-22", "done", "20 min").unwrap();
        db.log_routine(&routine.id, "2026-12-22", "skipped", "rain").unwrap();

        let logs = db.routine_logs("2026-12-22").unwrap();
        assert_eq!(logs.len(), 1, "one row per routine per day");
        assert_eq!(logs[0].status, "skipped");

        let summary = db.today_summary("2026-12-22", "2026-12-22T09:00:00Z").unwrap();
        assert_eq!(summary.routines.len(), 1);
        assert_eq!(summary.routine_logs.len(), 1);

        let _ = std::fs::remove_dir_all(&space);
    }

    #[test]
    fn reminders_are_due_today_or_past_and_can_be_fired() {
        let space = temp_space("reminders");
        let db = PlannerDb::open(&space).unwrap();
        let past = db.add_reminder("Call bank", "2026-12-21T10:00:00Z", None, None).unwrap();
        let today = db.add_reminder("Standup", "2026-12-22T18:00:00Z", Some("daily"), None).unwrap();
        let future = db.add_reminder("Later", "2026-12-30T10:00:00Z", None, None).unwrap();

        let due = db.due_reminders("2026-12-22T09:00:00Z", "2026-12-22").unwrap();
        let ids: Vec<&str> = due.iter().map(|r| r.id.as_str()).collect();
        assert!(ids.contains(&past.id.as_str()));
        assert!(ids.contains(&today.id.as_str()));
        assert!(!ids.contains(&future.id.as_str()));

        db.mark_reminder_fired(&today.id).unwrap();
        let due = db.due_reminders("2026-12-22T09:00:00Z", "2026-12-22").unwrap();
        assert!(!due.iter().any(|r| r.id == today.id));

        let _ = std::fs::remove_dir_all(&space);
    }

    #[test]
    fn jobs_upsert_and_follow_ups_only_list_open_ones() {
        let space = temp_space("jobs");
        let db = PlannerDb::open(&space).unwrap();
        let job = db
            .upsert_job(&JobInput {
                company: "Acme".into(),
                role: "Analyst".into(),
                follow_up_date: Some("2026-12-22".into()),
                ..Default::default()
            })
            .unwrap();
        db.upsert_job(&JobInput {
            id: Some(job.id.clone()),
            company: "Acme".into(),
            role: "Senior Analyst".into(),
            status: "interview".into(),
            follow_up_date: Some("2026-12-22".into()),
            ..Default::default()
        })
        .unwrap();

        let jobs = db.list_jobs().unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].role, "Senior Analyst");

        let summary = db.today_summary("2026-12-22", "2026-12-22T09:00:00Z").unwrap();
        assert_eq!(summary.follow_ups.len(), 1);

        db.upsert_job(&JobInput {
            id: Some(job.id.clone()),
            company: "Acme".into(),
            role: "Senior Analyst".into(),
            status: "rejected".into(),
            follow_up_date: Some("2026-12-22".into()),
            ..Default::default()
        })
        .unwrap();
        let summary = db.today_summary("2026-12-22", "2026-12-22T09:00:00Z").unwrap();
        assert!(summary.follow_ups.is_empty(), "closed applications are not chased");

        let _ = std::fs::remove_dir_all(&space);
    }
}
