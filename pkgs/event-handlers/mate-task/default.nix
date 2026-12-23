{
  lib,
  writeShellApplication,
  coreutils,
  jq,
  session-message,
}:
writeShellApplication {
  name = "event-handler-mate-task";
  runtimeInputs = [coreutils jq];
  text = ''
    event=$(cat)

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

    jq -cn --arg text "$text" '{to: "mate", text: $text}' |
      ${lib.getExe session-message}
  '';
}
