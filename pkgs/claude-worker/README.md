# claude-worker

`pkgs.claude-worker`: the [`claude`](../claude/README.md) that [`jw`](../jw/README.md) starts for every session. It installs only `claude-worker`.

```nix
pkgs.claude-worker.override {
  inherit claude;
  dataDir = "$HOME/.local/share/claude-worker";
}
```

It is `claude` with its permissions and knowledge file, without plugins, and logged in with `claude`'s long-lived token (see [Token](../claude/README.md#token)).

In the shell of a jw session start plain `claude` with `env -u CLAUDE_CONFIG_DIR claude`: otherwise it replaces the config of `claude-worker` with its own until the next `claude-worker` start.

```
~/.local/share/claude-worker/
  CLAUDE.md          -> /nix/store/...-claude-config/CLAUDE.md
  agents/, skills/   -> /nix/store/...-claude-config/...
  settings.json      -> /nix/store/...-claude-config/settings.json
  sessions           -> <claude's dataDir>/sessions
  projects           -> <claude's dataDir>/projects
```
