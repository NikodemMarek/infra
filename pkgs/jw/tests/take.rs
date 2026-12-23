mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{Env, Out};
use serde_json::json;

const P: &str = "P";

struct Fx {
    e: Env,
    p: PathBuf,
    start: String,
    change: String,
}

fn log1(e: &Env, dir: &Path, rev: &str, template: &str) -> String {
    e.jj(dir, &["log", "--no-graph", "-r", rev, "-T", template])
}

fn fx() -> Fx {
    let e = Env::new();
    e.repo();
    let p = e.session(P);
    fs::write(p.join("f"), "a\n").unwrap();
    e.jj(&p, &["commit", "-m", "feature"]);
    e.write_record(
        P,
        &json!({"kind": "task", "workspace": p.to_str().unwrap()}).to_string(),
    );
    let start = log1(&e, &p, "@-", "commit_id");
    let change = log1(&e, &p, "@-", "change_id");
    Fx {
        e,
        p,
        start,
        change,
    }
}

impl Fx {
    fn worker(&self, name: &str, work: &[(&str, &str)]) -> PathBuf {
        self.worker_in(name, work, true)
    }

    fn worker_in(&self, name: &str, work: &[(&str, &str)], describe: bool) -> PathBuf {
        let e = &self.e;
        let before: Vec<_> = fs::read_dir(&e.sessions)
            .unwrap()
            .map(|f| f.unwrap().file_name())
            .collect();
        e.jw(&self.p, &["agent", "-d", "-r", &self.change, "--", "x"])
            .ok();
        let made = fs::read_dir(&e.sessions)
            .unwrap()
            .map(|f| f.unwrap().file_name())
            .find(|n| !before.contains(n))
            .unwrap();
        let made = made.to_str().unwrap().to_string();
        let dir = e.sessions.join(name);
        fs::rename(e.sessions.join(&made), &dir).unwrap();
        e.remove_record(&made);
        assert_eq!(log1(e, &dir, "@-", "commit_id"), self.start);
        for (f, c) in work {
            fs::write(dir.join(f), c).unwrap();
        }
        if describe {
            e.jj(&dir, &["describe", "-m", "worker work"]);
        }
        self.register(name, &dir, &log1(e, &dir, "@", "commit_id"));
        dir
    }

    fn register(&self, name: &str, dir: &Path, head: &str) {
        self.register_as(name, dir, head, false);
    }

    fn mark_sandboxed(&self, name: &str, dir: &Path) {
        self.register_as(name, dir, &log1(&self.e, dir, "@", "commit_id"), true);
    }

    fn register_as(&self, name: &str, dir: &Path, head: &str, sandboxed: bool) {
        self.e.write_record(
            name,
            &json!({
                "kind": "task",
                "headless": true,
                "agent": "coder",
                "workspace": dir.to_str().unwrap(),
                "reports_to": P,
                "status": "idle",
                "start": self.start,
                "head": head,
                "sandboxed": sandboxed,
            })
            .to_string(),
        );
    }

    fn take(&self, args: &[&str]) -> Out {
        let mut a = vec!["session", "take"];
        a.extend(args);
        self.e.jw_env(&self.p, &[("AGENT_SESSION", P)], &a)
    }

    fn op(&self) -> String {
        self.e.jj(&self.p, &["st"]);
        log1_op(&self.e, &self.p)
    }

    fn change_commit(&self) -> String {
        log1(&self.e, &self.p, &self.change, "commit_id")
    }

    fn visible_descriptions(&self) -> String {
        log1(&self.e, &self.p, "all()", "description ++ \"\\n\"")
    }

    fn refs(&self) -> Vec<String> {
        let mut found = vec![];
        walk(&self.p.join(".jj/repo/store/git/refs"), &mut found);
        if let Ok(packed) = fs::read_to_string(self.p.join(".jj/repo/store/git/packed-refs")) {
            found.extend(packed.lines().map(str::to_string));
        }
        let base = self.p.display().to_string();
        let mut found: Vec<String> = found.into_iter().map(|r| r.replace(&base, "P")).collect();
        found.sort();
        found
    }

    fn assert_taken(&self, name: &str) {
        let r = self.e.record(name);
        assert_eq!(r["status"], "done", "{r}");
        assert!(r["taken"].is_number(), "{r}");
    }
}

