# jw

jw starts, tracks and retires Claude sessions, each in its own jj clone. The code is the reference for commands and formats (`jw --help`, `src/`); this file explains the design.

## What jw owns

- The session clones under the sessions root (`sessionsRoot` of the package, `JW_SESSIONS_ROOT`): creating them, finding them, removing the ones whose work is safe (pushed, merged or none).
- Per-remote repo config (`repoConfig` of the package, a JSON file named by `JW_REPO_CONFIG`): rules keyed by `host/path-prefix` (whole path segments, case-insensitive, the longest prefix wins per key) whose settings jw writes with `jj config set --repo` on every clone before its first change, so that change already has them. It is done at clone time because jj's path conditions can't match `<root>/<name>`, and jj has no condition on the remote.
- Its state directory, written `<state>/jw` below: `stateDir` of the package (an absolute path, `JW_STATE_DIR`), else `$XDG_STATE_HOME/jw`, else `~/.local/state/jw`. Keep it short: workers' sockets live below it and a socket path is limited to 107 characters.
- The repo registry, `<state>/jw/repos.json`: a map from a short repo name to a clone URL. The first URL you give `jw agent` registers its last path segment as the name, so briefs and handlers can use names. A URL whose name is already taken by another repo is still cloned under that name, but not registered (the name keeps pointing to the first repo).
- `<state>/jw/suspensions.json`: the times the machine was suspended, as `jw poll` noticed them.
- The session record: one entry per session, keyed by its name. The name is the identity: the session's environment, the record, the clone (`<root>/<name>`) and (for interactive sessions) the shpool session all carry it.
- Starting Claude (interactive in shpool, or as a headless worker), messaging it, and ending it.
- Finding running Claude sessions and transcripts in Claude's config directory (`claudeConfigDir` of the package, which must match the `dataDir` of `claude`; when unset, `~/.local/share/claude`). [`claude-worker`](../claude-worker/README.md) links its sessions and transcripts there.
- What its sessions need beyond `claude-worker` (`claude/`, below), and worker sessions (coder, tester, verifier) whose work comes back through `jw session take`.

jw does not own the event bus, the handlers that route events, or forge access (`forge`, `jj upload`); it publishes to the bus and calls those tools. It does not read or write your own checkouts, except that `jw agent -r` run inside one reads that revision from it.

## Starting a session

`jw agent` always makes a fresh jj clone of the repo (a registered name or a clone URL) at `<root>/<name>` and starts Claude in it, so sessions never share a checkout or a store. Every session, resumed and headless turns included, runs `claude-worker`, which must be on `PATH` (in the sandbox it is in the image). The clone is made by the host jw before the session starts, with the host's git credentials; the record keeps the repo URL. The clones are not colocated: nix ignores untracked files in colocated repos, and there is no `.git` for a sandbox to place.

There is no shared store: a session can only damage its own clone, and what moves between sessions is decided by jw, not by a common directory.

With `-r REV` run from a clone of the same repo, jw resolves REV there (after a snapshot) and copies that commit into the new clone with a local fetch: only `git upload-pack` runs in the source, so none of the source's git config (fsmonitor, hooks) runs during the copy, and the objects are copied, not hardlinked. Resolving REV does run jj in the source (with a snapshot), on the host. The new clone starts on a new change on top of it, and the record keeps the commit as `start`. Anywhere else REV is resolved in the fresh clone.

jw writes the record, then a one-shot script that sets the session environment and starts Claude. Every session has a record, and the record is what the rest of the system keys on.

A session has one of two roles, and the role decides the launch command (`launch_argv` in `agent.rs`):

