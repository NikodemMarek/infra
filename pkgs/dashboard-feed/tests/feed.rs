mod common;

use common::*;
use serde_json::{json, Value};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const UNREACHABLE: &str = "nats://127.0.0.1:1";
const URL_7: &str = "https://gitlab.example.com/g/p/-/merge_requests/7";

fn usage(pct: u64) -> String {
    json!({"updated_at": 1797339217u64, "five_hour": {"used_pct": pct, "resets_at": 1797351600u64}, "seven_day": null, "limited": false, "limited_until": null}).to_string()
}

fn seed(feed: &Feed) {
    feed.set_jw(&jw_lines(&[
        session("s-b", "busy", &[URL_1, URL_MERGED]),
        json!({"name": "a-mate", "kind": "mate", "title": null, "status": "idle", "running": true, "reports_to": null, "mrs": []}),
        session("s-done", "done", &[URL_3]),
        json!({"name": "s-review", "kind": "task", "title": null, "status": "done", "running": false, "reports_to": null, "mrs": [], "url": URL_7, "status_at": 1700000000.5}),
        json!({"name": "s-reaped", "kind": "task", "title": null, "status": "idle", "running": false, "reports_to": null, "mrs": [], "reaped": 1700000000}),
    ]));
    feed.set_forge(
        "list",
        HOST_A,
        &[mr(HOST_A, 1, URL_1, "one"), mr(HOST_A, 2, URL_2, "two")],
    );
    feed.set_forge("list", HOST_B, &[mr(HOST_B, 3, URL_3, "three")]);
    feed.set_forge(
        "requested",
        HOST_A,
        &[requested(HOST_A, 7, URL_7, "review me")],
    );
    feed.set_tm(&[
        json!({"line": 15, "status": "todo", "description": "write tests", "due": null, "extra": "x"}),
        json!({"line": 20, "status": "doing", "description": "ship", "due": "2026-12-20"}),
    ]);
    std::fs::write(feed.usage_file(), usage(60)).unwrap();
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn error_sources(snap: &Value) -> Vec<String> {
    snap["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["source"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn first_snapshot_joins_everything() {
    let mut feed = Feed::new();
    seed(&feed);
    feed.start(UNREACHABLE);
    let snap = feed.first();

    let g = snap["generated_at"]
        .as_u64()
        .expect("generated_at is an integer");
    assert!(g.abs_diff(now()) < 30);

    assert_eq!(sessions_of(&snap), vec!["a-mate", "s-b"]);
    let s_b = &snap["sessions"][1];
    assert_eq!(s_b["status"], "busy");
    assert_eq!(s_b["title"], "title of s-b");
    assert_eq!(s_b["running"], true);
    assert_eq!(s_b["reports_to"], Value::Null);
    let mrs = s_b["mrs"].as_array().unwrap();
    assert_eq!(mrs.len(), 1, "the merged url is dropped");
    assert_eq!(mrs[0], mr(HOST_A, 1, URL_1, "one"));
    assert_eq!(snap["sessions"][0]["mrs"], json!([]));

    let unowned = snap["unowned_mrs"].as_array().unwrap();
    let urls: Vec<&str> = unowned.iter().map(|m| m["url"].as_str().unwrap()).collect();
    assert!(!urls.contains(&URL_1));
    assert!(unowned.contains(&mr(HOST_A, 2, URL_2, "two")));

    let mut expected = requested(HOST_A, 7, URL_7, "review me");
    expected["session"] = json!({"name": "s-review", "status": "done", "running": false});
    assert_eq!(snap["review_requests"], json!([expected]));

    assert_eq!(
        snap["todos"],
        json!([
            {"line": 15, "status": "todo", "text": "write tests", "due": null, "tags": []},
            {"line": 20, "status": "doing", "text": "ship", "due": "2026-12-20", "tags": []}
        ])
    );

    assert_eq!(
        snap["usage"]["five_hour"],
        json!({"used_pct": 60, "resets_at": 1797351600u64})
    );
    assert_eq!(snap["usage"]["limited"], false);
    assert_eq!(snap["usage"]["updated_at"], 1797339217u64);
    assert_eq!(snap["errors"], json!([]));
}

#[test]
fn tm_lists_everything_as_json_without_a_status_filter() {
    let mut feed = Feed::new();
    seed(&feed);
    feed.start(UNREACHABLE);
    feed.first();
    let log = std::fs::read_to_string(feed.dir.join("tm.calls")).unwrap();
    assert!(
        log.lines()
            .any(|l| l.contains("--json") && l.contains("list")),
        "{log}"
    );
    assert!(!log.contains("--status"), "{log}");
}

#[test]
fn done_today_session_and_tagged_todo_are_forwarded() {
    let mut feed = Feed::new();
    seed(&feed);
    let finished = json!({"name": "s-fin", "kind": "task", "title": null, "status": "done", "running": false, "reports_to": null, "mrs": [], "task": "ship it", "merged_mrs": [URL_7], "status_at": now() as f64});
    feed.set_jw(&jw_lines(&[finished]));
    feed.set_tm(&[
        json!({"line": 1, "status": "todo", "description": "tagged", "due": null, "tags": ["a", "b"]}),
        json!({"line": 2, "status": "done", "description": "old", "due": null, "tags": [], "done_on": "1999-01-01"}),
    ]);
    feed.start(UNREACHABLE);
    let snap = feed.first();
    assert_eq!(snap["sessions"], json!([]));
    assert_eq!(snap["done_sessions"][0]["name"], "s-fin");
    assert_eq!(snap["done_sessions"][0]["task"], "ship it");
    assert_eq!(snap["done_sessions"][0]["merged_mrs"], json!([URL_7]));
    assert_eq!(snap["todos"][0]["tags"], json!(["a", "b"]));
    assert_eq!(snap["todos"].as_array().unwrap().len(), 1);
    assert_eq!(snap["done_todos"], json!([]));
}

#[test]
fn forge_is_queried_per_host() {
    let mut feed = Feed::new();
    seed(&feed);
    feed.start(UNREACHABLE);
    feed.first();
    let log = std::fs::read_to_string(feed.dir.join("forge.calls")).unwrap();
    for host in [HOST_A, HOST_B] {
        assert!(
            log.lines()
                .any(|l| l.contains("pr list") && l.contains("--mine") && l.contains(host)),
            "{log}"
        );
        assert!(
            log.lines()
                .any(|l| l.contains("pr requested") && l.contains(host)),
            "{log}"
        );
    }
}

#[test]
fn failing_forge_host_gives_an_error_and_keeps_the_rest() {
    let mut feed = Feed::new();
    seed(&feed);
    feed.fail(&format!("forge-fail-{HOST_B}"));
    feed.start(UNREACHABLE);
    let snap = feed.first();

    let errors = snap["errors"].as_array().unwrap();
    assert!(
        errors
            .iter()
            .any(|e| e["source"].as_str().unwrap().contains(HOST_B)
                && !e["message"].as_str().unwrap().is_empty()),
        "{errors:?}"
    );
    assert!(!error_sources(&snap).iter().any(|s| s.contains(HOST_A)));
    assert_eq!(sessions_of(&snap), vec!["a-mate", "s-b"]);
    assert_eq!(snap["sessions"][1]["mrs"].as_array().unwrap().len(), 1);
    assert!(snap["unowned_mrs"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["url"] == URL_2));
    assert_eq!(snap["todos"].as_array().unwrap().len(), 2);
    assert_eq!(snap["review_requests"].as_array().unwrap().len(), 1);
}

#[test]
fn failing_jw_and_tm_give_errors_and_the_rest_stays() {
    let mut feed = Feed::new();
    seed(&feed);
    feed.fail("jw.fail");
    feed.fail("tm.fail");
    feed.start(UNREACHABLE);
    let snap = feed.first();
    let sources = error_sources(&snap);
    assert!(sources.iter().any(|s| s.contains("jw")), "{sources:?}");
    assert!(sources.iter().any(|s| s.contains("tm")), "{sources:?}");
    assert_eq!(snap["sessions"], json!([]));
    assert_eq!(snap["todos"], json!([]));
    assert!(snap["unowned_mrs"].as_array().unwrap().len() >= 2);
    assert_eq!(snap["usage"]["five_hour"]["used_pct"], 60);
}

#[test]
fn touching_tm_file_posts_a_snapshot_with_new_todos() {
    let mut feed = Feed::new();
    seed(&feed);
    feed.start(UNREACHABLE);
    feed.first();
    feed.set_tm(&[json!({"line": 1, "status": "doing", "description": "new one", "due": null})]);
    feed.touch_tm_file();
    let snap = feed.wait_for(Duration::from_secs(8), |s| {
        s["todos"].as_array().map(|t| t.len()) == Some(1)
    });
    assert_eq!(
        snap["todos"][0],
        json!({"line": 1, "status": "doing", "text": "new one", "due": null, "tags": []})
    );
    assert_eq!(snap["sessions"].as_array().unwrap().len(), 2);
}

#[test]
fn unreachable_nats_still_posts_snapshots() {
    let mut feed = Feed::new();
    seed(&feed);
    feed.start(UNREACHABLE);
    let snap = feed.first();
    assert_eq!(sessions_of(&snap), vec!["a-mate", "s-b"]);
    feed.set_tm(&[]);
    feed.touch_tm_file();
    feed.wait_for(Duration::from_secs(8), |s| s["todos"] == json!([]));
}

fn publish_until(
    nats: &nats::NatsServer,
    feed: &Feed,
    subject: &str,
    done: impl Fn(&Value) -> bool,
) {
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        publish(&nats.url(), subject);
        if let Some(s) = feed.next(Duration::from_millis(1500)) {
            if done(&s) {
                return;
            }
        }
        assert!(Instant::now() < end, "no matching snapshot after {subject}");
    }
}

#[test]
fn nats_session_record_message_refreshes_sessions() {
    let nats = nats::NatsServer::start();
    let mut feed = Feed::new();
    seed(&feed);
    feed.start(&nats.url());
    feed.first();
    feed.set_jw(&jw_lines(&[session("s-new", "idle", &[])]));
    publish_until(&nats, &feed, "$KV.sessions.s-new", |s| {
        sessions_of(s) == vec!["s-new"]
    });
}

#[test]
fn usage_file_mtime_change_posts_a_snapshot_with_new_usage() {
    let mut feed = Feed::new();
    seed(&feed);
    feed.start(UNREACHABLE);
    feed.first();
    std::fs::write(feed.usage_file(), usage(85)).unwrap();
    feed.touch_usage_file();
    let snap = feed.wait_for(Duration::from_secs(8), |s| {
        s["usage"]["five_hour"]["used_pct"] == 85
    });
    assert_eq!(snap["errors"], json!([]));
}

#[test]
fn source_that_succeeded_then_fails_keeps_last_value_and_adds_an_error() {
    let mut feed = Feed::new();
    seed(&feed);
    feed.start(UNREACHABLE);
    let first = feed.first();
    assert_eq!(first["errors"], json!([]));
    feed.fail("tm.fail");
    feed.touch_tm_file();
    let snap = feed.wait_for(Duration::from_secs(8), |s| {
        error_sources(s).iter().any(|e| e.contains("tm"))
    });
    assert_eq!(snap["todos"], first["todos"]);
    assert_eq!(snap["todos"].as_array().unwrap().len(), 2);
    assert_eq!(snap["sessions"], first["sessions"]);
}

#[test]
fn nats_forge_event_refreshes_forge() {
    let nats = nats::NatsServer::start();
    let mut feed = Feed::new();
    seed(&feed);
    feed.start(&nats.url());
    feed.first();
    feed.set_forge("list", HOST_A, &[mr(HOST_A, 1, URL_1, "one")]);
    publish_until(&nats, &feed, "events.forge.merged", |s| {
        !s["unowned_mrs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["url"] == URL_2)
    });
}

#[test]
fn burst_of_triggers_is_debounced() {
    let nats = nats::NatsServer::start();
    let mut feed = Feed::new();
    seed(&feed);
    feed.start(&nats.url());
    feed.first();
    std::thread::sleep(Duration::from_secs(3));
    feed.drain();
    let before = feed.calls("jw");

    feed.set_jw(&jw_lines(&[session("s-burst", "idle", &[])]));
    let start = Instant::now();
    for i in 0..20 {
        publish(&nats.url(), &format!("$KV.sessions.s-{i}"));
    }
    let first = feed.wait_for(Duration::from_secs(5), |s| {
        sessions_of(s) == vec!["s-burst"]
    });
    assert_eq!(sessions_of(&first), vec!["s-burst"]);
    assert!(
        start.elapsed() < Duration::from_millis(3500),
        "took {:?}",
        start.elapsed()
    );
    std::thread::sleep(Duration::from_millis(2500));
    let extra = feed.drain().len();
    assert!(extra <= 1, "{extra} more posts after the first");
    let runs = feed.calls("jw") - before;
    assert!(runs <= 2, "jw ran {runs} times for one burst");
}
