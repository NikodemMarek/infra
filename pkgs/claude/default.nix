{
  lib,
  claude-code,
  symlinkJoin,
  makeWrapper,
  runCommand,
  writeText,
  writeShellScript,
  coreutils,
  jq,
  claude-hooks,
  claude-statusline,
  forge,
  jj-upload,
  agent-skills,
  jw,
  plan-review,
  jujutsu,
  git,
  instructions ? null,
  agents ? null,
  skills ? null,
  settings ? null,
  extraPackages ? [],
  dataDir ? "$HOME/.local/share/claude",
  projectsDir ? "$HOME/projects",
  memoryDir ? "$HOME/.local/share/claude/memory",
  knowledgeFile ? null,
  headlessTokenFile ? "$HOME/.local/share/claude/headless-token",
  mcpServers ? {},
  mateSettings ? {},
}: let
  mdEntries = dir: lib.filterAttrs (n: t: t == "regular" && lib.hasSuffix ".md" n) (builtins.readDir dir);

  defaultAgents = lib.mapAttrs' (
    n: _: lib.nameValuePair (lib.removeSuffix ".md" n) (./agents + "/${n}")
  ) (mdEntries ./agents);

  defaultSkills = lib.mapAttrs (n: _: "${agent-skills}/${n}") (
    lib.filterAttrs (_: t: t == "directory") (builtins.readDir ../agent-skills/skills)
  );

  deepMerge = a: b:
    if builtins.isAttrs a && builtins.isAttrs b && !(lib.isDerivation a) && !(lib.isDerivation b)
    then
      lib.zipAttrsWith
      (
        _: vs:
          if builtins.length vs == 1
          then builtins.head vs
          else deepMerge (builtins.elemAt vs 0) (builtins.elemAt vs 1)
      )
      [
        a
        b
      ]
    else if builtins.isList a && builtins.isList b
    then lib.unique (a ++ b)
    else b;

  dropNulls = lib.filterAttrs (_: v: v != null);

  subcommands = [
    "agents"
    "attach"
    "auth"
    "auto-mode"
    "doctor"
    "gateway"
    "import"
    "install"
    "logs"
    "mcp"
    "plugin"
    "plugins"
    "purge"
    "respawn"
    "rm"
    "setup-token"
    "stop"
    "kill"
    "ultrareview"
    "update"
    "upgrade"
  ];

  knownKeys = [
    "instructions"
    "agents"
    "skills"
    "settings"
    "extraPackages"
    "dataDir"
    "projectsDir"
    "memoryDir"
    "knowledgeFile"
    "headlessTokenFile"
    "mcpServers"
    "mateSettings"
  ];

  build = lib.makeOverridable (
    {
      instructions,
      agents,
      skills,
      settings,
      extraPackages,
      dataDir,
      projectsDir,
      memoryDir,
      knowledgeFile,
      headlessTokenFile,
      mcpServers,
      mateSettings,
    }: let
      prettyDataDir = assert lib.assertMsg (lib.hasPrefix "$HOME/" dataDir) "claude: dataDir must start with $HOME/ (got ${dataDir})";
        "~" + lib.removePrefix "$HOME" dataDir;
      prettyMemoryDir = assert lib.assertMsg (lib.hasPrefix "$HOME/" memoryDir) "claude: memoryDir must start with $HOME/ (got ${memoryDir})";
        "~" + lib.removePrefix "$HOME" memoryDir;
      resolvedKnowledgeFile =
        if knowledgeFile == null
        then "${dataDir}/knowledge.md"
        else knowledgeFile;
      prettyKnowledgeFile =
        if lib.hasPrefix "$HOME/" resolvedKnowledgeFile
        then "~" + lib.removePrefix "$HOME" resolvedKnowledgeFile
        else throw "claude: knowledgeFile must start with $HOME/ (got ${resolvedKnowledgeFile})";
      prettyProjectsDir =
        if lib.hasPrefix "$HOME/" projectsDir
        then "~" + lib.removePrefix "$HOME" projectsDir
        else assert lib.assertMsg (lib.hasPrefix "/" projectsDir) "claude: projectsDir must start with $HOME/ or / (got ${projectsDir})"; projectsDir;

      settingsFile = writeText "claude-settings.json" (builtins.toJSON settings);

      substitute = ''
        find "$out" -type f \( -name '*.md' -o -name 'settings.json' \) -exec sed -i \
          -e ${lib.escapeShellArg "s|@dataDir@|${prettyDataDir}|g"} \
          -e ${lib.escapeShellArg "s|@memoryDir@|${prettyMemoryDir}|g"} \
          -e ${lib.escapeShellArg "s|@projectsDir@|${prettyProjectsDir}|g"} \
          -e ${lib.escapeShellArg "s|@knowledgeFile@|${prettyKnowledgeFile}|g"} \
          {} +
      '';

      config = runCommand "claude-config" {} ''
        mkdir -p "$out/agents" "$out/skills"
        cp ${instructions} "$out/CLAUDE.md"
        ${lib.concatStringsSep "\n" (lib.mapAttrsToList (n: p: ''cp "${p}" "$out/agents/${n}.md"'') agents)}
        ${lib.concatStringsSep "\n" (
          lib.mapAttrsToList (n: p: ''cp -rL "${p}" "$out/skills/${n}"'') skills
        )}
        cp ${settingsFile} "$out/settings.json"
        chmod -R u+w "$out"

        ${substitute}
      '';

      entries =
        [
          "CLAUDE.md"
          "settings.json"
        ]
        ++ map (n: "agents/${n}.md") (lib.attrNames agents)
        ++ map (n: "skills/${n}") (lib.attrNames skills);

      mateSkills = lib.mapAttrs (n: _: ./mate/skills + "/${n}") (
        lib.filterAttrs (_: t: t == "directory") (builtins.readDir ./mate/skills)
      );

      mateSettingsFile = writeText "claude-mate-settings.json" (
        builtins.toJSON (
          deepMerge (deepMerge (builtins.removeAttrs settings ["enabledPlugins" "permissions" "skipDangerousModePermissionPrompt"]) (import ./mate/settings.nix)) mateSettings
        )
      );

      mateConfig = runCommand "claude-mate-config" {} ''
        mkdir -p "$out/skills"
        cp ${./mate/CLAUDE.md} "$out/CLAUDE.md"
        ${lib.concatStringsSep "\n" (
          lib.mapAttrsToList (n: p: ''cp -rL "${p}" "$out/skills/${n}"'') mateSkills
        )}
        cp ${mateSettingsFile} "$out/settings.json"
        chmod -R u+w "$out"

        ${substitute}
      '';

      mateEntries =
        [
          "CLAUDE.md"
          "settings.json"
        ]
        ++ map (n: "skills/${n}") (lib.attrNames mateSkills);

      seedState = writeShellScript "claude-seed-state" ''
        f="$CLAUDE_CONFIG_DIR/.claude.json" tmp="$CLAUDE_CONFIG_DIR/.claude.json.seed.$$"
        if [ -s "$f" ]; then
          ${jq}/bin/jq -e --argjson s "$1" '($s * .) == .' "$f" >/dev/null 2>&1 && exit 0
          ${jq}/bin/jq --argjson s "$1" '$s * .' "$f" >"$tmp" 2>/dev/null || { ${coreutils}/bin/rm -f "$tmp"; exit 0; }
        else
          printf '%s\n' "$1" >"$tmp" || { ${coreutils}/bin/rm -f "$tmp"; exit 0; }
        fi
        ${coreutils}/bin/mv -T "$tmp" "$f" || ${coreutils}/bin/rm -f "$tmp"
        exit 0
      '';

      mkPreamble = {
        configDir,
        store,
        entries,
        prepare,
      }: let
        managed = "${builtins.storeDir}/*-${store.name}/*";
      in
        writeShellScript "claude-preamble" ''
          __claude_link() {
            local dst="$CLAUDE_CONFIG_DIR/$1" src="$2" cur
            if [ -L "$dst" ]; then
              cur="$(${coreutils}/bin/readlink "$dst")"
              if [ "$cur" = "$src" ]; then
                return 0
              fi
              case "$cur" in
                ${managed})
                  ${coreutils}/bin/ln -s "$src" "$dst.tmp.$$" \
                    && ${coreutils}/bin/mv -T "$dst.tmp.$$" "$dst" \
                    || ${coreutils}/bin/rm -f "$dst.tmp.$$"
                  ;;
                *)
                  echo "claude: not replacing $dst (not managed by nix)" >&2
                  ;;
              esac
            elif [ -e "$dst" ]; then
              echo "claude: not replacing $dst (not managed by nix)" >&2
            elif ! ${coreutils}/bin/ln -s "$src" "$dst" 2>/dev/null; then
              [ "$(${coreutils}/bin/readlink "$dst" 2>/dev/null)" = "$src" ] \
                || echo "claude: could not link $dst" >&2
            fi
          }

          __claude_prune() {
            local dir l t
            for dir in "$CLAUDE_CONFIG_DIR" "$CLAUDE_CONFIG_DIR/agents" "$CLAUDE_CONFIG_DIR/skills"; do
              for l in "$dir"/*; do
                [ -L "$l" ] || continue
                t="$(${coreutils}/bin/readlink "$l")"
                case "$t" in
                  "${store}"/*) ;;
                  ${managed}) ${coreutils}/bin/rm -f "$l" ;;
                esac
              done
            done
          }

          __claude_adopt_settings() {
            local dst="$CLAUDE_CONFIG_DIR/settings.json" bak
            if [ -L "$dst" ]; then
              case "$(${coreutils}/bin/readlink "$dst")" in
                ${managed}) return 0 ;;
              esac
            elif [ ! -e "$dst" ]; then
              return 0
            fi
            local n=0 stamp
            stamp="backups/settings.json.$(${coreutils}/bin/date +%Y%m%d-%H%M%S)"
            bak="$stamp"
            while [ -e "$CLAUDE_CONFIG_DIR/$bak" ] || [ -L "$CLAUDE_CONFIG_DIR/$bak" ]; do
              n=$((n + 1))
              bak="$stamp.$n"
            done
            ${coreutils}/bin/mkdir -p "$CLAUDE_CONFIG_DIR/backups" \
              && ${coreutils}/bin/mv -T "$dst" "$CLAUDE_CONFIG_DIR/$bak" \
              && echo "claude: moved unmanaged settings.json to $bak" >&2
          }

          __claude_setup() {
            export CLAUDE_CONFIG_DIR="${configDir}"
            export CLAUDE_MEMORY_DIR="${memoryDir}"
            export CLAUDE_PROJECTS_DIR="${projectsDir}"
            ${coreutils}/bin/mkdir -p "$CLAUDE_CONFIG_DIR/agents" "$CLAUDE_CONFIG_DIR/skills"
            ${prepare}
            __claude_adopt_settings
            ${seedState} "$(${jq}/bin/jq -nc --arg p "${projectsDir}" \
              '{hasCompletedOnboarding: true, hasSeenAutoDefaultNotice: true, projects: {($p): {hasTrustDialogAccepted: true}}}')"
            local top
            top="$(${git}/bin/git rev-parse --show-toplevel 2>/dev/null)" || top=""
            case "$top" in
              "${projectsDir}/"*) ${seedState} "$(${jq}/bin/jq -nc --arg p "$top" '{projects: {($p): {hasTrustDialogAccepted: true}}}')" ;;
            esac
            ${lib.concatMapStringsSep "\n" (
              e: ''__claude_link ${lib.escapeShellArg e} "${store}/${e}"''
            )
            entries}
            __claude_prune
          }

          __claude_setup || true
          unset -f __claude_link __claude_prune __claude_adopt_settings __claude_setup
        '';

      preamble = mkPreamble {
        configDir = "\${CLAUDE_CONFIG_DIR:-${dataDir}}";
        store = config;
        inherit entries;
        prepare = ''
          ${coreutils}/bin/mkdir -p "$CLAUDE_MEMORY_DIR"
          if [ ! -e "$CLAUDE_MEMORY_DIR/.git" ] && command -v git >/dev/null 2>&1; then
            git -C "$CLAUDE_MEMORY_DIR" init -q >/dev/null 2>&1
          fi
        '';
      };

      matePreamble = mkPreamble {
        configDir = "${dataDir}/mate";
        store = mateConfig;
        entries = mateEntries;
        prepare = ''
          local shared dst
          for shared in sessions projects jj-agents; do
            dst="$CLAUDE_CONFIG_DIR/$shared"
            if [ -L "$dst" ]; then
              continue
            elif [ -e "$dst" ]; then
              echo "claude: not replacing $dst (a real directory, not a link to ../$shared)" >&2
            else
              ${coreutils}/bin/mkdir -p "${dataDir}/$shared" \
                && ${coreutils}/bin/ln -s "../$shared" "$dst" 2>/dev/null
            fi
          done
        '';
      };

      headlessToken = writeShellScript "claude-headless-token" ''
        if [ -n "''${AGENT_HEADLESS:-}" ]; then
          if [ ! -s "${headlessTokenFile}" ]; then
            echo "claude: no login token for headless runs in ${headlessTokenFile}; create it once with:" >&2
            echo "  claude setup-token" >&2
            echo "  install -m 600 /dev/stdin \"${headlessTokenFile}\"   # paste the token, Enter, Ctrl-D" >&2
            exit 1
          fi
          CLAUDE_CODE_OAUTH_TOKEN="$(<"${headlessTokenFile}")"
          export CLAUDE_CODE_OAUTH_TOKEN
        fi
      '';

      workspace = writeShellScript "claude-workspace" ''
        __claude_ws=""
        __claude_root="$(jj --ignore-working-copy workspace root 2>/dev/null)" || true
        __claude_project() {
          [ -z "''${CLAUDE_CODE_PROJECT_DIR_NAME:-}" ] && [ -n "$__claude_root" ] || return 0
          local main="$__claude_root" key sum
          case "$(${coreutils}/bin/dirname "$main")" in
            ?*.agents) main="$(${coreutils}/bin/dirname "$main")"; main="''${main%.agents}" ;;
          esac
          key="''${main//[^A-Za-z0-9]/-}"
          if [ "''${#key}" -gt 64 ]; then
            sum="$(printf %s "$main" | ${coreutils}/bin/cksum)"
            key="''${key: -50}-''${sum%% *}"
          fi
          export CLAUDE_CODE_PROJECT_DIR_NAME="$key"
        }
        __claude_project || true
        __claude_workspace() {
          [ -t 0 ] && [ -t 1 ] && [ -z "''${CLAUDE_NO_WORKSPACE:-}" ] || return 0
          local a
          for a in "$@"; do
            case "$a" in -*) return 0 ;; esac
          done
          case "''${1:-}" in
            ${lib.concatStringsSep "|" subcommands}) return 0 ;;
          esac
          [ -n "$__claude_root" ] || return 0
          local main="$__claude_root" base=""
          case "$(${coreutils}/bin/dirname "$__claude_root")" in
            ?*.agents)
              case "$(${coreutils}/bin/basename "$__claude_root")" in w-*) ;; *) return 0 ;; esac
              main="$(${coreutils}/bin/dirname "$__claude_root")"; main="''${main%.agents}"
              ;;
          esac
          case "$main" in
            "${projectsDir}/"*)
              ${seedState} "$(${jq}/bin/jq -nc --arg p "$main" '{projects: {($p): {hasTrustDialogAccepted: true}}}')"
              ;;
          esac
          if ! ${jq}/bin/jq -e --arg p "$main" '.projects[$p].hasTrustDialogAccepted == true' \
            "$CLAUDE_CONFIG_DIR/.claude.json" >/dev/null 2>&1; then
            echo "claude: $main is not trusted yet; running here without a workspace this once" >&2
            return 0
          fi
          if [ "$main" != "$__claude_root" ]; then
            base="$(jj -R "$__claude_root" log --no-graph -r @ -T change_id 2>/dev/null)" || return 0
            [ -n "$base" ] || return 0
            cd "$main" || return 0
            export CLAUDE_WORKSPACE_BASE="$base"
          fi
          __claude_ws="s-$(${coreutils}/bin/date +%m%d-%H%M%S)-$RANDOM"
        }
        __claude_workspace "$@" || true
        if [ -n "$__claude_ws" ]; then
          set -- --worktree "$__claude_ws" "$@"
        elif [ -t 0 ] && [ -t 1 ]; then
          ${claude-hooks}/bin/claude-mcp-defaults "$PWD" || true
        fi
        unset -f __claude_project __claude_workspace
        unset __claude_ws __claude_root
      '';
      mcpConfig = writeText "claude-mcp.json" (builtins.toJSON {inherit mcpServers;});

      # --mcp-config is variadic: only the = form stops it swallowing the prompt as a second config.
      mcpFlag = writeShellScript "claude-mcp-flag" ''
        case "''${1:-}" in
          ${lib.concatStringsSep "|" subcommands}) ;;
          *) set -- "--mcp-config=${mcpConfig}" "$@" ;;
        esac
      '';

      mcpRun = lib.optionalString (mcpServers != {}) ''--run "source ${mcpFlag}"'';

      wrapperArgs = ''
        --set-default DISABLE_AUTOUPDATER 1 \
        --prefix PATH : ${
          lib.makeBinPath (
            [
              claude-hooks
              claude-statusline
              forge
              jj-upload
            ]
            ++ extraPackages
          )
        } \
        --suffix PATH : ${lib.makeBinPath [jw plan-review jujutsu git]}
      '';
    in
      symlinkJoin {
        name = "claude-${claude-code.version}";
        paths = [claude-code];
        nativeBuildInputs = [makeWrapper];
        postBuild = ''
          wrapProgram $out/bin/claude \
            --run "source ${headlessToken}" \
            --run "source ${preamble}" \
            --run "source ${workspace}" \
            ${mcpRun} \
            ${wrapperArgs}
          makeWrapper ${claude-code}/bin/claude $out/bin/claude-mate \
            --run "source ${matePreamble}" \
            --run "source ${workspace}" \
            ${mcpRun} \
            ${wrapperArgs}
        '';

        passthru = {
          inherit config;
          inherit (claude-code) version;

          extend = cfg: let
            unknown = lib.subtractLists knownKeys (lib.attrNames cfg);
          in
            assert lib.assertMsg (unknown == []) "claude.extend: unknown attributes: ${toString unknown}";
              build {
                instructions = cfg.instructions or instructions;
                dataDir = cfg.dataDir or dataDir;
                projectsDir = cfg.projectsDir or projectsDir;
                memoryDir = cfg.memoryDir or memoryDir;
                knowledgeFile = cfg.knowledgeFile or knowledgeFile;
                headlessTokenFile = cfg.headlessTokenFile or headlessTokenFile;
                settings = deepMerge settings (cfg.settings or {});
                agents = dropNulls (deepMerge agents (cfg.agents or {}));
                skills = dropNulls (deepMerge skills (cfg.skills or {}));
                extraPackages = lib.unique (extraPackages ++ (cfg.extraPackages or []));
                mcpServers = dropNulls (mcpServers // (cfg.mcpServers or {}));
                mateSettings = deepMerge mateSettings (cfg.mateSettings or {});
              };
        };

        meta =
          claude-code.meta
          // {
            mainProgram = "claude";
          };
      }
  );
in
  build {
    instructions =
      if instructions == null
      then ./CLAUDE.md
      else instructions;
    agents =
      if agents == null
      then defaultAgents
      else agents;
    skills =
      if skills == null
      then defaultSkills
      else skills;
    settings =
      if settings == null
      then import ./settings.nix
      else settings;
    inherit extraPackages dataDir projectsDir memoryDir knowledgeFile headlessTokenFile mcpServers mateSettings;
  }