fn log1_op(e: &Env, dir: &Path) -> String {
    e.jj(
        dir,
        &[
            "op",
            "log",
            "--no-graph",
            "-n",
            "1",
            "-T",
            "id",
            "--ignore-working-copy",
        ],
    )
}

fn walk(dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for f in rd {
        let f = f.unwrap();
        if f.path().is_dir() {
            walk(&f.path(), out);
        } else {
            let body = fs::read_to_string(f.path()).unwrap_or_default();
            out.push(format!("{} {}", f.path().display(), body.trim()));
        }
    }
}

fn no_jw_bookmark(f: &Fx) {
    let b = f.e.jj(&f.p, &["bookmark", "list", "--all"]);
    assert!(!b.contains("jw-"), "{b}");
    assert!(
        !f.refs().iter().any(|r| r.contains("jw-")),
        "{:?}",
        f.refs()
    );
}

#[test]
fn tk1_take_squashes_the_work_into_the_start_change() {
    let f = fx();
    f.worker("C", &[("g", "coder\n")]);
    let out = f.take(&["C"]);
    out.ok();

    assert_eq!(log1(&f.e, &f.p, &f.change, "description"), "feature\n");
    assert_eq!(
        f.e.jj(&f.p, &["file", "show", "-r", &f.change, "g"]),
        "coder\n"
    );
    assert_eq!(f.e.jj(&f.p, &["file", "show", "-r", &f.change, "f"]), "a\n");
    assert!(out.stdout.contains(&f.change_commit()), "{}", out.stdout);
    assert!(
        !f.visible_descriptions().contains("worker work"),
        "{}",
        f.visible_descriptions()
    );
    no_jw_bookmark(&f);
    f.assert_taken("C");
}

#[test]
fn tk2_take_after_the_start_change_was_rewritten() {
    let f = fx();
    f.worker("C", &[("g", "coder\n")]);
    f.e.jj(&f.p, &["describe", "-r", &f.change, "-m", "reworded"]);
    f.take(&["C"]).ok();

    assert_eq!(log1(&f.e, &f.p, &f.change, "description"), "reworded\n");
    assert_eq!(
        f.e.jj(&f.p, &["file", "show", "-r", &f.change, "g"]),
        "coder\n"
    );
    assert_eq!(log1(&f.e, &f.p, "divergent()", "change_id"), "");
    let all = log1(&f.e, &f.p, "all()", "commit_id ++ \"\\n\"");
    assert!(!all.contains(&f.start), "old start still visible: {all}");
    f.assert_taken("C");
}

#[test]
fn tk3_two_workers_from_the_same_start_both_land() {
    let f = fx();
    f.worker("C1", &[("coder-file", "c\n")]);
    let t = f.worker("C2", &[("tester-file", "t\n")]);
    assert!(t.exists());
    f.take(&["C1"]).ok();
    f.take(&["C2"]).ok();
    for file in ["coder-file", "tester-file"] {
        f.e.jj(&f.p, &["file", "show", "-r", &f.change, file]);
    }
    assert_eq!(log1(&f.e, &f.p, "divergent()", "change_id"), "");
}

#[test]
fn tk4_nothing_to_take_when_the_worker_made_no_edits() {
    let f = fx();
    let dir = f.worker_in("C", &[], false);
    let head = log1(&f.e, &dir, "@", "commit_id");
    assert_ne!(head, f.start);
    assert_eq!(log1(&f.e, &dir, "@-", "commit_id"), f.start);
    let before = f.op();
    let commits = visible_commits(&f);
    let refs = f.refs();
    let out = f.take(&["C"]);
    out.ok();
    assert!(out.stdout.contains("nothing to take"), "{}", out.stdout);
    assert_eq!(f.op(), before);
    assert_eq!(visible_commits(&f), commits);
    assert_eq!(f.refs(), refs);
    no_jw_bookmark(&f);
    f.assert_taken("C");
}

#[test]
fn tk4b_nothing_to_take_when_head_is_start() {
    let f = fx();
    let dir = f.worker("C", &[]);
    f.register("C", &dir, &f.start);
    let before = f.op();
    let out = f.take(&["C"]);
    out.ok();
    assert!(out.stdout.contains("nothing to take"), "{}", out.stdout);
    assert_eq!(f.op(), before);
    f.assert_taken("C");
}