- Worker (`--agent NAME`): Claude runs as that agent in bypass mode, wrapped by the sandbox launcher when jw is built with one (`jw.override {sandbox = ...;}`, which sets `JW_SANDBOX`), else inside the repo's dev shell (`direnv exec .`). jw only prefixes the launcher; container details live in `agent-sandbox` (`pkgs/agent-base/sandbox.nix`).
- Coordinator (any other session): Claude runs in `dontAsk` mode, so it can only do what the allowlists of the user settings and `claude/permissions.nix` permit, with only the user's settings (`--setting-sources user`) and not through direnv. A coordinator is the one that delegates, so it gets neither the repo's project settings, hooks and agents, nor the dev shell that would let it run builds itself. Because project settings are skipped, the project's CLAUDE.md is not loaded either; `claude/coordinator.md` tells it to read the repo's AGENTS.md. With `--sandbox` (not with `--agent`; needs `JW_SANDBOX`) it runs in the sandbox like a worker, through the launcher with `--coordinator`, which adds the launcher's coordinator-only secrets; an interactive one runs under `systemd-run --user --scope -p Delegate=yes` so the container can split cgroups. The record keeps `sandboxed`, `jw resume` launches it through the sandbox again and refuses when this jw has none.

The package builds `claude/` into one store directory and hands it to jw as `JW_CLAUDE_FILES`; without it jw passes none of these flags. Every launch (interactive, headless, resumed, sandboxed) of `claude-worker`, which knows nothing of jw, gets them:

| Role | Flags | Content |
|------|-------|---------|
| worker | `--settings session.json` | hooks that keep the record current, the session name note, the status line, the deny rules of `claude/permissions.nix` |
| coordinator | `--settings coordinator.json` | the same plus the allow rules of `claude/permissions.nix` |
| | `--append-system-prompt-file coordinator.md` | the coordinator's instructions |
| | `--plugin-dir plugin` | the skills `jw:coordinator` and `jw:visual-plan` |

The hooks and status line call `jw` and `event-pub` from `PATH` (in the sandbox the relay shims), so the wrapper puts jw, `event-bus` and `dashboard` at the end of `PATH`. `pkgs.claude-mate` takes the hooks and status line from `jw.sessionSettings`.

Resuming continues a Claude transcript in its clone, picking among the records that are not running. A clone that is gone is made again on trunk. A session that jw stopped (reap, idle kill) is brought back the same way.

`jw review URL` makes a clone `r-<repo>-<number>` of the repo of a merge request, with its head checked out, for you to look at. A rerun reuses it.

The first mate is the separate command `mate` (`pkgs/claude-mate`), which keeps a jw record named `mate` of kind `mate` as its address. That kind is exempt from the idle kill, reaping and record pruning until `jw done`.

## Interactive and headless sessions

A session that reports to a supervisor is headless by default; one that does not is interactive and reports to the user.

