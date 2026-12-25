input=$(cat)

{
	read -r dir
	read -r session_name
	read -r start
	read -r model
	read -r ctx
	read -r limits
	read -r cost
	read -r lines
} < <(echo "$input" | jq -r '
  (.workspace.current_dir // .cwd // ""),
  (.session_name // ""),
  (.session.start_time // ""),
  (.model.display_name // ""),
  (.context_window.used_percentage | if . != null then "ctx:\(round)%" else "" end),
  ([(.rate_limits.five_hour.used_percentage | select(. != null) | "5h:\(round)%"),
    (.rate_limits.seven_day.used_percentage | select(. != null) | "7d:\(round)%")] | join(" ")),
  (.cost.total_cost_usd // ""),
  ((.cost.total_lines_added // 0) as $a | (.cost.total_lines_removed // 0) as $r
    | if $a + $r > 0 then "+\($a)/-\($r)" else "" end)')

[ -z "$dir" ] && dir=$(pwd)
location="${CLAUDE_STATUSLINE_LOCATION:-}"
short_dir="${dir/#"$HOME"/\~}"

jj_info=""
if [ -z "$location" ] && change=$(cd "$dir" 2>/dev/null && jj --ignore-working-copy log --no-graph -r @ -T 'change_id.shortest(8)' 2>/dev/null); then
	jj_info="@$change"
fi

git_branch=""
git_dirty=""
if [ -z "$location$jj_info" ] && command -v git >/dev/null 2>&1 && git -C "$dir" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
	git_branch=$(git -C "$dir" branch --show-current 2>/dev/null)
	if [ -n "$(git -C "$dir" status --porcelain 2>/dev/null)" ]; then
		git_dirty='[$]'
	fi
fi

session="${CLAUDE_STATUSLINE_SESSION:-${session_name:0:40}}"

cost_lines=""
[ -n "$cost" ] && cost_lines=$(printf '$%.2f' "$cost")
[ -n "$lines" ] && cost_lines="${cost_lines:+$cost_lines }$lines"

if [ -n "$start" ]; then
	now=$(date +%s)
	elapsed=$((now - start / 1000))
	if [ "$elapsed" -ge 3600 ]; then
		uptime="$((elapsed / 3600))h$(((elapsed % 3600) / 60))m"
	elif [ "$elapsed" -ge 60 ]; then
		uptime="$((elapsed / 60))m"
	else
		uptime="${elapsed}s"
	fi
else
	uptime=""
fi

out="${location:-$short_dir}"
[ -n "$jj_info" ] && out="$out $jj_info"
[ -n "$git_branch" ] && out="$out on  $git_branch $git_dirty"
[ -n "$session" ] && out="$out | $session"
[ -n "$model" ] && out="$out | $model"
[ -n "$ctx" ] && out="$out | $ctx"
[ -n "$limits" ] && out="$out | $limits"
[ -n "$cost_lines" ] && out="$out | $cost_lines"
[ -n "$uptime" ] && out="$out | ${uptime}"

printf '%s' "$out"
