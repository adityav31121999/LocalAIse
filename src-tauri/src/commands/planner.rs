//! Planner commands for the UI: routines, reminders, job applications and the
//! morning briefing. Each command opens the planner in the personal space.

use tauri::State;

use crate::error::AppResult;
use crate::planner::{
    JobApplication, JobInput, PlannerDb, Reminder, Routine, RoutineLog, TodaySummary,
};
use crate::util::time;
use crate::AppState;

fn db(state: &AppState) -> AppResult<PlannerDb> {
    PlannerDb::open(&state.personal_space()?)
}

#[tauri::command]
pub fn planner_today_summary(state: State<'_, AppState>) -> AppResult<TodaySummary> {
    db(&state)?.today_summary(&time::today_key(), &time::now_iso())
}

#[tauri::command]
pub fn planner_list_routines(state: State<'_, AppState>) -> AppResult<Vec<Routine>> {
    db(&state)?.list_routines()
}

#[tauri::command]
pub fn planner_upsert_routine(
    state: State<'_, AppState>,
    id: Option<String>,
    title: String,
    schedule_rule: Option<String>,
    active: Option<bool>,
) -> AppResult<Routine> {
    db(&state)?.upsert_routine(
        id.as_deref(),
        &title,
        schedule_rule.as_deref().unwrap_or("daily"),
        active.unwrap_or(true),
    )
}

#[tauri::command]
pub fn planner_log_routine(
    state: State<'_, AppState>,
    routine_id: String,
    date: Option<String>,
    status: Option<String>,
    note: Option<String>,
) -> AppResult<()> {
    let date = date.filter(|d| !d.trim().is_empty()).unwrap_or_else(time::today_key);
    db(&state)?.log_routine(
        &routine_id,
        &date,
        status.as_deref().unwrap_or("done"),
        note.as_deref().unwrap_or(""),
    )
}

#[tauri::command]
pub fn planner_delete_routine(state: State<'_, AppState>, id: String) -> AppResult<()> {
    db(&state)?.delete_routine(&id)
}

#[tauri::command]
pub fn planner_list_reminders(state: State<'_, AppState>) -> AppResult<Vec<Reminder>> {
    db(&state)?.list_reminders()
}

#[tauri::command]
pub fn planner_add_reminder(
    state: State<'_, AppState>,
    title: String,
    due_at: String,
    recurrence: Option<String>,
) -> AppResult<Reminder> {
    db(&state)?.add_reminder(&title, &due_at, recurrence.as_deref(), None)
}

#[tauri::command]
pub fn planner_mark_reminder_fired(state: State<'_, AppState>, id: String) -> AppResult<()> {
    db(&state)?.mark_reminder_fired(&id)
}

#[tauri::command]
pub fn planner_delete_reminder(state: State<'_, AppState>, id: String) -> AppResult<()> {
    db(&state)?.delete_reminder(&id)
}

#[tauri::command]
pub fn planner_list_jobs(state: State<'_, AppState>) -> AppResult<Vec<JobApplication>> {
    db(&state)?.list_jobs()
}

#[tauri::command]
pub fn planner_upsert_job(
    state: State<'_, AppState>,
    job: JobInput,
) -> AppResult<JobApplication> {
    db(&state)?.upsert_job(&job)
}

#[tauri::command]
pub fn planner_delete_job(state: State<'_, AppState>, id: String) -> AppResult<()> {
    db(&state)?.delete_job(&id)
}

/// Routine logs for one date, for the planner view's day column.
#[tauri::command]
pub fn planner_routine_logs(
    state: State<'_, AppState>,
    date: String,
) -> AppResult<Vec<RoutineLog>> {
    db(&state)?.routine_logs(&date)
}
