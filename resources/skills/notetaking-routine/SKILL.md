---
name: notetaking-routine
description: Runs a daily check-in: read the planner, log routines, and write one dated note.
extensions: md, txt
---

# Notetaking & daily routine

Use this when the user asks for a morning briefing, a daily check-in, or to
capture notes for the day.

1. Call `planner_today_summary` first. Do not guess what is scheduled.
2. Report in three short blocks: routines still open, reminders due, job
   follow-ups. Omit an empty block instead of writing "none".
3. When the user says a routine is finished, call `planner_log_routine` with
   its id from the summary. Never invent an id.
4. For a note, write one dated page under the project's `diary/` (for example
   `diary/2026-12-22.md`) with `append_file`: a short heading, what happened,
   and any decision or next step. Keep it under 200 words unless asked for more.
5. If the user mentions an interview or a reply from a company, offer to update
   the job tracker with `planner_upsert_job` (status and follow-up date).
6. Never read the personal diary in API mode unless the project explicitly
   allows it; prefer the project's own `diary/`.
