mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{age, Env};
use serde_json::json;

fn forge(e: &Env) -> String {
    e.repo().join(".git").to_str().unwrap().to_string()
}

fn sessions(e: &Env) -> PathBuf {
    let d = e.dir.join("sessions");
    fs::create_dir_all(&d).unwrap();
    d
}

fn clone_of(e: &Env, url: &str, dir: &Path) {
    e.jj(
        &e.dir,
        &["git", "clone", "--no-colocate", url, dir.to_str().unwrap()],
    );
    e.jj(
        dir,
        &[
            "config",
            "set",
            "--repo",
            "revset-aliases.\"trunk()\"",
            "main@origin",
        ],
    );
}

fn register(e: &Env, name: &str, url: &str) {
    let d = e.state.join("jw");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("repos.json"), json!({ name: url }).to_string()).unwrap();
}

#[test]
fn c1_agent_inside_a_clone_picks_its_repo() {
    let e = Env::new();
    let url = forge(&e);
    register(&e, "repo", &url);
    let root = sessions(&e);
    let parent = root.join("s-0101-000000");
    clone_of(&e, &url, &parent);

    let out = e.jw_env(
        &parent,
        &[("JW_SESSIONS_ROOT", root.to_str().unwrap())],
        &["agent", "-d", "--", "hello"],
    );
    out.ok();
    assert!(out.stderr.contains(" in repo"), "stderr: {}", out.stderr);
    let names: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .filter(|n| n != "s-0101-000000")
        .collect();
    assert_eq!(names.len(), 1, "{names:?}");
    let ws = root.join(&names[0]);
    assert!(ws.join(".jj").is_dir());
    assert!(!ws.join(".git").exists());
    assert_eq!(e.record(&names[0])["workspace"], ws.to_str().unwrap());
}

fn commit_of(e: &Env, dir: &Path, rev: &str) -> String {
    e.jj(dir, &["log", "--no-graph", "-r", rev, "-T", "commit_id"])
}

fn local_commit(e: &Env, dir: &Path, msg: &str) {
    fs::write(dir.join(msg.replace(' ', "-")), "not pushed\n").unwrap();
    e.jj(dir, &["commit", "-m", msg]);
}

fn not_merged(dir: &Path) {
    fs::write(dir.join(".jj/not-merged"), "").unwrap();
}

fn reap(e: &Env, root: &Path, args: &[&str]) -> String {
    let out = e.jw_env(
        &e.dir,
        &[("JW_SESSIONS_ROOT", root.to_str().unwrap())],
        args,
    );
    out.ok();
    format!("{}{}", out.stdout, out.stderr)
}

#[test]
fn c1b_agent_from_a_revision_copies_the_parent_and_its_trunk() {
    let e = Env::new();
    let url = forge(&e);
    register(&e, "repo", &url);
    let root = sessions(&e);
    let parent = root.join("s-0101-000000");
    clone_of(&e, &url, &parent);
    fs::write(parent.join("wip"), "work in progress\n").unwrap();

    e.jw_env(
        &parent,
        &[("JW_SESSIONS_ROOT", root.to_str().unwrap())],
        &["agent", "-d", "-r", "@", "--", "hello"],
    )
    .ok();
    let names: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .filter(|n| n != "s-0101-000000")
        .collect();
    assert_eq!(names.len(), 1, "{names:?}");
    let child = root.join(&names[0]);
    assert_eq!(commit_of(&e, &child, "@-"), commit_of(&e, &parent, "@"));
    assert!(child.join("wip").exists());
    let config = e.jj(&child, &["config", "list", "--repo"]);
    assert!(config.contains("main@origin"), "{config}");
    assert_eq!(
        commit_of(&e, &child, "trunk()"),
        commit_of(&e, &parent, "trunk()")
    );
}

