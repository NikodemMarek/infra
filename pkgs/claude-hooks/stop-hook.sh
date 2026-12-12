input=$(cat)
[ -n "${AGENT_SESSION:-}" ] || exit 0
claude-status-hook idle <<<"$input"
[ -z "${AGENT_HEADLESS:-}" ] || exit 0
jq -c --arg session "$AGENT_SESSION" '{session: $session}
  + (if (.last_assistant_message | type) == "string" then {body: .last_assistant_message} else {} end)' <<<"$input" |
	event-pub claude.waiting >&2
exit 0
