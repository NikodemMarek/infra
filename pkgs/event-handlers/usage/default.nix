{
  writeShellApplication,
  coreutils,
  util-linux,
  libnotify,
  jq,
}:
# event handler: a usage.updated event is kept as the latest Claude subscription usage in
# $XDG_STATE_HOME/claude-usage.json (read by the first mate), and notifies when the usage is
# limited and when a window crosses 80% / 95%, each once per window period. Events arrive stale and out
# of order (idle sessions repeat old values): per window only a later resets_at replaces the stored one, the
# same resets_at keeps the larger used_pct, so the file is also the notification state.
writeShellApplication {
  name = "event-handler-usage";
  runtimeInputs = [
    coreutils
    util-linux
    libnotify
    jq
  ];
  text = ''
    event=$(cat)

    state=''${XDG_STATE_HOME:-$HOME/.local/state}
    usage_file=$state/claude-usage.json
    mkdir -p "$state"

    # handlers run concurrently
    exec 9>"$state/claude-usage.lock"
    flock 9

    now=$(date +%s)
    old='{}'
    if [[ -s "$usage_file" ]]; then old=$(jq -cn 'try input catch {}' "$usage_file"); fi

    result=$(jq -c --argjson old "$old" --argjson now "$now" -f ${./usage.jq} <<<"$event")

    jq -c .state <<<"$result" >"$usage_file.tmp"
    mv "$usage_file.tmp" "$usage_file"

    while IFS=$'\t' read -r urgency text; do
      notify-send -a usage -u "$urgency" -- "$text" || true
    done < <(jq -r '.notes[] | [.urgency, .text] | @tsv' <<<"$result")
  '';
}
