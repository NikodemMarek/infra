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
    crate::agent::launch_argv(role, headless, ask, None, None, None).join(" ")
}

fn sandboxed_argv(role: &crate::agent::Role, headless: bool, ask: bool) -> String {
    let sandbox = crate::agent::Sandboxed {
        launcher: "/x/agent-sandbox",
        session: "s-1",
        dir: Path::new("/st/jw/workers/s-1"),
    };
    crate::agent::launch_argv(role, headless, ask, Some(&sandbox), None, None).join(" ")
}

#[test]
fn sandboxed_worker_argv_is_prefixed_by_the_launcher() {
    use crate::agent::Role;
    assert_eq!(
        sandboxed_argv(&Role::Worker("coder"), true, false),
        "/x/agent-sandbox --session s-1 --dir /st/jw/workers/s-1 -- claude-worker -p --output-format stream-json --verbose --disallowedTools AskUserQuestion --agent coder --permission-mode bypassPermissions"
    );
}

#[test]
fn sandboxed_worker_argv_with_ask_permissions() {
    use crate::agent::Role;
    let got = sandboxed_argv(&Role::Worker("coder"), true, true);
    assert!(
        got.starts_with(
            "/x/agent-sandbox --session s-1 --dir /st/jw/workers/s-1 -- claude-worker "
        ),
        "{got}"
    );
    assert!(
        got.ends_with("--agent coder --permission-prompts none"),
        "{got}"
    );
}

const SCOPE_PREFIX: &str = "systemd-run --user --scope --quiet -p Delegate=yes -- ";
const LAUNCHER_PREFIX: &str = "/x/agent-sandbox --session s-1 --dir /st/jw/workers/s-1";

#[test]
fn sandboxed_interactive_coordinator_argv_runs_in_a_delegated_scope() {
    use crate::agent::Role;
    assert_eq!(
        sandboxed_argv(&Role::Coordinator, false, false),
        format!(
            "{SCOPE_PREFIX}{LAUNCHER_PREFIX} --coordinator -- {}",
            argv(&Role::Coordinator, false, false)
        )
    );
}

#[test]
fn sandboxed_headless_coordinator_argv_has_no_scope() {
    use crate::agent::Role;
    for ask in [false, true] {
        let got = sandboxed_argv(&Role::Coordinator, true, ask);
        assert!(
            got.starts_with(&format!(
                "{LAUNCHER_PREFIX} --coordinator -- claude-worker -p "
            )),
            "{got}"
        );
        assert!(!got.contains("systemd-run"), "{got}");
    }
}

#[test]
fn sandboxed_worker_argv_has_no_coordinator_flag_and_no_scope() {
    use crate::agent::Role;
    let got = sandboxed_argv(&Role::Worker("coder"), true, false);
    assert!(!got.contains("--coordinator"), "{got}");
    assert!(got.starts_with(LAUNCHER_PREFIX), "{got}");
}

#[test]
fn unsandboxed_coordinator_argv_has_no_launcher_scope_or_coordinator_flag() {
    use crate::agent::Role;
    for headless in [false, true] {
        let got = argv(&Role::Coordinator, headless, false);
        assert!(got.starts_with("claude-worker "), "{got}");
        assert!(!got.contains("--coordinator"), "{got}");
    }
}

