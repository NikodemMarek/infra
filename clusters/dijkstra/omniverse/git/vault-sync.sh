#!/bin/sh
set -eu

: "${VAULT_DEVICE:?}" "${VAULT_IGNORE:?}"

max_deletes=${VAULT_MAX_DELETES:-50}
stop_ref=refs/stopped/$VAULT_DEVICE
conflict_branch=conflict-$VAULT_DEVICE
minutes_per_day=1440

export GIT_AUTHOR_NAME=vault-sync GIT_AUTHOR_EMAIL=vault-sync@localhost
export GIT_COMMITTER_NAME=vault-sync GIT_COMMITTER_EMAIL=vault-sync@localhost
export GIT_CONFIG_COUNT=3
export GIT_CONFIG_KEY_0=core.excludesFile GIT_CONFIG_VALUE_0="$VAULT_IGNORE"
export GIT_CONFIG_KEY_1=maintenance.autoDetach GIT_CONFIG_VALUE_1=false
export GIT_CONFIG_KEY_2=core.quotePath GIT_CONFIG_VALUE_2=false

stop() {
	trap - EXIT
	echo "$1" >&2
	git update-ref "$stop_ref" "$(echo "$1" | git hash-object -w --stdin)"
	git push -q origin "+$stop_ref" || true
	exit 1
}

stop_on_failure() {
	[ "$1" -eq 0 ] || stop "Sync failed unexpectedly, see its log"
}

clear_stop() {
	git rev-parse -q --verify "$stop_ref" >/dev/null || return 0
	git update-ref -d "$stop_ref"
	git push -q origin ":$stop_ref"
}

retry_later() {
	[ -e "$waiting_since" ] || touch "$waiting_since"
	[ -z "$(find "$waiting_since" -mmin "+$minutes_per_day")" ] ||
		stop "No successful sync with the server for a day"
	exit 0
}

require_complete_clone() {
	if ! git rev-parse -q --verify 'HEAD^{commit}' >/dev/null ||
		! git rev-parse -q --verify 'refs/remotes/origin/main^{commit}' >/dev/null ||
		[ ! -e "$git_dir/index" ]; then
		stop "The clone is incomplete, nothing was synced"
	fi
}

git_operation_unfinished() {
	[ -e "$git_dir/MERGE_HEAD" ] || [ -d "$git_dir/rebase-merge" ] ||
		[ -d "$git_dir/rebase-apply" ] || [ -n "$(git ls-files -u)" ]
}

commit_local_changes() {
	git add -A
	nested_repos=$(git ls-files -s | sed -n 's/^160000 [^	]*	//p' | tr '\n' ' ')
	if [ -n "$nested_repos" ]; then
		git reset -q
		stop "Git repositories inside the vault can't be synced: $nested_repos"
	fi
	deletes=$(git diff --cached --name-only --diff-filter=D -M | wc -l)
	if [ "$deletes" -gt "$max_deletes" ]; then
		git reset -q
		stop "$((deletes)) files were deleted at once, more than the limit of $max_deletes"
	fi
	git diff --cached --quiet || git commit -q -m "chore(vault): sync from $VAULT_DEVICE"
}

merge_server_changes() {
	merge_status=0
	merge_report=$(git merge-tree --write-tree --name-only --no-messages HEAD origin/main) || merge_status=$?
	case $merge_status in
	0) git merge -q --no-edit origin/main ;;
	1)
		git push -q origin "HEAD:refs/heads/$conflict_branch"
		stop "Changed on both sides: $(echo "$merge_report" | tail -n +2 | tr '\n' ' ')"
		;;
	*) return "$merge_status" ;;
	esac
}

git_dir=$(git rev-parse --absolute-git-dir)
waiting_since=$git_dir/vault-sync-waiting

cd "$(git rev-parse --show-toplevel)"
trap 'stop_on_failure $?' EXIT

! git_operation_unfinished || retry_later
require_complete_clone
commit_local_changes
git fetch -q --prune origin '+refs/heads/*:refs/remotes/origin/*' '+refs/stopped/*:refs/stopped/*' || retry_later
merge_server_changes
git push -q origin HEAD:refs/heads/main || retry_later
clear_stop
rm -f "$waiting_since"
