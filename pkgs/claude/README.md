# claude config

`pkgs.claude`: a wrapped `claude` (Claude Code) with the whole config bundled in the Nix store: `CLAUDE.md`, agents, skills, settings, hook scripts and the statusline, plus a separate config for the first mate (`claude-mate`).

```sh
nix build .#claude                                # build it (from the repo root)
./result/bin/claude                               # try it
```

## Layout

- `pkgs/claude/` - the wrapper (`default.nix`), `CLAUDE.md` (the coordinators', their workers' and subagents'), `agents/*.md`, `settings.nix` (rendered to `settings.json`), `permissions.nix` (imported by `settings.nix`), `mate/` (the first mate's own `CLAUDE.md`, `settings.nix` and `skills/`, see "First mate") and this README
- `pkgs/agent-skills/skills/` - `*/SKILL.md`, tool-agnostic skills shared by Claude and other tools (`jj`, `atomic-commits`, `commit`, `drill-me`, `visual-plan`, `review-comments` for draft review comments, `coordinator` for the main session); `claude` takes them from the `agent-skills` package
- `pkgs/jj-upload`, `pkgs/claude-hooks`, `pkgs/claude-statusline`, `pkgs/agent-skills` - the other tools
- `pkgs/default.nix` - registers `claude` and the tools; `overlays/default.nix` exposes them as the `additions` overlay and `flake.nix` exports them as `packages`

`@memoryDir@`, `@dataDir@`, `@projectsDir@` and `@knowledgeFile@` in the markdown files and the settings are substituted at build time. `knowledgeFile` (default `$dataDir/knowledge.md`) is the cross-repo knowledge file `CLAUDE.md` imports: edits are allowed without asking.

The wrapper takes `claude-hooks`, `claude-statusline`, `forge` and `jj-upload` from the package set (`callPackage`) and puts them on its `PATH`, so overriding any of them propagates into `claude`. `jw`, `jj` and `git`, which the workspace hooks (`jw hook`) need, and `plan-review` (for the `visual-plan` skill) go at the end of `PATH`, so the host's own win. Its default skills come from `agent-skills` the same way. `pkgs/default.nix` passes `null` for `instructions`, `agents`, `skills` and `settings` so that callPackage never injects a same-named package and the bundled defaults are used.

## Using it in this flake

On a NixOS host `pkgs` already has the `additions` overlay (see `flake.nix`), so just add the package, as `host/yenn/nikodem.nix` does:

```nix
environment.systemPackages = [
  pkgs.claude
  pkgs.jj-upload
];
```

`claude-code` is unfree; the flake's `pkgs` allows it.

## Using it from another flake

Add this repo as an input and apply its `additions` overlay to **your own** nixpkgs:

```nix
{
  inputs = {
    nixpkgs.url = "nixpkgs/nixos-unstable";
    dotfiles.url = "github:NikodemMarek/dotfiles";
  };

  outputs = { nixpkgs, dotfiles, ... }: {
    nixosConfigurations.myhost = nixpkgs.lib.nixosSystem {
      modules = [
        ({ pkgs, ... }: {
          nixpkgs.overlays = [ dotfiles.overlays.additions ];
          nixpkgs.config.allowUnfreePredicate =
            p: builtins.elem (nixpkgs.lib.getName p) [ "claude-code" "claude" ];
          environment.systemPackages = [ pkgs.claude pkgs.jj-upload ];
        })
      ];
    };
  };
}
```

(The same overlay works in `import nixpkgs { overlays = [ ... ]; }` for home-manager or a plain `packages` output.) After changing this repo, `nix flake update dotfiles` in that flake and rebuild.

Use the overlay, not `dotfiles.packages.<system>.claude`: the overlay builds the package with `callPackage` from your package set, so overrides you apply to nixpkgs or to other overlays (`claude-code`, `claude-hooks`, ...) propagate into it. `packages.*` are already built against this repo's nixpkgs and can't take overrides.

## Settings

`settings.nix` (hooks, statusLine, plugins, `effortLevel`, `theme`, ...; `permissions` live in `permissions.nix`) is rendered to JSON in the store and `$CLAUDE_CONFIG_DIR/settings.json` is a **read-only** symlink to it.

- In-session changes (`/theme`, `/config`, `/plugin`, "don't ask again" permission answers) apply only to the current session and are not persisted.
- To persist a change, edit `settings.nix` (or `permissions.nix`), or use `extend { settings = ...; }` from another layer (see below).
- Project `.claude/settings.json` and `.claude/settings.local.json` work as usual.
- An existing real `settings.json` (or a symlink not managed by Nix) is moved to `$CLAUDE_CONFIG_DIR/backups/settings.json.<YYYYmmdd-HHMMSS>` on first launch (a one-line notice is printed) and replaced by the link.

## Other tools

`agent-skills` holds the shared skills (`pkgs/agent-skills/skills/`) in the Agent Skills `SKILL.md` format: `$out/<name>/SKILL.md`. Link its entries into the skills directory of OpenCode (`~/.config/opencode/skills/`) or Antigravity, e.g. with home-manager:

