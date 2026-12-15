# jw

jw starts, tracks and retires Claude sessions, each in its own jj workspace. The code is the reference for commands and formats (`jw --help`, `src/`); this file explains the design.

## What jw owns

- Workspaces of the repos under the projects root: creating them, finding them, removing the ones whose work is safe (pushed, merged or none).
- The session record: one entry per session, keyed by its name. The name is the identity: the session's environment, the record, the workspace and (for interactive sessions) the shpool session all carry it. A session resumed by hand runs in the older workspace it was started in, so its name is that workspace's, not a new one.
- Starting Claude (interactive in shpool, or as a headless worker), messaging it, and ending it.
- Claude Code hooks that keep the record's status current and run subagent worktrees as jj workspaces.

jw does not own the event bus, the handlers that route events, or forge access (`forge`, `jj upload`); it publishes to the bus and calls those tools.

## Starting a session

`jw agent` always creates a fresh workspace on `trunk()` (or the given revision) and starts Claude in it, so sessions never share a checkout. It writes the record, then a one-shot script that sets the session environment and starts Claude inside the repo's dev shell. Everything starts through jw: that is what gives every session a record, and the record is what the rest of the system keys on.

Resuming continues a Claude transcript in its workspace. A session that jw stopped (reap, idle kill) is brought back the same way.

`jw mate` starts the first mate, a supervisor; there is one at a time, and `jw mate` refuses while a mate record exists that is not done or reaped (attach to it with `jw attach NAME` if it is running, else resume it with `jw resume --session NAME`). It is an ordinary session of record kind `mate` in its own repo. A mate does no project work; it dispatches sessions that report to it. It is exempt from the idle kill, reaping and record pruning until it runs `jw done`.

## Interactive sessions and headless workers

A session that reports to a supervisor is a headless worker by default; one that does not is interactive and reports to the user.

