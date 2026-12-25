input=$(cat)

{
	read -r dir
	read -r session_name
} < <(echo "$input" | jq -r '
  (.workspace.current_dir // .cwd // ""),
  (.session_name // "")')

usage=$(echo "$input" | jq -c '
  (.rate_limits // {}) as $r
  | [("five_hour", "seven_day") as $w | select($r[$w].used_percentage != null)
     | {key: $w, value: {used_pct: ($r[$w].used_percentage | round), resets_at: ($r[$w].resets_at // null)}}] as $ws
  | if ($ws | length) == 0 then empty
    else ($ws | from_entries) + {source: "statusline", limited: any(("five_hour", "seven_day"); $r[.].used_percentage >= 100)} end' 2>/dev/null)
usage_file="${XDG_RUNTIME_DIR:-/tmp}/claude-statusline-usage"
if [ -n "$usage" ] && [ "$usage" != "$(cat "$usage_file" 2>/dev/null)" ]; then
	printf '%s' "$usage" >"$usage_file"
	printf '%s' "$usage" | event-pub usage.updated >/dev/null 2>&1 &
fi

[ -z "$dir" ] && dir=$(pwd)

location=""
if info=$(cd "$dir" 2>/dev/null && jw info 2>/dev/null); then
	location=$(echo "$info" | jq -r '
    .repo + (if .subdir != "" then "/" + .subdir else "" end)
    + " ws:\(.workspace) @\(.change // "")" + (if .stack then " \(.stack.index)/\(.stack.size)" else "" end)')
fi

session=$(jw session get 2>/dev/null | jq -r --arg name "$session_name" '
  ((.title // "") | if . == "" then $name else . end | if length > 40 then .[:39] + "…" else . end) as $title
  | [$title,
     (.kind // "" | if . == "task" or . == "" then "" else "[\(.)]" end),
     (.status // ""),
     (.cache_expires_at | numbers | . - now | if . <= 0 then "cache:cold" else "cache:\(. / 60 | ceil)m" end),
     ((.mrs // [])[]
       | (capture("/merge_requests/(?<n>[0-9]+)") | "!" + .n) // (capture("/pull/(?<n>[0-9]+)") | "#" + .n) // empty)]
  | map(select(. != "")) | join(" ")' 2>/dev/null)

CLAUDE_STATUSLINE_LOCATION="$location" CLAUDE_STATUSLINE_SESSION="$session" exec claude-statusline <<<"$input"
