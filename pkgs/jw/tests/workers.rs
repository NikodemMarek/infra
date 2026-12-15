mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{Env, Out};
use serde_json::{json, Value};

fn commit_of(e: &Env, dir: &Path, rev: &str) -> String {
    e.jj(dir, &["log", "--no-graph", "-r", rev, "-T", "commit_id"])
}

fn parent_clone(e: &Env) -> PathBuf {
    e.repo();
    let p = e.session("s-0101-000001");
    fs::write(p.join("feature"), "feature\n").unwrap();
    e.jj(&p, &["commit", "-m", "feature"]);
    e.write_record(
        "s-0101-000001",
        &json!({"kind": "task", "workspace": p.to_str().unwrap()}).to_string(),
    );
    p
}

const P: &str = "s-0101-000001";

fn agent(e: &Env, cwd: &Path, session: Option<&str>, args: &[&str]) -> Out {
    let envs: Vec<(&str, &str)> = session.map(|s| ("AGENT_SESSION", s)).into_iter().collect();
    e.jw_env(cwd, &envs, args)
}

fn children(e: &Env) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(&e.sessions)
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .filter(|n| n != P)
        .collect();
    names.sort();
    names
}

#[test]
fn wk1_agent_starts_a_worker_reporting_to_the_calling_session() {
    let e = Env::new();
    let p = parent_clone(&e);
    let out = agent(
        &e,
        &p,
        Some(P),
        &["agent", "--agent", "coder", "-r", "@-", "--", "do it"],
    );
    out.ok();
    let names = children(&e);
    assert_eq!(names.len(), 1, "{names:?}");
    let r = e.record(&names[0]);
    assert_eq!(r["agent"], "coder");
    assert_eq!(r["headless"], true);
    assert_eq!(r["reports_to"], P);
    assert_eq!(r["start"], commit_of(&e, &p, "@-").as_str());
    let ws = e.sessions.join(&names[0]);
    assert!(ws.join(".jj").is_dir());
    assert!(ws.join("feature").exists(), "the clone is copied from P");
    assert_eq!(e.queue(&names[0]), ["do it"]);
    assert!(e
        .log("systemd-run.log")
        .contains(&format!("jw-worker-{}", names[0])));
}