- Interactive: Claude runs in a shpool session, the user can attach, and a turn end that nobody is attached to is relayed to the supervisor (if any).
- Any session: `--model MODEL` (e.g. `sonnet`) appends `--model MODEL` to the Claude launch of every role; it is recorded, and `jw resume` and every headless turn pass it again.
- Headless: there is no long-running process. Each turn is one `claude -p` run, resumed from the Claude session id the previous run reported (`claude_session` in the record; the newest transcript in the workspace may be another session that cd'd there), inside a transient user unit; the unit runs queued messages until the queue is empty and then exits. Not a long-lived stream-json host per session, because that adds a daemon and IPC to buy live permission prompts, and headless sessions deny and report instead.

A turn is open from the moment the runner claims messages until it closes. The record shows that a turn is open. The runner holds a lock under `<state>/jw/turn-locks` until it exits. An open turn died when its unit is inactive and its lock is free. A turn with no lock file is left alone.

## Workers

A worker is a headless session started with `jw agent --agent NAME -r CHANGE -- BRIEF` from a clone of the repo. The agent (coder, tester, verifier) is Claude's own `--agent`, so its tools, prompt and guards come from the agent definition. The worker reports to the session that started it unless `--reports-to` says otherwise, gets a copy of that clone made at CHANGE (the commit is recorded as `start`) and runs one turn per message. Workers are headless only, and `--ask-permissions` exists only for them.

When the supervisor is a sandboxed coordinator, its clone is not trusted: CHANGE is resolved by jj in an offline container that mounts the clone read-only (so `@` is its last snapshot), the new clone's repo comes from the supervisor's record instead of the current directory, and the copy fetches through an upload-pack in such a container. `agent-relay` runs it as `jw agent --agent NAME --reports-to SESSION [-r CHANGE] -- BRIEF` and `jw session take [--discard] NAME` for coordinators only.

After every turn, results and deaths alike, the runner resolves `@` in the worker's clone, with a snapshot, and stores it in the record as `head`, in the same update as the result. It is the runner and not the worker that does this: the coder's Bash only runs `nix build` and `nix flake check`, so it cannot report its head, and a worker that died still leaves its work behind. When the head cannot be read it is cleared and the result text says so. On an unsandboxed host the runner runs jj itself, the one place jj runs on the worker's side of its untrusted clone. With a sandbox, the launcher records the head after claude exits, in a second offline container run, into `<state>/jw/workers/NAME/head`, a directory the worker's container cannot write to; the runner only reads that file (no symlinks, at most 65 bytes, a commit id) and never runs jj. The result text never echoes the file's content.

Whether a session is sandboxed is fixed when it starts (`sandboxed` in the record) and does not depend on which jw binary later runs its turns: a turn whose jw disagrees (the session started sandboxed and this jw has no sandbox, or a worker started unsandboxed and this jw is sandboxed) launches nothing and ends as died with that reason. Workers started before the field existed count as unsandboxed. Finish or take the existing workers before enabling the sandbox on a host.

The supervisor integrates the work with `jw session take C`:

- Take never runs jj or git on the host in the worker's clone: its store is not trusted. Only `git upload-pack` reads it, through a fetch (the objects are copied); for a sandboxed worker that upload-pack, and so the worker's git config, runs only inside an offline container that mounts the source clone read-only, and a symlink or non-directory in the clone's git dir path is refused. Take of a sandboxed worker fails on a jw without a sandbox.
- A sandboxed supervisor's clone is just as untrusted, so for it every jj and git command of the take runs in one offline container with `--write` on that clone and the worker's clone mounted read-only (the fetch's upload-pack then runs in the same container); a jw without a sandbox refuses.
- The head is fetched into a temporary ref of the supervisor's clone, and every commit from `start` to the head must descend from `start` (a worker that rebased its work elsewhere is refused). The change of `start` is resolved before fetching, because importing the head makes the old `start` visible again next to any rewrite of it.
- The work is squashed into that change, keeping the change's description, and a `start` that was rewritten meanwhile is abandoned. A conflict with the supervisor's later edits is not an error: the conflicted change ids are printed.
- A head whose tree equals the tree of `start` is nothing to take: the temporary ref is dropped and nothing is imported. A failure before the squash restores the supervisor's operation log to where it was; once the squash is in, the worker is marked taken and later problems (a leftover `start`, a divergent change) are warnings. Takes by one supervisor are serialized by a lock under `<state>/jw/take-locks`, outside the clone.
- Taking marks the worker done and `taken`. `--discard` does the same without integrating, and stops a running turn, which writes no result. Either one releases the worker, which starts no further turn.

A worker is one-shot. A fix is a new worker on the current change, not a message to the old one: an incremental take would need a head per take and a worker that can be un-finished.

## Messaging

A message is written directly to the Claude session's own messaging socket, so it arrives between tool calls of a busy session or as a new turn of an idle one. Not a mailbox: a mailbox is read only at the next stop or prompt. A sandboxed session gets `<state>/jw/workers/NAME/run` as its `XDG_RUNTIME_DIR`, mounted at the same path, and jw only connects to a socket below it. If an interactive session is not running, sending fails; the caller decides whether to resume it.

A headless session has no socket. Its messages go to a queue and sending makes sure a turn will run them: a turn already open takes the message before it closes, otherwise a new unit starts. A sender that gives up withdraws its message; the queue entry is claimed or cancelled by compare-and-set, so exactly one wins. Messages of a turn that dies stay queued and run again in the next turn. Sending to a reaped or taken one fails.

Message text is quoted under a "Message from" header and stripped of control characters, so the content of a message cannot pass for a header.

## Status and the record

The record is the one source of truth for what a session is doing, as far as notifications and supervision go. Claude hooks write whether it is busy, idle, waiting or limited; the headless runner writes busy and idle around its turns. A session is marked done by its own request, by `jw session take` (also with `--discard`) for a worker, or by jw when the first message of a new worker cannot be delivered; done is sticky. Only poll marks a session died. Starting or resuming a session clears the marks that say it is finished.

`mrs` are the session's own MRs, which poll follows. `url` is the work item the session serves (for a review, the MR under review): notifications open it and the dashboard matches review requests by it. Never put a reviewed MR in `mrs`.

The kill decisions of reap are deliberately not based on the record's status: they read the session registry Claude keeps itself, because a missed hook must never be able to stop a working session.

The record and its results and queue live in a NATS key-value store, written with compare-and-set so concurrent writers (hooks, poll, reap, the runner) retry instead of locking.

## Results, ack and the supervisor wake

A headless turn normally ends with a numbered result (a reply, or a death) kept until the supervisor acks it. Compaction and turns that were dropped write none. When a result is written an event is published, and a handler turns it into a message to the supervisor. The wake is only a hint: the stored result is the truth, a lost event costs nothing, and a supervisor that was compacted or crashed finds unacked results by listing sessions and handles them. After an ack the wake renders nothing. No auto-ack on delivery, for the same reason.

Interactive children report with the Stop hook's waiting event instead, which is dropped while a user is attached to the child. A supervisor that is done or reaped is never woken.

A headless session that has open MRs and sits idle with a large context is compacted a couple of minutes after its turn, unless a message arrives first, so later event turns start from a summary.

## Poll, died, merged

`jw poll` runs on a timer, just before `jw reap`:

- Died: an interactive session that is `busy` with no shpool session, or a headless turn that is open with an inactive unit and a free turn lock, has died. A supervised session gets a `died` result through the same path as a normal result, so the supervisor needs only one mechanism; an unsupervised one only gets status `died`. A kill by the user looks the same as a crash.
- Limited: a turn ended by the usage or billing limit sets `limited`; a new turn, waiting or done replaces it, idle doesn't; poll's died check ignores it.
- MR activity: for the MRs in each record it publishes forge events (failed pipelines, new comments and reviews, merges); a handler turns them into messages. Forge text is other people's data: it is quoted, defanged and framed as not instructions. Events are published first and the marks stored after, so a failure repeats an event rather than losing it.
- Stalled: a supervised session that looks stuck wakes its supervisor through the same wake path, at most hourly: a turn with no status change for long, messages queued with no turn to run them, or a result nobody handled for long (only where the supervisor acks results, the mate, or takes them, for workers). Time the machine was suspended does not count.
- When all MRs are merged and the stack is merged (for a sandboxed coordinator, whose clone jj never reads: when all MRs are merged), the session gets one wrap-up message asking it to run `jw done`. The same `forge.merged` event carries the record's `task` (`jw agent --task`, the tm task the session was started for); a handler ticks it done. jw only stores and publishes it. The task is ticked only if the session is still running when its MRs merge: headless sessions always count as running, an interactive session stopped by reap or shpool's 24 h limit does not, so its task stays open. Adding an MR with `jw session set --mr` after the wrap-up re-arms it: polling resumes and the session gets a new wrap-up once the stack is merged again, this time without the task.

## Reap, prune, done

`jw done` marks a session finished. `jw reap` then stops it once it is idle and detached and removes its clone (the directory is deleted). A clone is removed only when nothing in it would be lost: its work is on trunk or in a pushed remote bookmark, its MR is merged (`jj stack status`, which catches squash merges whose branch is gone), or it holds none. Because deleting the clone deletes its whole store, every local commit counts, not only the working copy's stack: any commit that is not on trunk or in a remote bookmark and is not an empty undescribed change keeps the clone, reported as `kept ...: unpushed work: ...`. So does anything unclear (a working copy jj cannot snapshot or refuses files of, a stack it cannot check, a clone whose fetch failed: the pushed state is read after a fetch, and each clone fetches its own). Build output (`target`, `node_modules`, `.devenv`, ... directories, and symlinks) goes with the directory, but any other untracked or ignored file (a host key, a local env file) keeps the clone, as it exists nowhere else. `jw prune` is the same removal over every clone, by hand. A live session's clone (not done, not reaped) is the exception: it goes only once its MR is merged, since pushed work there may still be under review, and only once no Claude runs in it: merged MRs don't finish a session, only `jw done` does.

The candidates are only the directories jw names itself directly under the sessions root: sessions (`s-MMDD-HHMMSS[-n]`) and review clones (`r-<repo>-<n>`), real directories, never symlinks. Dotfiles and any checkout of your own there are never touched. A clone whose `@` stack is merged still keeps any other local commit (`unpushed work`); a live session's clone goes through the same unpushed and untracked checks. Reap also removes the clones that no live session record points to (the session is done or reaped, or its record is gone) once they are untouched for 7 days, by the same rule, at most once a day; a clone kept for unpushed work goes once the work is pushed. `jw reap --dry-run` snapshots and fetches, prints `would remove ...` for what either pass would remove, and stops, removes and writes nothing.

A released worker (taken or discarded, or whose supervisor record is missing, done or reaped) is the exception to all of this: it is never kept as a live session, and its clone is removed whole, with no fetch and no unpushed or untracked check, because its work either lives in the supervisor's clone now or was dropped on purpose. Only a process running in the clone keeps it (`kept ...: in use`), and the record is then marked reaped. The sandbox's per-worker state directory `<state>/jw/workers/NAME` goes with the clone. A worker that is not released is skipped quietly. Reap, prune and poll never run jj or git in a worker's clone, not even to look at it: the clone is only ever removed, and the state directory goes last. A sandboxed coordinator's clone is treated the same way, and is removed once the session is done, every recorded MR is merged on the forge (else `kept ...: MRs not merged`; with no MRs it is kept for 7 days after done, since its unpushed work can't be checked) and nothing but the session's own launcher, relay and container client runs in it.

Reap also stops detached sessions idle (or stuck on a permission prompt, which holds up later events) for hours, but keeps their clones: they come back by resuming. Mates and live headless sessions are never stopped or pruned between turns, so a worker's clone outlives its idle periods. Session records untouched for a week are deleted with their results and queue.

## Invariants

- Everything but the first mate starts through jw.
- Workers run in bypass mode unless started with the opt-out; then a headless turn denies what needs a prompt and reports it. Coordinators run in `dontAsk` mode and never in the dev shell.
- On unsandboxed hosts the worker's runner does read its `@` with jj on the worker's side; with a sandbox it reads a file the launcher wrote instead.
- jw never deletes work it cannot account for: reap and prune ask jj. What jj cannot read is kept, unless a person confirms its deletion in an interactive prune.
- A name is reserved by creating its empty directory under the naming lock; the clone runs outside the lock and its directory is removed on failure or timeout (the clone's whole process group is killed). If jw itself is killed mid-clone, the reserved directory stays behind (empty or partial); `jw agent` skips that name, and it is left for you to delete.
- One mechanism per concern: one record for status, one result path for turn ends and deaths, one wake path for supervisors.
