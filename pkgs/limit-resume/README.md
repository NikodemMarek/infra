# limit-resume

Timer (every minute, `modules/agents/units.nix`) that publishes `session.message` "continue" once for each session `jw` marks `limited`, after the usage limit has reset.

| Reset time | Source |
|------------|--------|
| the latest exhausted reset, else the earliest upcoming one | `~/.local/state/claude-usage.json` |
| 5 hours after the mark | when the file has neither |

Sent marks: `~/.local/state/limit-resume/sent`.
