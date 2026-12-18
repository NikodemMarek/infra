use super::*;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Once;

static INIT: Once = Once::new();

fn fixture(name: &str) -> PathBuf {
    let base = fs::canonicalize(std::env::temp_dir()).unwrap();
    INIT.call_once(|| {
        let home = base.join(format!("jw-test-{}-clone-home", std::process::id()));
        fs::create_dir_all(&home).unwrap();
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_CONFIG_HOME", home.join("config"));
        std::env::set_var("JJ_USER", "Test");
        std::env::set_var("JJ_EMAIL", "test@example.com");
    });
    let dir = base.join(format!("jw-test-{}-clone-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn jj(cwd: &Path, args: &[&str]) -> String {
    let o = Command::new("jj")
        .current_dir(cwd)
        .arg("--no-pager")
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "jj {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn commit_of(cwd: &Path, rev: &str) -> String {
    jj(cwd, &["log", "--no-graph", "-r", rev, "-T", "commit_id"])
}

fn is_empty(cwd: &Path) -> bool {
    jj(cwd, &["log", "--no-graph", "-r", "@", "-T", "empty"]) == "true"
}

fn git_dir(repo: &Path) -> String {
    repo.join(".jj/repo/store/git")
        .to_str()
        .unwrap()
        .to_string()
}

fn forge(root: &Path) -> String {
    let src = root.join("forge-src");
    jj(root, &["git", "init", "--no-colocate", "forge-src"]);
    fs::write(src.join("file"), "content\n").unwrap();
    jj(&src, &["commit", "-m", "init"]);
    jj(&src, &["bookmark", "create", "main", "-r", "@-"]);
    jj(&src, &["git", "export"]);
    git_dir(&src)
}

fn bookmarks(repo: &Path) -> String {
    jj(
        repo,
        &[
            "bookmark",
            "list",
            "--all-remotes",
            "-T",
            r#"name ++ "@" ++ remote ++ " " ++ normal_target.commit_id() ++ "\n""#,
        ],
    )
}

fn snapshot(repo: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.push((p.display().to_string(), fs::read(&p).unwrap()));
            }
        }
    }
    let git = repo.join(".jj/repo/store/git");
    let mut out = vec![];
    for f in ["config", "packed-refs"] {
        out.push((f.to_string(), fs::read(git.join(f)).unwrap_or_default()));
    }
    walk(&git.join("refs"), &mut out);
    out.push((
        "oplog".to_string(),
        jj(
            repo,
            &[
                "--ignore-working-copy",
                "op",
                "log",
                "--no-graph",
                "-T",
                r#"id ++ "\n""#,
            ],
        )
        .into_bytes(),
    ));
    out
}

