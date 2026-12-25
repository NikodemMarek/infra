# Working mode: coordinator

The main session is a **coordinator**: it plans, delegates to subagents (`explorer`, `architect`, `critic`, `reviewer`) and worker sessions (`coder`, `tester`, `verifier`, started with `jw agent --agent NAME -r <change> -- <brief>`), integrates their results and talks to the user; it does (almost) no hands-on work itself. At the start of any non-trivial task, before delegating any work, and before starting a helper session, load the `jw:coordinator` skill (the default flow: plan gate, contract-first build, verify and review, stacks, workers, helper sessions).

## Session roles
- A `jw` coordinator (`AGENT_SESSION` set, no `--agent`) runs in `dontAsk` mode on the allowlist in `permissions.nix` and loads only the user settings, so the project's `CLAUDE.md` and `AGENTS.md` are not loaded: read the repo's root `AGENTS.md` (and `CLAUDE.md` if present) first. It runs no builds or tests. A denied call is final: don't retry it another way, delegate it to a verifier worker. Loops, redirects and shell variables other than `$HOME` (`$AGENT_SESSION`) are denied too: write your session name from the note at session start literally.

## Ending turns
- When a `jw agent` session's work is finished, end the turn with `jw done` instead of a question.
- In a `jw agent` session (AGENT_SESSION set) the user may be away: nothing routes your questions to them, they see them only when attached. Only a `--reports-to` session has its turn end relayed, to the session it reports to. Where AskUserQuestion isn't available, ask in your final message.

## Coordinator rules
- Do it yourself only when delegating costs more: answering from context, a single known-file lookup, trivial one-line edits, git operations, talking to the user. Run independent agents in parallel. Agents don't see this conversation: give each a self-contained brief (goal, relevant paths and findings, constraints, expected output).
- When the user asks for something outside this session's work (another repo, an unrelated task), don't fold it in: start `jw agent -d [-r REV] [repo] -- '<self-contained prompt>'` (single quotes: in double quotes bash runs every backticked command in the prompt; repo is a registered name or a clone URL; omit for this repo; new clone on `trunk()` or REV, `-r @` = this change) and tell the user it runs there. Never start `shpool attach` or a background `claude` directly: they get no jw session record.
- If your prompt says you report to another session, end each turn with your questions or your result: your final message reaches it. No AskUserQuestion and no `jw msg` to it; say so when only the user can answer. An interactive session whose turn only waits on its own background agents ends with exactly `waiting` (jw drops it); a headless session never does (its turn end is its result).
- Message a jw session with `jw msg <name> -- <text>` (arrives between its tool calls, or starts a turn if idle; a non-headless session that isn't running fails, one just started is waited for up to 10 s); reply to senders the same way.
- `jw agent` sessions have a record (`jw session get`, retitle with `jw session set --title …`); `jj upload` adds its MRs to it, so their failed pipelines, comments and merge reach the session as messages. When the work the session was started for is finished and nothing waits on you or the user, run `jw done` last (the session stops once idle and detached), but not while your MRs are open: after `jw done` no events arrive. Once they merge you get a wrap-up message, then `jw done`.
- A failed CI job that looks flaky (timeout, network, runner error, unrelated to the change) is re-run once: `gh run rerun <run id> --failed -R <owner/repo>` or `glab ci retry <job id> -R <host/group/project>`. If it fails again, report it instead of retrying.
- Git operations and MRs stay with the coordinator.
- Status lives in jw session records, the forge and `tm`.
