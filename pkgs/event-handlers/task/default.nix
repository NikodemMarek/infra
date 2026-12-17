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
    revision=$(jq -r '(.revision | strings) // ""' <<<"$event")
    url=$(jq -r '(.url | strings) // ""' <<<"$event")
    model=$(jq -r '(.model | strings) // ""' <<<"$event")
    text=$(jq -r '((.prompt | strings) // "") | gsub("^\\s+|\\s+$"; "")' <<<"$event")

    title=$(jq -r '((.prompt | strings) // "") | gsub("^\\s+|\\s+$"; "") | split("\n") | map(select(test("\\S"))) | (.[0] // "") | .[0:200]' <<<"$event")
    if [[ -z "$title" ]]; then
      title="(no task)"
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
        ((.repo | strings) // "" | sub("/+$"; "") | split("/") | last // "" | split(":") | last // "" | sub("\\.git$"; "")) as $repo
        | {type: "task.failed", project: (if $repo != "" then $repo else "task" end), title: $title, reason: $reason}
      ' <<<"$event")
      post task.failed "$body"
      exit 0
    }

    if [[ -z "$text" && -z "$repo" ]]; then
      failed "empty task"
    fi

    if [[ -n "$repo" && ! "$repo" =~ ^[A-Za-z0-9_.][A-Za-z0-9_.:/@~-]*$ ]]; then
      failed "invalid repo"
    fi

    if [[ -n "$revision" && ! "$revision" =~ ^[A-Za-z0-9_@.][A-Za-z0-9_@.:/-]*$ ]]; then
      failed "invalid revision"
    fi

    if [[ -n "$model" && ! "$model" =~ ^[A-Za-z0-9._-]+$ ]]; then
      failed "invalid model"
    fi

    if (($(printf %s "$text" | wc -c) > 100000)); then
      failed "task too long"
    fi

    args=(agent -d)
    if [[ -n "$revision" ]]; then
      args+=(-r "$revision")
    fi
    if [[ -n "$model" ]]; then
      args+=(--model "$model")
    fi
    if [[ -n "$repo" ]]; then
      args+=("$repo" --)
    elif [[ -n "$text" ]]; then
      args+=(--)
    fi
    if [[ -n "$text" ]]; then
      args+=("$text")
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

    if [[ -n "$url" ]]; then
      if ! seterr=$(jw session set -s "$session" --url "$url" </dev/null 2>&1 >/dev/null); then
        echo "event-handler-task: cannot set the url of $session: $seterr" >&2
      fi
    fi

    body=$(jq -nc --arg project "$started_repo" --arg title "$title" --arg shpool "$session" '
      {type: "task.started", project: $project, title: $title, shpool: $shpool}
    ')
    post task.started "$body"
  '';
}