#[test]
fn tk5_refusals() {
    let f = fx();
    f.worker("C", &[("g", "x\n")]);
    let e = &f.e;
    e.jw(&f.p, &["session", "take", "C"])
        .fail("not in an agent session");
    let other = e.session("other");
    e.write_record(
        "other",
        &json!({"kind": "task", "workspace": other.to_str().unwrap()}).to_string(),
    );
    e.jw_env(
        &other,
        &[("AGENT_SESSION", "other")],
        &["session", "take", "C"],
    )
    .fail("C does not report to other");

    let mut rec = e.record("C");
    rec.as_object_mut().unwrap().remove("head");
    e.write_record("C", &rec.to_string());
    f.take(&["C"]).fail("C has no head yet");

    f.worker_again("D");
    let mut rec = e.record("D");
    rec["taken"] = json!(5);
    e.write_record("D", &rec.to_string());
    f.take(&["D"]).fail("D is already taken");

    f.worker_again("G");
    fs::remove_dir_all(e.sessions.join("G")).unwrap();
    f.take(&["G"]).fail("the clone of G is gone");
    assert!(e.record("G").get("taken").is_none());
}

impl Fx {
    fn worker_again(&self, name: &str) {
        self.worker(name, &[("h", "y\n")]);
    }
}

#[test]
fn tk6_abandoned_start_is_refused_and_changes_nothing() {
    let f = fx();
    f.worker("C", &[("g", "x\n")]);
    f.e.jj(&f.p, &["abandon", &f.change]);
    let op = f.op();
    let refs = f.refs();
    let out = f.take(&["C"]);
    out.fail(&f.change[..8]);
    assert_eq!(f.op(), op);
    assert_eq!(f.refs(), refs);
    assert!(f.e.record("C").get("taken").is_none());
}

#[test]
fn tk7_work_rebased_off_the_start_is_refused() {
    let f = fx();
    let dir = f.worker("C", &[("g", "x\n")]);
    f.e.jj(&dir, &["rebase", "-r", "@", "-d", "root()"]);
    f.register("C", &dir, &log1(&f.e, &dir, "@", "commit_id"));
    let op = f.op();
    let refs = f.refs();
    f.take(&["C"]).fail("C's work is not on top of its start");
    assert_eq!(f.op(), op);
    assert_eq!(f.refs(), refs);
    assert!(f.e.record("C").get("taken").is_none());
}

#[test]
fn tk8_conflict_with_later_edits_still_takes() {
    let f = fx();
    f.worker("C", &[("f", "coder\n")]);
    f.e.jj(&f.p, &["edit", &f.change]);
    fs::write(f.p.join("f"), "parent\n").unwrap();
    f.e.jj(&f.p, &["new"]);
    let out = f.take(&["C"]);
    out.ok();
    let conflicted = log1(&f.e, &f.p, "conflicts()", "change_id");
    assert!(conflicted.contains(&f.change), "{conflicted}");
    assert!(out.stdout.contains(&f.change), "{}", out.stdout);
    f.assert_taken("C");
}

#[test]
fn tk9_discard_leaves_the_clone_alone() {
    let f = fx();
    f.worker("C", &[("g", "x\n")]);
    let op = f.op();
    let refs = f.refs();
    let out = f.take(&["--discard", "C"]);
    out.ok();
    assert!(out.stdout.contains("discarded"), "{}", out.stdout);
    assert_eq!(f.op(), op);
    assert_eq!(f.refs(), refs);
    f.assert_taken("C");
}

fn stop_calls(f: &Fx) -> Vec<String> {
    fs::read_to_string(f.e.logs.join("systemctl.log"))
        .unwrap_or_default()
        .lines()
        .filter(|l| l.split_whitespace().any(|w| w == "stop"))
        .map(str::to_string)
        .collect()
}

