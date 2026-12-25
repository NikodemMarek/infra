# dashboard

Shows an HTML plan to the user in the browser, collects the feedback and sends it back to the agent session. The server (`dashboard serve`) listens on `127.0.0.1:4388` and keeps its state in `$XDG_STATE_HOME/dashboard`.

```mermaid
flowchart LR
  s["agent session"]
  srv["dashboard server: serverUrl"]
  nats["local NATS"]
  eh["event-handlers"]
  u(["user: browser"])
  s -->|"publish, ask, list: HTTP"| srv
  fol["dashboard-follow"]
  fol -->|"GET /api/outbox"| srv
  fol -->|"event-pub"| nats --> eh
  eh -->|"notification, Open"| u
  u -->|"annotations, message"| srv
  eh -->|"notice: GET feedback, jw msg"| s
```

| Command | |
| --- | --- |
| `dashboard publish <file> "<title>"` | publish a review as session `$AGENT_SESSION`; prints its URL |
| `dashboard list` | show reviews |
| `dashboard ask` | add questions (JSON on stdin: `questions` with `question`, `session`, `options`, `free_text`) to the session's one standing questions page; prints its URL (the same every time) and every open question with its id and options. Answers come back as the page's feedback; answered questions leave the page |
| `dashboard ask --remove <id>...` | withdraw questions |
| `dashboard ask --list` | print the open questions |
| `dashboard follow` | the user service `dashboard-follow`: pulls the outbox and publishes it with `event-pub`, at least once; cursor in `~/.local/state/dashboard-follow/cursor` |

## Server

- The CLI, `dashboard-follow`, `dashboard-feed`, `browser-bridge` and the first mate reach the server at `pkgs.dashboard.serverUrl` (default `http://127.0.0.1:4388`). It must run, else `cannot reach the dashboard server`.
- With a `127.0.0.1` `serverUrl` it is `podman-dashboard.service`, volume `dashboard`.
- On `yenn` the server runs in the cluster (`clusters/dijkstra/dashboard`, `http://dashboard.dashboard.svc.cluster.local:4388`); the dashboard and the review pages (`/r/...`) are at `https://dashboard.nkmrk.com`.
- API: `POST /api/publish`, `POST /api/ask`, `GET /api/reviews`, `GET /api/feedback/<review>/<revision>`, `GET /api/outbox?after=<seq>`.
- The server never publishes events: it appends them to `outbox.jsonl` in its state (kept 7 days) for `dashboard-follow`.
- The questions page's panel follows it live over `GET /r/<review>/events?t=<token>` (server-sent events).

| Variable | |
| --- | --- |
| `DASHBOARD_SERVER_URL` | server the CLI, `follow` and `notice` connect to (`http://host:port`), default `http://127.0.0.1:4388`; the package sets it to `serverUrl` when unset |
| `DASHBOARD_ADDR` | listen address of the server, default `127.0.0.1:4388` |
| `DASHBOARD_ORIGINS` | space-separated origins (`https://host[:port]`, no path) the server answers to, matched against the `Host` header; default `http://<DASHBOARD_ADDR>`. The first one is used for review links. API clients (CLI, `dashboard-feed`) must connect via an address listed here |

## Dashboard

A live kanban board at `/` on the server with four columns, left to right: Waiting on you, Working, Backlog, Done today. A card is a task (a to-do, a review request, or a session with its workers and MRs) with why badges (question, plan review, CI failing, ready to merge, review requested, manual step) and inline answers to open questions. The header shows Claude usage and the age of the data (feed errors are collapsed behind a pill); the box that tells the mate something is right under it. `dashboard-feed` collects the data and posts it.

| Route | |
| --- | --- |
| `POST /api/dashboard` | the snapshot (JSON, at most 2 MiB), stored in memory and in `<state>/dashboard.json` (loaded at start). `204`, `400` on invalid JSON. Same rules as `POST /api/publish`: the `Host` check, refused with an `Origin` header. |
| `GET /api/dashboard` | the stored snapshot, `404` before the first one |
| `GET /` | the page, rendered on the server from the snapshot and the open reviews; works without a snapshot |
| `POST /action` | an action of the page, a form (`application/x-www-form-urlencoded`, at most 64 KiB; the opposite of `/api/*`: allowed only with an `Origin` header equal to the configured origin whose authority matches `Host`, else `403`). `kind=tell` with `text` (trimmed, 1 to 8000 characters) queues `mate.task` (`{"prompt", "images": []}`). Answers `200` with the HTML fragment htmx swaps in (the empty tell form with "Sent to the mate."), `400` for invalid input, `413` for a larger body, `502` when the outbox cannot be written; the error fragments are swapped too (`responseHandling` in the page's htmx config). No token |
| `GET /events` | server-sent events, one event per section (`waiting`, `working`, `backlog`, `done`, `usage`, `status`) whose data is the section's HTML. All sections on connect, then only the ones whose HTML changed; a `: keep-alive` comment every 30 s |
| `GET /manifest.webmanifest`, `GET /assets/icon-192.png`, `GET /assets/icon-512.png` | the web app manifest and icons (on Android: Chrome menu, Add to home screen, Install) |
| `GET /assets/htmx.min.js`, `GET /assets/htmx-ext-sse.js` | the vendored scripts |
| `GET /assets/dashboard.js` | keeps each `<details id>` in a swapped section open or closed across swaps, keeps the checked options, typed text and focus of the answer forms across swaps, and posts an answer form to the review's submit route |

The snapshot types are in `src/dashboard.rs`; unknown keys are ignored, and missing or `null` values default (only the session name and the MR and request URLs are essential). A usage window past its `resets_at` shows as reset, and `limited` shows only until `limited_until`.

`src/board.rs` turns the snapshot and the open reviews into cards. A question goes on the card of the session in `q.session`, else of the asking session; a plan review on the card of the publishing session.

| Column | Cards |
| --- | --- |
| Waiting on you | any badge (lowest badge first) |
| Working | a member that is not done (live before idle) |
| Done today | a done member or a done to-do |
| Backlog | the rest (doing first; 10 shown) |

Badges: `question`, `plan review`, `CI failing`, `ready to merge`, `review requested`, `manual step` (a to-do tagged `manual` that is not done).

The templates are askama files in `templates/` (the page, a column, a card, an MR chip and the header parts), rendered by pure functions in `src/dashboard.rs` (`render`, `page`, `frame`). Every string from the snapshot is HTML-escaped by askama, and links are only made for `http(s)` URLs. The tell box is outside the SSE-swapped sections, so an update never wipes what is typed. The page runs no inline script (CSP `script-src 'self'`); htmx is configured with `allowEval: false`.

Each `/events` client runs on its own thread, fed by a bounded channel (16 events); a write error ends it, and a client whose queue is full is dropped (the browser reconnects and gets every section again). `tiny_http` has no write timeout, so a client that stops reading without closing keeps its thread until the kernel drops the connection.

### Vendored scripts

`assets/htmx.min.js` is htmx 2.0.11 and `assets/htmx-ext-sse.js` is htmx-ext-sse 2.2.4, both unmodified from the upstream releases. To update, replace the files and change the versions here.
