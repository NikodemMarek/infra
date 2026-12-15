{
  jail,
  writeShellApplication,
  coreutils,
  jq,
  event-bus,
  forge,
  dataDir ? null,
}: let
  review-requests = writeShellApplication {
    name = "review-requests";
    runtimeInputs = [
      coreutils
      jq
      event-bus
      forge
    ];
    text = ''
      state_dir=''${STATE_DIRECTORY:?STATE_DIRECTORY is not set}

      excluded=()
      hosts=()
      while (($#)); do
        case $1 in
          --exclude)
            excluded+=("''${2:?--exclude needs a project}")
            shift 2
            ;;
          *)
            hosts+=("$1")
            shift
            ;;
        esac
      done
      excluded_json=$(jq -nc '$ARGS.positional' --args "''${excluded[@]}")

      for host in "''${hosts[@]}"; do
        if ! list=$(forge pr requested --host "$host" </dev/null); then
          echo "review-requests: cannot list $host" >&2
          continue
        fi
        list=$(jq -c --argjson excluded "$excluded_json" 'map(select(.project as $p | $excluded | index($p) | not))' <<<"$list")

        state=$state_dir/$host
        new=$(mktemp -p "$state_dir" "$host.XXXXXX")

        if [[ ! -e "$state" ]]; then
          jq -r '.[].url' <<<"$list" >"$new"
          mv "$new" "$state"
          continue
        fi

        declare -A seen=()
        while IFS= read -r url; do
          seen["$url"]=1
        done <"$state"

        while IFS= read -r entry; do
          url=$(jq -r '.url' <<<"$entry")
          if [[ -n ''${seen["$url"]:-} ]] || event-pub forge.review_requested <<<"$entry" >/dev/null; then
            printf '%s\n' "$url" >>"$new"
          fi
        done < <(jq -c '.[]' <<<"$list")

        mv "$new" "$state"
      done
    '';
  };
in
  if dataDir == null
  then review-requests
  else jail review-requests {STATE_DIRECTORY = dataDir;}
