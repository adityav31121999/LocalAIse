/** Planner shapes. Mirrors `src-tauri/src/planner/mod.rs` (serde camelCase). */

export interface Routine {
  id: string;
  title: string;
  scheduleRule: string;
  active: boolean;
  createdAt: string;
}

export interface RoutineLog {
  routineId: string;
  date: string;
  status: string;
  note: string;
}

export interface Reminder {
  id: string;
  title: string;
  dueAt: string;
  recurrence: string | null;
  fired: boolean;
  projectPath: string | null;
}

export interface JobApplication {
  id: string;
  company: string;
  role: string;
  portal: string;
  status: string;
  appliedDate: string | null;
  followUpDate: string | null;
  resumePath: string | null;
  notes: string;
  projectPath: string | null;
}

/** Fields the upsert command accepts; only company and role are required. */
export interface JobInput {
  id?: string | null;
  company: string;
  role: string;
  portal?: string;
  status?: string;
  appliedDate?: string | null;
  followUpDate?: string | null;
  resumePath?: string | null;
  notes?: string;
  projectPath?: string | null;
}

export interface TodaySummary {
  date: string;
  routines: Routine[];
  routineLogs: RoutineLog[];
  dueReminders: Reminder[];
  followUps: JobApplication[];
}