#[test]
fn unsandboxed_worker_argv_still_uses_direnv() {
    use crate::agent::Role;
    assert!(
        argv(&Role::Worker("coder"), true, false).starts_with("direnv exec . claude-worker -p ")
    );
}

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn head_dir(name: &str) -> PathBuf {
    let base = std::fs::canonicalize(std::env::temp_dir()).unwrap();
    let dir = base.join(format!("jw-test-{}-head-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn read_head_file_accepts_a_commit_id_with_newline() {
    let dir = head_dir("ok");
    std::fs::write(dir.join("head"), format!("{COMMIT}\n")).unwrap();
    assert_eq!(read_head_file(&dir), Ok(COMMIT.to_string()));
}

#[test]
fn read_head_file_rejects_a_missing_file() {
    let dir = head_dir("missing");
    assert!(read_head_file(&dir).is_err());
}

#[test]
fn read_head_file_does_not_echo_garbage() {
    let dir = head_dir("garbage");
    std::fs::write(dir.join("head"), "SECRET not hex").unwrap();
    let err = read_head_file(&dir).unwrap_err();
    assert!(!err.contains("SECRET"), "{err}");
}

#[test]
fn read_head_file_rejects_a_symlink_to_a_valid_file() {
    let dir = head_dir("symlink");
    let target = dir.join("target");
    std::fs::write(&target, format!("{COMMIT}\n")).unwrap();
    std::os::unix::fs::symlink(&target, dir.join("head")).unwrap();
    assert!(read_head_file(&dir).is_err());
}

#[test]
fn read_head_file_rejects_an_oversized_file() {
    let dir = head_dir("big");
    std::fs::write(dir.join("head"), "a".repeat(100)).unwrap();
    assert!(read_head_file(&dir).is_err());
}

#[test]
fn read_head_file_rejects_a_directory() {
    let dir = head_dir("dir");
    std::fs::create_dir(dir.join("head")).unwrap();
    assert!(read_head_file(&dir).is_err());
}

#[test]
fn sandbox_dirs_are_under_the_state_home() {
    std::env::remove_var("JW_STATE_DIR");
    std::env::set_var("XDG_STATE_HOME", "/st");
    assert_eq!(sandbox_dirs(), PathBuf::from("/st/jw/workers"));
    assert_eq!(sandbox_dir("s-1"), PathBuf::from("/st/jw/workers/s-1"));
}

#[test]
fn launch_argv_model_is_appended_for_every_role() {
    use crate::agent::Role;
    let model = Some("sonnet");
    assert_eq!(
        crate::agent::launch_argv(&Role::Coordinator, false, false, None, model, None).join(" "),
        "claude-worker --permission-mode dontAsk --setting-sources user --model sonnet"
    );
    assert_eq!(
        crate::agent::launch_argv(&Role::Worker("coder"), true, false, None, model, None).join(" "),
        "direnv exec . claude-worker -p --output-format stream-json --verbose --disallowedTools AskUserQuestion --agent coder --permission-mode bypassPermissions --model sonnet"
    );
}

#[test]
fn launch_argv_without_model_has_no_model_flag() {
    use crate::agent::Role;
    assert!(!argv(&Role::Coordinator, false, false).contains("--model"));
}

#[test]
fn launch_argv_per_role() {
    use crate::agent::Role;
    let prefix = "direnv exec . claude-worker -p --output-format stream-json --verbose --disallowedTools AskUserQuestion";
    assert_eq!(
        argv(&Role::Coordinator, false, true),
        "claude-worker --permission-mode dontAsk --setting-sources user"
    );
    assert_eq!(
        argv(&Role::Coordinator, true, false),
        "claude-worker -p --output-format stream-json --verbose --disallowedTools AskUserQuestion --permission-mode dontAsk --setting-sources user"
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
        "direnv exec . claude-worker --agent tester"
    );
}

fn argv_with_claude_files(role: &crate::agent::Role, headless: bool) -> String {
    crate::agent::launch_argv(role, headless, false, None, None, Some(Path::new("/f"))).join(" ")
}

#[test]
fn launch_argv_gives_coordinators_their_settings_instructions_and_plugin() {
    use crate::agent::Role;
    for headless in [false, true] {
        let got = argv_with_claude_files(&Role::Coordinator, headless);
        assert!(
            got.ends_with("--setting-sources user --settings /f/coordinator.json --append-system-prompt-file /f/coordinator.md --plugin-dir /f/plugin"),
            "{got}"
        );
    }
}

#[test]
fn launch_argv_gives_workers_only_the_session_settings() {
    use crate::agent::Role;
    for headless in [false, true] {
        let got = argv_with_claude_files(&Role::Worker("coder"), headless);
        assert!(
            got.ends_with("--permission-mode bypassPermissions --settings /f/session.json"),
            "{got}"
        );
        assert!(!got.contains("--append-system-prompt-file"), "{got}");
        assert!(!got.contains("--plugin-dir"), "{got}");
    }
}

#[test]
fn role_of_a_record() {
    use crate::agent::Role;
    let worker = Record {
        agent: Some("coder".into()),
        ..Record::default()
    };
    assert!(matches!(Role::of(&worker), Role::Worker("coder")));
    let task = Record {
        kind: Some("task".into()),
        ..Record::default()
    };
    assert!(matches!(Role::of(&task), Role::Coordinator));
    assert!(matches!(Role::of(&Record::default()), Role::Coordinator));
}
