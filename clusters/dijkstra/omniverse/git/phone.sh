#!/bin/sh
set -eu

server_repo=/data/vault.git

env -u GIT_DIR -u GIT_WORK_TREE git init -q --bare -b main "$server_repo"
git config -f "$server_repo/config" receive.denyNonFastForwards true
git config -f "$server_repo/config" receive.denyDeletes true

git init -q -b main
git config core.fileMode false
git config remote.origin.url "$server_repo"
rm -f "$GIT_DIR/index.lock"

client_connected() {
	netstat -tn | grep -Eq ':22 .*ESTABLISHED'
}

sync() {
	sh /etc/vault/vault-sync.sh || true
}

trap 'exit 0' TERM

while true; do
	if client_connected; then
		echo "A client is connected, trying again later"
	elif git rev-parse -q --verify HEAD >/dev/null; then
		sync
	elif git fetch -q origin '+refs/heads/main:refs/remotes/origin/main'; then
		git merge -q origin/main || sync
	fi
	sleep 60 &
	wait $!
done
