mod common;

use common::{stack_block, Change, Env, Forge};
use serde_json::{json, Value};

fn target(v: &Value) -> &str {
    v["base"].as_str().expect("base")
}

fn desc(v: &Value) -> &str {
    v["body"].as_str().expect("body")
}

fn stack(forge: Forge) -> (Env, Change, Change) {
    let (e, a, b) = Env::with_stack(forge);
    assert_eq!(e.mr_count(), 0);
    (e, a, b)
}

fn refs(forge: Forge) -> [&'static str; 2] {
    match forge {
        Forge::GitLab => ["!1", "!2"],
        Forge::GitHub => ["#1", "#2"],
    }
}

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

fn count_pr(e: &Env, sub: &str) -> usize {
    e.calls().iter().filter(|c| Env::is_pr(c, sub)).count()
}

#[test]
fn gitlab_stack_creates_one_mr_per_change() {
    let (e, a, b) = stack(Forge::GitLab);
    let a_commit = e.commit_of(&a.change);
    let b_commit = e.commit_of(&b.change);

    let out = e.upload_with(&[], &[("AGENT_SESSION", "s-1")]);
    out.ok();

    assert_eq!(e.remote_branch(&a.branch), Some(a_commit));
    assert_eq!(e.remote_branch(&b.branch), Some(b_commit));
    assert_eq!(e.mr_count(), 2);

    let r = refs(Forge::GitLab);
    let mr1 = e.mr(1);
    assert_eq!(mr1["head"], a.branch.as_str());
    assert_eq!(target(&mr1), "main");
    assert_eq!(mr1["title"], "feat: a");
    assert_eq!(mr1["draft"], json!(false));
    assert_eq!(
        desc(&mr1),
        format!("Body A\n\n{}", stack_block(&r, "!1", Forge::GitLab))
    );
    let mr2 = e.mr(2);
    assert_eq!(mr2["head"], b.branch.as_str());
    assert_eq!(target(&mr2), a.branch);
    assert_eq!(mr2["title"], "feat: b");
    assert_eq!(desc(&mr2), stack_block(&r, "!2", Forge::GitLab));

    assert_eq!(count_pr(&e, "create"), 2);
    let calls = e.calls();
    assert!(
        calls.contains(&argv(&["--remote", "origin", "repo"])),
        "no repo call: {calls:?}"
    );
    for branch in [&a.branch, &b.branch] {
        let want = argv(&[
            "--remote", "origin", "pr", "list", "--head", branch, "--limit", "1",
        ]);
        assert!(calls.contains(&want), "no find call {want:?}: {calls:?}");
    }

    let jw = e.jw_calls();
    for n in [1, 2] {
        let url = e.mr(n)["url"].as_str().unwrap().to_string();
        let hits = jw
            .iter()
            .filter(|c| {
                c.len() >= 2
                    && c[0] == "session"
                    && c[1] == "set"
                    && c.windows(2).any(|w| w[0] == "--mr" && w[1] == url)
            })
            .count();
        assert_eq!(hits, 1, "jw session set --mr {url}: {jw:?}");
    }
}

