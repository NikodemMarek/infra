esc() {
	escaped=$(printf '%s' "$1" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g' -e 's/	/\\t/g' | awk 'BEGIN { ORS = "\\n" } { print }')
	printf '%s' "${escaped%\\n}"
}

argv_json() {
	separator=""
	printf '['
	for argument in "$@"; do
		printf '%s"%s"' "$separator" "$(esc "$argument")"
		separator=","
	done
	printf ']'
}

record() {
	program=$1
	extra=$2
	shift 2
	input=$(cat)
	printf '{"program":"%s","argv":%s,"session":"%s","cwd":"%s","stdin":"%s"%s}\n' \
		"$program" "$(argv_json "$@")" "$(esc "${AGENT_SESSION-}")" "$(esc "$(pwd)")" "$(esc "$input")" "$extra" \
		>>"$FAKE_LOG_DIR/$program.log"
}
