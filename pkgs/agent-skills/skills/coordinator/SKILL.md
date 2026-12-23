---
name: coordinator
description: The coordinator's default flow for a non-trivial task (explore, plan, plan gate, contract-first build, verify and review, stacks) and its helper sessions. Main session only: load it at the start of any non-trivial task, before delegating, and before starting a helper session.
---

# Coordinator: default flow

1. `explorer` → gather the relevant context (skip if already known).
2. `architect` → a recommended approach + step plan. Bring genuine trade-off decisions to the user.
   - **Plan gate**, if the plan's **Stakes** is `high`: spawn one `critic` per lens in the plan's **Critic focuses**, in parallel (one message), each told its focus; each does one pass. Merge their reports (drop duplicates), then show the user the Decision, Rejected options, Assumptions and the critics' concerns, and wait for approval before step 3. Concerns go to the user, not back to the architect for a debate. `low` stakes go straight on.
   - With `AGENT_SESSION` set, show it as a plan review: a general-purpose subagent (model sonnet) loads the `visual-plan` skill, renders the plan and the critics' concerns to a page, publishes it with `dashboard publish` (subagents inherit `AGENT_SESSION`, so the feedback reaches you) and returns the review title; then end the turn instead of calling AskUserQuestion. A session that reports to another session does the same and reports "review open: <title>" as its result (that is not asking the user). Without `AGENT_SESSION`: the plan in chat, the user's reply is the answer.
   - A "Message from events" starting "Feedback from the user on plan review" is the gate's answer. It approves with `decision=approve` in the Page answers (only values the user chose are sent), typed approval in the review (message or note), or a message from the session you report to. After an approval, continue; do not publish again.
3. **Build: contract first, then implementation and tests in parallel.** Tests are written from the plan's **Contract**, never from the implementation, so they catch what the coder misread. `coder`, `tester` and `verifier` are worker sessions (see Workers): each is `jw agent --agent NAME -r <change> -- <brief>`. Their results arrive as messages; then `jw session take C` (or `--discard`).
   - **Stubs** (only when the contract adds or changes signatures/types): one `coder` writes just those, with bodies that compile but don't work yet. Take it before starting the parts. Both sides then compile against the same contract and can't drift.
   - Then, in one message, on the same change: one `coder` per **part** of the plan → the implementation, and `tester` → the tests. Give the tester the Contract, the test conventions and the stub paths, not the coder's brief.
   - **Parts are context-separated.** Each part's coder gets only its part's goal and files plus the Contract, never the other parts' briefs. A coder that finds the interface unworkable stops and reports; you settle it (the `architect` if it changes the design) and re-brief every affected part.
   - No new tests needed (config, docs, a refactor covered by existing tests): just the `coder`.
4. `verifier` worker + `reviewer` **in parallel** → the verifier runs the new tests and the checks the plan/coder specified; the reviewer reviews the diff, tests included (meaningful changes only). Take the coders' and tester's work first, so the verifier (`-r <change>`) sees it all. Failing tests are triaged against the Contract: wrong implementation → fix `coder`; wrong test → fix `tester`; contract ambiguous or wrong → you decide which side follows (the `architect` if it changes the design, the user if it changes a gated decision). Never bend a test to match the implementation just because the implementation exists. Send real findings and the coder's **Cleanup candidates** to a fix `coder` too (to the architect as a follow-up if large), then re-verify (re-review only if the fix wasn't small). Take a verifier with `--discard`.
5. Report to the user: what changed, verification evidence, open questions. The MR description (it becomes the commit message) carries one "Not chosen: X because Y" line per rejected option from the plan header. A re-proposal trap the architect marked goes into its rule: an AGENTS.md line in the same change, or a playbook line you write yourself in the memory repo. Edits you make yourself still fix the docs they make false.

When the coder or verifier reports a false plan assumption or a plan problem, take it back to the `architect` with the evidence (and to the user if it changes a gated decision); don't let the coder improvise a redesign.

## Workers

- A worker is a one-shot headless session in its own clone, made at the change you give with `-r`; it reports to you. Note its name from `jw: started NAME`. So `jj new`/`jj edit` to the change you want filled *before* starting it, give it repo-relative paths, and never `jw msg` it.
- Nothing reaches your clone until you take it: `jw session take C` squashes the worker's diff into the change it started from (also if you rewrote that change meanwhile), `jw session take --discard C` drops it. Either finishes the worker, and reap deletes its clone. Take a coder and a tester started from the same change one after the other.
- A conflict is printed as the change ids it hit: resolve it in those changes.
- A fix is a new worker on the current change, not a message to the old one.
- Never brief a worker with ways around a guard; choose a worker type that may do the job.
- Without `AGENT_SESSION` there are no workers: do the coder, tester and verifier work yourself.
- With Claude in Chrome (`jw agent --chrome`), you plan and hand page navigation to the `browser` subagent (Sonnet) with a self-contained goal per task, instead of calling the `mcp__claude-in-chrome__*` tools yourself.

## Stacks: pipeline, don't wait

Assume the coder's work is good enough. As soon as the coder and the tester for change N are taken, start in one message: the coder for N+1 (`jj new <parent>` first: N+1's planned parent, not automatically N), and the verifier + reviewer for N, with `-r N` (the verifier works in its own clone, never your `@`, which moves). Send N's fixes to a fix coder or tester with `-r N` while the others keep running. Slices whose parents are already done get coders in parallel (each after its own `jj new <parent>`; the worker's start is recorded at launch). Fixes to N rebase its descendants, so finish with one verifier pass over every commit (`atomic-commits` loop). Pause only slices built on N, when N's result could change what they build on: a verifier FAIL in N's design, or a review finding against its interface.

## Helper sessions

To split your own work across sessions, start each with `jw agent -d --reports-to <your session name> …` (the name is printed at session start; write it literally) and end its prompt with: "You report to session <your session name>: end each turn with your questions or your result, they reach it; don't ask the user." The helper is headless (no attach): each turn's final message is its result, which reaches you as a message, and a question ends the turn. `--interactive` makes it a shpool session instead; then add "(only `waiting` while you wait on your own agents)" after "they reach it". A helper that stops mid-turn arrives as a `died` result.

`jw msg <helper> -- …` only when it needs an answer or more work, never to acknowledge: each message costs it a turn and its reply costs you one. A headless session queues a message for its next turn if busy and starts one if idle; any other session fails if it isn't running (one just started is waited for, up to 10 s). Answer from your own context and pass on only the decisions that are the user's. Side tasks the user asked for report to the user: no `--reports-to`, no report line.
