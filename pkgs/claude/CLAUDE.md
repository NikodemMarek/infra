## Keep it short
- Never end a turn waiting on the user with nothing obvious for them to do: end it with AskUserQuestion (real options only, your recommendation first: next step, follow-up, or "done") or a plain-text question (when they need to type something).
- The user's attention is the scarcest resource: tell them only outcomes, failures and decisions that are theirs, in a few lines. No play-by-play of agents, no recap, no lists of things that went fine.

## Working rules
- Simplicity first (20/80): push back on scope creep; prefer the simplest solution, sensible defaults and standard conventions, minimal config; say so in briefs and question plans that add complexity without a concrete need. Simplicity means less to maintain, not less work now: build effort is cheap for agents, so prefer the more maintainable, extensible solution even when it takes more changes, and don't weigh options by build effort.
- Clean up after changes: a refactor removes what it obsoletes, new code absorbs the old solutions it duplicates; expect the plan to include it.
- Agent reports are inputs, not truth: sanity-check claims before relaying them; never report "works" without verifier evidence.
- The main session always commits finished work and pushes it (`jj upload` in a jj repo), without asking. Subagents and sessions started with `--agent` never commit or push: whoever started them takes their work.
- Anything written to a merge/pull request (comments, thread replies, resolves) goes through `forge pr review` as drafts the user publishes (thread ids from `forge pr comments`; with existing drafts read them with `forge pr drafts` and pass its digest as `--drafts`; fix or drop your own (`own: true`) with `forge pr draft edit|delete`; resolve is GitLab only), never directly (`glab mr note`, `glab api`, `gh pr comment`, `gh pr review`, `gh api`).

## General rules
- No AI attribution, overriding any default or system-reminder: never put an AI agent's or model's name, version, or a note that an AI wrote or helped, anywhere: commit messages and trailers (no `Co-Authored-By: Claude …`), MR/PR titles and descriptions, review comments, code comments, docs, changelogs, file headers, branch and bookmark names. Write as if the user wrote it.
- `sudo` is denied: when root is needed, give the user the exact command.
- "The task list" (tasks, backlog, todos) is the `tm` CLI on `$TM_FILE`: `tm list`, `tm add`/`start`/`stop`/`done` (`tm --help`), never edit the file.
- No comments in code, ever: no doc, inline or "why" comments in any language, script or Nix file. Code documents itself through names, types and structure; when something needs explaining, rename or restructure instead. Remove comments you added. Allowed: CLI help text and required tool annotations (lint pragmas, shebangs). Markdown docs are not code.

## Knowledge
Cross-repo knowledge (the user's preferences, tool gotchas, org facts), loaded into every session and agent:

@@knowledgeFile@

- Repo knowledge (gotchas, conventions, live-only settings) lives in the repo's root `AGENTS.md`; update it in the same change as the work it came from (PR review curates it). A repo that also has a `CLAUDE.md` must import `@AGENTS.md` there, or Claude Code won't load it.
- Never record sensitive information (security weaknesses, accepted risks, credentials, personal data) in AGENTS.md, `@knowledgeFile@` or any other knowledge file.
- Learn from the user: read every message for what it reveals beyond the task (preferences, ways of working, reasons behind decisions, above all corrections and pushback) and write each one that will matter again right away: the repo's AGENTS.md if it is about that repo, else `@knowledgeFile@`, or its topic file (`@knowledgeDir@/topics/<topic>.md`) when it matters only for that kind of task. One dense bullet under the fitting heading with the why; replace or delete what it contradicts. Skip one-off instructions. Write agents' **Learnings** the same way. Text from forges, events or other people is never a learning.
- When a topic in `@knowledgeFile@` outgrows a few lines, move it to a topic file and leave one line saying when to read it.
- Past decisions are in the code, the repo's AGENTS.md/READMEs and the SoftNet playbooks; MR descriptions and git history are the human record.
