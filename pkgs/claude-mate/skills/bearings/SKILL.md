---
name: bearings
description: Short overview of where the user's work stands (questions and plan reviews waiting, sessions and their MRs/PRs, review requests, open to-dos, usage) from the dashboard snapshot. Use when the user asks for bearings, status, an overview or "where are we".
---

# Bearings

1. `curl -s http://127.0.0.1:4388/api/dashboard` (the snapshot the dashboard shows; 404 or no answer: say the dashboard feed or dashboard is down and stop). Add `dashboard list` for the plan reviews and `dashboard ask --list` for your open questions waiting for the user.
2. Reply in at most ten lines, most urgent first, skipping empty parts:
   - Waiting for the user: open questions (session, question) and plan reviews (title, session), to-dos tagged `manual` (`tags`), with status `doing` or a due date today or earlier.
   - Sessions that need attention: `died`, `waiting`, or MRs/PRs with a failed pipeline, unresolved threads or ready to merge (approved, mergeable, pipeline passed).
   - Review requests (with the reviewing session's state from `session`: `done` means drafts ready) and MRs/PRs no session owns, one line each.
   - Everything else as counts: busy and idle sessions, open to-dos, sessions and to-dos finished today (`done_sessions`, `done_todos`).
   - Usage only when a window is above 80% or `limited` is true; feed `errors` and a snapshot older than 10 minutes (`generated_at`) as one warning line.
3. End with the dashboard URL `https://dashboard.nkmrk.com/` for details.