#[test]
fn c2_reap_keeps_a_clone_with_a_local_only_commit() {
    let e = Env::new();
    let url = forge(&e);
    let root = sessions(&e);
    let off_stack = root.join("s-0101-000001");
    let clean = root.join("s-0101-000002");
    let merged = root.join("s-0101-000003");
    let unmerged = root.join("s-0101-000004");
    for dir in [&off_stack, &clean, &merged, &unmerged] {
        clone_of(&e, &url, dir);
    }
    local_commit(&e, &off_stack, "local work");
    e.jj(&off_stack, &["new", "main@origin"]);
    local_commit(&e, &merged, "merged work");
    local_commit(&e, &unmerged, "unmerged work");
    not_merged(&unmerged);
    for dir in [&off_stack, &clean, &merged, &unmerged] {
        let name = dir.file_name().unwrap().to_str().unwrap();
        e.write_record(
            name,
            &json!({"workspace": dir.to_str().unwrap(), "status": "done"}).to_string(),
        );
    }

    let out = reap(&e, &root, &["reap"]);
    assert!(
        out.contains("kept ")
            && out.contains("s-0101-000001: unpushed work: ")
            && out.contains("local work"),
        "{out}"
    );
    assert!(out.contains("s-0101-000004: unpushed work: "), "{out}");
    assert!(
        off_stack.join(".jj").is_dir(),
        "a merged @ stack hid other work"
    );
    assert!(unmerged.join(".jj").is_dir());
    assert!(!clean.exists(), "clean clone should be removed");
    assert!(!merged.exists(), "merged stack should be removed");
}

#[test]
fn c3_reap_and_prune_never_remove_a_checkout_jw_did_not_name() {
    let e = Env::new();
    let url = forge(&e);
    let root = sessions(&e);
    let elsewhere = e.dir.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let target = elsewhere.join("s-0101-000009");
    let mut kept = vec![];
    for name in ["dotfiles", "home-infra", "mate", "repo.agents"] {
        let dir = root.join(name);
        clone_of(&e, &url, &dir);
        kept.push(dir);
    }
    clone_of(&e, &url, &target);
    std::os::unix::fs::symlink(&target, root.join("s-0101-000005")).unwrap();
    kept.push(target.clone());
    let dotfiles = root.join("dotfiles");
    e.write_record(
        "dotfiles",
        &json!({"workspace": dotfiles.to_str().unwrap(), "status": "done"}).to_string(),
    );
    let reap_canary = root.join("s-0101-000006");
    clone_of(&e, &url, &reap_canary);
    for dir in kept.iter().chain([&reap_canary]) {
        age(dir, 8 * 24);
    }

    let out = reap(&e, &root, &["reap"]);
    assert!(
        !reap_canary.exists(),
        "an owned clean clone should go: {out}"
    );

    let prune_canary = root.join("s-0101-000007");
    clone_of(&e, &url, &prune_canary);
    age(&prune_canary, 8 * 24);
    let out = reap(&e, &root, &["prune", "--yes"]);
    assert!(
        !prune_canary.exists(),
        "an owned clean clone should go: {out}"
    );

    for dir in &kept {
        assert!(dir.join(".jj").is_dir(), "{} was removed", dir.display());
    }
    assert!(root.join("s-0101-000005").exists());
    assert!(e.record("dotfiles").get("reaped").is_none());
}

#[test]
fn c4_reap_of_a_live_merged_session_checks_unpushed_and_untracked_work() {
    let e = Env::new();
    let url = forge(&e);
    let home = e.root.join("repo");
    fs::write(home.join(".gitignore"), "secret.key\n").unwrap();
    e.jj(&home, &["commit", "-m", "ignore secret"]);
    e.jj(&home, &["bookmark", "set", "main", "-r", "@-"]);
    let root = sessions(&e);
    let off_stack = root.join("s-0101-000001");
    let untracked = root.join("s-0101-000002");
    let clean = root.join("s-0101-000003");
    for dir in [&off_stack, &untracked, &clean] {
        clone_of(&e, &url, dir);
    }
    local_commit(&e, &off_stack, "local work");
    e.jj(&off_stack, &["new", "main@origin"]);
    fs::write(untracked.join("secret.key"), "k\n").unwrap();
    for dir in [&off_stack, &untracked, &clean] {
        let name = dir.file_name().unwrap().to_str().unwrap();
        e.write_record(
            name,
            &json!({
                "workspace": dir.to_str().unwrap(),
                "status": "idle",
                "mrs": ["https://example.com/mr/1"],
            })
            .to_string(),
        );
    }

    let out = reap(&e, &root, &["reap"]);
    assert!(off_stack.join(".jj").is_dir(), "{out}");
    assert!(untracked.join("secret.key").exists(), "{out}");
    assert!(out.contains("unpushed work: "), "{out}");
    assert!(out.contains("untracked files: secret.key"), "{out}");
    assert!(!clean.exists(), "{out}");
}

