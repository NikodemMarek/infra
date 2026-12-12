{
  writeShellApplication,
  coreutils,
  libnotify,
  xdg-utils,
  jq,
  jw,
  urgency ? "normal",
}:
writeShellApplication {
  name = "event-handler-notify-${urgency}";
  runtimeInputs = [
    libnotify
    xdg-utils
    jq
    coreutils
  ];
  text = ''
    event=$(cat)
    export PATH="$PATH:${jw}/bin"

    summary=$(jq -r '"\(.project // .host): \(.type | split(".") | last | gsub("_"; " "))"' <<<"$event")
    body=$(jq -r '
      [ .title, (if .author then "by @\(.author)" else empty end),
        ((.body // "") | .[0:300]) ]
      | map(select(. != null and . != "") | @html) | join("\n")
    ' <<<"$event")
    url=$(jq -r '.url | strings // ""' <<<"$event")
    if [[ -z "$url" ]]; then
      session=$(jq -r '.session | strings | select(test("^[A-Za-z0-9][A-Za-z0-9._-]*\\z"))' <<<"$event" || true)
      if [[ -n "$session" ]]; then
        url=$(jw session get -s "$session" 2>/dev/null |
          jq -r '(.url | strings | select(. != "")) // (.mrs | arrays | first | strings) // ""' 2>/dev/null || true)
      fi
    fi

    url=$(jq -rn --arg u "$url" '$u | select(length <= 2048 and test("^https://[!-~]+\\z"))' || true)

    (
      action=$(notify-send -a events -u ${urgency} -A open=Open -- "$summary" "$body" || true)
      if [[ "$action" == open && -n "$url" ]]; then
        xdg-open "$url"
      fi
    ) </dev/null >/dev/null 2>&1 &
  '';
}
