# plan-review

Shows an HTML plan to the user in the browser, collects the feedback and sends it back to the agent session (`plan-review publish <file> "<title>"`, `plan-review list`). The server (`plan-review serve`) listens on `127.0.0.1:4388` and keeps its state in `$XDG_STATE_HOME/plan-review`. The root README describes the review flow; this file covers the dashboard.

## Dashboard

A live overview at `http://127.0.0.1:4388/`: "Act now" (questions, plan reviews, failing MRs, MRs ready to merge and review requests), the sessions with their MRs (active ones first, the idle ones collapsed), MRs without a session, open to-dos, Claude usage and the age of the data; feed errors are collapsed behind a pill in the header. `dashboard-feed` collects the data and posts it. One action: a box that tells the mate something.

| Route | |
| --- | --- |
| `POST /api/dashboard` | the snapshot (JSON, at most 2 MiB), stored in memory and in `<state>/dashboard.json` (loaded at start). `204`, `400` on invalid JSON. Same rules as `POST /api/publish`: the `Host` check, refused with an `Origin` header. |
| `GET /api/dashboard` | the stored snapshot, `404` before the first one |
| `GET /` | the page, rendered on the server from the snapshot and the open reviews; works without a snapshot |
| `POST /action` | an action of the page, a form (`application/x-www-form-urlencoded`, at most 64 KiB; the opposite of `/api/*`: allowed only with an `Origin` header equal to `http://<the server's Host>`, else `403`). `kind=tell` with `text` (trimmed, 1 to 8000 characters) publishes `mate.task` (`{"prompt", "images": []}`). Answers `200` with the HTML fragment htmx swaps in (the empty tell form with "Sent to the mate."), `400` for invalid input, `413` for a larger body, `502` when `event-pub` fails; the error fragments are swapped too (`responseHandling` in the page's htmx config). No token: the page is same-origin on a fixed address |
| `GET /events` | server-sent events, one event per section (`waiting`, `sessions`, `others`, `todos`, `usage`, `status`) whose data is the section's HTML. All sections on connect, then only the ones whose HTML changed; a `: keep-alive` comment every 30 s |
| `GET /assets/htmx.min.js`, `GET /assets/htmx-ext-sse.js` | the vendored scripts |
| `GET /assets/dashboard.js` | keeps each `<details id>` in a swapped section open or closed across swaps |

The snapshot types are in `src/dashboard.rs`; unknown keys are ignored, and missing or `null` values default (only the session name and the MR and request URLs are essential). A usage window past its `resets_at` shows as reset, and `limited` shows only until `limited_until`. The `waiting` section ("Act now") lists first each session's standing questions page that has open questions (a link, the session, the count and the question texts), then the plan reviews not yet sent, newest first, then from the snapshot the MRs with a failed pipeline, the MRs ready to merge and the review requests; it shows "nothing needs you" when all are empty. Only what can be acted on now is listed: "Failing" skips drafts, MRs in archived projects and stacked MRs, and "Review requests" skips drafts. An MR is stacked when its `base` differs from the project's `default_branch` (both present; only the bottom of a stack targets the default branch). The skipped MRs stay under their session or "My MRs without a session". Draft review requests are collapsed in "N draft review requests" at the end of the section; they don't count for "nothing needs you". An MR row shows only its problems as pills (a pipeline that is not `success`, `none` or empty, missing approvals, unresolved threads, `stacked`, `archived`, `draft`), or `ready` when it has none; the ready MRs are the ones listed under "Ready to merge", so a draft, stacked or archived MR is never ready. `not mergeable` appears only when no other problem pill is shown (the forge reports every draft as not mergeable); an unknown mergeable state is not a problem. MRs without a session are sorted failed pipeline first, then with problems, then ready, and the list shows 6; the to-dos show 10 (doing first). The rest is folded under "N more". A new snapshot, a published review, asked or removed questions and a submitted review update the sections at once; every 30 s the server renders again, so the ages and countdowns move even when nothing is posted.

The templates are askama files in `templates/`, one per section plus the page, rendered by pure functions in `src/dashboard.rs` (`render`, `page`, `frame`). Every string from the snapshot is HTML-escaped by askama, and links are only made for `http(s)` URLs. The tell box is outside the SSE-swapped sections, so an update never wipes what is typed. The page runs no inline script (CSP `script-src 'self'`); htmx is configured with `allowEval: false`.

Each `/events` client runs on its own thread, fed by a bounded channel (16 events); a write error ends it, and a client whose queue is full is dropped (the browser reconnects and gets every section again). `tiny_http` has no write timeout, so a client that stops reading without closing keeps its thread until the kernel drops the connection.

### Vendored scripts

`assets/htmx.min.js` is htmx 2.0.11 and `assets/htmx-ext-sse.js` is htmx-ext-sse 2.2.4, both unmodified from the upstream releases. To update, replace the files and change the versions here.
