# agent-relay

Lets an agent session sandboxed in a container reach `jw` records, events and `plan-review` on the host. The session identity comes from the socket a request arrives on (`--session`), never from the request. Requests are checked by `authorize` (`src/authorize.rs`), the only place that holds the policy.

| Command | |
| --- | --- |
| `agent-relay serve --session S --socket P` | listen on `P`, run the allowed requests on the host as session `S` |
| `agent-relay run --session S --socket P -- CMD...` | serve on `P` while `CMD` runs, forward its termination signals, exit with its status, remove `P` |
| `agent-relay send PROGRAM ARGS...` | send a request to the socket in `AGENT_RELAY_SOCKET` (stdin goes along unless it is a terminal) |

`send` exits with the program's status, `77` when the request is denied, `69` when the socket is unreachable, `65` when its stdin is unusable (not UTF-8, over 8 MiB), `124` when the program ran over 120 s.

Coordinators (records without an agent) may also run `jw agent --agent NAME [-r REV] -- BRIEF`, always forwarded with `--reports-to` set to the caller, and `jw session take [--discard] NAME` for sessions that report to them; workers may do neither.

`plan-review publish - TITLE` stages stdin at `$XDG_RUNTIME_DIR/agent-relay/S/TITLE.html` (kept, so publishing the same title again makes a new revision).
