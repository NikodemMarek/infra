{pkgs}: let
  server = ../clusters/dijkstra/omniverse/git;
  syncFor = device: pkgs.lib.getExe (pkgs.vault-sync.override {inherit device;});
in
  pkgs.runCommand "vault-sync-test" {nativeBuildInputs = [pkgs.git];} ''
    export HOME=$PWD/home
    mkdir "$HOME"
    git config --global user.name tester
    git config --global user.email tester@example.com
    git config --global init.defaultBranch main
    root=$PWD
    failures=()

    fail() {
      echo "FAIL: $*" >&2
      exit 1
    }

    equal() {
      [ "$1" = "$2" ] || fail "$3: expected '$2', got '$1'"
    }

    succeeds() {
      "$@" || fail "exit $? from: $*"
    }

    stops() {
      if "$@"; then
        fail "expected a non-zero exit from: $*"
      fi
    }

    on_server() {
      git --git-dir="$vault/server.git" "$@"
    }

    on_yenn() {
      (cd "$vault/yenn" && "$@")
    }

    on_phone() {
      (cd "$vault/phone" && GIT_DIR="$vault/phone.git" GIT_WORK_TREE="$vault/phone" "$@")
    }

    on() {
      local device=$1
      shift
      "on_$device" "$@"
    }

    phone_script() {
      case $phone_runner in
      packaged) ${syncFor "phone"} ;;
      busybox)
        env PATH=${pkgs.busybox}/bin:${pkgs.git}/bin VAULT_DEVICE=phone VAULT_IGNORE=${server}/gitignore \
          ${pkgs.busybox}/bin/sh ${server}/vault-sync.sh
        ;;
      esac
    }

    sync_yenn() {
      on_yenn ${syncFor "yenn"}
    }

    sync_phone() {
      on_phone phone_script
    }

    other() {
      case $1 in
      yenn) echo phone ;;
      phone) echo yenn ;;
      esac
    }

    write() {
      mkdir -p "$(dirname -- "$vault/$1/$2")"
      printf '%s\n' "$3" >"$vault/$1/$2"
    }

    content() {
      cat -- "$vault/$1/$2"
    }

    present() {
      [ -e "$vault/$1/$2" ] || fail "$1 lacks $2"
    }

    absent() {
      [ ! -e "$vault/$1/$2" ] || fail "$1 still has $2"
    }

    files_of() {
      (cd "$vault/$1" && find . -path ./.git -prune -o -type f -print0 | sort -z | xargs -0 -r sha256sum)
    }

    server_main() {
      on_server rev-parse main
    }

    server_files() {
      on_server ls-tree -r --name-only main
    }

    head_of() {
      on "$1" git rev-parse -q --verify HEAD || echo none
    }

    git_dir_of() {
      on "$1" git rev-parse --absolute-git-dir
    }

    has_ref() {
      on "$1" git rev-parse -q --verify "$2" >/dev/null
    }

    server_has_ref() {
      on_server rev-parse -q --verify "$1" >/dev/null
    }

    merge_in_progress() {
      [ -e "$(git_dir_of "$1")/MERGE_HEAD" ]
    }

    new_server() {
      vault=$(mktemp -d "$root/vault.XXXXXX")
      git init -q --bare "$vault/server.git"
      on_server config receive.denyNonFastForwards true
      on_server config receive.denyDeletes true
    }

    new_vault() {
      new_server
      git clone -q "$vault/server.git" "$vault/yenn" 2>/dev/null
      write yenn "shared note.md" "$(seq 1 30)"
      on_yenn git add -A
      on_yenn git commit -q -m seed
      on_yenn git push -q origin HEAD:refs/heads/main
      mkdir "$vault/phone"
      on_phone git init -q
      on_phone git config core.fileMode false
      on_phone git config remote.origin.url "$vault/server.git"
      on_phone git fetch -q origin '+refs/heads/main:refs/remotes/origin/main'
      on_phone git reset -q --hard origin/main
    }

    sync_both() {
      succeeds "sync_$1"
      succeeds "sync_$(other "$1")"
    }

    travels() {
      local from=$1 to
      to=$(other "$from")
      local names=("with space.md" "zażółć gęślą ü.md" "-leading dash.md" "folder é/-nested file.md")
      new_vault

      for name in "''${names[@]}"; do write "$from" "$name" "new $name"; done
      write "$from" .obsidian/x ignored
      write "$from" a.tacitpart ignored
      write "$from" "folder é/.obsidian/y" ignored
      write "$from" "folder é/b.tacitpart" ignored
      sync_both "$from"
      for name in "''${names[@]}"; do equal "$(content "$to" "$name")" "new $name" "new file $name"; done
      for name in .obsidian/x a.tacitpart "folder é/.obsidian/y" "folder é/b.tacitpart"; do
        absent "$to" "$name"
        present "$from" "$name"
      done
      equal "$(on_server log --all --name-only --format= | grep -c -e obsidian -e tacitpart || true)" 0 "ignored files on the server"

      for name in "''${names[@]}"; do write "$from" "$name" "edited $name"; done
      sync_both "$from"
      for name in "''${names[@]}"; do equal "$(content "$to" "$name")" "edited $name" "edit of $name"; done

      for name in "''${names[@]}"; do mv -- "$vault/$from/$name" "$vault/$from/$name.renamed é.md"; done
      sync_both "$from"
      for name in "''${names[@]}"; do
        absent "$to" "$name"
        equal "$(content "$to" "$name.renamed é.md")" "edited $name" "rename of $name"
      done

      for name in "''${names[@]}"; do rm -- "$vault/$from/$name.renamed é.md"; done
      sync_both "$from"
      for name in "''${names[@]}"; do absent "$to" "$name.renamed é.md"; done
      equal "$(server_files)" "shared note.md" "server files after deletions"
    }

    merges() {
      local first=$1 second
      second=$(other "$first")
      new_vault
      write "$first" "shared note.md" "$(echo "top from $first"; seq 2 30)"
      write "$second" "shared note.md" "$(seq 1 29; echo "bottom from $second")"
      write "$first" "only $first.md" "$first"
      write "$second" "only $second.md" "$second"
      sync_both "$first"
      succeeds "sync_$first"
      local expected
      expected=$(echo "top from $first"; seq 2 29; echo "bottom from $second")
      for device in yenn phone; do
        equal "$(content "$device" "shared note.md")" "$expected" "merged note on $device"
        equal "$(content "$device" "only yenn.md")" yenn "yenn file on $device"
        equal "$(content "$device" "only phone.md")" phone "phone file on $device"
      done
      if server_has_ref refs/stopped/yenn || server_has_ref refs/stopped/phone; then
        fail "a clean merge left a stop ref"
      fi
    }

    conflicting_edits() {
      local first=$1 second
      second=$(other "$first")
      write "$first" "shared note.md" "$2 from $first"
      write "$second" "shared note.md" "$2 from $second"
      succeeds "sync_$first"
    }

    check_stopped_on_conflict() {
      local device=$1 files main
      files=$(files_of "$device")
      main=$(server_main)
      stops "sync_$device"
      equal "$(files_of "$device")" "$files" "files of $device"
      equal "$(grep -rlE '^(<<<<<<<|>>>>>>>)' "$vault/$device" | wc -l)" 0 "files with conflict markers"
      if merge_in_progress "$device"; then fail "$device has MERGE_HEAD"; fi
      equal "$(server_main)" "$main" "server main"
      equal "$(on_server rev-parse "conflict-$device")" "$(head_of "$device")" "conflict-$device"
      equal "$(on_server show "conflict-$device:shared note.md")" "$(content "$device" "shared note.md")" "note on conflict-$device"
      equal "$(on_server cat-file -t "refs/stopped/$device")" blob "type of refs/stopped/$device"
      on_server cat-file blob "refs/stopped/$device" | grep -F "shared note.md" || fail "stop blob does not name the file"
    }

    conflict_stops() {
      local first=$1 second
      second=$(other "$first")
      new_vault
      conflicting_edits "$first" one
      check_stopped_on_conflict "$second"
      local head
      head=$(head_of "$second")
      check_stopped_on_conflict "$second"
      equal "$(head_of "$second")" "$head" "HEAD of $second after the second run"
    }

    resolution() {
      new_vault
      conflicting_edits yenn one
      check_stopped_on_conflict phone

      succeeds sync_yenn
      has_ref yenn refs/stopped/phone || fail "yenn did not learn that the phone stopped"
      on_yenn git merge origin/conflict-phone && fail "the merge on yenn should conflict"
      write yenn "shared note.md" "one from yenn"
      on_yenn git add -A
      on_yenn git commit -q --no-edit
      succeeds sync_yenn
      succeeds sync_phone
      equal "$(content phone "shared note.md")" "one from yenn" "resolution on the phone"
      if server_has_ref refs/stopped/phone; then fail "server keeps refs/stopped/phone"; fi
      succeeds sync_yenn
      if has_ref yenn refs/stopped/phone; then fail "yenn keeps refs/stopped/phone"; fi

      local previous
      previous=$(on_server rev-parse conflict-phone)
      conflicting_edits yenn two
      check_stopped_on_conflict phone
      [ "$(on_server rev-parse conflict-phone)" != "$previous" ] || fail "conflict-phone was not updated"
    }

    seed_many() {
      new_vault
      for i in $(seq 1 60); do write yenn "many/file $i.md" "content $i"; done
      sync_both yenn
    }

    delete_files() {
      for i in $(seq 1 "$2"); do rm -- "$vault/$1/many/file $i.md"; done
    }

    count_server_files() {
      server_files | grep -c '^many' || true
    }

    too_many_deletes() {
      local device=$1 head main
      seed_many
      delete_files "$device" 51
      head=$(head_of "$device")
      main=$(server_main)
      stops "sync_$device"
      equal "$(head_of "$device")" "$head" "HEAD of $device"
      equal "$(server_main)" "$main" "server main"
      server_has_ref "refs/stopped/$device" || fail "no refs/stopped/$device on the server"
      has_ref "$device" "refs/stopped/$device" || fail "no refs/stopped/$device on $device"

      on "$device" git restore .
      for i in $(seq 1 60); do present "$device" "many/file $i.md"; done
      succeeds "sync_$device"
      equal "$(count_server_files)" 60 "server files after restore"
      if server_has_ref "refs/stopped/$device"; then fail "server keeps refs/stopped/$device"; fi

      delete_files "$device" 51
      stops "sync_$device"
      VAULT_MAX_DELETES=9999 succeeds "sync_$device"
      equal "$(count_server_files)" 9 "server files after accepting"
      if server_has_ref "refs/stopped/$device"; then fail "server keeps refs/stopped/$device"; fi
    }

    fifty_deletes() {
      seed_many
      delete_files "$1" 50
      succeeds "sync_$1"
      equal "$(count_server_files)" 10 "server files"
    }

    folder_rename() {
      seed_many
      mv "$vault/$1/many" "$vault/$1/many renamed"
      sync_both "$1"
      equal "$(count_server_files)" 60 "server files"
      for i in $(seq 1 60); do present "$(other "$1")" "many renamed/file $i.md"; done
      absent "$(other "$1")" "many/file 1.md"
    }

    check_incomplete() {
      local device=$1 head files main
      head=$(head_of "$device")
      files=$(files_of "$device")
      main=$(server_main)
      stops "sync_$device"
      equal "$(head_of "$device")" "$head" "HEAD of $device"
      equal "$(files_of "$device")" "$files" "files of $device"
      equal "$(server_main)" "$main" "server main"
    }

    no_index() {
      new_vault
      write "$1" "local.md" local
      rm "$(git_dir_of "$1")/index"
      check_incomplete "$1"
    }

    no_commit() {
      new_vault
      rm -rf "$(git_dir_of "$1")"
      on "$1" git init -q
      on "$1" git config remote.origin.url "$vault/server.git"
      on "$1" git fetch -q origin '+refs/heads/main:refs/remotes/origin/main'
      write "$1" "local.md" local
      check_incomplete "$1"
    }

    no_commit_with_index() {
      new_vault
      on "$1" git update-ref -d refs/heads/main
      write "$1" "local.md" local
      check_incomplete "$1"
    }

    no_origin_main() {
      new_vault
      write "$1" "local.md" local
      on "$1" git update-ref -d refs/remotes/origin/main
      check_incomplete "$1"
    }

    merge_head() {
      local device=$1
      new_vault
      conflicting_edits "$(other "$device")" one
      on "$device" git commit -q -a -m local
      on "$device" git fetch -q origin '+refs/heads/main:refs/remotes/origin/main'
      on "$device" git merge -q origin/main && fail "the merge should conflict"
      write "$device" "untracked.md" untracked
      local head files index refs
      head=$(head_of "$device")
      files=$(files_of "$device")
      index=$(on "$device" git ls-files --stage)
      refs=$(on_server for-each-ref)
      succeeds "sync_$device"
      merge_in_progress "$device" || fail "MERGE_HEAD is gone"
      equal "$(head_of "$device")" "$head" "HEAD"
      equal "$(files_of "$device")" "$files" "files"
      equal "$(on "$device" git ls-files --stage)" "$index" "index"
      equal "$(on_server for-each-ref)" "$refs" "server refs"

      touch -d '2 days ago' "$(git_dir_of "$device")/vault-sync-waiting"
      stops "sync_$device"
      equal "$(files_of "$device")" "$files" "files after the reminder"
    }

    unfinished_rebase() {
      local device=$1 main
      new_vault
      conflicting_edits "$(other "$device")" one
      on "$device" git commit -q -a -m local
      on "$device" git fetch -q origin '+refs/heads/main:refs/remotes/origin/main'
      on "$device" git rebase -q origin/main && fail "the rebase should conflict"
      main=$(server_main)
      succeeds "sync_$device"
      equal "$(server_main)" "$main" "server main"
      [ -n "$(on "$device" git ls-files -u)" ] || fail "the conflict was marked as resolved"
    }

    nested_repo() {
      local device=$1 head
      new_vault
      head=$(head_of "$device")
      git init -q "$vault/$device/projekt ż"
      git -C "$vault/$device/projekt ż" commit -q --allow-empty -m nested
      stops "sync_$device"
      equal "$(head_of "$device")" "$head" "HEAD of $device"
      on_server cat-file blob "refs/stopped/$device" | grep -F "projekt ż" || fail "stop blob does not name the repository"
      mv "$vault/$device/projekt ż/.git" "$vault/nested.git"
      write "$device" "projekt ż/note.md" kept
      sync_both "$device"
      equal "$(content "$(other "$device")" "projekt ż/note.md")" kept "former nested repository"
    }

    undo_keeps_edits() {
      local device=$1
      seed_many
      delete_files "$device" 51
      stops "sync_$device"
      write "$device" "shared note.md" "edited after the stop"
      on "$device" git ls-files -dz | on "$device" xargs -0 git restore --
      sync_both "$device"
      equal "$(count_server_files)" 60 "server files after the undo"
      equal "$(content "$(other "$device")" "shared note.md")" "edited after the stop" "later edit"
    }

    unreachable() {
      local device=$1 head marker
      new_vault
      head=$(head_of "$device")
      mv "$vault/server.git" "$vault/away.git"
      write "$device" "offline.md" offline
      succeeds "sync_$device"
      equal "$(on "$device" git rev-parse HEAD^)" "$head" "parent of the offline commit"
      equal "$(on "$device" git show HEAD:offline.md)" offline "offline commit"
      marker=$(git_dir_of "$device")/vault-sync-waiting
      [ -e "$marker" ] || fail "no vault-sync-waiting marker"
      succeeds "sync_$device"

      mv "$vault/away.git" "$vault/server.git"
      sync_both "$device"
      equal "$(content "$(other "$device")" offline.md)" offline "offline file after reconnect"

      mv "$vault/server.git" "$vault/away.git"
      succeeds "sync_$device"
      touch -d '23 hours ago' "$marker"
      succeeds "sync_$device"
      touch -d '2 days ago' "$marker"
      stops "sync_$device"
    }

    shallow_yenn() {
      new_vault
      write yenn "history.md" first
      succeeds sync_yenn
      write yenn "history.md" second
      succeeds sync_yenn

      mv "$vault/yenn" "$vault/full"
      mkdir "$vault/yenn"
      cp "$vault/full/shared note.md" "$vault/full/history.md" "$vault/yenn/"
      write yenn "already here.md" "already here"
      on_yenn git init -q
      on_yenn git remote add origin "file://$vault/server.git"
      on_yenn git fetch -q --depth 1 origin
      on_yenn git reset -q origin/main
      equal "$(on_yenn git rev-parse --is-shallow-repository)" true "shallow"

      sync_both yenn
      equal "$(content phone "already here.md")" "already here" "existing file"
      write phone "from phone.md" phone
      write yenn "from yenn.md" yenn
      sync_both phone
      succeeds sync_phone
      for device in yenn phone; do
        equal "$(content "$device" "from phone.md")" phone "phone file on $device"
        equal "$(content "$device" "from yenn.md")" yenn "yenn file on $device"
        equal "$(content "$device" "history.md")" second "history on $device"
      done
      equal "$(on_yenn git rev-parse --is-shallow-repository)" true "still shallow"
    }

    run_case() {
      local status
      echo "=== [phone: $phone_runner] $*"
      set +e
      (
        set -e
        "$@"
      )
      status=$?
      set -e
      if [ "$status" -eq 0 ]; then
        echo "=== PASS [phone: $phone_runner] $*"
      else
        echo "=== FAILED [phone: $phone_runner] $*"
        failures+=("[phone: $phone_runner] $*")
      fi
    }

    for phone_runner in packaged busybox; do
      for device in yenn phone; do
        run_case travels "$device"
        run_case merges "$device"
        run_case conflict_stops "$device"
        run_case too_many_deletes "$device"
        run_case fifty_deletes "$device"
        run_case folder_rename "$device"
        run_case no_index "$device"
        run_case no_commit "$device"
        run_case no_commit_with_index "$device"
        run_case no_origin_main "$device"
        run_case merge_head "$device"
        run_case unreachable "$device"
        run_case unfinished_rebase "$device"
        run_case nested_repo "$device"
        run_case undo_keeps_edits "$device"
      done
      run_case resolution
      run_case shallow_yenn
    done

    if [ "''${#failures[@]}" -gt 0 ]; then
      printf 'failed: %s\n' "''${failures[@]}"
      exit 1
    fi
    touch "$out"
  ''