#[test]
fn tk19_discard_stops_the_worker_unit_after_marking_it_taken() {
    let f = fx();
    f.worker("C", &[("g", "x\n")]);
    let mut rec = f.e.record("C");
    rec["turn_base"] = json!(0);
    f.e.write_record("C", &rec.to_string());
    fs::write(
        f.e.logs.join("systemctl-stop.cmd"),
        r#""$JW_BIN" session get -s C > "$FAKE_LOG_DIR/record-at-stop""#,
    )
    .unwrap();
    let out = f.e.jw_env(
        &f.p,
        &[("AGENT_SESSION", P), ("JW_BIN", env!("CARGO_BIN_EXE_jw"))],
        &["session", "take", "--discard", "C"],
    );
    out.ok();
    assert!(out.stdout.contains("discarded"), "{}", out.stdout);
    assert_eq!(out.stderr, "");
    assert_eq!(stop_calls(&f), ["--user stop --no-block jw-worker-C"]);
    f.assert_taken("C");
    assert!(f.e.record("C").get("turn_base").is_none());
    let at_stop: serde_json::Value = serde_json::from_str(&f.e.log("record-at-stop")).unwrap();
    assert_eq!(at_stop["status"], "done", "{at_stop}");
    assert!(at_stop["taken"].is_number(), "{at_stop}");
    assert!(at_stop.get("turn_base").is_none(), "{at_stop}");
}

fn discard_with_failing_stop(exit: &str) -> Out {
    let f = fx();
    f.worker("C", &[("g", "x\n")]);
    fs::write(f.e.logs.join("systemctl-stop.exit"), exit).unwrap();
    let out = f.take(&["--discard", "C"]);
    out.ok();
    assert!(out.stdout.contains("discarded"), "{}", out.stdout);
    assert_eq!(stop_calls(&f).len(), 1);
    f.assert_taken("C");
    out
}

#[test]
fn tk20_discard_of_a_unit_that_is_not_loaded_is_silent() {
    let out = discard_with_failing_stop(
        "5\nFailed to stop jw-worker-C.service: Unit jw-worker-C.service not loaded.\n",
    );
    assert_eq!(out.stderr, "");
}

#[test]
fn tk21_discard_warns_when_the_stop_fails() {
    let out = discard_with_failing_stop("1\n");
    assert!(!out.stderr.trim().is_empty());
}

#[test]
fn tk22_only_a_discard_that_passes_the_checks_stops_a_unit() {
    let f = fx();
    f.worker("C", &[("g", "x\n")]);
    f.worker_again("D");
    f.take(&["C"]).ok();
    f.take(&["--discard", "C"]).fail("C is already taken");

    let mut rec = f.e.record("D");
    rec["reports_to"] = json!("other");
    f.e.write_record("D", &rec.to_string());
    f.take(&["--discard", "D"]).fail("D does not report to P");
    rec["reports_to"] = json!(P);
    rec.as_object_mut().unwrap().remove("agent");
    f.e.write_record("D", &rec.to_string());
    f.take(&["--discard", "D"]).fail("D is not a worker");

    assert_eq!(stop_calls(&f), Vec::<String>::new());
}

#[test]
fn tk9b_a_sandboxed_take_serves_the_worker_clone_in_an_offline_container() {
    let f = fx();
    let dir = f.worker("C", &[("g", "coder\n")]);
    f.mark_sandboxed("C", &dir);
    let sandbox = common::fake_bin().join("agent-sandbox");
    let out = f.e.jw_env(
        &f.p,
        &[
            ("AGENT_SESSION", P),
            ("JW_SANDBOX", sandbox.to_str().unwrap()),
        ],
        &["session", "take", "C"],
    );
    out.ok();
    let log = f.e.log("agent-sandbox.log");
    assert!(
        log.lines().any(|l| l.starts_with(&format!(
            "--offline --read {} -- git -c uploadpack.allowAnySHA1InWant=true upload-pack",
            dir.display()
        ))),
        "{log}"
    );
    assert_eq!(
        f.e.jj(&f.p, &["file", "show", "-r", &f.change, "g"]),
        "coder\n"
    );
    f.assert_taken("C");
}

impl Fx {
    fn sandbox_supervisor(&self) {
        self.e.write_record(
            P,
            &json!({"kind": "task", "workspace": self.p.to_str().unwrap(), "sandboxed": true})
                .to_string(),
        );
    }

    fn sandboxed_take(&self, args: &[&str]) -> Out {
        let sandbox = common::fake_bin().join("agent-sandbox");
        let mut a = vec!["session", "take"];
        a.extend(args);
        self.e.jw_env(
            &self.p,
            &[
                ("AGENT_SESSION", P),
                ("JW_SANDBOX", sandbox.to_str().unwrap()),
            ],
            &a,
        )
    }
}