- Interactive: Claude runs in a shpool session, the user can attach, and a turn end that nobody is attached to is relayed to the supervisor (if any).
- Headless: there is no long-running process. Each turn is one `claude -p` run, resumed from the Claude session id the previous run reported (`claude_session` in the record; the newest transcript in the workspace may be another session that cd'd there), inside a transient user unit; the unit runs queued messages until the queue is empty and then exits. Not a long-lived stream-json host per worker, because that adds a daemon and IPC to buy live permission prompts, and workers deny and report instead.

A turn is open from the moment the runner claims messages until it closes. The record shows that a turn is open; whether it is still running is asked of systemd, and an open turn with no unit means it died.

## Messaging

A message is written directly to the Claude session's own messaging socket, so it arrives between tool calls of a busy session or as a new turn of an idle one. Not a mailbox: a mailbox is read only at the next stop or prompt. If an interactive session is not running, sending fails; the caller decides whether to resume it.

A headless worker has no socket. Its messages go to a queue and sending makes sure a turn will run them: a turn already open takes the message before it closes, otherwise a new unit starts. A sender that gives up withdraws its message; the queue entry is claimed or cancelled by compare-and-set, so exactly one wins. Messages of a turn that dies stay queued and run again in the next turn.

Message text is quoted under a "Message from" header and stripped of control characters, so the content of a message cannot pass for a header.

## Status and the record

The record is the one source of truth for what a session is doing, as far as notifications and supervision go. Claude hooks write whether it is busy, idle or waiting; the headless runner writes busy and idle around its turns. A session is marked done by its own request, or by jw when the first message of a new worker cannot be delivered; done is sticky. Only poll marks a session died. Starting or resuming a session clears the marks that say it is finished.

The kill decisions of reap are deliberately not based on the record's status: they read the session registry Claude keeps itself, because a missed hook must never be able to stop a working session.

The record and its results and queue live in a NATS key-value store, written with compare-and-set so concurrent writers (hooks, poll, reap, the runner) retry instead of locking.

## Results, ack and the supervisor wake

A headless turn normally ends with a numbered result (a reply, or a death) kept until the supervisor acks it. Compaction and turns that were dropped write none. When a result is written an event is published, and a handler turns it into a message to the supervisor. The wake is only a hint: the stored result is the truth, a lost event costs nothing, and a supervisor that was compacted or crashed finds unacked results by listing sessions and handles them. After an ack the wake renders nothing. No auto-ack on delivery, for the same reason.

Interactive children report with the Stop hook's waiting event instead, which is dropped while a user is attached to the child. A supervisor that is done or reaped is never woken.

A worker that has open MRs and sits idle with a large context is compacted a couple of minutes after its turn, unless a message arrives first, so later event turns start from a summary.

## Poll, died, merged

`jw poll` runs on a timer, just before `jw reap`:

- Died: an interactive session that is `busy` with no shpool session, or a headless turn that is open with no running unit, has died. A supervised session gets a `died` result through the same path as a normal result, so the supervisor needs only one mechanism; an unsupervised one only gets status `died`. A kill by the user looks the same as a crash.
- MR activity: for the MRs in each record it publishes forge events (failed pipelines, new comments and reviews, merges); a handler turns them into messages. Forge text is other people's data: it is quoted, defanged and framed as not instructions. Events are published first and the marks stored after, so a failure repeats an event rather than losing it.
- When all MRs are merged and the stack is merged, the session gets one wrap-up message asking it to run `jw done`. The same `forge.merged` event carries the record's `task` (`jw agent --task`, the tm task the session was started for); a handler ticks it done. jw only stores and publishes it. The task is ticked only if the session is still running when its MRs merge: headless `--reports-to` workers always count as running, an interactive session stopped by reap or shpool's 24 h limit does not, so its task stays open.

## Reap, prune, done

`jw done` marks a session finished. `jw reap` then stops it once it is idle and detached and removes its workspace, and the worktrees it created if they hold no work. A workspace is removed only when nothing in it would be lost: its work is on trunk or in a pushed remote bookmark, its MR is merged (`jj stack status`, which catches squash merges whose branch is gone), or it holds none. Work of the workspace's stack (trunk to `@` and its descendants) that exists only locally is kept and reported (`kept ...: unpushed work: ...`), as is anything unclear (a working copy jj cannot snapshot or refuses files of, a stack it cannot check, a repo whose fetch failed: the pushed state is read after a fetch). Commits elsewhere in the repo that no workspace shows are not checked; only logged. Build output (`target`, `node_modules`, `.devenv`, ... directories, and symlinks) goes with the directory, but any other untracked or ignored file (a host key, a local env file) keeps the workspace, as it exists nowhere else. `jw prune` is the same removal over every workspace, by hand. A live session's workspace (not done, not reaped) is the exception: it goes only once its MR is merged, since pushed work there may still be under review, and only once no Claude runs in it: merged MRs don't finish a session, only `jw done` does.

Reap also removes the workspaces that no live session record points to (the session is done or reaped, or its record is gone) once they are untouched for 7 days, by the same rule, at most once a day; a workspace kept for unpushed work goes once the work is pushed. The isolated agents' workspaces (`jw hook create`, `a-*`) are dropped through the hook registry instead, which keeps those holding changes; a dry run leaves them out. `jw reap --dry-run` snapshots and fetches, prints `would remove ...` for what either pass would remove, and stops, removes and writes nothing.

Reap also stops detached sessions idle (or stuck on a permission prompt, which holds up later events) for hours, but keeps their workspaces: they come back by resuming. Mates and live headless workers are never stopped or pruned between turns, so a worker's workspace outlives its idle periods. Session records untouched for a week are deleted with their results and queue.

## Invariants

- Everything starts through jw; there is no other launcher.
- Sessions run in bypass mode unless started with the opt-out; then a headless turn denies what needs a prompt and reports it.
- jw never deletes work it cannot account for: reap and prune ask jj. What jj cannot read is kept, unless a person confirms its deletion in an interactive prune.
- One mechanism per concern: one record for status, one result path for turn ends and deaths, one wake path for supervisors.
