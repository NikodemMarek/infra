# claude config

`pkgs.claude`: a wrapped `claude` (Claude Code) with the whole config bundled in the Nix store: `CLAUDE.md`, agents, skills, settings, hook scripts and the statusline. It runs without [`jw`](../jw/README.md). The variant jw starts is built from it in [`pkgs/claude-worker`](../claude-worker/README.md), the first mate in [`pkgs/claude-mate`](../claude-mate/README.md).

```sh
nix build .#claude                                # build it (from the repo root)
./result/bin/claude                               # try it
```

## Layout

- `pkgs/claude/` - the wrapper (`default.nix`), `CLAUDE.md`, `agents/*.md`, `settings.nix` (rendered to `settings.json`), `permissions.nix` (imported by `settings.nix`) and this README
- `pkgs/agent-skills/skills/` - `*/SKILL.md`, tool-agnostic skills shared by Claude and other tools (`jj`, `atomic-commits`, `commit`, `drill-me`, `review-comments` for draft review comments); `claude` takes them from the `agent-skills` package
- `pkgs/jj-upload`, `pkgs/claude-hooks`, `pkgs/claude-statusline`, `pkgs/agent-skills` - the other tools
- `pkgs/default.nix` - registers `claude` and the tools; `overlays/default.nix` exposes them as the `additions` overlay and `flake.nix` exports them as `packages`

`@dataDir@`, `@knowledgeFile@` and `@knowledgeDir@` (its directory) in the markdown files and the settings are substituted at build time. `knowledgeFile` (default `$dataDir/knowledge.md`) is the cross-repo knowledge file `CLAUDE.md` imports: edits are allowed without asking.

The wrapper takes `claude-hooks`, `claude-statusline` and `forge` from the package set (`callPackage`) and puts them on its `PATH`, so overriding any of them propagates into `claude`. `jj` and `git` go at the end of `PATH`, so the host's own win; `jj upload` needs `pkgs.jujutsu` of this flake on the host. Its default skills come from `agent-skills` the same way. `pkgs/default.nix` passes `null` for `instructions`, `agents`, `skills` and `settings` so that callPackage never injects a same-named package and the bundled defaults are used.

`@knowledgeDir@/topics/*.md` are topic files the knowledge file points to; sessions read them when a task needs them and may edit them like the knowledge file.

## Using it in this flake

On a NixOS host `pkgs` already has the `additions` overlay (see `flake.nix`), so just add the package, as `host/yenn/nikodem.nix` does:

```nix
environment.systemPackages = [
  pkgs.claude
  pkgs.jujutsu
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
          environment.systemPackages = [ pkgs.claude pkgs.jujutsu ];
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

On launch the wrapper uses `CLAUDE_CONFIG_DIR` (default: the package's `dataDir`, `$HOME/.local/share/claude`).

```
~/.local/share/claude/
  CLAUDE.md          -> /nix/store/...-claude-config/CLAUDE.md
  agents/<name>.md   -> /nix/store/...-claude-config/agents/<name>.md
  skills/<name>      -> /nix/store/...-claude-config/skills/<name>
  settings.json      -> /nix/store/...-claude-config/settings.json (read-only)
  backups/           unmanaged settings.json files moved aside on launch
  ...                sessions, credentials, etc. (claude's own state)
```

`.claude.json` (claude's own state) gets `hasCompletedOnboarding`, `hasSeenAutoDefaultNotice` and `projects.<path>.hasTrustDialogAccepted` for `trustedDir` (default `$HOME/sessions`) added when missing, so a fresh data dir skips the first-run screens (theme picker, security notes, terminal setup), the auto mode notice and the trust prompt there; existing values are kept. Claude stops the trust lookup at the repo root, so the jj repo claude is launched in is trusted on its own when it is below `trustedDir`. Interactive `claude` logs in with `/login`, unless built with `alwaysUseToken` (see [Token](#token)).

Managed entries are symlinks refreshed on every launch; stale ones from older builds are pruned. Real files or foreign symlinks are never overwritten (a warning is printed), except `settings.json`, which is moved to `backups/` first.

With `sharedDataDir` (default unset) every launch whose config dir is `dataDir` also trusts it and links its `sessions` and `projects` to the ones in `sharedDataDir`, so both share one session registry and one transcript store. A link pointing elsewhere is replaced; a real directory in the way is left alone with a warning.

`dataDir` and `sharedDataDir` start with `$HOME/` or `/` (checked at build time). With an absolute `dataDir` set `knowledgeFile` too, which must be under `$HOME/`, and give jw the same directory (`jw.override {claudeConfigDir = ...;}`). Variants (e.g. different `extend` results) sharing one `dataDir` re-link each other's entries on every launch; give a variant its own `dataDir` to run them side by side.

## Token

Every run of a variant built with `alwaysUseToken` ([`claude-worker`](../claude-worker/README.md), the [first mate](../claude-mate/README.md)) reads a long-lived token from `tokenFile` (default `$HOME/.local/share/claude/headless-token`, shell-expanded) and passes it as `CLAUDE_CODE_OAUTH_TOKEN` (already set in the environment, it is kept and the file is not read), which claude never refreshes or writes; the variant refuses to start without either. Many parallel turns sharing one refreshed `.credentials.json` can race, and a headless turn cannot ask anyone to log in again. Plain `claude` never uses the token. Create the token from any logged-in `claude` with `claude setup-token`; it lasts about a year. On `yenn` it is the host secret `yenn/CLAUDE_CODE_OAUTH_TOKEN` (project `hosts`), which `host/yenn/nikodem.nix` passes as `tokenFile`: store the token there and run `host-switch`. Elsewhere put it in the default file: `install -m 600 /dev/stdin ~/.local/share/claude/headless-token`, paste the token, Enter, Ctrl-D.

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

`extend` accepts `instructions`, `agents`, `skills`, `settings`, `extraPackages`, `dataDir`, `sharedDataDir`, `trustedDir`, `knowledgeFile`, `tokenFile` and `alwaysUseToken` (other names fail with an error). It deep-merges `settings`, `agents` and `skills` (attrsets recurse, lists such as `permissions.allow` are concatenated and deduplicated), concatenates `extraPackages`, and replaces `instructions` / `dataDir` / `sharedDataDir` / `trustedDir` / `knowledgeFile` / `tokenFile` / `alwaysUseToken`. A `null` agent/skill removes it: `claude.extend { skills.atomic-commits = null; }`. The result carries `extend` again, so layers chain, and still supports `.override { ... }`, which replaces `instructions` / `agents` / `skills` / `settings` wholesale instead.

The result also exposes the resolved `settings`, `dataDir` and `knowledgeFile`, plus `config`, `tokenFile`, `requireToken` (a script that fails with instructions when the token file is missing or empty) and `version`.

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
