{
  writeShellApplication,
  coreutils,
  util-linux,
  libnotify,
  jq,
  phone-push,
}:
writeShellApplication {
  name = "event-handler-usage";
  runtimeInputs = [
    coreutils
    util-linux
    libnotify
    jq
    phone-push
  ];
  text = ''
    event=$(cat)

    state=''${XDG_STATE_HOME:-$HOME/.local/state}
    usage_file=$state/claude-usage.json
    mkdir -p "$state"

    exec 9>"$state/claude-usage.lock"
    flock 9

    now=$(date +%s)
    old='{}'
    if [[ -s "$usage_file" ]]; then old=$(jq -cn 'try input catch {}' "$usage_file"); fi

    result=$(jq -c --argjson old "$old" --argjson now "$now" -f ${./usage.jq} <<<"$event")

    jq -c .state <<<"$result" >"$usage_file.tmp"
    mv "$usage_file.tmp" "$usage_file"
    exec 9>&-

    while IFS=$'\t' read -r urgency text; do
      notify-send -a usage -u "$urgency" -- "$text" || true
      jq -cn --arg urgency "$urgency" --arg text "$text" '
        {title: $text, priority: (if $urgency == "critical" then 4 else 3 end)}
      ' | phone-push || true
    done < <(jq -r '.notes[] | [.urgency, .text] | @tsv' <<<"$result")
  '';
}
