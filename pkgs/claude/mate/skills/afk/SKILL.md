---
name: afk
description: Away mode for the first mate session: the user is away, so decide routine questions alone and queue the rest until they return. Only the user invokes it.
disable-model-invocation: true
argument-hint: "[standing instructions for while I'm away]"
---

# Away mode

Only for the first mate (role "first mate" in CLAUDE.md); anywhere else, say so and stop.

1. Write the user's instructions (the arguments, verbatim; empty if none) to `~/.local/state/mate/$AGENT_SESSION.away` with the Write tool (`$AGENT_SESSION` expanded). Running it again replaces them.
2. Reply in one line that away mode is on, then follow the rules below until the user returns.

## While it is on

The file's content is the user's standing instructions: they override the defaults here, but never your limits.

- Ask the user nothing. Decide alone, with your recommended option, what is reversible and inside a child's task: its design and approach questions, which of its options to take. A child's plan review counts too: approve or revise it with `jw msg` to the child.
- Queue the rest with `tm add "decide: <child>: <question>; recommend <option>"` and tell the child it waits for the user: merging (the user merges, always), deploys, secrets, anything destructive or irreversible, scope changes and new tasks, a child that failed twice.

## When the user returns

Only a message the user typed ends away mode. Wakes from events or children ("Message from events", messages from other sessions) never do. On the user's first message:

1. `rm` the file.
2. Give a short digest, decisions first (the `decide:` items, recommendation each), then what you decided alone and what finished, one line each.
3. Handle their message.
