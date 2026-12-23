{
  lib,
  writeShellApplication,
  agent-base-image,
  agent-desktop,
  agent-egress-hook,
  agent-relay,
  podman,
  claude,
  coreutils,
  secrets ? {},
  coordinatorSecrets ? {},
}: let
  image = agent-base-image.override {inherit claude;};
  sortedNames = set: lib.sort lib.lessThan (lib.attrNames set);
  validSecrets = set:
    lib.all (
      name:
        lib.assertMsg (builtins.match "[A-Z_][A-Z0-9_]*" name != null)
        "agent-sandbox: secret name ${name} must match [A-Z_][A-Z0-9_]*"
        && lib.assertMsg (lib.hasPrefix "/" set.${name})
        "agent-sandbox: secret ${name} path must be absolute"
    )
    (sortedNames set);
  repeatedSecrets = lib.intersectLists (lib.attrNames secrets) (lib.attrNames coordinatorSecrets);
  disjointSecrets =
    lib.assertMsg (repeatedSecrets == [])
    "agent-sandbox: coordinatorSecrets must not repeat a key of secrets";
  loadSecret = set: name: ''
    if ! { ${name}=$(<${lib.escapeShellArg set.${name}}); } 2>/dev/null || [ -z "''${${name}}" ]; then
      echo ${lib.escapeShellArg "agent-sandbox: cannot read secret ${name} from ${set.${name}}"} >&2
      exit 1
    fi
    export ${name}
  '';
  secretLoader = loaderName: set:
    writeShellApplication {
      name = loaderName;
      text = ''
        ${lib.concatMapStrings (loadSecret set) (sortedNames set)}
        exec "$@"
      '';
    };
  secretArgs = set: lib.concatMapStrings (name: "-e ${name} ") (sortedNames set);
  coordinatorSet = secrets // coordinatorSecrets;
in
  assert validSecrets secrets;
  assert validSecrets coordinatorSecrets;
  assert disjointSecrets;
    writeShellApplication {
      name = "agent-sandbox";
      runtimeInputs = [agent-relay podman coreutils];
      text = ''
        ref=${image.imageName}:${image.imageTag}
        offline_timeout_seconds=1800

        load_image() {
          podman image exists "$ref" || ${image} | podman load >&2
        }

        offline_usage() {
          echo "usage: agent-sandbox --offline [--write DIR]... [--read DIR]... -- CMD..." >&2
          exit 2
        }

        offline_mount() {
          case $2 in
            /*) ;;
            *) offline_usage ;;
          esac
          if [ ! -d "$2" ] || [ -L "$2" ]; then
            offline_usage
          fi
          offline_mounts+=(-v "$2:$2$1")
        }

        offline() {
          offline_mounts=()
          while [ $# -gt 0 ]; do
            case $1 in
              --write) [ $# -ge 2 ] || offline_usage; offline_mount "" "$2"; shift 2 ;;
              --read) [ $# -ge 2 ] || offline_usage; offline_mount ":ro" "$2"; shift 2 ;;
              --) shift; break ;;
              *) offline_usage ;;
            esac
          done
          [ $# -gt 0 ] || offline_usage
          load_image
          exec podman run --rm --pull=never --timeout="$offline_timeout_seconds" -i --init \
            --userns=keep-id --read-only --cap-drop=all \
            --security-opt=no-new-privileges --network=none --memory=6g \
            --tmpfs "$HOME:rw,mode=1777" -w / -v /nix/store:/nix/store:ro \
            "''${offline_mounts[@]}" "$ref" "$@"
        }

        [ "''${1:-}" = --offline ] && { shift; offline "$@"; }

        session=""
        dir=""
        coordinator=0
        desktop=0
        while [ $# -gt 0 ]; do
          case $1 in
            --session) session=$2; shift 2 ;;
            --dir) dir=$2; shift 2 ;;
            --coordinator) coordinator=1; shift ;;
            --desktop) desktop=1; shift ;;
            --) shift; break ;;
            *) echo "agent-sandbox: unknown option $1" >&2; exit 2 ;;
          esac
        done
        if [ -z "$session" ] || [ -z "$dir" ] || [ $# -eq 0 ] || [ "$coordinator$desktop" = 11 ]; then
          echo "usage: agent-sandbox --session NAME --dir DIR [--coordinator | --desktop] -- CMD..." >&2
          exit 2
        fi

        desktop_args=()
        if [ "$desktop" = 1 ]; then
          wayland=''${WAYLAND_DISPLAY:-}
          case $wayland in
            "" | /*) ;;
            *) wayland=''${XDG_RUNTIME_DIR:+$XDG_RUNTIME_DIR/$wayland} ;;
          esac
          if [ ! -S "$wayland" ]; then
            echo "agent-sandbox: --desktop needs WAYLAND_DISPLAY to name a Wayland socket" >&2
            exit 2
          fi
          desktop_args=(
            -v "$wayland:/run/agent/wayland.sock" -e WAYLAND_DISPLAY=/run/agent/wayland.sock
            -e PATH=/bin:${agent-desktop}/bin -e AGENT_DESKTOP_HOST_NOTIFY=0
          )
        fi

        loader=${secretLoader "agent-sandbox-secrets" secrets}/bin/agent-sandbox-secrets
        secret_args=(${secretArgs secrets})
        tty_args=()
        if [ "$coordinator" = 1 ]; then
          loader=${secretLoader "agent-sandbox-coordinator-secrets" coordinatorSet}/bin/agent-sandbox-coordinator-secrets
          secret_args=(${secretArgs coordinatorSet})
        fi
        if [ -t 0 ]; then
          tty_args=(-t -e TERM)
        fi

        ws=$PWD
        knowledge="${claude.knowledgeFile}"

        load_image
        mkdir -p "$dir/claude" "$dir/run"

        mounts=()
        if [ -e "$knowledge" ]; then
          mounts+=(-v "$knowledge:$knowledge:ro")
        fi
        topics="''${knowledge%/*}/topics"
        if [ -d "$topics" ]; then
          mounts+=(-v "$topics:$topics:ro")
        fi

        trap "" TERM INT HUP

        status=0
        agent-relay run --session "$session" --socket "$dir/relay.sock" -- \
          "$loader" \
          podman run --rm --replace --pull=never --name "agent-$session" \
            --memory=6g "''${secret_args[@]}" "''${tty_args[@]}" -i --init --cgroups=split --userns=keep-id --read-only --cap-drop=all \
            --security-opt=no-new-privileges --network=pasta:--no-map-gw \
            --hooks-dir ${agent-egress-hook}/hooks.d \
            --tmpfs "$HOME:rw,mode=1777" -w "$ws" \
            -v "$ws:$ws" -v /nix/store:/nix/store:ro \
            -v /nix/var/nix/daemon-socket:/nix/var/nix/daemon-socket:ro \
            "''${mounts[@]}" \
            -v "$dir/claude:/run/agent/claude" -v "$dir/relay.sock:/run/agent/relay.sock" \
            -v "$dir/run:$dir/run" -e "XDG_RUNTIME_DIR=$dir/run" \
            -e HOME -e "AGENT_SESSION=$session" -e AGENT_HEADLESS \
            -e CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS \
            -e CLAUDE_CONFIG_DIR=/run/agent/claude -e AGENT_RELAY_SOCKET=/run/agent/relay.sock \
            "''${desktop_args[@]}" \
            "$ref" "$@" || status=$?

        if [ "$coordinator" = 0 ]; then
          offline --write "$ws" -- \
            jj -R "$ws" log --no-graph -r @ -T commit_id | head -c 64 > "$dir/head" || true
        fi

        exit "$status"
      '';
    }
