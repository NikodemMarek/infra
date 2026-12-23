{
  lib,
  writeShellApplication,
  coreutils,
  util-linux,
  jq,
  jw,
  notify,
}:
writeShellApplication {
  name = "event-handler-session-message";
  runtimeInputs = [coreutils util-linux jq];
  text = ''
    event=$(cat)
    export PATH="$PATH:${jw}/bin"
    session=""

    fail() {
      echo "session-message: not delivered: $1" >&2
      jq -cn --arg type "''${ER_TYPE:-session.message}" --arg session "$session" --arg reason "$1" '
        {type: $type, project: "jw"}
        + (if $session != "" then {session: $session} else {} end)
        + {title: "not delivered: \($reason)"}
      ' | ER_TYPE=''${ER_TYPE:-session.message} ${lib.getExe notify} || true
      exit 1
    }

    reason() {
      local last=''${1##*$'\n'}
      echo "''${last#jw: }"
    }

    deliver() {
      printf '%s' "$text" | jw msg --from events "$to"
    }

    to=$(jq -r '(.to | strings) // ""' <<<"$event" 2>/dev/null) || to=""
    text=$(jq -r '(.text | strings) // ""' <<<"$event" 2>/dev/null) || text=""

    name_re='^[A-Za-z0-9][A-Za-z0-9._-]*$'
    [[ $to =~ $name_re ]] || fail "invalid session name"
    session=$to
    [[ $text =~ [^[:space:]] ]] || fail "empty text"

    if err=$(deliver 2>&1); then
      exit 0
    fi
    [[ $err == *"no running session"* ]] || fail "$(reason "$err")"

    exec 9>"$XDG_RUNTIME_DIR/session-message-$to.lock"
    flock -w 300 9 || fail "busy"
    if err=$(deliver 2>&1); then
      exit 0
    fi
    [[ $err == *"no running session"* ]] || fail "$(reason "$err")"

    if [[ $to == mate ]]; then
      resume=(mate -d)
    else
      resume=(jw resume -d --session "$to")
    fi
    if ! err=$(timeout 5m "''${resume[@]}" </dev/null 9>&- 2>&1 >/dev/null); then
      [[ $err == *"is running"* ]] || fail "cannot resume: $(reason "$err")"
    fi
    for attempt in 1 2 3; do
      if err=$(deliver 2>&1); then
        exit 0
      fi
      ((attempt == 3)) || sleep 10
    done
    fail "$(reason "$err")"
  '';
}