#[test]
fn wk2_an_explicit_reports_to_wins() {
    let e = Env::new();
    let p = parent_clone(&e);
    e.write_record("Q", r#"{"kind":"mate"}"#);
    agent(
        &e,
        &p,
        Some(P),
        &[
            "agent",
            "--agent",
            "tester",
            "--reports-to",
            "Q",
            "-r",
            "@-",
            "--",
            "x",
        ],
    )
    .ok();
    let names = children(&e);
    assert_eq!(names.len(), 1, "{names:?}");
    let r = e.record(&names[0]);
    assert_eq!(r["reports_to"], "Q");
    assert_eq!(r["agent"], "tester");
}

#[test]
fn wk3_agent_refusals_start_nothing() {
    let e = Env::new();
    let p = parent_clone(&e);
    let cases: Vec<(&Path, Option<&str>, Vec<&str>, &str)> = vec![
        (
            &p,
            None,
            vec!["agent", "--agent", "coder", "-r", "@-", "--", "x"],
            "--agent: needs --reports-to or a jw session",
        ),
        (
            &p,
            Some(P),
            vec!["agent", "--agent", "coder", "--", "x"],
            "--agent: run it in a clone of the repo with -r <change>",
        ),
        (
            &e.root,
            Some(P),
            vec!["agent", "--agent", "coder", "-r", "@-", "--", "x"],
            "--agent: run it in a clone of the repo with -r <change>",
        ),
        (
            &p,
            Some(P),
            vec![
                "agent",
                "--interactive",
                "--agent",
                "coder",
                "-r",
                "@-",
                "--",
                "x",
            ],
            "--agent: workers are headless",
        ),
        (
            &p,
            Some(P),
            vec!["agent", "--agent", "a b", "-r", "@-", "--", "x"],
            "invalid agent name: 'a b'",
        ),
        (
            &p,
            Some(P),
            vec!["agent", "repo", "--agent", "coder", "-r", "@-", "--", "x"],
            "options go before the repo",
        ),
    ];
    for (cwd, session, args, want) in cases {
        agent(&e, cwd, session, &args).fail(want);
    }
    assert!(children(&e).is_empty(), "{:?}", children(&e));
    assert!(!e.logs.join("systemd-run.log").exists());
}

fn worker(e: &Env, extra: Value) -> PathBuf {
    e.repo();
    let ws = e.session("C");
    let mut rec = json!({
        "kind": "task",
        "headless": true,
        "agent": "coder",
        "workspace": ws.to_str().unwrap(),
        "reports_to": "M",
        "status": "idle",
        "title": "t"
    });
    for (k, v) in extra.as_object().unwrap() {
        rec[k] = v.clone();
    }
    e.write_record("C", &rec.to_string());
    e.write_record("M", r#"{"kind":"mate"}"#);
    e.put_queue("C", &format!("{:020}-1", 1), "go");
    ws
}

fn turn(e: &Env) -> Out {
    let jw = env!("CARGO_BIN_EXE_jw");
    let o = e
        .command("timeout", &e.root)
        .args(["60", jw, "worker", "turn", "C"])
        .env("JW_BIN", jw)
        .output()
        .unwrap();
    Out {
        code: o.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    }
}

fn result_out(e: &Env) {
    let ev = json!({"type":"result","subtype":"success","is_error":false,"result":"done",
        "total_cost_usd":0.1,"duration_ms":1,"num_turns":1,"permission_denials":[]});
    fs::write(e.logs.join("claude.out"), format!("{ev}\n")).unwrap();
}

#[test]
fn wk4_worker_turn_records_the_head_including_the_turns_edits() {
    let e = Env::new();
    let ws = worker(&e, json!({}));
    result_out(&e);
    fs::write(e.logs.join("claude.cmd"), "echo made > made").unwrap();
    turn(&e).ok();
    let head = e.record("C")["head"].as_str().unwrap().to_string();
    assert_eq!(head, commit_of(&e, &ws, "@"));
    let shown = e.jj(&ws, &["file", "show", "-r", &head, "made"]);
    assert_eq!(shown, "made\n");
}

#[test]
fn wk5_a_died_turn_records_the_head_too() {
    let e = Env::new();
    let ws = worker(&e, json!({}));
    fs::write(e.logs.join("claude.out"), "not json\n").unwrap();
    fs::write(e.logs.join("claude.exit"), "3\n").unwrap();
    turn(&e);
    assert_eq!(e.result("C", 1)["kind"], "died");
    assert_eq!(e.record("C")["head"], commit_of(&e, &ws, "@").as_str());
}

#[test]
fn wk6_a_coordinator_never_gets_a_head() {
    let e = Env::new();
    worker(&e, json!({"agent": null}));
    result_out(&e);
    turn(&e).ok();
    assert_eq!(e.result("C", 1)["text"], "done");
    assert!(e.record("C").get("head").is_none_or(Value::is_null));
}

#[test]
fn wk7_an_unreadable_head_is_reported_in_the_result() {
    let e = Env::new();
    worker(&e, json!({"head": "stale"}));
    result_out(&e);
    fs::write(e.logs.join("claude.cmd"), "rm -rf .jj").unwrap();
    turn(&e).ok();
    let text = e.result("C", 1)["text"].as_str().unwrap().to_string();
    assert!(
        text.starts_with("done") && text.contains("\n\njw: could not read the head: "),
        "{text}"
    );
    assert!(e.record("C").get("head").is_none_or(Value::is_null));
}

fn released_worker(e: &Env, name: &str, extra: Value) -> PathBuf {
    let ws = e.session(name);
    let mut rec = json!({
        "kind": "task",
        "headless": true,
        "agent": "coder",
        "workspace": ws.to_str().unwrap(),
        "reports_to": "S",
        "status": "idle",
    });
    for (k, v) in extra.as_object().unwrap() {
        rec[k] = v.clone();
    }
    e.write_record(name, &rec.to_string());
    ws
}

fn reap(e: &Env, args: &[&str]) -> String {
    let out = e.jw(&e.root, args);
    out.ok();
    format!("{}{}", out.stdout, out.stderr)
}

#[test]
fn rp1_reap_removes_a_released_worker_clone_whole() {
    let e = Env::new();
    e.repo();
    e.write_record("S", r#"{"kind":"task","status":"idle"}"#);
    let taken = released_worker(&e, "s-0101-000002", json!({"taken": 5}));
    fs::write(taken.join("unpushed"), "x\n").unwrap();
    e.jj(&taken, &["commit", "-m", "local work"]);
    fs::write(taken.join("untracked"), "x\n").unwrap();
    let orphaned = released_worker(&e, "s-0101-000003", json!({"reports_to": "gone"}));
    fs::write(orphaned.join("untracked"), "x\n").unwrap();

    let out = reap(&e, &["reap"]);
    assert!(!taken.exists(), "{out}");
    assert!(!orphaned.exists(), "{out}");
    assert!(e.record("s-0101-000002").get("reaped").is_some());
    assert!(e.record("s-0101-000003").get("reaped").is_some());
}

#[test]
fn rp2_reap_skips_an_unreleased_worker_quietly() {
    let e = Env::new();
    e.repo();
    e.write_record("S", r#"{"kind":"task","status":"idle"}"#);
    let ws = released_worker(&e, "s-0101-000004", json!({}));
    let out = reap(&e, &["reap"]);
    assert!(ws.join(".jj").is_dir());
    assert!(!out.contains("s-0101-000004"), "{out}");
    assert!(e.record("s-0101-000004").get("reaped").is_none());
}

#[test]
fn rp3_reap_removes_the_worker_of_a_done_supervisor() {
    let e = Env::new();
    e.repo();
    e.write_record("S", r#"{"kind":"task","status":"done"}"#);
    let ws = released_worker(&e, "s-0101-000005", json!({}));
    reap(&e, &["reap"]);
    assert!(!ws.exists());
}

#[test]
fn rp4_dry_run_only_says_would_remove() {
    let e = Env::new();
    e.repo();
    e.write_record("S", r#"{"kind":"task","status":"idle"}"#);
    let ws = released_worker(&e, "s-0101-000006", json!({"taken": 5}));
    let out = reap(&e, &["reap", "--dry-run"]);
    assert!(out.contains("would remove"), "{out}");
    assert!(ws.join(".jj").is_dir());
    assert!(e.record("s-0101-000006").get("reaped").is_none());
}

#[test]
fn rp5_a_process_in_the_clone_keeps_a_released_worker() {
    let e = Env::new();
    e.repo();
    e.write_record("S", r#"{"kind":"task","status":"idle"}"#);
    let ws = released_worker(&e, "s-0101-000007", json!({"taken": 5}));
    let mut sleeper = e.command("sleep", &ws).arg("60").spawn().unwrap();
    let out = reap(&e, &["reap"]);
    let _ = sleeper.kill();
    let _ = sleeper.wait();
    assert!(ws.join(".jj").is_dir(), "{out}");
    assert!(out.contains("in use"), "{out}");
}
