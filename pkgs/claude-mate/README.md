# claude-mate

`pkgs.claude-mate`: the first mate, the one supervisor session with one conversation, built on [`pkgs.claude`](../claude/README.md). It installs only `mate`.

| Command | Does |
|---------|------|
| `mate` | attach; when it is not running, resume its conversation or start the first one |
| `mate -d` | the same in the background, without attaching |
| `/exit`, then `mate` | restart with the current config and binary |
| `/clear` | start a new conversation |

```nix
pkgs.claude-mate.override {
  inherit claude jw;
  dataDir = "$HOME/.local/share/mate";
  stateDir = "$HOME/.local/state/mate";
}
```

Its shpool session and jw record are named `mate`; the record's `claude_session` is the conversation to resume. It runs its own `claude` (`passthru.claude`) with `--setting-sources user` in `dataDir`, so its `CLAUDE.md` is not loaded again as project memory.

```
~/.local/share/mate/
  CLAUDE.md          -> /nix/store/...-claude-config/CLAUDE.md
  settings.json      -> /nix/store/...-claude-config/settings.json
  skills/afk         -> /nix/store/...-claude-config/skills/afk
  skills/bearings    -> /nix/store/...-claude-config/skills/bearings
  sessions           -> <claude's dataDir>/sessions
  projects           -> <claude's dataDir>/projects
```

- The settings are `claude`'s without `enabledPlugins`, `permissions` and `skipDangerousModePermissionPrompt`, plus the session hooks and status line of [`jw`](../jw/README.md) and `settings.nix`: an allow list in `dontAsk` mode (bypass disabled), so anything not listed is denied without a prompt. Edit/Write reach only the knowledge file, its topic files and `stateDir` (notes and the `/afk` file). It has no agents and only the skills in `skills/`.
- The mate logs in with `claude`'s long-lived token (see [Token](../claude/README.md#token)); `mate` does not start it without the token file.
- Never point `claude` at the mate's dir (`CLAUDE_CONFIG_DIR=<dataDir> claude`): it replaces the mate's whole config with `claude`'s until the next `mate` start.