#[test]
fn c5_agent_registers_a_new_url() {
    let e = Env::new();
    let url = forge(&e);
    let root = sessions(&e);
    let new_url = "https://example.com/g/newrepo.git";
    fs::write(
        e.home.join(".gitconfig"),
        format!("[url \"{url}\"]\n\tinsteadOf = {new_url}\n"),
    )
    .unwrap();
    let registry = e.state.join("jw/repos.json");

    e.jw_env(
        &e.dir,
        &[("JW_SESSIONS_ROOT", root.to_str().unwrap())],
        &["agent", "-d", new_url, "--", "hello"],
    )
    .ok();
    let saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&registry).unwrap()).unwrap();
    assert_eq!(saved["newrepo"], new_url);
}

#[test]
fn c5c_the_package_state_dir_wins_over_the_state_home() {
    let e = Env::new();
    let url = forge(&e);
    let root = sessions(&e);
    let new_url = "https://example.com/g/newrepo.git";
    fs::write(
        e.home.join(".gitconfig"),
        format!("[url \"{url}\"]\n\tinsteadOf = {new_url}\n"),
    )
    .unwrap();
    let state = e.dir.join("package-state");

    e.jw_env(
        &e.dir,
        &[
            ("JW_SESSIONS_ROOT", root.to_str().unwrap()),
            ("JW_STATE_DIR", state.to_str().unwrap()),
        ],
        &["agent", "-d", new_url, "--", "hello"],
    )
    .ok();
    let saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(state.join("repos.json")).unwrap()).unwrap();
    assert_eq!(saved["newrepo"], new_url);
    let default_registry = fs::read_to_string(e.state.join("jw/repos.json")).unwrap();
    assert!(!default_registry.contains("newrepo"));
}

#[test]
fn c5b_a_sandboxed_coordinator_registers_a_new_url() {
    let e = Env::new();
    let url = forge(&e);
    let root = sessions(&e);
    let new_url = "https://example.com/g/newrepo.git";
    fs::write(
        e.home.join(".gitconfig"),
        format!("[url \"{url}\"]\n\tinsteadOf = {new_url}\n"),
    )
    .unwrap();
    let sandbox = common::fake_bin().join("agent-sandbox");

    e.jw_env(
        &e.dir,
        &[
            ("JW_SESSIONS_ROOT", root.to_str().unwrap()),
            ("JW_SANDBOX", sandbox.to_str().unwrap()),
        ],
        &["agent", "-d", "--sandbox", new_url, "--", "hello"],
    )
    .ok();
    let saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(e.state.join("jw/repos.json")).unwrap()).unwrap();
    assert_eq!(saved["newrepo"], new_url);
}

const RULE_URL: &str = "https://example.com/owner/ruled";
const RULE_EMAIL: &str = "owner@example.com";

fn rules_file(e: &Env) -> String {
    let f = e.dir.join("repo-config.json");
    fs::write(
        &f,
        json!({"example.com/owner": {"user.email": RULE_EMAIL, "user.name": "Rule Owner"}})
            .to_string(),
    )
    .unwrap();
    f.to_str().unwrap().to_string()
}

fn rewrite(e: &Env, from: &str) {
    fs::write(
        e.home.join(".gitconfig"),
        format!("[url \"{}\"]\n\tinsteadOf = {from}\n", forge(e)),
    )
    .unwrap();
}

fn new_clones(root: &Path, before: &[&str]) -> Vec<PathBuf> {
    fs::read_dir(root)
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .filter(|n| !before.contains(&n.as_str()))
        .map(|n| root.join(n))
        .collect()
}

fn author_email(e: &Env, dir: &Path) -> String {
    e.jj(
        dir,
        &["log", "--no-graph", "-r", "@", "-T", "author.email()"],
    )
    .trim()
    .to_string()
}

fn config_get(e: &Env, dir: &Path, key: &str) -> String {
    e.jj(dir, &["config", "get", key]).trim().to_string()
}

