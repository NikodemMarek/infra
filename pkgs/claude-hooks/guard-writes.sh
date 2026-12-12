MODE="${1:-}"
CFG="${CLAUDE_CONFIG_DIR:-$HOME/.claude}"
MEM="${CLAUDE_MEMORY_DIR:-}"
PROJECTS="${CLAUDE_PROJECTS_DIR:-}"
input="$(cat)"
path="$(jq -r '.tool_input.file_path // .tool_input.notebook_path // empty' <<<"$input")"
cwd="$(jq -r '.cwd // empty' <<<"$input")"
[ -z "$cwd" ] && cwd="$PWD"

deny() {
	jq -n --arg r "$1" '{hookSpecificOutput:{hookEventName:"PreToolUse",permissionDecision:"deny",permissionDecisionReason:$r}}'
	exit 0
}

[ -z "$MEM" ] && deny "CLAUDE_MEMORY_DIR is not set; start claude through the nix wrapper."
[ -z "$path" ] && deny "No file path in tool input."
case "$path" in /*) ;; *) path="$cwd/$path" ;; esac
abs="$(realpath -m -- "$path")"
under() {
	case "$abs/" in "$(realpath -m -- "$1")"/*) return 0 ;; esac
	return 1
}

case "$abs" in */.git/* | */.git) deny "Writing inside .git is not allowed for this agent." ;; esac
case "$abs" in */.jj/* | */.jj) deny "Writing inside .jj is not allowed for this agent." ;; esac

case "$MODE" in code | tests) ;; *) deny "Unknown mode $MODE (expected code or tests)." ;; esac

home="$cwd"
case "$(dirname -- "$cwd")" in *.agents) home="$(dirname -- "$cwd")" && home="${home%.agents}" ;; esac
under "$cwd" || { [ -n "$PROJECTS" ] && under "$PROJECTS" && ! under "$home" && ! under "$home.agents"; } ||
	deny "Writes outside the working directory ($cwd) and other repos under ${PROJECTS:-\$CLAUDE_PROJECTS_DIR (unset)} are not allowed (got $abs)."
for p in "$HOME/.claude" "$CFG" "$HOME/.ssh" "$HOME/.gnupg" "$HOME/.config" "$HOME/.local" "$HOME/.aws" "$HOME/.kube" "$HOME/.m2/settings.xml" "$MEM"; do
	under "$p" && deny "Path $abs is protected (config/secrets/memory dir)."
done
[ "$(dirname -- "$abs")" = "$HOME" ] && case "$(basename -- "$abs")" in .*) deny "Home dotfiles are protected." ;; esac
case "$(basename -- "$abs")" in .env | .env.* | *.pem | *.key | id_rsa* | id_ed25519*) deny "Secret-like files are protected." ;; esac
[ "$MODE" = tests ] || exit 0

case "$abs" in */test/* | */tests/* | */__tests__/* | */spec/* | */specs/* | */testdata/* | */fixtures/* | */testing/*) exit 0 ;; esac
case "$(basename -- "$abs")" in
test_* | *_test.* | *_tests.* | *.test.* | *.spec.* | *_spec.* | *Test.* | *Tests.* | conftest.py) exit 0 ;;
esac
deny "Only test files may be written (test/, tests/, __tests__/, spec/, testdata/, fixtures/, *_test.*, test_*, *.test.*, *.spec.*, *Test.*, ...); got $abs."
