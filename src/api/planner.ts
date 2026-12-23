/** Planner API. Mirrors the 13 commands in `commands/planner.rs`.
 *
 * The browser fallback keeps `npm run dev` usable; it is dev scaffolding, not
 * a product feature. */

import { delay, invoke, isTauri } from "./index";
import type {
  JobApplication,
  JobInput,
  Reminder,
  Routine,
  RoutineLog,
  TodaySummary,
} from "../types/planner";

// Local date, not UTC: in IST the UTC day is still yesterday until 05:30.
const todayKey = () => {
  const d = new Date();
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
};

let mockRoutines: Routine[] = [
  { id: "r1", title: "Check priority emails", scheduleRule: "daily", active: true, createdAt: todayKey() },
];
let mockLogs: RoutineLog[] = [];
let mockReminders: Reminder[] = [
  {
    id: "m1",
    title: "Send updated resume",
    dueAt: new Date(Date.now() - 3_600_000).toISOString(),
    recurrence: null,
    fired: false,
    projectPath: null,
  },
];
let mockJobs: JobApplication[] = [];

export async function plannerTodaySummary(): Promise<TodaySummary> {
  if (isTauri) return invoke<TodaySummary>("planner_today_summary");
  await delay(60);
  const now = new Date().toISOString();
  return {
    date: todayKey(),
    routines: mockRoutines.filter((r) => r.active),
    routineLogs: mockLogs.filter((l) => l.date === todayKey()),
    dueReminders: mockReminders.filter((r) => !r.fired && r.dueAt <= now),
    followUps: mockJobs.filter((j) => j.followUpDate && j.followUpDate <= todayKey()),
  };
}

export async function plannerListRoutines(): Promise<Routine[]> {
  if (isTauri) return invoke<Routine[]>("planner_list_routines");
  await delay(40);
  return [...mockRoutines];
}

export async function plannerUpsertRoutine(input: {
  id?: string | null;
  title: string;
  scheduleRule?: string;
  active?: boolean;
}): Promise<Routine> {
  if (isTauri) {
    return invoke<Routine>("planner_upsert_routine", {
      id: input.id ?? null,
      title: input.title,
      scheduleRule: input.scheduleRule ?? null,
      active: input.active ?? null,
    });
  }
  await delay(40);
  const item: Routine = {
    id: input.id ?? `r-${Date.now()}`,
    title: input.title,
    scheduleRule: input.scheduleRule ?? "daily",
    active: input.active ?? true,
    createdAt: todayKey(),
  };
  mockRoutines = [...mockRoutines.filter((r) => r.id !== item.id), item];
  return item;
}

export async function plannerLogRoutine(input: {
  routineId: string;
  date?: string;
  status?: string;
  note?: string;
}): Promise<void> {
  if (isTauri) {
    return invoke<void>("planner_log_routine", {
      routineId: input.routineId,
      date: input.date ?? null,
      status: input.status ?? null,
      note: input.note ?? null,
    });
  }
  const date = input.date ?? todayKey();
  mockLogs = [
    ...mockLogs.filter((l) => !(l.routineId === input.routineId && l.date === date)),
    { routineId: input.routineId, date, status: input.status ?? "done", note: input.note ?? "" },
  ];
}

export async function plannerDeleteRoutine(id: string): Promise<void> {
  if (isTauri) return invoke<void>("planner_delete_routine", { id });
  mockRoutines = mockRoutines.filter((r) => r.id !== id);
}

export async function plannerListReminders(): Promise<Reminder[]> {
  if (isTauri) return invoke<Reminder[]>("planner_list_reminders");
  await delay(40);
  return [...mockReminders];
}

export async function plannerAddReminder(input: {
  title: string;
  dueAt: string;
  recurrence?: string | null;
}): Promise<Reminder> {
  if (isTauri) {
    return invoke<Reminder>("planner_add_reminder", {
      title: input.title,
      dueAt: input.dueAt,
      recurrence: input.recurrence ?? null,
    });
  }
  const item: Reminder = {
    id: `m-${Date.now()}`,
    title: input.title,
    dueAt: input.dueAt,
    recurrence: input.recurrence ?? null,
    fired: false,
    projectPath: null,
  };
  mockReminders = [...mockReminders, item];
  return item;
}

export async function plannerMarkReminderFired(id: string): Promise<void> {
  if (isTauri) return invoke<void>("planner_mark_reminder_fired", { id });
  mockReminders = mockReminders.map((r) => (r.id === id ? { ...r, fired: true } : r));
}

export async function plannerDeleteReminder(id: string): Promise<void> {
  if (isTauri) return invoke<void>("planner_delete_reminder", { id });
  mockReminders = mockReminders.filter((r) => r.id !== id);
}

export async function plannerListJobs(): Promise<JobApplication[]> {
  if (isTauri) return invoke<JobApplication[]>("planner_list_jobs");
  await delay(40);
  return [...mockJobs];
}

export async function plannerUpsertJob(job: JobInput): Promise<JobApplication> {
  if (isTauri) return invoke<JobApplication>("planner_upsert_job", { job });
  await delay(40);
  const item: JobApplication = {
    id: job.id ?? `j-${Date.now()}`,
    company: job.company,
    role: job.role,
    portal: job.portal ?? "",
    status: job.status ?? "applied",
    appliedDate: job.appliedDate ?? todayKey(),
    followUpDate: job.followUpDate ?? null,
    resumePath: job.resumePath ?? null,
    notes: job.notes ?? "",
    projectPath: job.projectPath ?? null,
  };
  mockJobs = [...mockJobs.filter((j) => j.id !== item.id), item];
  return item;
}

export async function plannerDeleteJob(id: string): Promise<void> {
  if (isTauri) return invoke<void>("planner_delete_job", { id });
  mockJobs = mockJobs.filter((j) => j.id !== id);
}

export async function plannerRoutineLogs(date: string): Promise<RoutineLog[]> {
  if (isTauri) return invoke<RoutineLog[]>("planner_routine_logs", { date });
  await delay(40);
  return mockLogs.filter((l) => l.date === date);
}
