mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{Env, Out};

const URL: &str = "https://gitlab.example.com/g/p/-/merge_requests/7";
const N: &str = "7";

struct Fixture {
    e: Env,
    origin: PathBuf,
    head: String,
}

impl Fixture {
    fn new() -> Fixture {
        let e = Env::new();
        let origin = e.dir.join("g/p");
        fs::create_dir_all(&origin).unwrap();
        e.jj(&origin, &["git", "init", "--no-colocate"]);
        let commit = |name: &str, msg: &str| {
            fs::write(origin.join(name), format!("{msg}\n")).unwrap();
            e.jj(&origin, &["commit", "-m", msg]);
        };
        let parent = |rev: &str| {
            e.jj(
                &origin,
                &["log", "-r", rev, "--no-graph", "-T", "commit_id"],
            )
            .trim()
            .to_string()
        };
        commit("a.txt", "A");
        let a = parent("@-");
        commit("b.txt", "B");
        e.jj(&origin, &["bookmark", "create", "main", "-r", "@-"]);
        e.jj(&origin, &["git", "export"]);
        e.jj(&origin, &["new", &a]);
        commit("c.txt", "C");
        commit("d.txt", "D");
        let head = parent("@-");
        Fixture { e, origin, head }
    }

    fn url(&self) -> String {
        self.origin
            .join(".jj/repo/store/git")
            .to_str()
            .unwrap()
            .to_string()
    }

    fn clone(&self, name: &str) -> PathBuf {
        let dest = self.e.root.join(name);
        self.e.jj(
            &self.e.root,
            &[
                "--config",
                "revset-aliases.\"trunk()\"=\"root()\"",
                "git",
                "clone",
                "--no-colocate",
                &self.url(),
                dest.to_str().unwrap(),
            ],
        );
        self.e.jj(&dest, &["bookmark", "track", "main@origin"]);
        self.e.jj(
            &dest,
            &[
                "config",
                "set",
                "--repo",
                "revset-aliases.\"trunk()\"",
                "main",
            ],
        );
        fs::write(
            self.e.logs.join(format!("forge-repo-{name}.json")),
            r#"{"forge":"gitlab","host":"gitlab.example.com","project":"g/p"}"#,
        )
        .unwrap();
        dest
    }

    fn push_mr(&self) {
        self.e.jj(
            &self.origin,
            &["bookmark", "create", "mr", "-r", &self.head],
        );
        self.e.jj(&self.origin, &["git", "export"]);
    }

    fn pr_json(&self, head: &str) {
        let v = serde_json::json!({
            "host": "gitlab.example.com",
            "project": "g/p",
            "number": 7,
            "head_sha": head,
            "base": "main",
            "title": "t",
        });
        fs::write(self.e.logs.join("forge-view.json"), v.to_string()).unwrap();
    }

    fn review(&self) -> Out {
        self.e.jw(&self.e.root, &["review", URL])
    }

    fn dir(&self, repo: &str) -> PathBuf {
        self.e.root.join(format!("{repo}.agents/r-{N}"))
    }

    fn push_new_head(&self) -> String {
        self.e.jj(&self.origin, &["new", "mr"]);
        fs::write(self.origin.join("e.txt"), "e\n").unwrap();
        self.e.jj(&self.origin, &["commit", "-m", "E"]);
        self.e
            .jj(&self.origin, &["bookmark", "set", "mr", "-r", "@-"]);
        self.e.jj(&self.origin, &["git", "export"]);
        self.head_of(&self.origin)
    }

    fn head_of(&self, dir: &Path) -> String {
        self.e
            .jj(dir, &["log", "-r", "@-", "--no-graph", "-T", "commit_id"])
            .trim()
            .to_string()
    }
}

#[test]
fn review_prints_the_workspace_dir_at_head() {
    let f = Fixture::new();
    f.clone("p");
    f.push_mr();
    f.pr_json(&f.head);
    let out = f.review();
    out.ok();
    let dir = f.dir("p");
    assert_eq!(out.stdout, format!("{}\n", dir.display()));
    assert_eq!(f.head_of(&dir), f.head);
    assert!(dir.join("d.txt").exists());
}