```nix
xdg.configFile."opencode/skills".source = "${pkgs.agent-skills}";
```

Claude-only frontmatter (`allowed-tools`, and `disable-model-invocation` in `commit` and `drill-me`) is ignored by other tools.
## Data dir

On launch the wrapper uses `CLAUDE_CONFIG_DIR` (default: the package's `dataDir`, `$HOME/.local/share/claude`) and sets `CLAUDE_MEMORY_DIR` to the package's `memoryDir` (default `$HOME/.local/share/claude/memory`; always, a value from the environment is overwritten, since the knowledge `@import` and the permission rules have that path baked in) and `CLAUDE_PROJECTS_DIR` (the package's `projectsDir`, where `claude-guard-writes` lets agents write to other repos). The memory dir is `git init`ed if it is not a repo yet.

```
~/.local/share/claude/
  CLAUDE.md          -> /nix/store/...-claude-config/CLAUDE.md
  agents/<name>.md   -> /nix/store/...-claude-config/agents/<name>.md
  skills/<name>      -> /nix/store/...-claude-config/skills/<name>
  settings.json      -> /nix/store/...-claude-config/settings.json (read-only)
  backups/           unmanaged settings.json files moved aside on launch
  memory/            `memoryDir` (default location): the memory repo (a git repo, not managed by Nix, committed by hand): the knowledge
                     file, tools.md and the org/ playbooks; private/ is the user's
  ...                sessions, credentials, etc. (claude's own state)
```

`.claude.json` (claude's own state) gets `hasCompletedOnboarding`, `hasSeenAutoDefaultNotice` and `projects.<path>.hasTrustDialogAccepted` for `projectsDir` (default `$HOME/projects`) added when missing, so a fresh data dir skips the first-run screens (theme picker, security notes, terminal setup), the auto mode notice and the trust prompt there; existing values are kept. Claude stops the trust lookup at the git root, so the git repo claude is launched in (and the main repo of a `w-*` workspace) is trusted on its own when it is below `projectsDir`. Log in with `/login`.

Managed entries are symlinks refreshed on every launch; stale ones from older builds are pruned. Real files or foreign symlinks are never overwritten (a warning is printed), except `settings.json`, which is moved to `backups/` first.

`dataDir` is shell-expanded at runtime and must start with `$HOME/` (checked at build time; the markdown prose shows it as `~/...`). Variants (e.g. different `extend` results) sharing one `dataDir` re-link each other's entries on every launch; give a variant its own `dataDir` to run them side by side. `memoryDir` follows the same rules (shell-expanded, `$HOME/` prefix) and is independent of `dataDir`: variants with different `dataDir`s can share one memory repo.

## First mate

The same package also installs `bin/claude-mate`, the entry point of the first mate (the supervisor session `jw mate` runs). It always uses `CLAUDE_CONFIG_DIR=<dataDir>/mate` (ignoring the environment) and is built from the same inputs, so `extend` reaches it too.

```
~/.local/share/claude/mate/
  CLAUDE.md          -> /nix/store/...-claude-mate-config/CLAUDE.md (from pkgs/claude/mate/, standalone)
  settings.json      -> /nix/store/...-claude-mate-config/settings.json
  skills/afk         -> /nix/store/...-claude-mate-config/skills/afk
  skills/bearings    -> /nix/store/...-claude-mate-config/skills/bearings
  sessions           -> ../sessions
  projects           -> ../projects
  jj-agents          -> ../jj-agents
```

- The settings are the coordinator's without `enabledPlugins` and `permissions`, plus `mate/settings.nix`: an allow list in `dontAsk` mode (bypass disabled; jw starts the mate without `--permission-mode`), so anything not listed is denied without a prompt: `jw`, `tm`, `plan-review list` and `plan-review ask` (the one standing questions page, `--remove` and `--list` included), `curl -s` of the dashboard snapshot (for `/bearings`), `systemctl --user` list-timers/status/is-active, read-only jj/glab/gh/forge status, `cd` and plain reads, and Edit/Write only under `memoryDir` and `~/.local/state/mate` (the `/afk` file). Claude Code also denies loops, redirects to files and shell variables other than `$HOME` there, so a SessionStart hook prints the session name for the mate to use literally. It has no agents and only the skills in `mate/skills/`. A host's `extend { mateSettings = ...; }` is deep-merged on top of that (lists such as `permissions.allow` are appended), e.g. to allow its MCP tools.
- `sessions`, `projects` and `jj-agents` are relative links into the coordinator's dir, so both roles share one session registry and one transcript store (jw reads them from there). A real directory in the way is left alone with a warning.
- The login is not linked: the mate has its own claude.ai login in `<dataDir>/mate/.credentials.json` (claude replaces that file on every token refresh, so sharing it would log the coordinators out), and Remote Control refuses a `setup-token` login. Log in once with `claude-mate auth login`, or `/login` in the mate. Never point `claude` at the mate's dir (`CLAUDE_CONFIG_DIR=…/mate claude`): it swaps the mate's settings, agents and skills for the coordinators', and `claude-mate` won't swap them back.
- The launch does not touch the memory dir, but exports `CLAUDE_MEMORY_DIR` and `CLAUDE_PROJECTS_DIR` like `claude`, and uses the same workspace logic.

## Headless runs

Headless sessions (jw workers, `claude -p` with `AGENT_HEADLESS` set) read a long-lived token from `headlessTokenFile` (default `$HOME/.local/share/claude/headless-token`, shell-expanded) and pass it as `CLAUDE_CODE_OAUTH_TOKEN`, which claude never refreshes or writes; `claude` refuses to start a headless run without it. Many parallel turns sharing one refreshed `.credentials.json` can race, and a headless turn cannot ask anyone to log in again. Interactive `claude` is unaffected. Create the token from any logged-in `claude` with `claude setup-token`; it lasts about a year. On `yenn` it is the host secret `yenn/CLAUDE_CODE_OAUTH_TOKEN` (project `hosts`), which `host/yenn/nikodem.nix` passes as `headlessTokenFile`: store the token there and run `host-switch`. Elsewhere put it in the default file: `install -m 600 /dev/stdin ~/.local/share/claude/headless-token`, paste the token, Enter, Ctrl-D.

## Migrating from ~/.claude

1. Quit all running claude sessions.
2. `mv ~/.claude ~/.local/share/claude`
3. `mv ~/.claude.json ~/.local/share/claude/.claude.json`
4. Remove the old symlinks to a previous config (e.g. `CLAUDE.md`, `agents/*`, `skills/*`, `settings.json`, hook scripts under `~/.local/share/claude`).
5. A previous memory repo must become the memory dir itself, not a subdirectory of it. Before the first launch: `mv <old memory repo> ~/.local/share/claude/memory`. If the wrapper already created `memory/`: `rm -rf ~/.local/share/claude/memory/.git && mv <old memory repo>/* <old memory repo>/.git ~/.local/share/claude/memory/`.
6. Add `claude` and `jj-upload` to your system packages (see above) and rebuild.

## Extending

`extend` builds a new `claude` with extra config layered on top, so another layer (e.g. a work or private flake) can add its own skills, agents and permission rules without touching this repo:

```nix
let
  claude = pkgs.claude.extend {
    skills.changelog = ./skills/changelog;
    settings.permissions.allow = [ "mcp__grafana__query_loki_stats" ];
    extraPackages = [ pkgs.glab ];
  };
in
{
  environment.systemPackages = [ claude ];
}
```

Or as an overlay, so every consumer of `pkgs.claude` gets the extended one (apply it after `additions`):

```nix
final: prev: {
  claude = prev.claude.extend {
    skills.changelog = ./skills/changelog;
    settings.permissions.allow = [ "mcp__grafana__query_loki_stats" ];
  };
}
```

`extend` accepts `instructions`, `agents`, `skills`, `settings`, `mateSettings`, `mcpServers`, `extraPackages`, `dataDir`, `projectsDir`, `memoryDir`, `knowledgeFile` and `headlessTokenFile` (other names fail with an error). It deep-merges `settings`, `mateSettings`, `agents` and `skills` (attrsets recurse, lists such as `permissions.allow` are concatenated and deduplicated), concatenates `extraPackages`, replaces `mcpServers` per server, and replaces `instructions` / `dataDir` / `projectsDir` / `memoryDir` / `knowledgeFile` / `headlessTokenFile`. A `null` agent/skill/MCP server removes it: `claude.extend { skills.atomic-commits = null; }`. The result carries `extend` again, so layers chain, and still supports `.override { ... }`, which replaces `instructions` / `agents` / `skills` / `settings` wholesale instead.

`mcpServers` maps a name to a server object exactly as in `.mcp.json`'s `mcpServers`. The servers reach every session (interactive, `claude-mate`, headless `claude -p` turns) through `--mcp-config` on the command line, not for subcommands (`mcp`, `auth`, `update`, ...). There are none by default, and then the wrappers carry no such flag. Secrets come from `headersHelper` or files read at runtime, never from the store.

## Local/private extensions

Keep private settings, skills or agents out of this repo with a separate flake that takes it as input (see "Using it from another flake" for the overlay and unfree setup):

```nix
{
  inputs = {
    nixpkgs.url = "nixpkgs/nixos-unstable";
    dotfiles.url = "github:NikodemMarek/dotfiles";
  };

  outputs = { nixpkgs, dotfiles, ... }:
    let
      pkgs = import nixpkgs {
        system = "x86_64-linux";
        overlays = [ dotfiles.overlays.additions ];
        config.allowUnfreePredicate = p: builtins.elem (nixpkgs.lib.getName p) [ "claude-code" "claude" ];
      };
    in
    {
      packages.x86_64-linux.default = pkgs.claude.extend {
        skills.team-review = ./skills/team-review;
        settings.permissions.allow = [ "Bash(make lint:*)" ];
      };
    };
}
```

Or do the same inside your system / home-manager flake: apply `dotfiles.overlays.additions`, then `home.packages = [ (pkgs.claude.extend { ... }) ];`.