#[test]
fn upload_pack_runs_offline_with_only_the_clone_root_shell_quoted() {
    let root = fixture("serve-launcher");
    fs::create_dir_all(root.join(".jj/repo/store/git")).unwrap();
    let served = upload_pack_in(
        "/bin/agent'sandbox",
        &git_dir(&root),
        "git -c uploadpack.allowAnySHA1InWant=true upload-pack",
    );
    assert_eq!(
        served,
        Ok(format!(
            "'/bin/agent'\\''sandbox' --offline --read '{}' -- git -c uploadpack.allowAnySHA1InWant=true upload-pack",
            root.display()
        ))
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn upload_pack_quotes_a_root_with_spaces_and_quotes() {
    let root = fixture("serve-quoted").join("it's here");
    fs::create_dir_all(root.join(".jj/repo/store/git")).unwrap();
    let served = upload_pack_in("/bin/agent-sandbox", &git_dir(&root), "git upload-pack").unwrap();
    assert!(
        served.contains(&format!(
            "--read '{}'",
            root.display().to_string().replace('\'', r"'\''")
        )),
        "{served}"
    );
    fs::remove_dir_all(root.parent().unwrap()).unwrap();
}

#[test]
fn upload_pack_refuses_a_regular_file_in_the_git_dir_path() {
    let root = fixture("serve-file");
    fs::create_dir_all(root.join(".jj/repo/store")).unwrap();
    fs::write(root.join(".jj/repo/store/git"), "x").unwrap();
    let served = upload_pack_in("/bin/agent-sandbox", &git_dir(&root), "git upload-pack");
    assert!(served.is_err_and(|e| e.contains("is not a directory")));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn upload_pack_refuses_a_symlinked_component_of_the_git_dir() {
    for link in [".jj", ".jj/repo", ".jj/repo/store", ".jj/repo/store/git"] {
        let root = fixture("serve-symlink");
        let elsewhere = root.join("elsewhere");
        for tail in ["repo/store/git", "store/git", "git"] {
            fs::create_dir_all(elsewhere.join(tail)).unwrap();
        }
        fs::create_dir_all(root.join(".jj/repo/store/git")).unwrap();
        let path = root.join(link);
        fs::remove_dir_all(&path).unwrap();
        std::os::unix::fs::symlink(root.join("elsewhere"), &path).unwrap();
        let served = upload_pack_in("/bin/agent-sandbox", &git_dir(&root), "git upload-pack");
        assert!(served.is_err_and(|e| e.contains("is a symlink")), "{link}");
        fs::remove_dir_all(&root).unwrap();
    }
}

#[test]
fn upload_pack_refuses_a_path_that_is_not_a_clone_git_dir() {
    let served = upload_pack_in("/bin/agent-sandbox", "/srv/repo.git", "git upload-pack");
    assert!(served.is_err());
}

#[test]
fn create_plain_clone_is_non_colocated_on_trunk() {
    let root = fixture("plain");
    let url = forge(&root);
    let dir = root.join("c");

    create(&dir, &url, None).unwrap();

    assert!(dir.join(".jj").is_dir());
    assert!(!dir.join(".git").exists());
    assert_eq!(commit_of(&dir, "@-"), commit_of(&dir, "trunk()"));
    assert!(is_empty(&dir));
    assert_eq!(
        jj(&dir, &["git", "remote", "list"]),
        format!("origin {url}")
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn create_from_parent_keeps_wip_snapshot_and_leaves_parent_alone() {
    let root = fixture("from");
    let url = forge(&root);
    let parent = root.join("parent");
    create(&parent, &url, None).unwrap();
    fs::write(parent.join("wip"), "work in progress\n").unwrap();
    let sha = commit_of(&parent, "@");
    let marker = root.join("source-config-ran");
    let hooks = root.join("hooks");
    fs::create_dir_all(&hooks).unwrap();
    let touch = format!("#!/bin/sh\ntouch {}\n", marker.display());
    for hook in [
        "fsmonitor",
        "reference-transaction",
        "post-checkout",
        "pre-push",
        "post-index-change",
    ] {
        let path = hooks.join(hook);
        fs::write(&path, &touch).unwrap();
        fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    let git_config = |key: &str, value: &str| {
        let ok = Command::new("git")
            .args(["--git-dir", &git_dir(&parent), "config", key, value])
            .status()
            .unwrap()
            .success();
        assert!(ok, "git config {key}");
    };
    git_config("core.fsmonitor", hooks.join("fsmonitor").to_str().unwrap());
    git_config("core.hooksPath", hooks.to_str().unwrap());
    let before = snapshot(&parent);
    let parent_bookmarks = bookmarks(&parent);

    let dir = root.join("child");
    let parent_git = git_dir(&parent);
    let source = Source {
        git_dir: &parent_git,
        sha: &sha,
        offline_launcher: None,
    };
    create(&dir, &url, Some(source)).unwrap();

    assert!(!dir.join(".git").exists());
    assert_eq!(commit_of(&dir, "@-"), sha);
    assert!(is_empty(&dir));
    assert_eq!(
        commit_of(&dir, "main@origin"),
        commit_of(&parent, "main@origin")
    );
    assert_eq!(
        jj(&dir, &["git", "remote", "list"]),
        format!("origin {url}")
    );
    assert_eq!(bookmarks(&dir), parent_bookmarks);
    assert!(snapshot(&parent) == before, "parent changed");
    assert!(!marker.exists(), "the source's git config ran");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn create_missing_sha_fails_and_removes_dir() {
    let root = fixture("nosha");
    let url = forge(&root);
    let parent = root.join("parent");
    create(&parent, &url, None).unwrap();
    let dir = root.join("child");

    let missing = "0123456789abcdef0123456789abcdef01234567";
    let parent_git = git_dir(&parent);
    let source = Source {
        git_dir: &parent_git,
        sha: missing,
        offline_launcher: None,
    };
    assert!(create(&dir, &url, Some(source)).is_err());
    assert!(!dir.exists());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn create_from_unreachable_url_fails_and_removes_dir() {
    let root = fixture("badurl");
    let dir = root.join("c");
    let url = root.join("nowhere");
    assert!(create(&dir, url.to_str().unwrap(), None).is_err());
    assert!(!dir.exists());
    fs::remove_dir_all(&root).unwrap();
}