#[test]
fn review_rerun_moves_an_untouched_workspace_to_the_new_head() {
    let f = Fixture::new();
    f.clone("p");
    f.push_mr();
    f.pr_json(&f.head);
    f.review().ok();
    let new_head = f.push_new_head();
    f.pr_json(&new_head);
    let out = f.review();
    out.ok();
    let dir = f.dir("p");
    assert_eq!(out.stdout, format!("{}\n", dir.display()));
    assert_eq!(f.head_of(&dir), new_head);
    assert!(dir.join("e.txt").exists());
}

#[test]
fn review_rerun_keeps_a_workspace_with_an_edit() {
    let f = Fixture::new();
    f.clone("p");
    f.push_mr();
    f.pr_json(&f.head);
    f.review().ok();
    let dir = f.dir("p");
    fs::write(dir.join("c.txt"), "changed\n").unwrap();
    let new_head = f.push_new_head();
    f.pr_json(&new_head);
    let out = f.review();
    out.ok();
    assert_eq!(out.stdout, format!("{}\n", dir.display()));
    let msg = format!(
        "jw: {} holds work, left as it is (MR head {})",
        dir.display(),
        &new_head[..8]
    );
    assert!(out.stderr.contains(&msg), "{}", out.stderr);
    assert_eq!(fs::read_to_string(dir.join("c.txt")).unwrap(), "changed\n");
    assert!(!dir.join("e.txt").exists());
}

#[test]
fn review_prefers_the_clone_named_like_the_project() {
    let f = Fixture::new();
    f.clone("p-cp");
    f.clone("p");
    f.push_mr();
    f.pr_json(&f.head);
    f.review().ok();
    assert!(f.dir("p").is_dir());
    assert!(!f.e.root.join("p-cp.agents").exists());
}

#[test]
fn review_fails_with_several_clones_none_named_like_the_project() {
    let f = Fixture::new();
    f.clone("x");
    f.clone("y");
    f.push_mr();
    f.pr_json(&f.head);
    f.review().fail("several clones");
}

#[test]
fn review_fails_without_a_clone() {
    let f = Fixture::new();
    f.pr_json(&f.head);
    f.review().fail("no clone of");
}

#[test]
fn review_fails_when_head_is_not_in_the_repo() {
    let f = Fixture::new();
    f.clone("p");
    f.push_mr();
    f.pr_json("0123456789abcdef0123456789abcdef01234567");
    f.review()
        .fail("head 01234567 of https://gitlab.example.com/g/p/-/merge_requests/7 is not in p (fork, or branch deleted?)");
    assert!(!f.dir("p").exists());
}

#[test]
fn review_fails_without_a_head_commit() {
    let f = Fixture::new();
    f.clone("p");
    f.push_mr();
    let v = serde_json::json!({
        "host": "gitlab.example.com", "project": "g/p", "number": 7, "base": "main",
    });
    fs::write(f.e.logs.join("forge-view.json"), v.to_string()).unwrap();
    f.review().fail("no head commit");
    f.pr_json("not-hex!");
    f.review().fail("no head commit");
    assert!(!f.dir("p").exists());
}

#[test]
fn review_reports_forge_failure() {
    let f = Fixture::new();
    f.clone("p");
    fs::write(f.e.logs.join("forge-view.err"), "forge: boom from forge\n").unwrap();
    let out = f.review();
    out.fail("boom from forge");
    assert!(!out.stderr.contains("forge: forge:"), "{}", out.stderr);
}

#[test]
fn review_fails_when_the_clone_is_of_another_project() {
    let f = Fixture::new();
    let repo = f.clone("p");
    fs::write(
        f.e.logs.join("forge-repo-p.json"),
        r#"{"forge":"gitlab","host":"gitlab.example.com","project":"other/project"}"#,
    )
    .unwrap();
    f.e.jj(
        &repo,
        &[
            "git",
            "remote",
            "add",
            "mirror",
            "https://gitlab.example.com/g/p.git",
        ],
    );
    f.push_mr();
    f.pr_json(&f.head);
    f.review().fail("no clone of");
    assert!(!f.dir("p").exists());
}