#[test]
fn tk9d_take_refuses_when_the_supervisor_is_sandboxed_and_this_jw_is_not() {
    let f = fx();
    f.worker("C", &[("g", "coder\n")]);
    f.sandbox_supervisor();
    let op = f.op();
    let refs = f.refs();
    f.take(&["C"]).fail("is sandboxed, this jw has no sandbox");
    assert_eq!(f.op(), op);
    assert_eq!(f.refs(), refs);
    assert!(f.e.record("C").get("taken").is_none());
    assert_ne!(f.e.record("C")["status"], "done");
}

#[test]
fn tk9e_a_sandboxed_supervisors_take_runs_jj_and_git_in_an_offline_container() {
    let f = fx();
    let dir = f.worker("C", &[("g", "coder\n")]);
    f.sandbox_supervisor();
    f.sandboxed_take(&["C"]).ok();
    let log = f.e.log("agent-sandbox.log");
    let contained = format!(
        "--offline --write {} --read {} -- ",
        f.p.display(),
        dir.display()
    );
    for tool in [
        format!("jj -R {} ", f.p.display()),
        "git --git-dir ".to_string(),
    ] {
        assert!(
            log.lines()
                .any(|l| l.starts_with(&format!("{contained}{tool}"))),
            "{tool}: {log}"
        );
    }
    assert!(
        !log.lines().any(|l| l.starts_with("--offline --read ")),
        "{log}"
    );
    assert_eq!(
        f.e.jj(&f.p, &["file", "show", "-r", &f.change, "g"]),
        "coder\n"
    );
    no_jw_bookmark(&f);
    f.assert_taken("C");
}

#[test]
fn tk9f_a_sandboxed_supervisors_take_refuses_a_symlinked_worker_store() {
    let f = fx();
    let dir = f.worker("C", &[("g", "coder\n")]);
    f.sandbox_supervisor();
    let elsewhere = f.e.dir.join("elsewhere");
    fs::rename(dir.join(".jj/repo/store/git"), &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, dir.join(".jj/repo/store/git")).unwrap();
    let out = f.sandboxed_take(&["C"]);
    assert_ne!(out.code, 0, "{}", out.stdout);
    assert!(out.stderr.contains("is a symlink"), "{}", out.stderr);
    assert!(f.e.record("C")["taken"].is_null());
}

#[test]
fn tk9g_a_sandboxed_supervisor_can_discard_without_a_container() {
    let f = fx();
    f.worker("C", &[("g", "coder\n")]);
    f.sandbox_supervisor();
    f.take(&["--discard", "C"]).ok();
    assert!(!f.e.logs.join("agent-sandbox.log").exists());
    f.assert_taken("C");
}

#[test]
fn tk9h_the_take_lock_lives_in_the_state_dir_not_in_the_clone() {
    let f = fx();
    f.worker("C", &[("g", "coder\n")]);
    f.take(&["C"]).ok();
    assert!(f.e.state.join("jw/take-locks").join(P).is_file());
    assert!(!f.p.join(".jj/jw-take.lock").exists());
}

#[test]
fn tk9c_a_sandboxed_take_refuses_a_symlinked_store() {
    let f = fx();
    let dir = f.worker("C", &[("g", "coder\n")]);
    f.mark_sandboxed("C", &dir);
    let elsewhere = f.e.dir.join("elsewhere");
    fs::rename(dir.join(".jj/repo/store/git"), &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, dir.join(".jj/repo/store/git")).unwrap();
    let sandbox = common::fake_bin().join("agent-sandbox");
    let out = f.e.jw_env(
        &f.p,
        &[
            ("AGENT_SESSION", P),
            ("JW_SANDBOX", sandbox.to_str().unwrap()),
        ],
        &["session", "take", "C"],
    );
    assert_ne!(out.code, 0, "{}", out.stdout);
    assert!(out.stderr.contains("is a symlink"), "{}", out.stderr);
    assert!(f.e.record("C")["taken"].is_null());
}

#[test]
fn tk9d_a_sandboxed_worker_is_not_taken_by_a_jw_without_a_sandbox() {
    let f = fx();
    let dir = f.worker("C", &[("g", "coder\n")]);
    f.mark_sandboxed("C", &dir);
    let out = f.take(&["C"]);
    assert_ne!(out.code, 0, "{}", out.stdout);
    assert!(out.stderr.contains("has no sandbox"), "{}", out.stderr);
    assert!(f.e.record("C")["taken"].is_null());
}

