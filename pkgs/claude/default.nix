{
  lib,
  claude-code,
  symlinkJoin,
  makeWrapper,
  runCommand,
  writeText,
  writeShellScript,
  writeShellApplication,
  coreutils,
  gnugrep,
  jq,
  shpool,
  util-linux,
  claude-hooks,
  claude-statusline,
  forge,
  jj-upload,
  agent-skills,
  jw,
  dashboard,
  jujutsu,
  git,
  instructions ? null,
  agents ? null,
  skills ? null,
  settings ? null,
  extraPackages ? [],
  dataDir ? "$HOME/.local/share/claude",
  mateDataDir ? "$HOME/.local/share/mate",
  mateStateDir ? "$HOME/.local/state/mate",
  sessionsDir ? "$HOME/sessions",
  knowledgeFile ? null,
  headlessTokenFile ? "$HOME/.local/share/claude/headless-token",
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

  knownKeys = [
    "instructions"
    "agents"
    "skills"
    "settings"
    "extraPackages"
    "dataDir"
    "mateDataDir"
    "mateStateDir"
    "sessionsDir"
    "knowledgeFile"
    "headlessTokenFile"
  ];

  build = lib.makeOverridable (
    {
      instructions,
      agents,
      skills,
      settings,
      extraPackages,
      dataDir,
      mateDataDir,
      mateStateDir,
      sessionsDir,
      knowledgeFile,
      headlessTokenFile,
      claude-hooks,
    }: let
      prettyDataDir = assert lib.assertMsg (lib.hasPrefix "$HOME/" dataDir) "claude: dataDir must start with $HOME/ (got ${dataDir})";
        "~" + lib.removePrefix "$HOME" dataDir;
      prettyMateDataDir = assert lib.assertMsg (lib.hasPrefix "$HOME/" mateDataDir) "claude: mateDataDir must start with $HOME/ (got ${mateDataDir})";
        "~" + lib.removePrefix "$HOME" mateDataDir;
      resolvedKnowledgeFile =
        if knowledgeFile == null
        then "${dataDir}/knowledge.md"
        else knowledgeFile;
      prettyKnowledgeFile =
        if lib.hasPrefix "$HOME/" resolvedKnowledgeFile
        then "~" + lib.removePrefix "$HOME" resolvedKnowledgeFile
        else throw "claude: knowledgeFile must start with $HOME/ (got ${resolvedKnowledgeFile})";
      prettyHomeOrAbsolute = name: dir:
        if lib.hasPrefix "$HOME/" dir
        then "~" + lib.removePrefix "$HOME" dir
        else assert lib.assertMsg (lib.hasPrefix "/" dir) "claude: ${name} must start with $HOME/ or / (got ${dir})"; dir;
      prettySessionsDir = prettyHomeOrAbsolute "sessionsDir" sessionsDir;
      prettyMateStateDir = prettyHomeOrAbsolute "mateStateDir" mateStateDir;
      mateStateRule = lib.optionalString (lib.hasPrefix "/" prettyMateStateDir) "/" + prettyMateStateDir;
      runtimeSessionsDir = "\${JW_SESSIONS_ROOT:-${sessionsDir}}";

      settingsFile = writeText "claude-settings.json" (builtins.toJSON settings);

      substitute = ''
        find "$out" -type f \( -name '*.md' -o -name 'settings.json' \) -exec sed -i \
          -e ${lib.escapeShellArg "s|@dataDir@|${prettyDataDir}|g"} \
          -e ${lib.escapeShellArg "s|@mateDataDir@|${prettyMateDataDir}|g"} \
          -e ${lib.escapeShellArg "s|@mateStateDir@|${prettyMateStateDir}|g"} \
          -e ${lib.escapeShellArg "s|@mateStateRule@|${mateStateRule}|g"} \
          -e ${lib.escapeShellArg "s|@knowledgeDir@|${builtins.dirOf prettyKnowledgeFile}|g"} \
          -e ${lib.escapeShellArg "s|@sessionsDir@|${prettySessionsDir}|g"} \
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
          deepMerge (builtins.removeAttrs settings ["enabledPlugins" "permissions" "skipDangerousModePermissionPrompt"]) (import ./mate/settings.nix)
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
            ${coreutils}/bin/mkdir -p "$CLAUDE_CONFIG_DIR/agents" "$CLAUDE_CONFIG_DIR/skills"
            ${prepare}
            __claude_adopt_settings
            ${seedState} "$(${jq}/bin/jq -nc --arg p "${runtimeSessionsDir}" \
              '{hasCompletedOnboarding: true, hasSeenAutoDefaultNotice: true, projects: {($p): {hasTrustDialogAccepted: true}}}')"
            local top
            top="$(${jujutsu}/bin/jj --ignore-working-copy workspace root 2>/dev/null)" || top=""
            case "$top" in
              "${runtimeSessionsDir}/"*) ${seedState} "$(${jq}/bin/jq -nc --arg p "$top" '{projects: {($p): {hasTrustDialogAccepted: true}}}')" ;;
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
        prepare = "";
      };

      matePreamble = mkPreamble {
        configDir = mateDataDir;
        store = mateConfig;
        entries = mateEntries;
        prepare = ''
          ${seedState} "$(${jq}/bin/jq -nc --arg p "$(cd -P "$CLAUDE_CONFIG_DIR" && pwd)" \
            '{projects: {($p): {hasTrustDialogAccepted: true}}}')"
          local shared dst
          for shared in sessions projects; do
            dst="$CLAUDE_CONFIG_DIR/$shared"
            if [ "$(${coreutils}/bin/readlink "$dst")" = "${dataDir}/$shared" ]; then
              continue
            elif [ -e "$dst" ] && [ ! -L "$dst" ]; then
              echo "claude: not replacing $dst (a real directory, not a link to ${dataDir}/$shared)" >&2
            else
              ${coreutils}/bin/mkdir -p "${dataDir}/$shared" \
                && ${coreutils}/bin/ln -sfnT "${dataDir}/$shared" "$dst" 2>/dev/null
            fi
          done
        '';
      };

      mateRuntimeDir = "\${XDG_RUNTIME_DIR:-/run/user/$(id -u)}";

      mateSession = writeShellApplication {
        name = "mate-session";
        text = ''
          # shellcheck disable=SC1090
          source "$1"
          rm -f -- "$1"
          export PATH="$PATH:${lib.makeBinPath [coreutils gnugrep jq jw util-linux]}"
          unset CLAUDECODE AI_AGENT AGENT_HEADLESS "''${!CLAUDE_@}"
          if [ "''${TERM:-dumb}" = dumb ]; then
            export TERM=xterm-256color
          fi
          export COLORTERM="''${COLORTERM:-truecolor}" SHPOOL_SESSION_NAME=mate
          export AGENT_SESSION=mate CLAUDE_CODE_PROJECT_DIR_NAME=mate

          mkdir -p "${mateDataDir}"
          cd -P "${mateDataDir}"

          projects="${dataDir}/projects"
          has_messages() { grep -qs '"type":"user"' "$@"; }
          newest_conversation() {
            local file newest=""
            for file in "$projects"/mate/*.jsonl; do
              if [ "$file" -nt "$newest" ] && has_messages "$file"; then
                newest=$file
              fi
            done
            basename "$newest" .jsonl
          }

          record=$(jw session get 2>/dev/null) || record='{}'
          id=$(jq -r '.claude_session // empty' <<<"$record")
          [ -n "$id" ] || id=$(newest_conversation)
          resume=()
          if [ -n "$id" ] && has_messages "$projects"/*/"$id.jsonl"; then
            resume=(--resume "$id")
          fi
          jw session set --kind mate --workspace "$PWD" ''${id:+--claude-session "$id"} \
            || echo "mate: no session record: messages and wakes will not arrive" >&2
          exec flock --timeout 5 --close "${mateRuntimeDir}/mate.session.lock" \
            "$MATE_CLAUDE" --setting-sources user "''${resume[@]}"
        '';
      };

      mate = writeShellApplication {
        name = "mate";
        text = ''
          export PATH="$PATH:${lib.makeBinPath [coreutils gnugrep jq jw shpool util-linux]}"

          usage() {
            echo "usage: mate [-d|--detach]"
            echo "Attach to the first mate; when it is not running, resume its conversation or start the first one."
            echo "  -d, --detach  start it in the background"
          }

          shpool_control() {
            timeout --foreground 10 shpool --no-daemonize "$@"
          }

          running() {
            ! flock --nonblock "${mateRuntimeDir}/mate.session.lock" true
          }

          listed() {
            grep -q "^mate[[:space:]].*''${1:-}" <<<"$(shpool_control list)"
          }

          wait_for_clients_to_leave() {
            for _ in {1..50}; do
              listed attached || return 0
              sleep 0.1
            done
          }

          start() {
            local env_file
            wait_for_clients_to_leave
            env_file=$(mktemp "${mateRuntimeDir}/mate.env.XXXXXX")
            export -p >"$env_file"
            if shpool_control attach -b -c "${lib.getExe mateSession} $env_file" mate; then
              for _ in {1..100}; do
                if running && listed disconnected; then
                  return 0
                fi
                sleep 0.1
              done
            fi
            rm -f -- "$env_file"
            running
          }

          clear_done() {
            local record workspace id
            record=$(jw session get -s mate 2>/dev/null) || return 0
            if jq -e '.status == "done" or has("reaped")' <<<"$record" >/dev/null; then
              workspace=$(jq -r '.workspace // empty' <<<"$record")
              id=$(jq -r '.claude_session // empty' <<<"$record")
              jw session set -s mate --workspace "$workspace" ''${id:+--claude-session "$id"} || true
            fi
          }

          detach=""
          case "$*" in
            "") ;;
            -d | --detach) detach=1 ;;
            -h | --help)
              usage
              exit 0
              ;;
            *)
              usage >&2
              exit 2
              ;;
          esac

          exec 9>"${mateRuntimeDir}/mate.start.lock"
          flock --timeout 60 9 || {
            echo "mate: another start is still in progress" >&2
            exit 1
          }
          if running && sleep 0.1 && running; then
            clear_done
          elif ! start; then
            echo "mate: did not start" >&2
            exit 1
          fi
          exec 9>&-

          if [ -z "$detach" ] && ! shpool --no-daemonize attach -c "${lib.getExe' coreutils "false"}" mate; then
            echo "mate: the session ended; run mate to resume it" >&2
            exit 1
          fi
        '';
      };

      headlessToken = writeShellScript "claude-headless-token" ''
        if [ -n "''${AGENT_HEADLESS:-}" ] && [ -z "''${CLAUDE_CODE_OAUTH_TOKEN:-}" ]; then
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

      project = writeShellScript "claude-project" ''
        __claude_root="$(jj --ignore-working-copy workspace root 2>/dev/null)" || true
        __claude_project() {
          [ -z "''${CLAUDE_CODE_PROJECT_DIR_NAME:-}" ] && [ -n "$__claude_root" ] || return 0
          local key sum
          key="''${__claude_root//[^A-Za-z0-9]/-}"
          if [ "''${#key}" -gt 64 ]; then
            sum="$(printf %s "$__claude_root" | ${coreutils}/bin/cksum)"
            key="''${key: -50}-''${sum%% *}"
          fi
          export CLAUDE_CODE_PROJECT_DIR_NAME="$key"
        }
        __claude_project || true
        if [ -t 0 ] && [ -t 1 ]; then
          ${claude-hooks}/bin/claude-mcp-defaults "$PWD" || true
        fi
        unset -f __claude_project
        unset __claude_root
      '';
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
        --suffix PATH : ${lib.makeBinPath [jw dashboard jujutsu git]}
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
            --run "source ${project}" \
            ${wrapperArgs}
          makeWrapper ${claude-code}/bin/claude $out/bin/claude-mate \
            --run "source ${matePreamble}" \
            --run "source ${project}" \
            ${wrapperArgs}
          makeWrapper ${lib.getExe mate} $out/bin/mate --set MATE_CLAUDE $out/bin/claude-mate
        '';

        passthru = {
          inherit config headlessTokenFile;
          inherit (claude-code) version;
          knowledgeFile = resolvedKnowledgeFile;

          extend = cfg: let
            unknown = lib.subtractLists knownKeys (lib.attrNames cfg);
          in
            assert lib.assertMsg (unknown == []) "claude.extend: unknown attributes: ${toString unknown}";
              build {
                instructions = cfg.instructions or instructions;
                dataDir = cfg.dataDir or dataDir;
                mateDataDir = cfg.mateDataDir or mateDataDir;
                mateStateDir = cfg.mateStateDir or mateStateDir;
                sessionsDir = cfg.sessionsDir or sessionsDir;
                knowledgeFile = cfg.knowledgeFile or knowledgeFile;
                headlessTokenFile = cfg.headlessTokenFile or headlessTokenFile;
                inherit claude-hooks;
                settings = deepMerge settings (cfg.settings or {});
                agents = dropNulls (deepMerge agents (cfg.agents or {}));
                skills = dropNulls (deepMerge skills (cfg.skills or {}));
                extraPackages = lib.unique (extraPackages ++ (cfg.extraPackages or []));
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
    inherit extraPackages dataDir mateDataDir mateStateDir sessionsDir knowledgeFile headlessTokenFile claude-hooks;
  }
