# event-handlers

User service (`modules/agents/units.nix`) that subscribes each handler in `handlers` (lines `<subject> <handler>`) through `event-subscribe`.

| Subject | Handler | Does |
|---------|---------|------|
| `events.task.new` | `task` | `jw agent -d` for `repo` (a registered name or a clone URL) at `revision` (optional), then `task.started` or `task.failed`; an optional `url` becomes the session's work item (`jw session set --url`); an optional `model` (`[A-Za-z0-9._-]+`, else `task.failed` "invalid model") is passed as `--model` |
| `events.mate.task` | `mate-task` | message to the first mate with the task text and image paths (published by `agent-task`, the Super+C popup); a desktop notification when there is no or more than one mate |
| `events.task.failed` | `notify-normal` | desktop notification |
| `events.backup.>` | `notify-critical` | critical notification |
| `events.claude.waiting`, `events.session.result` | `report` | message to the supervisor session |
| `events.forge.pipeline_failed`, `events.forge.comment`, `events.forge.merged` | `forge` | message to the MR's session |
| `events.forge.merged` | `tm` | `tm done` for the `task` of a finished session |
| `events.session.message` | `session-message` | `text` as a message to session `to`, resuming it when stopped (published by `limit-resume`) |
| `events.review.requested` | `review-intake` | notification that opens the review |
| `events.forge.review_requested` | `mr-review` | `task.new` for the clone URL at the head commit (`forge pr view`) of a merge/pull request whose review is requested, passing the MR url as `url` (published by `review-requests`), with a review prompt, on `model` `sonnet` |
| `events.review.submitted` | `review` | feedback message to the session |
| `events.usage.updated` | `usage` | keeps the freshest Claude usage per window (stale events are ignored) in `~/.local/state/claude-usage.json`; notification on a limit hit and at 80% / 95% |
