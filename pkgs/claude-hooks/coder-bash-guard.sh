input="$(cat)"
cmd="$(jq -r '.tool_input.command // empty' <<<"$input")"
deny() {
	jq -n --arg r "$1" '{hookSpecificOutput:{hookEventName:"PreToolUse",permissionDecision:"deny",permissionDecisionReason:$r}}'
	exit 0
}

allowed='^nix (build|flake check)( |$)'
shell_syntax="[;&|<>\`\$()\\\\[:cntrl:]]"

[[ "$cmd" =~ $allowed ]] || deny "Only 'nix build' and 'nix flake check' are allowed for coder."
[[ "$cmd" =~ $shell_syntax ]] && deny "No chaining, redirects, substitution or other shell syntax is allowed for coder."
exit 0
