mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{Env, NatsServer};
use serde_json::json;

fn old_dir(e: &Env) -> PathBuf {
    e.state.join("agent-sessions")
}

fn migrated(dir: &Path) -> PathBuf {
    let mut s = dir.as_os_str().to_owned();
    s.push(".migrated");
    PathBuf::from(s)
}

fn put(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn populate(dir: &Path) {
    put(
        dir,
        "s-1.json",
        r#"{"kind":"agent","workspace":"/w/s-1","title":"old","mrs":["u1"],"result_seq":2}"#,
    );
    put(
        dir,
        "results/s-1/2.json",
        r#"{"seq":2,"kind":"result","text":"hello","at":1767225600.0}"#,
    );
    put(dir, "queue/s-1/123-77.txt", "queued text");
}

#[test]
fn imports_records_results_and_queue() {
    let e = Env::new();
    let dir = old_dir(&e);
    populate(&dir);
    let out = e.jw(&e.home, &["session", "import"]);
    out.ok();
    assert!(out.stdout.contains("record s-1"), "{}", out.stdout);
    let r = e.record("s-1");
    assert_eq!(r["kind"], "agent");
    assert_eq!(r["title"], "old");
    assert_eq!(r["result_seq"], 2);
    assert_eq!(e.result("s-1", 2)["text"], "hello");
    assert_eq!(e.result("s-1", 2)["kind"], "result");
    assert_eq!(e.queue("s-1"), vec!["queued text".to_string()]);
    assert!(!dir.exists());
    assert!(migrated(&dir).is_dir());
}

#[test]
fn queue_key_is_zero_padded() {
    let e = Env::new();
    let dir = old_dir(&e);
    put(&dir, "queue/s-1/123-77.txt", "a");
    e.jw(&e.home, &["session", "import"]).ok();
    assert_eq!(
        e.queue_text("s-1", "00000000000000000123-77"),
        Some("a".to_string())
    );
}

#[test]
fn kv_fields_win_and_file_fills_gaps() {
    let e = Env::new();
    e.write_record(
        "s-1",
        r#"{"kind":"mate","workspace":"/kv/ws","mrs":["b"],"result_seq":5}"#,
    );
    let dir = old_dir(&e);
    put(
        &dir,
        "s-1.json",
        &json!({
            "kind": "agent", "workspace": "/old/ws", "title": "t", "mrs": ["a", "b"],
            "result_seq": 3, "headless": true
        })
        .to_string(),
    );
    e.jw(&e.home, &["session", "import"]).ok();
    let r = e.record("s-1");
    assert_eq!(r["kind"], "mate");
    assert_eq!(r["workspace"], "/kv/ws");
    assert_eq!(r["title"], "t");
    assert_eq!(r["mrs"], json!(["b", "a"]));
    assert_eq!(r["result_seq"], 5);
    assert_eq!(r["headless"], true);
}

#[test]
fn result_seq_raised_to_imported_results() {
    let e = Env::new();
    let dir = old_dir(&e);
    put(&dir, "s-1.json", r#"{"kind":"agent","result_seq":1}"#);
    put(
        &dir,
        "results/s-1/4.json",
        r#"{"seq":4,"kind":"result","text":"x","at":1767225600.0}"#,
    );
    e.jw(&e.home, &["session", "import"]).ok();
    assert_eq!(e.record("s-1")["result_seq"], 4);
}

#[test]
fn rerun_from_fresh_copy_is_idempotent() {
    let e = Env::new();
    let dir = old_dir(&e);
    populate(&dir);
    e.jw(&e.home, &["session", "import"]).ok();
    assert!(migrated(&dir).is_dir());

    populate(&dir);
    let out = e.jw(&e.home, &["session", "import"]);
    assert_ne!(out.code, 0, "DIR.migrated exists: must not rename");
    assert!(dir.exists());
    assert_eq!(e.results("s-1").len(), 1);
    assert_eq!(e.queue("s-1").len(), 1);

    fs::remove_dir_all(migrated(&dir)).unwrap();
    e.jw(&e.home, &["session", "import"]).ok();
    assert_eq!(e.results("s-1").len(), 1);
    assert_eq!(e.queue("s-1").len(), 1);
    assert_eq!(e.record("s-1")["mrs"], json!(["u1"]));
    assert!(migrated(&dir).is_dir());
}

#[test]
fn conflicting_result_fails_and_leaves_dir() {
    let e = Env::new();
    e.put_result(
        "s-1",
        2,
        r#"{"seq":2,"kind":"result","text":"other","at":1767225600.0}"#,
    );
    let dir = old_dir(&e);
    populate(&dir);
    let out = e.jw(&e.home, &["session", "import"]);
    assert_ne!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.contains("import incomplete"), "{}", out.stderr);
    assert!(out.stderr.contains("holds"), "{}", out.stderr);
    assert!(!out.stderr.contains("unparsable"), "{}", out.stderr);
    assert_eq!(e.result("s-1", 2)["text"], "other");
    assert!(dir.is_dir());
    assert!(!migrated(&dir).exists());
}

const MARKS: &str = r#"{"status":"busy","status_at":5.0,"waiting_for":"w","cache_expires_at":9,"notified":6.0,"reaped":7.0,"turn_base":1,"title":"t"}"#;

#[test]
fn kv_record_with_workspace_keeps_its_cleared_marks() {
    let e = Env::new();
    e.write_record("s-1", r#"{"kind":"agent","workspace":"/kv/ws"}"#);
    put(&old_dir(&e), "s-1.json", MARKS);
    e.jw(&e.home, &["session", "import"]).ok();
    let r = e.record("s-1");
    assert_eq!(r["title"], "t");
    for k in [
        "status",
        "status_at",
        "waiting_for",
        "cache_expires_at",
        "notified",
        "reaped",
        "turn_base",
    ] {
        assert!(r.get(k).is_none(), "{k} filled: {r}");
    }
}

#[test]
fn kv_record_without_workspace_gets_the_marks() {
    let e = Env::new();
    e.write_record("s-1", r#"{"kind":"agent"}"#);
    put(&old_dir(&e), "s-1.json", MARKS);
    e.jw(&e.home, &["session", "import"]).ok();
    let r = e.record("s-1");
    assert_eq!(r["status"], "busy");
    assert_eq!(r["status_at"], 5.0);
    assert_eq!(r["waiting_for"], "w");
    assert_eq!(r["cache_expires_at"], 9);
    assert_eq!(r["notified"], 6.0);
    assert_eq!(r["reaped"], 7.0);
    assert_eq!(r["turn_base"], 1);
}

#[test]
fn open_turn_blocks_raising_result_seq() {
    let e = Env::new();
    e.write_record("s-1", r#"{"workspace":"/w","turn_base":3,"result_seq":3}"#);
    let dir = old_dir(&e);
    put(&dir, "s-1.json", r#"{"result_seq":5}"#);
    put(
        &dir,
        "results/s-1/5.json",
        r#"{"seq":5,"kind":"result","text":"x","at":1767225600.0}"#,
    );
    let out = e.jw(&e.home, &["session", "import"]);
    assert_ne!(out.code, 0, "{}", out.stdout);
    assert!(dir.is_dir());
    assert!(!migrated(&dir).exists());
    assert_eq!(e.record("s-1")["result_seq"], 3);
}

#[test]
fn already_acked_result_is_skipped() {
    let e = Env::new();
    e.write_record("s-1", r#"{"kind":"agent","result_seq":3}"#);
    let dir = old_dir(&e);
    put(
        &dir,
        "results/s-1/2.json",
        r#"{"seq":2,"kind":"result","text":"x","at":1767225600.0}"#,
    );
    e.jw(&e.home, &["session", "import"]).ok();
    assert!(!e.has_result("s-1", 2));
    assert_eq!(e.record("s-1")["result_seq"], 3);
    assert!(migrated(&dir).is_dir());
}

#[test]
fn tmp_leftovers_and_empty_queue_files_are_ignored() {
    let e = Env::new();
    let dir = old_dir(&e);
    put(&dir, "results/s-1/.2.tmp", "garbage");
    put(&dir, "queue/s-1/5-1.txt", "");
    put(&dir, "queue/s-1/.6-1.tmp", "x");
    e.jw(&e.home, &["session", "import"]).ok();
    assert!(e.results("s-1").is_empty());
    assert!(e.queue("s-1").is_empty());
    assert!(migrated(&dir).is_dir());
}

#[test]
fn unparsable_record_file_fails_and_leaves_dir() {
    let e = Env::new();
    let dir = old_dir(&e);
    put(&dir, "s-1.json", "not json");
    let out = e.jw(&e.home, &["session", "import"]);
    assert_ne!(out.code, 0, "{}", out.stdout);
    assert!(out.stderr.contains("s-1.json"), "{}", out.stderr);
    assert!(dir.is_dir());
    assert!(!migrated(&dir).exists());
}

#[test]
fn missing_dir_is_an_error() {
    let e = Env::new();
    let out = e.jw(&e.home, &["session", "import"]);
    assert_ne!(out.code, 0);
    assert!(out.stderr.contains("nothing to import"), "{}", out.stderr);
}

#[test]
fn explicit_dir_argument() {
    let e = Env::new();
    let dir = e.dir.join("elsewhere");
    populate(&dir);
    e.jw(&e.home, &["session", "import", dir.to_str().unwrap()])
        .ok();
    assert!(e.has_record("s-1"));
    assert!(!dir.exists());
    assert!(migrated(&dir).is_dir());
}

#[test]
fn jetstream_off_gives_clear_error() {
    let e = Env::new();
    let server = NatsServer::start_without_jetstream();
    let url = server.url();
    let out = e.jw_env(&e.home, &[("NATS_URL", &url)], &["session", "list"]);
    assert_ne!(out.code, 0);
    assert!(out.stderr.contains("JetStream"), "{}", out.stderr);
    assert!(
        !out.stderr.contains("usable sessions bucket"),
        "{}",
        out.stderr
    );
}
