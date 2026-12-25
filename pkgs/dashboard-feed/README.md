# dashboard-feed

Host daemon that keeps the dashboard current. It gathers sessions, merge/pull requests, to-dos and Claude usage, joins them into one snapshot and posts it to `POST /api/dashboard`.

```
dashboard-feed [--host HOST]... [--server URL]
```

| Input | Meaning |
|-------|---------|
| `--host HOST` | forge host to read from, repeatable |
| `--server URL` | dashboard server, default `http://127.0.0.1:4388` |
| `TM_FILE` | task file (required, no default) |
| `NATS_URL` | default `nats://127.0.0.1:4222` |
| `XDG_STATE_HOME` | the usage file is `$XDG_STATE_HOME/claude-usage.json` (else `~/.local/state/`) |

Logs go to stderr. The NixOS module `services.agents` runs it as the user service `dashboard-feed` (`Restart=always`, `--server` set to `pkgs.dashboard.serverUrl`) on every host with `services.agents.forgeHosts` set; `TM_FILE` is set on the unit by the host config (`host/yenn/nikodem.nix`).

## Sources

Each source is a subprocess (or the usage file) and is only re-read when its trigger fires:

| Part | Source | Trigger |
|------|--------|---------|
| `sessions`, `done_sessions` | `jw session list` | any write to `$KV.sessions.>` (jw's session records) |
| `usage` | the usage file | change of its modification time (polled every 2 s) |
| `todos`, `done_todos` | `tm --json list` | change of `TM_FILE`'s modification time (polled every 2 s) |
| `unowned_mrs`, `review_requests` | `forge pr list --mine --host H` and `forge pr requested --host H`, per host | `events.forge.>`, a sweep every 3 min, and at start |

Subscriptions are core NATS (no JetStream API). Triggers are debounced for 1 s; then the triggered sources are refreshed and the snapshot is posted. When NATS is unreachable the client logs and reconnects, while the forge sweep and the file polls keep running; a reconnect refreshes sessions and forge. The usage file is polled, not triggered by `events.usage.updated`, so a read never races the handler that writes it.

## Snapshot

```json
{
  "generated_at": 1797339217,
  "usage": {"updated_at": 1797339217, "five_hour": {"used_pct": 60, "resets_at": 1797351600}, "limited": false},
  "sessions": [{"name": "s-1215-104657", "kind": "task", "status": "busy", "running": true, "mrs": []}],
  "done_sessions": [],
  "unowned_mrs": [],
  "review_requests": [],
  "todos": [{"line": 15, "status": "todo", "text": "...", "due": null, "tags": ["work"]}],
  "done_todos": [],
  "errors": [{"source": "forge gitlab.example.com", "message": "..."}]
}
```

- Times are unix seconds. A session's `kind`, `title`, `status`, `reports_to`, `task`, `status_at` and `merged_mrs` and the usage windows and `limited_until` are left out when unknown or empty (the server also accepts `null`).
- `sessions` holds the session records whose `status` is not `done` and which have no `reaped` key, sorted by name. A session's `mrs` are the open MRs (from `forge pr list --mine`) whose `url` its record lists; URLs that are no longer open (merged, closed) are left out.
- A session's `task`, `status_at` (unix seconds) and `merged_mrs` (URLs) come from its record. `running` is false for a reaped session.
- `done_sessions` holds the sessions whose `status` is `done` with `status_at` since local midnight (reaped or not), sorted by name; older or undated done sessions are left out. Their open MRs count as owned.
- `todos` are the `tm` items that are not done, in `tm` order, each with its `tags`. `done_todos` are the done items whose `done_on` is today's local date.
- `unowned_mrs` are the open MRs no listed or done-today session names. MRs and review requests are passed through as `forge` printed them.
- A review request carries a `session` (`name`, `status`, `running`) when a session record's `url` equals the request's `url`. The most recently active one (`status_at`, a missing one counts as newest, then the greatest name) wins; done and reaped sessions count, and `running` is false for a reaped one.
- `usage` is the usage file as written by the `usage` event handler, `null` while it does not exist.
- `errors` has one entry per failed source: `jw session list`, `tm`, `usage file`, `forge <host>`. A failed source keeps its last good value, so a part is stale rather than empty. The entry goes away when the source works again.
- A failed POST is logged and not retried until the next trigger.

## Tests

`nix build .#dashboard-feed` runs them. They never use the live NATS server: a test that needs one starts its own `nats-server` and passes it through `NATS_URL`.
