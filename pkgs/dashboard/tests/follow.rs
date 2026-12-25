mod common;

use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use common::{fake_bin, Env};
use serde_json::Value;

const WAIT: Duration = Duration::from_secs(20);

struct Follower(Child);

impl Drop for Follower {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_for<T>(timeout: Duration, probe: impl Fn() -> Option<T>) -> Option<T> {
    let start = Instant::now();
    std::iter::from_fn(|| {
        std::thread::sleep(Duration::from_millis(50));
        Some(probe())
    })
    .take_while(|_| start.elapsed() < timeout)
    .flatten()
    .next()
}

fn follow_state(e: &Env) -> PathBuf {
    let dir = e.dir.join("follow-state");
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn cursor_file(e: &Env) -> PathBuf {
    follow_state(e).join("dashboard-follow").join("cursor")
}

fn start_follower(e: &Env) -> Follower {
    Follower(
        Command::new(env!("CARGO_BIN_EXE_dashboard"))
            .arg("follow")
            .current_dir(&e.work)
            .env_clear()
            .env("PATH", fake_bin())
            .env("HOME", e.dir.join("home"))
            .env("XDG_STATE_HOME", follow_state(e))
            .env("FAKE_LOG_DIR", &e.logs)
            .env("DASHBOARD_SERVER_URL", e.origin())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    )
}

fn stored_cursor(e: &Env, at_least: u64) -> Option<u64> {
    let file = cursor_file(e);
    wait_for(WAIT, || {
        fs::read_to_string(&file)
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|c| *c >= at_least)
    })
}

fn publish_plan(e: &Env) -> String {
    e.write_plan("plan.html", "<html>x</html>");
    assert_eq!(e.publish("plan.html", "My plan").code, 0);
    e.ids()[0].clone()
}

fn attempts(e: &Env) -> usize {
    e.log("event-pub.log")
        .lines()
        .filter(|line| *line == "type=review.requested")
        .count()
}

#[test]
fn follow_publishes_the_queued_event_and_stores_the_cursor() {
    let e = Env::new();
    let _follower = start_follower(&e);
    assert_eq!(stored_cursor(&e, 0), Some(0));

    let id = publish_plan(&e);
    assert_eq!(stored_cursor(&e, 1), Some(1));

    let log = e.log("event-pub.log");
    let mut lines = log.lines();
    assert_eq!(lines.next(), Some("type=review.requested"));
    let payload: Value =
        serde_json::from_str(lines.next().unwrap().strip_prefix("stdin=").unwrap()).unwrap();
    assert_eq!(payload["review"], id);
    assert_eq!(payload["revision"], 1);
    assert_eq!(payload["session"], "sess-1");
    assert_eq!(lines.next(), None);
}

#[test]
fn follow_resumes_from_the_stored_cursor_and_delivers_what_queued_meanwhile() {
    let e = Env::new();
    let first = start_follower(&e);
    assert_eq!(stored_cursor(&e, 0), Some(0));
    drop(first);

    publish_plan(&e);
    assert_eq!(attempts(&e), 0);

    let _second = start_follower(&e);
    assert_eq!(stored_cursor(&e, 1), Some(1));
    assert_eq!(attempts(&e), 1);
}

#[test]
fn follow_retries_an_event_after_an_event_pub_failure() {
    let e = Env::new();
    let _follower = start_follower(&e);
    assert_eq!(stored_cursor(&e, 0), Some(0));

    e.set_flag("event-pub.fail", "");
    publish_plan(&e);
    assert!(wait_for(WAIT, || (attempts(&e) >= 2).then_some(())).is_some());
    assert_eq!(fs::read_to_string(cursor_file(&e)).unwrap().trim(), "0");

    e.clear_flag("event-pub.fail");
    assert_eq!(stored_cursor(&e, 1), Some(1));
    assert!(attempts(&e) >= 3);
}
