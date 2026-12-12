{
  writeShellApplication,
  coreutils,
  jq,
  event-bus,
  jw,
}:
writeShellApplication {
  name = "event-handler-task";
  runtimeInputs = [
    coreutils
    jq
    event-bus
  ];
  text = ''
    event=$(cat)
    export PATH="$PATH:${jw}/bin"

    repo=$(jq -r '(.repo | strings) // ""' <<<"$event")
    text=$(jq -r '((.prompt | strings) // "") | gsub("^\\s+|\\s+$"; "")' <<<"$event")

    allowed=$(realpath -m -- "''${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/agent-task")
    images=()
    while IFS= read -r p; do
      [[ "$p" == /* && -f "$p" && ! -L "$p" ]] || continue
      real=$(realpath -e -- "$p") || continue
      if [[ "$real" == "$allowed"/* ]]; then
        images+=("$real")
      fi
    done < <(jq -r '(.images // []) | if type == "array" then .[] | strings else empty end' <<<"$event")

    prompt=$text
    if ((''${#images[@]} > 0)); then
      block="Attached images (open each with the Read tool):"
      for p in "''${images[@]}"; do
        block+=$'\n'"- $p"
      done
      prompt=''${text:+$text$'\n\n'}$block
    fi

    title=$(jq -r '((.prompt | strings) // "") | gsub("^\\s+|\\s+$"; "") | split("\n") | map(select(test("\\S"))) | (.[0] // "") | .[0:200]' <<<"$event")
    if [[ -z "$title" ]]; then
      if ((''${#images[@]} > 0)); then
        title="(images only)"
      else
        title="(no task)"
      fi
    fi

    post() {
      local type=$1 body=$2
      printf '%s\n' "$body"
      if ! event-pub "$type" <<<"$body" >/dev/null; then
        echo "event-handler-task: cannot publish $type: $body" >&2
        exit 1
      fi
    }

    failed() {
      local body
      body=$(jq -c --arg title "$title" --arg reason "$1" '
        ((.repo | strings) // "") as $repo
        | {type: "task.failed", project: (if $repo != "" then $repo else "task" end), title: $title, reason: $reason}
      ' <<<"$event")
      post task.failed "$body"
      exit 0
    }

    if [[ -z "$text" && ''${#images[@]} == 0 && -z "$repo" ]]; then
      failed "empty task"
    fi

    if [[ -n "$repo" && ! "$repo" =~ ^[A-Za-z0-9_.][A-Za-z0-9_.-]*$ ]]; then
      failed "invalid repo"
    fi

    if (($(printf %s "$prompt" | wc -c) > 100000)); then
      failed "task too long"
    fi

    args=(agent -d)
    if [[ -n "$repo" ]]; then
      args+=("$repo" --)
    elif [[ -n "$prompt" ]]; then
      args+=(--)
    fi
    if [[ -n "$prompt" ]]; then
      args+=("$prompt")
    fi

    rc=0
    err=$(jw "''${args[@]}" </dev/null 2>&1 >/dev/null) || rc=$?

    session=""
    started_repo=""
    last=""
    while IFS= read -r line; do
      if [[ "$line" =~ ^jw:\ started\ ([^\ ]+)\ in\ (.+)$ ]]; then
        session=''${BASH_REMATCH[1]}
        started_repo=''${BASH_REMATCH[2]}
      fi
      if [[ "$line" =~ [^[:space:]] ]]; then
        last=$line
      fi
    done <<<"$err"

    if [[ "$rc" != 0 || -z "$session" ]]; then
      reason=''${last#jw: }
      failed "''${reason:-jw exited with $rc}"
    fi

    body=$(jq -nc --arg project "$started_repo" --arg title "$title" --arg shpool "$session" '
      {type: "task.started", project: $project, title: $title, shpool: $shpool}
    ')
    post task.started "$body"
  '';
}