#[test]
fn c6_clone_matching_a_rule_gets_the_repo_config_and_author() {
    let e = Env::new();
    rewrite(&e, RULE_URL);
    let rules = rules_file(&e);
    let root = sessions(&e);

    e.jw_env(
        &e.dir,
        &[
            ("JW_SESSIONS_ROOT", root.to_str().unwrap()),
            ("JW_REPO_CONFIG", &rules),
        ],
        &["agent", "-d", RULE_URL, "--", "hello"],
    )
    .ok();
    let made = new_clones(&root, &[]);
    assert_eq!(made.len(), 1, "{made:?}");
    assert_eq!(config_get(&e, &made[0], "user.email"), RULE_EMAIL);
    assert_eq!(config_get(&e, &made[0], "user.name"), "Rule Owner");
    assert_eq!(author_email(&e, &made[0]), RULE_EMAIL);
}

#[test]
fn c6b_copy_from_a_revision_gets_the_repo_config_and_author() {
    let e = Env::new();
    let url = format!("file://localhost{}", forge(&e));
    register(&e, "ruled", &url);
    let rules = e.dir.join("repo-config.json");
    fs::write(
        &rules,
        json!({"localhost": {"user.email": RULE_EMAIL}}).to_string(),
    )
    .unwrap();
    let rules = rules.to_str().unwrap().to_string();
    let root = sessions(&e);
    let parent = root.join("s-0101-000000");
    clone_of(&e, &url, &parent);
    fs::write(parent.join("wip"), "work in progress\n").unwrap();

    e.jw_env(
        &parent,
        &[
            ("JW_SESSIONS_ROOT", root.to_str().unwrap()),
            ("JW_REPO_CONFIG", &rules),
        ],
        &["agent", "-d", "-r", "@", "--", "hello"],
    )
    .ok();
    let made = new_clones(&root, &["s-0101-000000"]);
    assert_eq!(made.len(), 1, "{made:?}");
    assert_eq!(config_get(&e, &made[0], "user.email"), RULE_EMAIL);
    assert_eq!(author_email(&e, &made[0]), RULE_EMAIL);
}

#[test]
fn c7_clone_not_matching_a_rule_keeps_the_default_identity() {
    let e = Env::new();
    let other = "https://example.com/elsewhere/plain";
    rewrite(&e, other);
    let rules = rules_file(&e);
    let root = sessions(&e);

    e.jw_env(
        &e.dir,
        &[
            ("JW_SESSIONS_ROOT", root.to_str().unwrap()),
            ("JW_REPO_CONFIG", &rules),
        ],
        &["agent", "-d", other, "--", "hello"],
    )
    .ok();
    let made = new_clones(&root, &[]);
    assert_eq!(made.len(), 1, "{made:?}");
    assert_eq!(config_get(&e, &made[0], "user.email"), "test@example.com");
    assert_eq!(author_email(&e, &made[0]), "test@example.com");
}

#[test]
fn c8_invalid_repo_config_fails_agent() {
    let e = Env::new();
    rewrite(&e, RULE_URL);
    let root = sessions(&e);
    let bad = e.dir.join("bad.json");
    fs::write(&bad, "{not json").unwrap();
    let missing = e.dir.join("missing.json");

    for path in [&bad, &missing] {
        let path = path.to_str().unwrap();
        let out = e.jw_env(
            &e.dir,
            &[
                ("JW_SESSIONS_ROOT", root.to_str().unwrap()),
                ("JW_REPO_CONFIG", path),
            ],
            &["agent", "-d", RULE_URL, "--", "hello"],
        );
        out.fail(&format!("JW_REPO_CONFIG {path}"));
        assert!(new_clones(&root, &[]).is_empty());
    }
}

#[test]
fn c8b_empty_repo_config_means_no_rules() {
    let e = Env::new();
    rewrite(&e, RULE_URL);
    let root = sessions(&e);

    e.jw_env(
        &e.dir,
        &[
            ("JW_SESSIONS_ROOT", root.to_str().unwrap()),
            ("JW_REPO_CONFIG", ""),
        ],
        &["agent", "-d", RULE_URL, "--", "hello"],
    )
    .ok();
    let made = new_clones(&root, &[]);
    assert_eq!(made.len(), 1, "{made:?}");
    assert_eq!(config_get(&e, &made[0], "user.email"), "test@example.com");
}
