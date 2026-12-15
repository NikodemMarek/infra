use super::*;

use crate::kv::{Bucket, Kv};
use std::time::{Duration, Instant};

#[path = "../common/nats.rs"]
#[allow(clippy::duplicate_mod)]
mod nats;

#[test]
fn finish_retrying_waits_for_nats_and_writes_once_it_is_back() {
    let mut server = nats::NatsServer::start();
    let url = server.url();
    server.stop();
    let start = Instant::now();
    let restarter = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        server.restart();
        server
    });
    let got = finish_retrying(&url, "w", ResultKind::Result, "done", |_| true);
    assert_eq!(got, Ok(Some(1)));
    assert!(start.elapsed() >= Duration::from_secs(3));
    let server = restarter.join().unwrap();
    let kv = Kv::connect(&server.url()).unwrap();
    let entry = kv.get(Bucket::Results, "w.1").unwrap().unwrap();
    let body: serde_json::Value = serde_json::from_slice(&entry.value).unwrap();
    assert_eq!(body["text"], "done");
    assert_eq!(body["kind"], "result");
    let keys: Vec<String> = kv
        .keys(Bucket::Results)
        .unwrap()
        .into_iter()
        .filter(|k| k.starts_with("w."))
        .collect();
    assert_eq!(keys, vec!["w.1".to_string()]);
}

#[test]
fn finish_makes_a_single_attempt_and_fails_fast_when_nats_is_down() {
    let mut server = nats::NatsServer::start();
    let records = Records::connect(&server.url()).unwrap();
    server.stop();
    let start = Instant::now();
    let got = finish(&records, "w", ResultKind::Result, "done", |_| true);
    assert!(got.is_err(), "{got:?}");
    assert!(start.elapsed() < Duration::from_secs(20), "no retry");
}

fn rate_limit_line(status: &str, five: Option<(f64, &str)>, seven: Option<(f64, &str)>) -> String {
    let mut windows = serde_json::Map::new();
    for (name, w) in [("five_hour", five), ("seven_day", seven)] {
        if let Some((util, st)) = w {
            windows.insert(
                name.to_string(),
                serde_json::json!({"utilization": util, "resetsAt": 1797018000, "status": st}),
            );
        }
    }
    serde_json::json!({
        "type": "rate_limit_event",
        "rate_limit_info": {"status": status, "unifiedWindows": windows},
    })
    .to_string()
}

#[test]
fn usage_event_reads_both_windows_from_a_real_line() {
    let line = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","resetsAt":1797018000,"rateLimitType":"five_hour","overageStatus":"rejected","isUsingOverage":false,"unifiedWindows":{"five_hour":{"utilization":0.03,"resetsAt":1797018000,"status":"allowed"},"seven_day":{"utilization":0.25,"resetsAt":1797195600,"status":"allowed"}}}}"#;
    let event = usage_event(line).unwrap();
    assert_eq!(event["type"], "usage.updated");
    assert_eq!(event["source"], "worker");
    assert_eq!(event["limited"], false);
    assert_eq!(event["five_hour"]["used_pct"], 3);
    assert_eq!(event["five_hour"]["resets_at"], 1797018000);
    assert_eq!(event["seven_day"]["used_pct"], 25);
    assert_eq!(event["seven_day"]["resets_at"], 1797195600);
}

#[test]
fn usage_event_is_limited_when_a_window_is_rejected() {
    let line = rate_limit_line("allowed", Some((0.5, "allowed")), Some((1.0, "rejected")));
    let event = usage_event(&line).unwrap();
    assert_eq!(event["limited"], true);
    assert_eq!(event["seven_day"]["used_pct"], 100);
}

#[test]
fn usage_event_is_limited_when_the_top_level_status_is_rejected() {
    let line = rate_limit_line("rejected", Some((0.5, "allowed")), Some((0.1, "allowed")));
    assert_eq!(usage_event(&line).unwrap()["limited"], true);
}

#[test]
fn usage_event_omits_a_missing_window() {
    let line = rate_limit_line("allowed", Some((0.07, "allowed")), None);
    let event = usage_event(&line).unwrap();
    assert_eq!(event["five_hour"]["used_pct"], 7);
    assert!(event.get("seven_day").is_none());
}

#[test]
fn usage_event_ignores_other_line_types() {
    assert_eq!(
        usage_event(r#"{"type":"result","subtype":"success","result":"done"}"#),
        None
    );
}

#[test]
fn usage_event_ignores_unparseable_input() {
    assert_eq!(usage_event("not json {"), None);
}

fn argv(role: &crate::agent::Role, headless: bool, ask: bool) -> String {
    crate::agent::launch_argv(role, headless, ask).join(" ")
}

#[test]
fn launch_argv_per_role() {
    use crate::agent::Role;
    let prefix = "direnv exec . claude -p --output-format stream-json --verbose --disallowedTools AskUserQuestion";
    assert_eq!(argv(&Role::Mate, false, false), "claude-mate");
    assert_eq!(
        argv(&Role::Coordinator, false, true),
        "claude --permission-mode dontAsk --setting-sources user"
    );
    assert_eq!(
        argv(&Role::Coordinator, true, false),
        "claude -p --output-format stream-json --verbose --disallowedTools AskUserQuestion --permission-mode dontAsk --setting-sources user"
    );
    assert_eq!(
        argv(&Role::Worker("coder"), true, false),
        format!("{prefix} --agent coder --permission-mode bypassPermissions")
    );
    assert_eq!(
        argv(&Role::Worker("tester"), true, true),
        format!("{prefix} --agent tester --permission-prompts none")
    );
    assert_eq!(
        argv(&Role::Worker("tester"), false, true),
        "direnv exec . claude --agent tester"
    );
}

#[test]
fn role_of_a_record() {
    use crate::agent::Role;
    let worker = Record {
        agent: Some("coder".into()),
        ..Record::default()
    };
    assert!(matches!(Role::of(&worker), Role::Worker("coder")));
    let mate = Record {
        kind: Some("mate".into()),
        ..Record::default()
    };
    assert!(matches!(Role::of(&mate), Role::Mate));
    let task = Record {
        kind: Some("task".into()),
        ..Record::default()
    };
    assert!(matches!(Role::of(&task), Role::Coordinator));
    assert!(matches!(Role::of(&Record::default()), Role::Coordinator));
}
