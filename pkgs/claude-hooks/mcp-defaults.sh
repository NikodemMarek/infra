dir="${1:-}"
mcp="$dir/.mcp.json"
settings="$dir/.claude/settings.local.json"
if [ -z "$dir" ] || [ ! -f "$mcp" ]; then
	exit 0
fi
files=("${CLAUDE_CONFIG_DIR:-$HOME/.claude}/settings.json" "$dir/.claude/settings.json" "$settings")
for i in "${!files[@]}"; do
	[ -e "${files[$i]}" ] || files[i]=/dev/null
done
if ! out="$(jq -n --slurpfile m "$mcp" --slurpfile g "${files[0]}" --slurpfile p "${files[1]}" --slurpfile l "${files[2]}" '
  [($g, $p, $l) | (.[0] // {}) | if type != "object" then error("not an object") else . end] as $all
  | if any($all[]; .enableAllProjectMcpServers == true) then empty else . end
  | ([$all[] | (.enabledMcpjsonServers // []) + (.disabledMcpjsonServers // [])] | add) as $known
  | [($m[0].mcpServers // {}) | keys_unsorted[] | select(. as $n | $known | index($n) | not)] as $add
  | if ($add | length) == 0 then empty
    else $all[2] | .disabledMcpjsonServers = ((.disabledMcpjsonServers // []) + $add) end
  ')"; then
	echo "claude-mcp-defaults: leaving $settings alone" >&2
	exit 0
fi
if [ -z "$out" ]; then
	exit 0
fi
if mkdir -p -- "$dir/.claude" && tmp="$(mktemp -- "$settings.XXXXXX")"; then
	printf '%s\n' "$out" >"$tmp" && mv -f -- "$tmp" "$settings"
	rm -f -- "$tmp"
fi
exit 0
