{
  writeShellApplication,
  agent-base-image,
  agent-egress-hook,
  agent-relay,
  podman,
  claude,
  coreutils,
}: let
  image = agent-base-image.override {inherit claude;};
in
  writeShellApplication {
    name = "agent-sandbox";
    runtimeInputs = [agent-relay podman coreutils];
    text = ''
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
      ref=${image.imageName}:${image.imageTag}
      token="${claude.headlessTokenFile}"
      knowledge="${claude.knowledgeFile}"

      podman image exists "$ref" || ${image} | podman load >&2
      mkdir -p "$dir/claude"

      mounts=(-v "$token:$token:ro")
      if [ -e "$knowledge" ]; then
        mounts+=(-v "$knowledge:$knowledge:ro")
      fi

      trap "" TERM INT HUP

      status=0
      agent-relay run --session "$session" --socket "$dir/relay.sock" -- \
        podman run --rm --replace --pull=never --name "agent-$session" \
          -i --init --cgroups=split --userns=keep-id --read-only --cap-drop=all \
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

      timeout 60 podman run --rm --replace --pull=never --name "agent-$session-head" \
        --cgroups=split --userns=keep-id --read-only --cap-drop=all \
        --security-opt=no-new-privileges --network=none \
        --tmpfs "$HOME:rw,mode=1777" -w "$ws" \
        -v "$ws:$ws" -v /nix/store:/nix/store:ro \
        "$ref" jj log --no-graph -r @ -T commit_id | head -c 64 > "$dir/head" || true

      exit "$status"
    '';
  }
