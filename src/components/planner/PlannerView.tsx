import { useCallback, useEffect, useMemo, useState } from "react";
import {
  plannerAddReminder,
  plannerDeleteJob,
  plannerDeleteReminder,
  plannerDeleteRoutine,
  plannerListJobs,
  plannerListReminders,
  plannerListRoutines,
  plannerLogRoutine,
  plannerMarkReminderFired,
  plannerRoutineLogs,
  plannerTodaySummary,
  plannerUpsertJob,
  plannerUpsertRoutine,
} from "../../api/planner";
import type {
  JobApplication,
  Reminder,
  Routine,
  RoutineLog,
  TodaySummary,
} from "../../types/planner";

const JOB_STATUSES = ["applied", "interview", "offer", "rejected", "saved"];
const notifyBadge = () => window.dispatchEvent(new Event("planner:updated"));

// Local date, not UTC: in IST the UTC day is still yesterday until 05:30.
const todayKey = () => {
  const d = new Date();
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
};

export function PlannerView({ projectPath }: { projectPath?: string }) {
  const [summary, setSummary] = useState<TodaySummary | null>(null);
  const [routines, setRoutines] = useState<Routine[]>([]);
  const [logs, setLogs] = useState<RoutineLog[]>([]);
  const [reminders, setReminders] = useState<Reminder[]>([]);
  const [jobs, setJobs] = useState<JobApplication[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);

  const [routineTitle, setRoutineTitle] = useState("");
  const [remTitle, setRemTitle] = useState("");
  const [remDue, setRemDue] = useState("");
  const [remRecurrence, setRemRecurrence] = useState("");
  const [jobForm, setJobForm] = useState({
    company: "",
    role: "",
    portal: "",
    followUpDate: "",
    notes: "",
  });

  const refresh = useCallback(async () => {
    setError(null);
    try {
      const today = todayKey();
      const [s, r, l, m, j] = await Promise.all([
        plannerTodaySummary(),
        plannerListRoutines(),
        plannerRoutineLogs(today),
        plannerListReminders(),
        plannerListJobs(),
      ]);
      setSummary(s);
      setRoutines(r);
      setLogs(l);
      setReminders(m);
      setJobs(j);
      notifyBadge();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const logByRoutine = useMemo(
    () => new Map(logs.map((l) => [l.routineId, l])),
    [logs],
  );

  const { missed, upcoming, fired } = useMemo(() => {
    const now = Date.now();
    const sorted = [...reminders].sort((a, b) => a.dueAt.localeCompare(b.dueAt));
    return {
      missed: sorted.filter((r) => !r.fired && Date.parse(r.dueAt) < now),
      upcoming: sorted.filter((r) => !r.fired && Date.parse(r.dueAt) >= now),
      fired: sorted.filter((r) => r.fired),
    };
  }, [reminders]);

  const run = async (fn: () => Promise<unknown>) => {
    setError(null);
    try {
      await fn();
      await refresh();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const today = todayKey();
  const loggedTodayIds = new Set((summary?.routineLogs ?? logs).map((l) => l.routineId));
  const pendingCount = (summary?.routines ?? routines).filter(
    (r) => r.active && !loggedTodayIds.has(r.id),
  ).length;
  const followUpCount =
    summary?.followUps.length ??
    jobs.filter((j) => j.followUpDate !== null && j.followUpDate <= today).length;

  return (
    <div style={{ padding: 20, maxWidth: 1080, margin: "0 auto", display: "grid", gap: 20 }}>
      <section className="card" style={{ padding: 16 }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <div>
            <h2 style={{ margin: 0 }}>Morning Briefing</h2>
            <p style={{ margin: "4px 0 0", opacity: 0.75 }}>
              {summary?.date ?? today} · {pendingCount} pending routine{pendingCount === 1 ? "" : "s"} ·{" "}
              {missed.length} missed reminder{missed.length === 1 ? "" : "s"} ·{" "}
              {followUpCount} follow-up{followUpCount === 1 ? "" : "s"} due
            </p>
          </div>
          <button type="button" className="btn" onClick={() => void refresh()} disabled={loading}>
            Refresh
          </button>
        </div>
        {error && (
          <div className="badge badge--attention" style={{ marginTop: 10 }}>
            {error}
          </div>
        )}
      </section>

      <section className="card" style={{ padding: 16, display: "grid", gap: 10 }}>
        <h3 style={{ margin: 0 }}>
          Reminders{" "}
          {missed.length > 0 && <span className="badge badge--attention">{missed.length} missed</span>}
        </h3>
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (!remTitle.trim() || !remDue) return;
            void run(() =>
              plannerAddReminder({
                title: remTitle.trim(),
                dueAt: new Date(remDue).toISOString(),
                recurrence: remRecurrence || null,
              }).then(() => {
                setRemTitle("");
                setRemDue("");
                setRemRecurrence("");
              }),
            );
          }}
          style={{ display: "flex", gap: 8, flexWrap: "wrap" }}
        >
          <input
            className="text-input"
            placeholder="Reminder title…"
            value={remTitle}
            onChange={(e) => setRemTitle(e.target.value)}
            style={{ flex: 2, minWidth: 200 }}
          />
          <input
            type="datetime-local"
            className="text-input"
            value={remDue}
            onChange={(e) => setRemDue(e.target.value)}
          />
          <select
            className="text-input"
            value={remRecurrence}
            onChange={(e) => setRemRecurrence(e.target.value)}
          >
            <option value="">One-time</option>
            <option value="daily">Daily</option>
            <option value="weekly">Weekly</option>
          </select>
          <button type="submit" className="btn">Add</button>
        </form>

        {missed.length === 0 && upcoming.length === 0 && (
          <div style={{ opacity: 0.65 }}>No active reminders.</div>
        )}
        {[...missed.map((r) => ({ r, isMissed: true })), ...upcoming.map((r) => ({ r, isMissed: false }))].map(
          ({ r, isMissed }) => (
            <div
              key={r.id}
              style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}
            >
              <span>
                {isMissed && (
                  <span className="badge badge--attention" style={{ marginRight: 6 }}>
                    Missed
                  </span>
                )}
                <strong>{r.title}</strong>{" "}
                <span className="mono" style={{ opacity: 0.7 }}>
                  {new Date(r.dueAt).toLocaleString()}
                  {r.recurrence ? ` (${r.recurrence})` : ""}
                </span>
              </span>
              <span style={{ display: "flex", gap: 6 }}>
                <button
                  type="button"
                  className="btn"
                  onClick={() => void run(() => plannerMarkReminderFired(r.id))}
                >
                  Dismiss
                </button>
                <button
                  type="button"
                  className="icon-btn icon-btn--sm"
                  onClick={() => void run(() => plannerDeleteReminder(r.id))}
                >
                  ✕
                </button>
              </span>
            </div>
          ),
        )}
        {fired.length > 0 && (
          <details>
            <summary style={{ cursor: "pointer", opacity: 0.7 }}>
              Completed / dismissed ({fired.length})
            </summary>
            {fired.map((r) => (
              <div
                key={r.id}
                style={{ display: "flex", justifyContent: "space-between", opacity: 0.65, paddingTop: 4 }}
              >
                <span>
                  {r.title} — {new Date(r.dueAt).toLocaleString()}
                </span>
                <button
                  type="button"
                  className="icon-btn icon-btn--sm"
                  onClick={() => void run(() => plannerDeleteReminder(r.id))}
                >
                  ✕
                </button>
              </div>
            ))}
          </details>
        )}
      </section>

      <section className="card" style={{ padding: 16, display: "grid", gap: 10 }}>
        <h3 style={{ margin: 0 }}>Daily Routines</h3>
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (!routineTitle.trim()) return;
            void run(() =>
              plannerUpsertRoutine({
                title: routineTitle.trim(),
                scheduleRule: "daily",
                active: true,
              }).then(() => setRoutineTitle("")),
            );
          }}
          style={{ display: "flex", gap: 8 }}
        >
          <input
            className="text-input"
            placeholder="New daily routine…"
            value={routineTitle}
            onChange={(e) => setRoutineTitle(e.target.value)}
            style={{ flex: 1 }}
          />
          <button type="submit" className="btn">Add</button>
        </form>

        {routines.map((r) => {
          const log = logByRoutine.get(r.id);
          return (
            <div
              key={r.id}
              style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}
            >
              <span style={{ opacity: r.active ? 1 : 0.55 }}>
                {r.title} {log && <span className="badge badge--general">{log.status}</span>}
              </span>
              <span style={{ display: "flex", gap: 6 }}>
                <button
                  type="button"
                  className="btn"
                  onClick={() => void run(() => plannerLogRoutine({ routineId: r.id, status: "done" }))}
                >
                  Done
                </button>
                <button
                  type="button"
                  className="btn"
                  onClick={() => void run(() => plannerLogRoutine({ routineId: r.id, status: "skipped" }))}
                >
                  Skip
                </button>
                <button
                  type="button"
                  className="icon-btn icon-btn--sm"
                  onClick={() => void run(() => plannerDeleteRoutine(r.id))}
                >
                  ✕
                </button>
              </span>
            </div>
          );
        })}
      </section>

      <section className="card" style={{ padding: 16, display: "grid", gap: 10 }}>
        <h3 style={{ margin: 0 }}>Job Applications</h3>
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (!jobForm.company.trim() || !jobForm.role.trim()) return;
            void run(() =>
              plannerUpsertJob({
                company: jobForm.company.trim(),
                role: jobForm.role.trim(),
                portal: jobForm.portal.trim(),
                status: "applied",
                appliedDate: todayKey(),
                followUpDate: jobForm.followUpDate || null,
                notes: jobForm.notes.trim(),
                projectPath: projectPath ?? null,
              }).then(() =>
                setJobForm({ company: "", role: "", portal: "", followUpDate: "", notes: "" }),
              ),
            );
          }}
          style={{ display: "flex", gap: 8, flexWrap: "wrap" }}
        >
          <input
            className="text-input"
            placeholder="Company"
            value={jobForm.company}
            onChange={(e) => setJobForm({ ...jobForm, company: e.target.value })}
          />
          <input
            className="text-input"
            placeholder="Role"
            value={jobForm.role}
            onChange={(e) => setJobForm({ ...jobForm, role: e.target.value })}
          />
          <input
            className="text-input"
            placeholder="Portal"
            value={jobForm.portal}
            onChange={(e) => setJobForm({ ...jobForm, portal: e.target.value })}
          />
          <input
            type="date"
            className="text-input"
            value={jobForm.followUpDate}
            onChange={(e) => setJobForm({ ...jobForm, followUpDate: e.target.value })}
            title="Follow-up date"
          />
          <input
            className="text-input"
            placeholder="Notes"
            value={jobForm.notes}
            onChange={(e) => setJobForm({ ...jobForm, notes: e.target.value })}
            style={{ flex: 1, minWidth: 160 }}
          />
          <button type="submit" className="btn">Add</button>
        </form>

        <div style={{ overflowX: "auto" }}>
          <table style={{ width: "100%", borderCollapse: "collapse" }}>
            <thead>
              <tr style={{ textAlign: "left", opacity: 0.75 }}>
                <th>Company</th>
                <th>Role</th>
                <th>Portal</th>
                <th>Status</th>
                <th>Applied</th>
                <th>Follow-up</th>
                <th>Notes</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {jobs.map((j) => (
                <tr key={j.id} style={{ borderTop: "1px solid var(--border, #333)" }}>
                  <td>{j.company}</td>
                  <td>{j.role}</td>
                  <td>{j.portal}</td>
                  <td>
                    <select
                      className="text-input"
                      value={j.status}
                      onChange={(e) =>
                        void run(() => plannerUpsertJob({ ...j, status: e.target.value }))
                      }
                    >
                      {JOB_STATUSES.map((s) => (
                        <option key={s} value={s}>{s}</option>
                      ))}
                    </select>
                  </td>
                  <td className="mono">{j.appliedDate ?? "—"}</td>
                  <td className="mono">{j.followUpDate ?? "—"}</td>
                  <td>{j.notes}</td>
                  <td>
                    <button
                      type="button"
                      className="icon-btn icon-btn--sm"
                      onClick={() => void run(() => plannerDeleteJob(j.id))}
                    >
                      ✕
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>
    </div>
  );
}
