{
  lib,
  writeShellApplication,
  agent-base-image,
  agent-egress-hook,
  agent-relay,
  podman,
  claude,
  coreutils,
  secrets ? {},
}: let
  image = agent-base-image.override {inherit claude;};
  secretNames = lib.sort lib.lessThan (lib.attrNames secrets);
  validSecrets =
    lib.all (
      name:
        lib.assertMsg (builtins.match "[A-Z_][A-Z0-9_]*" name != null)
        "agent-sandbox: secret name ${name} must match [A-Z_][A-Z0-9_]*"
        && lib.assertMsg (lib.hasPrefix "/" secrets.${name})
        "agent-sandbox: secret ${name} path must be absolute"
    )
    secretNames;
  loadSecret = name: ''
    if ! { ${name}=$(<${lib.escapeShellArg secrets.${name}}); } 2>/dev/null || [ -z "''${${name}}" ]; then
      echo ${lib.escapeShellArg "agent-sandbox: cannot read secret ${name} from ${secrets.${name}}"} >&2
      exit 1
    fi
    export ${name}
  '';
  secretLoader = writeShellApplication {
    name = "agent-sandbox-secrets";
    text = ''
      ${lib.concatMapStrings loadSecret secretNames}
      exec "$@"
    '';
  };
  secretArgs = lib.concatMapStrings (name: "-e ${name} ") secretNames;
in
  assert validSecrets;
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
        while [ $# -gt 0 ]; do
          case $1 in
            --session) session=$2; shift 2 ;;
            --dir) dir=$2; shift 2 ;;
            --) shift; break ;;
            *) echo "agent-sandbox: unknown option $1" >&2; exit 2 ;;
          esac
        done
        if [ -z "$session" ] || [ -z "$dir" ] || [ $# -eq 0 ]; then
          echo "usage: agent-sandbox --session NAME --dir DIR -- CMD..." >&2
          exit 2
        fi

        ws=$PWD
        knowledge="${claude.knowledgeFile}"

        load_image
        mkdir -p "$dir/claude"

        mounts=()
        if [ -e "$knowledge" ]; then
          mounts+=(-v "$knowledge:$knowledge:ro")
        fi

        trap "" TERM INT HUP

        status=0
        agent-relay run --session "$session" --socket "$dir/relay.sock" -- \
          ${secretLoader}/bin/agent-sandbox-secrets \
          podman run --rm --replace --pull=never --name "agent-$session" \
            --memory=6g ${secretArgs}-i --init --cgroups=split --userns=keep-id --read-only --cap-drop=all \
            --security-opt=no-new-privileges --network=pasta:--no-map-gw \
            --hooks-dir ${agent-egress-hook}/hooks.d \
            --tmpfs "$HOME:rw,mode=1777" -w "$ws" \
            -v "$ws:$ws" -v /nix/store:/nix/store:ro \
            -v /nix/var/nix/daemon-socket:/nix/var/nix/daemon-socket:ro \
            "''${mounts[@]}" \
            -v "$dir/claude:/run/agent/claude" -v "$dir/relay.sock:/run/agent/relay.sock" \
            -e HOME -e "AGENT_SESSION=$session" -e AGENT_HEADLESS \
            -e CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS \
            -e CLAUDE_CONFIG_DIR=/run/agent/claude -e AGENT_RELAY_SOCKET=/run/agent/relay.sock \
            "$ref" "$@" || status=$?

        offline --write "$ws" -- \
          jj -R "$ws" log --no-graph -r @ -T commit_id | head -c 64 > "$dir/head" || true

        exit "$status"
      '';
    }
