{
  writeShellApplication,
  symlinkJoin,
  natscli,
  jq,
  coreutils,
  writeText,
}: let
  stream = "EVENTS";
  natsUrl = "nats://127.0.0.1:4222";
  typeRe = "^[a-z][a-z0-9_]*(\\.[a-z][a-z0-9_]*)*$";
  maxAgeHours = 24;

  streamConfig = writeText "event-stream.json" (builtins.toJSON {
    name = stream;
    subjects = ["events.>"];
    storage = "file";
    retention = "interest";
    discard = "old";
    max_age = maxAgeHours * 60 * 60 * 1000000000;
    max_bytes = 256 * 1024 * 1024;
    num_replicas = 1;
  });

  eventStreamEnsure = writeShellApplication {
    name = "event-stream-ensure";
    runtimeInputs = [natscli];
    text = ''
      nats=(nats --server "''${NATS_URL:-${natsUrl}}")

      if "''${nats[@]}" stream info ${stream} >/dev/null 2>&1; then
        "''${nats[@]}" stream edit ${stream} --config ${streamConfig} --force >/dev/null
      else
        "''${nats[@]}" stream add --config ${streamConfig} >/dev/null
      fi
    '';
  };

  eventPub = writeShellApplication {
    name = "event-pub";
    runtimeInputs = [
      natscli
      jq
      coreutils
    ];
    text = ''
      type_re='${typeRe}'

      if [[ $# -ne 1 ]] || ! [[ $1 =~ $type_re ]]; then
        echo "usage: event-pub TYPE (TYPE matches $type_re; a JSON object on stdin)" >&2
        exit 2
      fi
      type=$1

      payload=$(jq -cs --arg t "$type" '
        if length == 0 then {}
        elif length == 1 and (.[0] | type) == "object" then .[0]
        else empty end
        | .type = $t
      ' 2>/dev/null) || payload=""
      if [[ -z $payload ]]; then
        echo "event-pub: stdin must be a single JSON object" >&2
        exit 2
      fi

      if ! err=$(printf '%s' "$payload" | timeout 4 nats --server "''${NATS_URL:-${natsUrl}}" pub --jetstream --no-templates "events.$type" 2>&1 >/dev/null); then
        echo "event-pub: cannot publish events.$type: $err" >&2
        exit 1
      fi
    '';
  };

  eventSubscribe = writeShellApplication {
    name = "event-subscribe";
    runtimeInputs = [
      natscli
      jq
      coreutils
    ];
    text = ''
      type_re='${typeRe}'

      if [[ $# -lt 2 ]]; then
        echo "usage: event-subscribe HANDLER SUBJECT..." >&2
        exit 2
      fi
      handler=$1
      shift

      consumer=''${handler##*/}
      consumer=''${consumer//[^A-Za-z0-9_-]/_}
      pull_timeout=30

      nats=(nats --server "''${NATS_URL:-${natsUrl}}")

      all_durable() {
        local subject
        for subject in "$@"; do
          [[ $subject == events.* ]] || return 1
        done
      }

      ensure_consumer() {
        local filters=() subject
        for subject in "$@"; do
          filters+=(--filter "$subject")
        done

        if "''${nats[@]}" consumer info ${stream} "$consumer" >/dev/null 2>&1; then
          "''${nats[@]}" consumer edit ${stream} "$consumer" "''${filters[@]}" --inactive-threshold ${toString maxAgeHours}h --force >/dev/null
        else
          "''${nats[@]}" consumer add ${stream} "$consumer" --pull --deliver new --ack explicit --replay instant "''${filters[@]}" --inactive-threshold ${toString maxAgeHours}h --defaults >/dev/null
        fi
      }

      pull() {
        trap 'kill "$!" 2>/dev/null; exit 0' TERM INT
        local started
        while :; do
          started=$SECONDS
          "''${nats[@]}" --timeout "''${pull_timeout}s" consumer next ${stream} "$consumer" --raw 2>/dev/null &
          if ! wait "$!"; then
            ((SECONDS - started >= pull_timeout - 1)) || exit 1
          fi
        done
      }

      cd /

      trap 'kill "''${sub:-}" 2>/dev/null; exit 0' TERM INT

      if all_durable "$@"; then
        ensure_consumer "$@"
        exec 3< <(pull)
      else
        exec 3< <("''${nats[@]}" sub --raw "$@")
      fi
      sub=$!

      while IFS= read -r line <&3; do
        t=$(jq -rs 'if length == 1 and (.[0] | type) == "object" then .[0].type | strings else empty end' <<<"$line" 2>/dev/null) || continue
        [[ $t =~ $type_re ]] || continue

        (
          rc=0
          ER_TYPE=$t "$handler" <<<"$line" || rc=$?
          if ((rc != 0)); then
            echo "event-subscribe: ''${handler##*/} exited with $rc ($t)" >&2
          fi
        ) 3<&- &
      done

      echo "event-subscribe: subscription exited" >&2
      exit 1
    '';
  };
in
  symlinkJoin {
    name = "event-bus";
    paths = [
      eventStreamEnsure
      eventPub
      eventSubscribe
    ];
  }
