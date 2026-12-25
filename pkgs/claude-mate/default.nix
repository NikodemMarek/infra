{
  lib,
  claude,
  runCommand,
  writeShellApplication,
  coreutils,
  dashboard,
  event-bus,
  gnugrep,
  jq,
  jw,
  shpool,
  util-linux,
  dataDir ? "$HOME/.local/share/mate",
  stateDir ? "$HOME/.local/state/mate",
}: let
  prettyStateDir =
    if lib.hasPrefix "$HOME/" stateDir
    then "~" + lib.removePrefix "$HOME" stateDir
    else assert lib.assertMsg (lib.hasPrefix "/" stateDir) "claude-mate: stateDir must start with $HOME/ or / (got ${stateDir})"; stateDir;

  files = runCommand "claude-mate-files" {} ''
    mkdir "$out"
    cp -r ${./CLAUDE.md} "$out/CLAUDE.md"
    cp -r ${./skills} "$out/skills"
    chmod -R u+w "$out"
    find "$out" -type f -name '*.md' -exec sed -i \
      -e ${lib.escapeShellArg "s|@mateStateDir@|${prettyStateDir}|g"} \
      -e ${lib.escapeShellArg "s|@sessionsDir@|${jw.sessionsRoot}|g"} \
      -e ${lib.escapeShellArg "s|@dashboardServerUrl@|${dashboard.serverUrl}|g"} \
      {} +
  '';

  inner = ((claude.override {
      inherit dataDir;
      sharedDataDir = claude.dataDir;
      inherit (claude) knowledgeFile tokenFile;
      alwaysUseToken = true;
      instructions = "${files}/CLAUDE.md";
      agents = {};
      skills = lib.mapAttrs (n: _: "${files}/skills/${n}") (
        lib.filterAttrs (_: t: t == "directory") (builtins.readDir ./skills)
      );
      settings = builtins.removeAttrs claude.settings ["enabledPlugins" "permissions" "skipDangerousModePermissionPrompt"];
    }).extend {
      settings = jw.sessionSettings;
    }).extend {
    settings = import ./settings.nix {
      inherit lib;
      inherit (jw) sessionsRoot;
      stateDir = prettyStateDir;
      dashboardServerUrl = dashboard.serverUrl;
    };
  };

  runtimeDir = "\${XDG_RUNTIME_DIR:-/run/user/$(id -u)}";

  mateSession = writeShellApplication {
    name = "mate-session";
    text = ''
      # shellcheck disable=SC1090
      source "$1"
      rm -f -- "$1"
      export PATH="$PATH:${lib.makeBinPath [coreutils dashboard event-bus gnugrep jq jw util-linux]}"
      if [ "''${TERM:-dumb}" = dumb ]; then
        export TERM=xterm-256color
      fi
      export COLORTERM="''${COLORTERM:-truecolor}" SHPOOL_SESSION_NAME=mate
      export AGENT_SESSION=mate CLAUDE_CODE_PROJECT_DIR_NAME=mate

      mkdir -p "${dataDir}"
      cd -P "${dataDir}"

      projects="${claude.dataDir}/projects"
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
      exec flock --timeout 5 --close "${runtimeDir}/mate.session.lock" \
        "${lib.getExe inner}" --setting-sources user "''${resume[@]}"
    '';
  };
in
  writeShellApplication {
    name = "mate";
    passthru.claude = inner;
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
        ! flock --nonblock "${runtimeDir}/mate.session.lock" true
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
        env_file=$(mktemp "${runtimeDir}/mate.env.XXXXXX")
        (
          unset CLAUDECODE AI_AGENT AGENT_HEADLESS "''${!CLAUDE_@}"
          export -p >"$env_file"
        )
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

      exec 9>"${runtimeDir}/mate.start.lock"
      flock --timeout 60 9 || {
        echo "mate: another start is still in progress" >&2
        exit 1
      }
      if running && sleep 0.1 && running; then
        clear_done
      elif ! ${inner.requireToken}; then
        exit 1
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
  }