#[test]
fn reupload_updates_existing_mrs() {
    let (e, a, b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    let r = refs(Forge::GitLab);
    let block = stack_block(&r, "!1", Forge::GitLab);

    let mut mr1 = e.mr(1);
    mr1["title"] = json!("feat: a edited");
    mr1["body"] = json!(format!("Edited body\n\n{block}"));
    e.set_mr(1, &mr1);

    e.write("b.txt", "changed\n");
    e.jj(&["squash", "--into", &b.change]);
    let calls_before = e.calls().len();

    e.upload(&[]).ok();

    let new_calls = &e.calls()[calls_before..];
    assert!(
        !new_calls.iter().any(|c| Env::is_pr(c, "create")),
        "unexpected create: {new_calls:?}"
    );
    assert_eq!(e.mr_count(), 2);
    assert_eq!(e.remote_branch(&b.branch), Some(e.commit_of(&b.change)));
    assert_eq!(e.remote_branch(&a.branch), Some(e.commit_of(&a.change)));
    assert_eq!(
        e.description_of(&a.change).trim(),
        "feat: a edited\n\nEdited body"
    );
    assert_eq!(e.mr(1)["head"], a.branch.as_str());
    assert_eq!(e.mr(2)["head"], b.branch.as_str());
    assert_eq!(desc(&e.mr(1)), format!("Edited body\n\n{block}"));
}

#[test]
fn reupload_sets_existing_mr_on_session() {
    let (e, _a, _b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    assert!(e.jw_calls().is_empty(), "{:?}", e.jw_calls());

    e.upload_with(&[], &[("AGENT_SESSION", "s-1")]).ok();

    let jw = e.jw_calls();
    for n in [1, 2] {
        let url = e.mr(n)["url"].as_str().unwrap().to_string();
        assert!(
            jw.iter().any(|c| c.len() >= 2
                && c[0] == "session"
                && c[1] == "set"
                && c.windows(2).any(|w| w[0] == "--mr" && w[1] == url)),
            "no jw session set --mr {url}: {jw:?}"
        );
    }
}

#[test]
fn github_stack_creates_one_pr_per_change() {
    let (e, a, b) = stack(Forge::GitHub);
    let a_commit = e.commit_of(&a.change);
    let b_commit = e.commit_of(&b.change);

    e.upload(&[]).ok();

    assert_eq!(e.remote_branch(&a.branch), Some(a_commit));
    assert_eq!(e.remote_branch(&b.branch), Some(b_commit));
    assert_eq!(e.mr_count(), 2);

    let r = refs(Forge::GitHub);
    let pr1 = e.mr(1);
    assert_eq!(pr1["head"], a.branch.as_str());
    assert_eq!(target(&pr1), "main");
    assert_eq!(pr1["title"], "feat: a");
    assert_eq!(pr1["draft"], json!(false));
    assert_eq!(
        desc(&pr1),
        format!("Body A\n\n{}", stack_block(&r, "#1", Forge::GitHub))
    );
    let pr2 = e.mr(2);
    assert_eq!(pr2["head"], b.branch.as_str());
    assert_eq!(target(&pr2), a.branch);
    assert_eq!(pr2["title"], "feat: b");
    assert_eq!(pr2["draft"], json!(false));
    assert_eq!(desc(&pr2), stack_block(&r, "#2", Forge::GitHub));
}

#[test]
fn upload_rebases_stack_onto_new_trunk() {
    let (e, a, b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    let new_main = e.advance_remote_main();

    e.upload(&[]).ok();

    assert_eq!(e.parent_commit_of(&a.change).trim(), new_main);
    assert_eq!(e.remote_branch(&a.branch), Some(e.commit_of(&a.change)));
    assert_eq!(e.remote_branch(&b.branch), Some(e.commit_of(&b.change)));
    assert_ne!(e.remote_branch(&a.branch).unwrap(), e.base);
    assert_eq!(e.mr_count(), 2);
}

#[test]
fn merged_bottom_retargets_rest() {
    let (e, a, b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    let a_sha = e.remote_branch(&a.branch).unwrap();
    e.set_remote_main(&a_sha);
    let mut mr1 = e.mr(1);
    mr1["state"] = json!("merged");
    mr1["head_sha"] = json!(a_sha);
    mr1["landed"] = json!([a_sha]);
    e.set_mr(1, &mr1);

    e.upload(&[]).ok();

    assert_eq!(e.mr_count(), 2);
    let mr2 = e.mr(2);
    assert_eq!(mr2["head"], b.branch.as_str());
    assert_eq!(target(&mr2), "main");
    assert!(!desc(&mr2).contains("jj-stack"), "{}", desc(&mr2));
}

#[test]
fn abandoned_change_closes_mr_and_deletes_branch() {
    let (e, a, b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    assert!(e.remote_branch(&b.branch).is_some());
    e.jj(&["abandon", &b.change]);

    e.upload(&[]).ok();

    assert_eq!(e.mr(2)["state"], "closed");
    assert!(
        e.calls().iter().any(|c| Env::is_pr(c, "close")),
        "no close call: {:?}",
        e.calls()
    );
    assert_eq!(e.remote_branch(&b.branch), None);
    assert!(e.remote_branch(&a.branch).is_some());
    assert_eq!(desc(&e.mr(1)), "Body A");
}

#[test]
fn stack_status_lines() {
    let (e, a, b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    let c = e.add_change("c.txt", "feat: c");

    let out = e.upload(&["stack", "status"]);
    let url1 = e.mr(1)["url"].as_str().unwrap().to_string();
    let url2 = e.mr(2)["url"].as_str().unwrap().to_string();
    assert_eq!(
        out.stdout,
        format!(
            "{}\topen\t{url1}\tfeat: a\n{}\topen\t{url2}\tfeat: b\n{c}\tno-mr\t-\tfeat: c\nnot merged\n",
            a.change, b.change
        ),
        "stderr: {}",
        out.stderr
    );
    assert_eq!(out.code, 1);

    let empty = Env::new(Forge::GitLab);
    let out = empty.upload(&["stack", "status"]);
    assert_eq!(out.stdout, "merged\n", "stderr: {}", out.stderr);
    assert_eq!(out.code, 0);
}

#[test]
fn dry_run_writes_nothing() {
    let (e, a, b) = stack(Forge::GitLab);

    let out = e.upload(&["-n"]);

    out.ok();
    for want in [
        "dry run: not syncing",
        "Uploading 2 change(s) to origin, bottom MR targets main:",
        a.branch.as_str(),
        b.branch.as_str(),
    ] {
        assert!(
            out.stderr.contains(want),
            "stderr lacks {want:?}:\n{}",
            out.stderr
        );
    }
    assert!(e.remote_branches("nm/").is_empty());
    assert!(
        !e.calls().iter().any(|c| Env::is_mutating(c)),
        "mutating call: {:?}",
        e.calls()
    );
    assert_eq!(e.mr_count(), 0);
}

fn closed_mr_env(forge: Forge) -> (Env, Change) {
    let (e, a, _b) = stack(forge);
    e.upload(&[]).ok();
    let mut mr1 = e.mr(1);
    mr1["state"] = json!("closed");
    e.set_mr(1, &mr1);
    (e, a)
}

#[test]
fn closed_mr_is_reopened() {
    let (e, _a) = closed_mr_env(Forge::GitLab);

    e.upload(&[]).ok();

    assert_eq!(e.mr_count(), 2);
    assert_eq!(e.mr(1)["state"], "open");
    assert!(
        e.calls().iter().any(|c| Env::is_pr(c, "reopen")),
        "no reopen call: {:?}",
        e.calls()
    );
}

#[test]
fn refused_reopen_warns_and_creates_a_new_mr() {
    let (e, a) = closed_mr_env(Forge::GitLab);
    e.fake_on("reopen_refuse");

    let out = e.upload(&[]);

    out.ok();
    assert!(
        out.stderr.to_lowercase().contains("reopen"),
        "no reopen warning:\n{}",
        out.stderr
    );
    assert_eq!(e.mr_count(), 3);
    assert_eq!(e.mr(1)["state"], "closed");
    let new = e.mr(3);
    assert_eq!(new["state"], "open");
    assert_eq!(new["head"], a.branch.as_str());
    assert_eq!(target(&new), "main");
    assert_eq!(new["title"], "feat: a");
}

fn picture_env(forge: Forge) -> Env {
    let e = Env::new(forge);
    e.write(".gitignore", "shot.png\n");
    e.write("shot.png", "png\n");
    e.add_change("p.txt", "feat: pic\n\n![shot](shot.png)");
    e
}

#[test]
fn ignored_image_is_uploaded_and_link_rewritten() {
    let e = picture_env(Forge::GitLab);

    e.upload(&[]).ok();

    assert_eq!(e.mr_count(), 1);
    let body = desc(&e.mr(1)).to_string();
    assert!(
        body.contains("![shot](/uploads/") && body.contains("shot.png)"),
        "link not rewritten: {body}"
    );
    assert!(
        e.calls()
            .iter()
            .any(|c| matches!(Env::args(c), [u, ..] if u == "upload")),
        "no upload call: {:?}",
        e.calls()
    );
}

#[test]
fn failed_image_upload_leaves_link_and_warns() {
    let e = picture_env(Forge::GitLab);
    e.fake_on("upload_fail");

    let out = e.upload(&[]);

    out.ok();
    assert_eq!(e.mr_count(), 1);
    assert!(
        desc(&e.mr(1)).contains("![shot](shot.png)"),
        "link changed: {}",
        desc(&e.mr(1))
    );
    assert!(
        out.stderr.contains("shot.png"),
        "no warning naming the file:\n{}",
        out.stderr
    );
}

#[test]
fn image_links_in_code_are_left_alone() {
    let e = Env::new(Forge::GitLab);
    e.write(".gitignore", "shot.png\n");
    e.write("shot.png", "png\n");
    let body = "feat: pic\n\nUse `![alt](shot.png)` or ``![a](shot.png)``.\n\n```\n![shot](shot.png)\n```\n\n~~~~md\n![shot](shot.png)\n~~~~";
    e.add_change("p.txt", body);

    let out = e.upload(&[]);

    out.ok();
    assert_eq!(e.mr_count(), 1);
    assert!(
        !e.calls()
            .iter()
            .any(|c| matches!(Env::args(c), [u, ..] if u == "upload")),
        "upload called: {:?}",
        e.calls()
    );
    assert!(desc(&e.mr(1)).contains("`![alt](shot.png)`"));
    assert!(desc(&e.mr(1)).contains("```\n![shot](shot.png)\n```"));
}

#[test]
fn image_link_after_code_is_uploaded() {
    let e = Env::new(Forge::GitLab);
    e.write(".gitignore", "shot.png\n");
    e.write("shot.png", "png\n");
    e.add_change(
        "p.txt",
        "feat: pic\n\n```\ncode\n```\n\n`x` ![shot](shot.png)",
    );

    e.upload(&[]).ok();

    let body = desc(&e.mr(1)).to_string();
    assert!(
        body.contains("![shot](/uploads/"),
        "link not rewritten: {body}"
    );
}

fn pr_create_calls(e: &Env) -> Vec<Vec<String>> {
    e.calls()
        .into_iter()
        .filter(|c| Env::is_pr(c, "create"))
        .collect()
}

#[test]
fn draft_flag_creates_draft_mrs() {
    let (e, _a, _b) = stack(Forge::GitLab);

    e.upload(&["--draft"]).ok();

    assert_eq!(e.mr_count(), 2);
    assert_eq!(e.mr(1)["draft"], json!(true));
    assert_eq!(e.mr(2)["draft"], json!(true));
    let creates = pr_create_calls(&e);
    assert_eq!(creates.len(), 2);
    assert!(creates.iter().all(|c| c.iter().any(|a| a == "--draft")));
}

#[test]
fn draft_config_creates_draft_mrs() {
    let (e, _a, _b) = stack(Forge::GitLab);
    e.jj(&["config", "set", "--repo", "upload.draft", "true"]);

    e.upload(&[]).ok();

    assert_eq!(e.mr(1)["draft"], json!(true));
    assert!(pr_create_calls(&e)
        .iter()
        .all(|c| c.iter().any(|a| a == "--draft")));
}

#[test]
fn no_draft_flag_by_default() {
    let (e, _a, _b) = stack(Forge::GitLab);

    e.upload(&[]).ok();

    assert!(!pr_create_calls(&e).is_empty());
    assert!(pr_create_calls(&e)
        .iter()
        .all(|c| !c.iter().any(|a| a == "--draft")));
}

#[test]
fn github_image_link_warns_and_is_left_alone() {
    let e = picture_env(Forge::GitHub);

    let out = e.upload(&[]);

    out.ok();
    assert_eq!(e.mr_count(), 1);
    assert!(
        desc(&e.mr(1)).contains("![shot](shot.png)"),
        "link changed: {}",
        desc(&e.mr(1))
    );
    assert!(
        out.stderr.contains("shot.png") && out.stderr.contains("github has no file upload API"),
        "no warning:\n{}",
        out.stderr
    );
}

#[test]
fn status_finds_mr_through_recent_list_without_local_bookmark() {
    let (e, a, _b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    e.jj(&["bookmark", "forget", "--include-remotes", &a.branch]);
    let before = e.calls().len();

    let out = e.upload(&["stack", "status"]);

    let url1 = e.mr(1)["url"].as_str().unwrap().to_string();
    assert!(
        out.stdout
            .contains(&format!("{}\topen\t{url1}\t", a.change)),
        "stdout: {}\nstderr: {}",
        out.stdout,
        out.stderr
    );
    let calls = e.calls();
    assert!(
        calls[before..].iter().any(|c| matches!(
            Env::args(c),
            [pr, list] if pr == "pr" && list == "list"
        )),
        "no `pr list` without --head: {:?}",
        &calls[before..]
    );
}

fn remote_commit(e: &Env, branch: &str, parent: &str, file: &str, content: &str) -> String {
    let git = |args: &[&str], stdin: Option<&str>, index: &std::path::Path| {
        use std::io::Write;
        use std::process::Stdio;
        let mut c = std::process::Command::new("git");
        c.arg("-C")
            .arg(&e.remote)
            .args(args)
            .env("GIT_INDEX_FILE", index)
            .env("GIT_AUTHOR_NAME", "Other")
            .env("GIT_AUTHOR_EMAIL", "other@example.com")
            .env("GIT_COMMITTER_NAME", "Other")
            .env("GIT_COMMITTER_EMAIL", "other@example.com")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.unwrap_or("").as_bytes())
            .unwrap();
        let o = child.wait_with_output().unwrap();
        assert!(
            o.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    let index = e.dir.join("remote-index");
    git(&["read-tree", parent], None, &index);
    let blob = git(&["hash-object", "-w", "--stdin"], Some(content), &index);
    git(
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("100644,{blob},{file}"),
        ],
        None,
        &index,
    );
    let tree = git(&["write-tree"], None, &index);
    let sha = git(
        &["commit-tree", &tree, "-p", parent, "-m", "remote edit"],
        None,
        &index,
    );
    git(
        &["update-ref", &format!("refs/heads/{branch}"), &sha],
        None,
        &index,
    );
    sha
}

fn file_at(e: &Env, rev: &str, file: &str) -> String {
    e.jj(&["file", "show", "-r", rev, file])
}

fn stack_changes(e: &Env) -> String {
    e.jj(&[
        "log",
        "--no-graph",
        "-r",
        "trunk()..@",
        "-T",
        "change_id.short(8) ++ \"\\n\"",
    ])
}

#[test]
fn sync_squashes_remote_only_commit_into_unchanged_change() {
    let (e, a, b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    let pushed = e.remote_branch(&a.branch).unwrap();
    let changes = stack_changes(&e);
    remote_commit(&e, &a.branch, &pushed, "a.txt", "remote edit\n");

    let out = e.upload(&["sync"]);

    out.ok();
    assert!(
        out.stderr
            .contains(&format!("pulled remote commits of {}", a.branch)),
        "stderr: {}",
        out.stderr
    );
    assert_eq!(file_at(&e, &a.change, "a.txt"), "remote edit\n");
    assert_eq!(file_at(&e, &b.change, "a.txt"), "remote edit\n");
    assert_eq!(stack_changes(&e), changes);
    assert_eq!(
        e.jj(&[
            "log",
            "--no-graph",
            "-r",
            r#"description(substring:"remote changes on")"#,
            "-T",
            "change_id"
        ]),
        ""
    );
}

#[test]
fn sync_puts_remote_commit_after_locally_amended_change() {
    let (e, a, b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    let pushed = e.remote_branch(&a.branch).unwrap();
    remote_commit(&e, &a.branch, &pushed, "a.txt", "remote edit\n");
    e.jj(&["edit", &a.change]);
    e.write("local.txt", "local\n");
    e.jj(&["new", &b.change]);

    let out = e.upload(&["sync"]);

    assert_eq!(out.code, 1, "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains(&a.branch) && out.stderr.contains("the remote has commits not in"),
        "stderr: {}",
        out.stderr
    );
    let marker = format!(r#"description(substring:"remote changes on {}")"#, a.branch);
    let remote_change = e.change_of(&marker);
    assert_eq!(
        e.parent_commit_of(&remote_change).trim(),
        e.commit_of(&a.change).trim()
    );
    assert_eq!(file_at(&e, &a.change, "local.txt"), "local\n");
    assert_eq!(file_at(&e, &remote_change, "a.txt"), "remote edit\n");
    assert_eq!(file_at(&e, &remote_change, "local.txt"), "local\n");
}

#[test]
fn sync_fails_when_remote_branch_shares_no_version() {
    let (e, a, _b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    let base = e.base.clone();
    let before = e.commit_of(&a.change);
    remote_commit(&e, &a.branch, &base, "a.txt", "rewritten\n");

    let out = e.upload(&["sync"]);

    assert_eq!(out.code, 1, "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("shares no version"),
        "stderr: {}",
        out.stderr
    );
    assert_eq!(e.commit_of(&a.change), before);
    assert_eq!(file_at(&e, &a.change, "a.txt"), "feat: a\n\nBody A\n");
}

fn push_extra_bookmark(e: &Env, change: &str, name: &str) {
    e.jj(&["bookmark", "create", name, "-r", change]);
    e.jj(&["git", "push", "--remote", "origin", "--bookmark", name]);
    assert!(e.remote_branch(name).is_some());
}

fn reject_deletions(e: &Env) {
    use std::os::unix::fs::PermissionsExt;
    let hook = e.remote.join("hooks/pre-receive");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(
        &hook,
        "#!/bin/sh\nz=0000000000000000000000000000000000000000\n\
         while read old new ref; do\n  [ \"$new\" = \"$z\" ] && exit 1\ndone\nexit 0\n",
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn local_only_extra_bookmark_is_deleted_without_push() {
    let (e, a, _b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    e.jj(&["bookmark", "create", "nm/extra", "-r", &a.change]);

    e.upload(&[]).ok();

    assert_eq!(e.remote_branch("nm/extra"), None);
    assert!(e.remote_branch(&a.branch).is_some());
    assert!(!e.jj(&["bookmark", "list", "nm/extra"]).contains("nm/extra"));
}

#[test]
fn failing_stale_branch_delete_fails_the_upload() {
    let (e, a, _b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    push_extra_bookmark(&e, &a.change, "nm/extra");
    reject_deletions(&e);

    let out = e.upload(&[]);

    assert_ne!(out.code, 0, "stdout: {}", out.stdout);
    assert!(
        out.stderr.contains("deleting stale branches failed"),
        "stderr: {}",
        out.stderr
    );
    assert!(e.remote_branch("nm/extra").is_some());
}

#[test]
fn stale_branch_is_deleted_from_remote() {
    let (e, a, _b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    push_extra_bookmark(&e, &a.change, "nm/extra");

    e.upload(&[]).ok();

    assert_eq!(e.remote_branch("nm/extra"), None);
    assert!(e.remote_branch(&a.branch).is_some());
}

fn describe(e: &Env, change: &str, message: &str) {
    e.jj(&["describe", "-r", change, "-m", message]);
}

fn text_edits_since(e: &Env, before: usize, flag: &str) -> Vec<Vec<String>> {
    e.calls()[before..]
        .iter()
        .filter(|c| Env::is_pr(c, "edit") && c.iter().any(|a| a == flag))
        .cloned()
        .collect()
}

fn flag_value<'a>(call: &'a [String], flag: &str) -> &'a str {
    let at = call.iter().position(|a| a == flag).expect(flag);
    &call[at + 1]
}

fn edit_mr_text(e: &Env, n: usize, title: &str, body: &str) {
    let mut mr = e.mr(n);
    mr["title"] = json!(title);
    mr["body"] = json!(body);
    e.set_mr(n, &mr);
}

#[test]
fn described_commit_is_sent_to_unchanged_mr() {
    let (e, a, _b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    describe(&e, &a.change, "feat: a2\n\nNew body");

    e.upload(&[]).ok();

    let r = refs(Forge::GitLab);
    let mr1 = e.mr(1);
    assert_eq!(mr1["title"], "feat: a2");
    assert_eq!(
        desc(&mr1),
        format!("New body\n\n{}", stack_block(&r, "!1", Forge::GitLab))
    );
    assert_eq!(e.description_of(&a.change).trim(), "feat: a2\n\nNew body");
}

#[test]
fn github_body_added_to_bodyless_change_is_sent() {
    let (e, _a, b) = stack(Forge::GitHub);
    e.upload(&[]).ok();
    describe(&e, &b.change, "feat: b\n\nBody B");

    e.upload(&[]).ok();

    let r = refs(Forge::GitHub);
    assert_eq!(
        desc(&e.mr(2)),
        format!("Body B\n\n{}", stack_block(&r, "#2", Forge::GitHub))
    );
    assert_eq!(e.mr(2)["title"], "feat: b");
}

#[test]
fn edited_mr_wins_over_local_edit() {
    let (e, a, _b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    let r = refs(Forge::GitLab);
    let block = stack_block(&r, "!1", Forge::GitLab);
    let edited_body = format!("Edited body\n\n{block}");
    edit_mr_text(&e, 1, "feat: a edited", &edited_body);
    describe(&e, &a.change, "feat: a local\n\nLocal body");
    let before = e.calls().len();

    e.upload(&[]).ok();

    assert_eq!(
        e.description_of(&a.change).trim(),
        "feat: a edited\n\nEdited body"
    );
    assert_eq!(e.mr(1)["title"], "feat: a edited");
    assert_eq!(desc(&e.mr(1)), edited_body);
    assert!(
        text_edits_since(&e, before, "--title").is_empty(),
        "{:?}",
        e.calls()
    );
}

#[test]
fn second_upload_without_edits_writes_no_text() {
    let (e, _a, _b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    let before = e.calls().len();

    e.upload(&[]).ok();

    assert!(text_edits_since(&e, before, "--title").is_empty());
    assert!(text_edits_since(&e, before, "--body").is_empty());
}

#[test]
fn sync_keeps_local_description_and_writes_nothing() {
    let (e, a, _b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    describe(&e, &a.change, "feat: a local\n\nLocal body");
    let before = e.calls().len();

    e.upload(&["sync"]).ok();

    assert_eq!(
        e.description_of(&a.change).trim(),
        "feat: a local\n\nLocal body"
    );
    let new_calls = &e.calls()[before..];
    assert!(
        !new_calls.iter().any(|c| Env::is_mutating(c)),
        "forge write: {new_calls:?}"
    );
}

#[test]
fn sync_pulls_edited_mr_text() {
    let (e, a, _b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    let r = refs(Forge::GitLab);
    let block = stack_block(&r, "!1", Forge::GitLab);
    edit_mr_text(&e, 1, "feat: a edited", &format!("Edited body\n\n{block}"));
    let before = e.calls().len();

    e.upload(&["sync"]).ok();

    assert_eq!(
        e.description_of(&a.change).trim(),
        "feat: a edited\n\nEdited body"
    );
    let new_calls = &e.calls()[before..];
    assert!(
        !new_calls.iter().any(|c| Env::is_mutating(c)),
        "forge write: {new_calls:?}"
    );
}

#[test]
fn body_without_blank_line_is_stable() {
    let e = Env::new(Forge::GitLab);
    let c = e.add_change("c.txt", "feat: c\nBody C");
    e.upload(&[]).ok();
    let before = e.calls().len();

    e.upload(&[]).ok();

    assert_eq!(e.description_of(&c).trim(), "feat: c\nBody C");
    assert!(text_edits_since(&e, before, "--body").is_empty());
}

fn assert_remote_equals_local(e: &Env, changes: &[&Change]) {
    for c in changes {
        assert_eq!(
            e.remote_branch(&c.branch),
            Some(e.commit_of(&c.change)),
            "{}",
            c.branch
        );
    }
}

const QUICK_ACTION_MESSAGE: &str = "feat: q\n\n/label ~skip_changelog_generation\nBody";

fn body_edits_since(e: &Env, before: usize) -> Vec<Vec<String>> {
    text_edits_since(e, before, "--body")
}

#[test]
fn failed_send_keeps_local_edit_and_retries() {
    let (e, a, _b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    describe(&e, &a.change, "feat: a2\n\nNew body");
    e.fake_on("edit_fail_once");

    let failed = e.upload(&[]);

    assert_ne!(failed.code, 0, "stderr: {}", failed.stderr);
    assert_eq!(e.mr(1)["title"], "feat: a");
    assert_eq!(e.description_of(&a.change).trim(), "feat: a2\n\nNew body");

    e.upload(&[]).ok();

    let r = refs(Forge::GitLab);
    assert_eq!(e.mr(1)["title"], "feat: a2");
    assert_eq!(
        desc(&e.mr(1)),
        format!("New body\n\n{}", stack_block(&r, "!1", Forge::GitLab))
    );
    assert_eq!(e.description_of(&a.change).trim(), "feat: a2\n\nNew body");
}

#[test]
fn local_edit_after_sync_is_sent() {
    let (e, a, _b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    let r = refs(Forge::GitLab);
    let block = stack_block(&r, "!1", Forge::GitLab);
    edit_mr_text(&e, 1, "feat: a edited", &format!("Edited body\n\n{block}"));
    e.upload(&["sync"]).ok();
    assert_eq!(
        e.description_of(&a.change).trim(),
        "feat: a edited\n\nEdited body"
    );
    describe(&e, &a.change, "feat: a again\n\nAgain body");

    e.upload(&[]).ok();

    assert_eq!(e.mr(1)["title"], "feat: a again");
    assert_eq!(desc(&e.mr(1)), format!("Again body\n\n{block}"));
    assert_eq!(
        e.description_of(&a.change).trim(),
        "feat: a again\n\nAgain body"
    );
}

#[test]
fn sent_description_converges() {
    let (e, a, _b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    describe(&e, &a.change, "feat: a2\n\nNew body");
    e.upload(&[]).ok();
    let before = e.calls().len();

    e.upload(&[]).ok();

    assert!(text_edits_since(&e, before, "--title").is_empty());
    assert!(body_edits_since(&e, before).is_empty());
    assert_eq!(e.description_of(&a.change).trim(), "feat: a2\n\nNew body");
}

#[test]
fn image_link_is_pulled_in_the_same_run_then_stable() {
    let e = Env::new(Forge::GitLab);
    e.write(".gitignore", "shot.png\n");
    let c = e.add_change("p.txt", "feat: pic");
    e.upload(&[]).ok();
    e.write("shot.png", "png\n");
    describe(&e, &c, "feat: pic\n\n![shot](shot.png)");
    let before_pull = e.calls().len();
    e.upload(&[]).ok();

    assert!(
        e.calls()[before_pull..]
            .iter()
            .any(|c| matches!(Env::args(c), [u, ..] if u == "upload")),
        "no upload call: {:?}",
        e.calls()
    );
    let pulled = e.description_of(&c);
    assert!(pulled.contains("![shot](/uploads/"), "{pulled}");
    let before = e.calls().len();

    e.upload(&[]).ok();

    assert!(text_edits_since(&e, before, "--title").is_empty());
    assert!(body_edits_since(&e, before).is_empty());
    assert_eq!(e.description_of(&c), pulled);
}

#[test]
fn dry_run_does_not_pull_into_commit() {
    let (e, a, _b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    let r = refs(Forge::GitLab);
    let block = stack_block(&r, "!1", Forge::GitLab);
    edit_mr_text(&e, 1, "feat: a edited", &format!("Edited body\n\n{block}"));
    let commit = e.commit_of(&a.change);

    e.upload(&["-n"]).ok();

    assert_eq!(e.description_of(&a.change).trim(), "feat: a\n\nBody A");
    assert_eq!(e.commit_of(&a.change), commit);
}

#[test]
fn dry_run_does_not_send_to_mr() {
    let (e, a, _b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    describe(&e, &a.change, "feat: a2\n\nNew body");
    let before = e.calls().len();

    e.upload(&["-n"]).ok();

    assert!(
        !e.calls()[before..].iter().any(|c| Env::is_pr(c, "edit")),
        "{:?}",
        e.calls()
    );
    assert_eq!(e.mr(1)["title"], "feat: a");
    assert_eq!(e.description_of(&a.change).trim(), "feat: a2\n\nNew body");
}

#[test]
fn one_send_writes_body_once_in_a_stack() {
    let (e, a, _b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    describe(&e, &a.change, "feat: a2\n\nNew body");
    let before = e.calls().len();

    e.upload(&[]).ok();

    let edits = body_edits_since(&e, before);
    assert_eq!(edits.len(), 1, "{:?}", e.calls());
    assert_eq!(Env::args(&edits[0])[2], "1");
}

#[test]
fn quick_action_in_local_description_is_pulled_back_in_the_same_run() {
    let (e, a, b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    describe(&e, &a.change, "feat: a\n\n/label ~x\nBody");
    let before = e.calls().len();

    e.upload(&[]).ok();

    let edits = body_edits_since(&e, before);
    assert_eq!(edits.len(), 1, "{:?}", e.calls());
    assert!(
        flag_value(&edits[0], "--body").starts_with("/label ~x\nBody"),
        "{:?}",
        edits[0]
    );
    assert_eq!(e.description_of(&a.change).trim(), "feat: a\n\nBody");
    assert_remote_equals_local(&e, &[&a, &b]);
    let before = e.calls().len();

    e.upload(&[]).ok();

    assert!(text_edits_since(&e, before, "--title").is_empty());
    assert!(body_edits_since(&e, before).is_empty());
}

#[test]
fn quick_action_in_new_change_is_pulled_back_in_the_same_run() {
    let e = Env::new(Forge::GitLab);
    let c = e.add_change("q.txt", QUICK_ACTION_MESSAGE);

    e.upload(&[]).ok();

    let creates = pr_create_calls(&e);
    assert_eq!(creates.len(), 1);
    assert_eq!(
        flag_value(&creates[0], "--body"),
        "/label ~skip_changelog_generation\nBody"
    );
    assert_eq!(e.description_of(&c).trim(), "feat: q\n\nBody");
    let before = e.calls().len();

    e.upload(&[]).ok();

    assert!(text_edits_since(&e, before, "--title").is_empty());
    assert!(body_edits_since(&e, before).is_empty());
    assert_eq!(e.description_of(&c).trim(), "feat: q\n\nBody");
}

#[test]
fn edit_after_sync_squashed_remote_commit_is_sent() {
    let (e, a, _b) = stack(Forge::GitLab);
    e.upload(&[]).ok();
    let pushed = e.remote_branch(&a.branch).unwrap();
    remote_commit(&e, &a.branch, &pushed, "a.txt", "remote edit\n");
    e.upload(&["sync"]).ok();
    describe(&e, &a.change, "feat: a renamed\n\nRenamed body");

    e.upload(&[]).ok();

    assert_eq!(e.mr(1)["title"], "feat: a renamed");
    assert_eq!(
        e.description_of(&a.change).trim(),
        "feat: a renamed\n\nRenamed body"
    );
}

#[test]
fn github_pull_takes_edited_pr_text_into_commit() {
    let (e, a, _b) = stack(Forge::GitHub);
    e.upload(&[]).ok();
    let r = refs(Forge::GitHub);
    let block = stack_block(&r, "#1", Forge::GitHub);
    edit_mr_text(&e, 1, "feat: a edited", &format!("Edited body\n\n{block}"));
    let before = e.calls().len();

    e.upload(&[]).ok();

    assert_eq!(
        e.description_of(&a.change).trim(),
        "feat: a edited\n\nEdited body"
    );
    assert!(text_edits_since(&e, before, "--title").is_empty());
    assert!(body_edits_since(&e, before).is_empty());
}

#[test]
fn quick_action_on_bottom_of_new_stack_leaves_branches_equal_and_second_upload_quiet() {
    let e = Env::new(Forge::GitLab);
    let a_id = e.add_change("a.txt", "feat: a\n\n/label ~x\nBody A");
    let b_id = e.add_change("b.txt", "feat: b");
    let a = Change {
        branch: format!("nm/feat-a-{a_id}"),
        change: a_id,
    };
    let b = Change {
        branch: format!("nm/feat-b-{b_id}"),
        change: b_id,
    };

    e.upload(&[]).ok();

    assert_remote_equals_local(&e, &[&a, &b]);
    assert_eq!(e.description_of(&a.change).trim(), "feat: a\n\nBody A");
    assert_eq!(e.description_of(&b.change).trim(), "feat: b");
    let changes = stack_changes(&e);
    let before = e.calls().len();

    let second = e.upload(&[]);

    second.ok();
    assert_eq!(stack_changes(&e), changes);
    assert!(!e
        .jj(&["log", "--no-graph", "-r", "all()", "-T", "description"])
        .contains("remote changes on"));
    assert!(text_edits_since(&e, before, "--title").is_empty());
    assert!(body_edits_since(&e, before).is_empty());
    assert_remote_equals_local(&e, &[&a, &b]);
}

#[test]
fn describe_after_create_take_back_is_sent() {
    let e = Env::new(Forge::GitLab);
    let c = e.add_change("q.txt", QUICK_ACTION_MESSAGE);
    e.upload(&[]).ok();
    assert_eq!(e.description_of(&c).trim(), "feat: q\n\nBody");
    describe(&e, &c, "feat: q2\n\nNew body");

    e.upload(&[]).ok();

    assert_eq!(e.mr(1)["title"], "feat: q2");
    assert!(desc(&e.mr(1)).starts_with("New body"), "{}", desc(&e.mr(1)));
    assert_eq!(e.description_of(&c).trim(), "feat: q2\n\nNew body");
}
