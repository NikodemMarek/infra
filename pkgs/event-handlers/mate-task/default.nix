{
  lib,
  writeShellApplication,
  coreutils,
  jq,
  jw,
  notify,
  session-message,
}:
writeShellApplication {
  name = "event-handler-mate-task";
  runtimeInputs = [coreutils jq];
  text = ''
    event=$(cat)
    export PATH="$PATH:${jw}/bin"

    fail() {
      echo "mate-task: not delivered: $1" >&2
      jq -cn --arg reason "$1" '
        {type: "mate.task", project: "jw", title: "not delivered: \($reason)"}
      ' | ER_TYPE=mate.task ${lib.getExe notify} || true
      exit 1
    }

    prompt=$(jq -r '((.prompt | strings) // "") | gsub("^\\s+|\\s+$"; "")' <<<"$event")

    allowed=$(realpath -m -- "''${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/agent-task")
    images=()
    while IFS= read -r p; do
      [[ "$p" == /* && -f "$p" && ! -L "$p" ]] || continue
      real=$(realpath -e -- "$p") || continue
      if [[ "$real" == "$allowed"/* ]]; then
        images+=("$real")
      fi
    done < <(jq -r '(.images // []) | if type == "array" then .[] | strings else empty end' <<<"$event")

    if [[ -z "$prompt" && ''${#images[@]} == 0 ]]; then
      exit 0
    fi

    list=$(jw session list) || fail "cannot list sessions"
    mapfile -t mates < <(jq -r 'select(.kind == "mate" and .status != "done" and (has("reaped") | not)) | .name' <<<"$list")
    case ''${#mates[@]} in
      0) fail "no mate session" ;;
      1) ;;
      *) fail "several mate sessions: ''${mates[*]}" ;;
    esac

    text="Task from the user (Super+C):"
    if [[ -n "$prompt" ]]; then
      text+=$'\n'"$prompt"
    fi
    if ((''${#images[@]} > 0)); then
      text+=$'\n'"Attached images:"
      for p in "''${images[@]}"; do
        text+=$'\n'"$p"
      done
    fi

    jq -cn --arg to "''${mates[0]}" --arg text "$text" '{to: $to, text: $text}' |
      ${lib.getExe session-message}
  '';
}
