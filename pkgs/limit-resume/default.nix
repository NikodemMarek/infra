{
  writeShellApplication,
  coreutils,
  jq,
  event-bus,
}:
writeShellApplication {
  name = "limit-resume";
  runtimeInputs = [
    coreutils
    jq
    event-bus
  ];
  text = ''
    state=''${XDG_STATE_HOME:-$HOME/.local/state}
    usage_file=$state/claude-usage.json
    dir=$state/limit-resume
    ledger=$dir/sent
    mkdir -p "$dir"
    touch "$ledger"

    usage='{}'
    if [[ -s "$usage_file" ]]; then usage=$(jq -cn 'try input catch {}' "$usage_file"); fi

    candidates=$(jw session list | jq -r --argjson now "$(date +%s)" --argjson usage "$usage" -f ${./resume.jq})

    declare -A due=()
    while IFS=$'\t' read -r name marked_at is_due; do
      [[ -n "$name" ]] || continue
      due["$name $marked_at"]=$is_due
    done <<<"$candidates"

    declare -A sent=()
    while IFS= read -r line; do
      if [[ -n "''${due[$line]+x}" ]]; then
        sent["$line"]=1
      fi
    done <"$ledger"

    : >"$ledger.tmp"
    for key in "''${!sent[@]}"; do
      echo "$key" >>"$ledger.tmp"
    done
    mv "$ledger.tmp" "$ledger"

    status=0
    for key in "''${!due[@]}"; do
      [[ "''${due[$key]}" == true && -z "''${sent[$key]+x}" ]] || continue
      name=''${key% *}
      if jq -cn --arg to "$name" '{to: $to, text: "continue"}' | event-pub session.message >/dev/null; then
        echo "$key" >>"$ledger"
      else
        echo "limit-resume: cannot send to $name" >&2
        status=1
      fi
    done
    exit "$status"
  '';
}
