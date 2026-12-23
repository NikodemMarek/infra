# vault-sync

Commits, merges and pushes the vault in the current directory. The server pod runs the same script on the phone's folder; the script and ignore list live in `clusters/dijkstra/omniverse/git/`.

| What | Where |
|------|-------|
| Server | `ssh://yenn@git.omniverse.svc.cluster.local/data/vault.git` (git), user `phone`, folder `/vault` (SFTP; `/test` is not synced, for trying an app); keys in `authorized-keys/` |
| FolderSync | temporary files on, conflicts skipped, `.obsidian` and `.trash` excluded |
| Timer on `yenn` | user unit `vault-sync`, runs only if `~/omniverse/.git/vault-sync-enabled` exists |
| `VAULT_MAX_DELETES` | deletions allowed in one run, default 50 |
| `refs/stopped/<device>` | why a device stopped; `yenn` shows it as a notification |
| `conflict-<device>` | the commits of a device that stopped on a conflict |

| Stopped | Do |
|---------|----|
| Phone clone incomplete | files were in `/vault` before the first checkout: move them away over SFTP |
| Phone conflict | on `yenn`: `git merge origin/conflict-phone`, fix, commit |
| `yenn` conflict | `git merge origin/main`, fix, commit |
| Deletions on `yenn` | accept: `VAULT_MAX_DELETES=9999 vault-sync`; undo: `git ls-files -dz \| xargs -0 git restore --` |
| Deletions on the phone | accept: `kubectl -n omniverse exec deploy/git -c phone -- env VAULT_MAX_DELETES=9999 sh /etc/vault/vault-sync.sh`; undo: `kubectl -n omniverse exec deploy/git -c phone -- sh -c 'git ls-files -dz \| xargs -0 git restore --'` |
