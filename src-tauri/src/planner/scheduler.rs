//! The 60-second reminder ticker.
//!
//! Runs on its own thread for as long as the app lives in the tray, not just
//! while a window is visible. A first pass at startup reports what was missed
//! while the app was closed. Reminders are desktop-only by design.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;

use crate::planner::PlannerDb;
use crate::util::time;

static STOP: AtomicBool = AtomicBool::new(false);

pub fn start(app: &AppHandle) {
    let handle = app.clone();
    let _ = std::thread::Builder::new()
        .name("LocalAIse-reminders".into())
        .spawn(move || {
            // Report overdue items immediately on launch, then every minute.
            check_once(&handle, true);
            loop {
                std::thread::sleep(Duration::from_secs(60));
                if STOP.load(Ordering::SeqCst) {
                    break;
                }
                check_once(&handle, false);
            }
        });
}

pub fn stop() {
    STOP.store(true, Ordering::SeqCst);
}

fn check_once(app: &AppHandle, startup: bool) {
    let Some(state) = app.try_state::<crate::AppState>() else {
        return;
    };
    let Ok(space) = state.personal_space() else {
        return;
    };
    let Ok(db) = PlannerDb::open(&space) else {
        return;
    };
    let Ok(due) = db.due_reminders(&time::now_iso(), &time::today_key()) else {
        return;
    };

    for reminder in due {
        let body = if startup {
            format!("Missed while the app was closed: {}", reminder.title)
        } else {
            reminder.title.clone()
        };
        notify(app, "LocalAIse reminder", &body);

        match reminder
            .recurrence
            .as_deref()
            .and_then(|rule| next_due(&reminder.due_at, rule))
        {
            Some(next) => {
                let _ = db.reschedule_reminder(&reminder.id, &next);
            }
            None => {
                let _ = db.mark_reminder_fired(&reminder.id);
            }
        }
    }
}

fn notify(app: &AppHandle, title: &str, body: &str) {
    if let Err(error) = app
        .notification()
        .builder()
        .title(title)
        .body(body)
        .show()
    {
        log::warn!("[reminders] could not show a notification: {error}");
    }
}

/// The next occurrence of a recurring reminder, always in the future.
pub fn next_due(due_at: &str, rule: &str) -> Option<String> {
    let days = match rule.trim().to_ascii_lowercase().as_str() {
        "daily" => 1,
        "weekly" => 7,
        "monthly" => 30,
        _ => return None,
    };
    let mut next = chrono::DateTime::parse_from_rfc3339(due_at).ok()?.with_timezone(&chrono::Utc);
    let now = chrono::Utc::now();
    while next <= now {
        next += chrono::Duration::days(days);
    }
    Some(next.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recurring_reminder_moves_into_the_future() {
        let next = next_due("2020-01-01T08:00:00Z", "daily").unwrap();
        let parsed = chrono::DateTime::parse_from_rfc3339(&next).unwrap();
        assert!(parsed.with_timezone(&chrono::Utc) > chrono::Utc::now());
        assert!(next.ends_with('Z'));
    }

    #[test]
    fn one_off_and_unknown_rules_do_not_reschedule() {
        assert!(next_due("2020-01-01T08:00:00Z", "once").is_none());
        assert!(next_due("not a date", "daily").is_none());
    }
}