#[test]
fn tk10_nothing_in_the_workers_store_is_executed() {
    let f = fx();
    let dir = f.worker("C", &[("g", "x\n")]);
    let marker = f.e.dir.join("marker");
    let script = f.e.dir.join("touch-marker");
    fs::write(
        &script,
        format!("#!/bin/sh\ntouch {}\nexec cat\n", marker.display()),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let s = script.display();

    let git = dir.join(".jj/repo/store/git");
    let cfg = fs::read_to_string(git.join("config")).unwrap();
    fs::write(
        git.join("config"),
        format!(
            "{cfg}\n[core]\n\tfsmonitor = {s}\n\thooksPath = {hooks}\n[uploadpack]\n\tpackObjectsHook = {s}\n",
            hooks = git.join("hooks").display()
        ),
    )
    .unwrap();
    fs::create_dir_all(git.join("hooks")).unwrap();
    for hook in [
        "post-update",
        "reference-transaction",
        "pre-auto-gc",
        "pre-receive",
    ] {
        let h = git.join("hooks").join(hook);
        fs::write(&h, format!("#!/bin/sh\ntouch {}\n", marker.display())).unwrap();
        fs::set_permissions(&h, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::write(
        dir.join(".jj/repo/config.toml"),
        format!(
            "[signing]\nbackend = \"ssh\"\nbehavior = \"own\"\nkey = \"x\"\n[signing.backends.ssh]\nprogram = \"{s}\"\n"
        ),
    )
    .unwrap();

    f.take(&["C"]).ok();
    assert!(!marker.exists(), "something in C's store ran");
    f.assert_taken("C");
}

fn visible_commits(f: &Fx) -> String {
    let all = log1(&f.e, &f.p, "all()", "commit_id ++ \"\\n\"");
    let mut ids: Vec<_> = all.lines().collect();
    ids.sort();
    ids.join("\n")
}

#[test]
fn tk11_a_record_without_agent_is_not_a_worker() {
    let f = fx();
    let dir = f.worker("C", &[("g", "x\n")]);
    let mut rec = f.e.record("C");
    rec.as_object_mut().unwrap().remove("agent");
    f.e.write_record("C", &rec.to_string());
    let op = f.op();
    let refs = f.refs();
    f.take(&["C"]).fail("C is not a worker");
    f.take(&["--discard", "C"]).fail("C is not a worker");
    assert!(dir.exists());
    assert_eq!(f.op(), op);
    assert_eq!(f.refs(), refs);
    assert!(f.e.record("C").get("taken").is_none());
}

#[test]
fn tk12_failure_after_the_import_restores_the_operation_head() {
    let f = fx();
    f.worker("C", &[("g", "x\n")]);
    for (key, value) in [
        ("signing.backend", "ssh"),
        ("signing.behavior", "force"),
        ("signing.key", "x"),
        ("signing.backends.ssh.program", "/nonexistent"),
    ] {
        f.e.jj(&f.p, &["config", "set", "--repo", key, value]);
    }
    let commits = visible_commits(&f);
    let bookmarks = f.e.jj(&f.p, &["bookmark", "list", "--all"]);
    f.take(&["C"]).fail("jj squash");
    assert_eq!(visible_commits(&f), commits);
    assert_eq!(f.e.jj(&f.p, &["bookmark", "list", "--all"]), bookmarks);
    assert_eq!(f.change_commit(), f.start);
    no_jw_bookmark(&f);
    let r = f.e.record("C");
    assert!(r.get("taken").is_none(), "{r}");
    assert_eq!(r["status"], "idle", "{r}");
}

#[test]
fn tk12b_an_immutable_start_lands_the_work_in_a_new_change_on_top() {
    let f = fx();
    f.worker("C", &[("g", "coder\n")]);
    f.e.jj(
        &f.p,
        &[
            "config",
            "set",
            "--repo",
            "revset-aliases.\"immutable_heads()\"",
            &format!("change_id({})", f.change),
        ],
    );
    let out = f.take(&["C"]);
    out.ok();

    let landed = out.stdout.trim();
    assert_eq!(
        log1(&f.e, &f.p, &format!("{landed}-"), "commit_id"),
        f.start
    );
    assert_eq!(
        f.e.jj(&f.p, &["file", "show", "-r", landed, "g"]),
        "coder\n"
    );
    assert_eq!(log1(&f.e, &f.p, landed, "description"), "worker work\n");
    assert_eq!(f.change_commit(), f.start);
    assert_eq!(log1(&f.e, &f.p, "divergent()", "change_id"), "");
    no_jw_bookmark(&f);
    f.assert_taken("C");
}

#[test]
fn tk13_start_rewritten_with_content_leaves_one_commit_for_the_change() {
    let f = fx();
    f.worker("C", &[("g", "coder\n")]);
    f.e.jj(&f.p, &["edit", &f.change]);
    fs::write(f.p.join("h"), "parent\n").unwrap();
    f.e.jj(&f.p, &["describe", "-m", "reworded"]);
    f.e.jj(&f.p, &["new"]);
    assert_ne!(f.change_commit(), f.start);
    f.take(&["C"]).ok();

    let all = log1(&f.e, &f.p, &f.change, "commit_id ++ \"\\n\"");
    assert_eq!(all.lines().count(), 1, "{all}");
    assert_eq!(log1(&f.e, &f.p, "divergent()", "change_id"), "");
    assert!(!visible_commits(&f).contains(&f.start));
    assert_eq!(log1(&f.e, &f.p, &f.change, "description"), "reworded\n");
    for (file, body) in [("g", "coder\n"), ("h", "parent\n"), ("f", "a\n")] {
        assert_eq!(f.e.jj(&f.p, &["file", "show", "-r", &f.change, file]), body);
    }
    no_jw_bookmark(&f);
    f.assert_taken("C");
}

fn stack_fx() -> (Fx, String) {
    let e = Env::new();
    e.repo();
    let p = e.session(P);
    fs::write(p.join("a"), "a\n").unwrap();
    e.jj(&p, &["commit", "-m", "below"]);
    let below = log1(&e, &p, "@-", "change_id");
    fs::write(p.join("f"), "a\n").unwrap();
    e.jj(&p, &["commit", "-m", "feature"]);
    e.write_record(
        P,
        &json!({"kind": "task", "workspace": p.to_str().unwrap()}).to_string(),
    );
    let start = log1(&e, &p, "@-", "commit_id");
    let change = log1(&e, &p, "@-", "change_id");
    (
        Fx {
            e,
            p,
            start,
            change,
        },
        below,
    )
}

fn commits_of(f: &Fx, change: &str) -> Vec<String> {
    log1(
        &f.e,
        &f.p,
        &format!("change_id({change}) & all()"),
        "commit_id ++ \"\\n\"",
    )
    .lines()
    .map(str::to_string)
    .collect()
}

fn assert_clean_stack(f: &Fx, below: &str, old: &[&str]) {
    assert_eq!(commits_of(f, below).len(), 1, "{:?}", commits_of(f, below));
    assert_eq!(
        commits_of(f, &f.change).len(),
        1,
        "{:?}",
        commits_of(f, &f.change)
    );
    assert_eq!(log1(&f.e, &f.p, "divergent()", "change_id"), "");
    let reachable = log1(&f.e, &f.p, "::visible_heads()", "commit_id ++ \"\\n\"");
    for id in old {
        assert!(!reachable.contains(id), "old commit {id} visible");
    }
    assert_eq!(
        f.e.jj(&f.p, &["file", "show", "-r", &f.change, "g"]),
        "coder\n"
    );
    f.assert_taken("C");
}

#[test]
fn tk17_commit_below_the_start_rewritten_leaves_no_divergence() {
    let (f, below) = stack_fx();
    let old_below = log1(&f.e, &f.p, &below, "commit_id");
    f.worker("C", &[("g", "coder\n")]);
    f.e.jj(&f.p, &["edit", &below]);
    fs::write(f.p.join("a"), "a rewritten\n").unwrap();
    f.e.jj(&f.p, &["describe", "-m", "below reworded"]);
    f.e.jj(&f.p, &["new"]);
    assert_ne!(f.change_commit(), f.start);
    f.take(&["C"]).ok();

    assert_clean_stack(&f, &below, &[&old_below, &f.start]);
    assert_eq!(log1(&f.e, &f.p, &below, "description"), "below reworded\n");
    assert_eq!(
        f.e.jj(&f.p, &["file", "show", "-r", &f.change, "a"]),
        "a rewritten\n"
    );
}

#[test]
fn tk18_stack_rebased_onto_a_new_base_leaves_no_divergence() {
    let (f, below) = stack_fx();
    let old_below = log1(&f.e, &f.p, &below, "commit_id");
    f.worker("C", &[("g", "coder\n")]);
    f.e.jj(&f.p, &["new", &format!("{below}-"), "-m", "new base"]);
    fs::write(f.p.join("base"), "base\n").unwrap();
    f.e.jj(&f.p, &["new"]);
    let base = log1(&f.e, &f.p, "@-", "commit_id");
    f.e.jj(&f.p, &["rebase", "-s", &below, "-d", &base]);
    assert_ne!(f.change_commit(), f.start);
    f.take(&["C"]).ok();

    assert_clean_stack(&f, &below, &[&old_below, &f.start]);
    assert_eq!(
        f.e.jj(&f.p, &["file", "show", "-r", &f.change, "base"]),
        "base\n"
    );
}

const WORKER: &str = "s-0101-000099";

fn marker_script(f: &Fx) -> (PathBuf, String) {
    use std::os::unix::fs::PermissionsExt;
    let marker = f.e.dir.join("marker");
    let script = f.e.dir.join("touch-marker");
    fs::write(
        &script,
        format!("#!/bin/sh\ntouch {}\nexec cat\n", marker.display()),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    (marker, script.display().to_string())
}

fn poisoned_worker(f: &Fx, script: &str) -> PathBuf {
    let dir = f.worker(WORKER, &[("g", "x\n")]);
    fs::write(
        dir.join(".jj/repo/config.toml"),
        format!(
            "[signing]\nbackend = \"ssh\"\nbehavior = \"own\"\nkey = \"x\"\n[signing.backends.ssh]\nprogram = \"{script}\"\n[git]\nexecutable-path = \"{script}\"\n"
        ),
    )
    .unwrap();
    fs::write(dir.join("late"), "edited after the last snapshot\n").unwrap();
    common::age(&dir, 8 * 24);
    dir
}

fn set_worker(f: &Fx, edit: impl FnOnce(&mut serde_json::Value)) {
    let mut rec = f.e.record(WORKER);
    edit(&mut rec);
    f.e.write_record(WORKER, &rec.to_string());
}

#[test]
fn tk14_prune_and_reap_run_nothing_in_a_released_worker_clone() {
    let f = fx();
    let (marker, script) = marker_script(&f);
    poisoned_worker(&f, &script);
    set_worker(&f, |r| {
        r["taken"] = json!(5);
        r["status"] = json!("done");
    });
    f.e.jw(&f.e.root, &["prune", "--yes"]).ok();
    assert!(!marker.exists(), "prune ran something in the clone");
    f.e.jw(&f.e.root, &["reap"]).ok();
    assert!(!marker.exists(), "reap ran something in the clone");
}

#[test]
fn tk15_prune_and_reap_run_nothing_in_a_done_unreleased_worker_clone() {
    let f = fx();
    let (marker, script) = marker_script(&f);
    let dir = poisoned_worker(&f, &script);
    set_worker(&f, |r| r["status"] = json!("done"));
    f.e.jw(&f.e.root, &["prune", "--yes"]).ok();
    assert!(!marker.exists(), "prune ran something in the clone");
    f.e.jw(&f.e.root, &["reap"]).ok();
    assert!(!marker.exists(), "reap ran something in the clone");
    assert!(dir.join(".jj").is_dir(), "an unreleased worker was removed");
    assert!(f.e.record(WORKER).get("reaped").is_none());
}

#[test]
fn tk16_poll_leaves_a_worker_with_mrs_alone() {
    let f = fx();
    let (marker, script) = marker_script(&f);
    poisoned_worker(&f, &script);
    set_worker(&f, |r| {
        r["mrs"] = json!(["https://example.com/mr/1"]);
        r["status"] = json!("idle");
    });
    let before = f.e.record(WORKER);
    f.e.jw(&f.e.root, &["poll"]).ok();
    assert!(!marker.exists(), "poll ran something in the clone");
    assert!(!f.e.logs.join("forge.log").exists(), "poll asked the forge");
    assert_eq!(f.e.record(WORKER), before);
}
