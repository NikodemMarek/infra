use dashboard_feed::snapshot::{join, Input, ListedSession};
use serde_json::{json, Value};

const URL: &str = "https://gitlab.example.com/g/p/-/merge_requests/7";
const OTHER: &str = "https://gitlab.example.com/g/p/-/merge_requests/8";

fn listed(value: Value) -> ListedSession {
    serde_json::from_value(value).unwrap()
}

fn on(name: &str, url: &str, status: Option<&str>, status_at: Option<f64>) -> Value {
    let mut v = json!({"name": name, "running": true, "url": url, "mrs": []});
    if let Some(status) = status {
        v["status"] = json!(status);
    }
    if let Some(at) = status_at {
        v["status_at"] = json!(at);
    }
    v
}

fn request(url: Value) -> Value {
    json!({"forge": "gitlab", "host": "gitlab.example.com", "number": 7,
           "title": "review me", "author": "alice", "draft": false, "url": url})
}

fn run(sessions: Vec<Value>, requests: Vec<Value>) -> Value {
    let input = Input {
        sessions: sessions.into_iter().map(listed).collect(),
        requested: requests
            .into_iter()
            .map(|r| r.as_object().unwrap().clone())
            .collect(),
        ..Input::default()
    };
    serde_json::to_value(join(1, input)).unwrap()
}

fn session_of(snap: &Value) -> &Value {
    &snap["review_requests"][0]["session"]
}

#[test]
fn matching_session_is_attached_and_request_keys_are_unchanged() {
    let snap = run(
        vec![on("s-a", URL, Some("idle"), None)],
        vec![request(json!(URL))],
    );
    assert_eq!(
        session_of(&snap),
        &json!({"name": "s-a", "status": "idle", "running": true})
    );
    let mut stripped = snap["review_requests"][0].clone();
    stripped.as_object_mut().unwrap().remove("session");
    assert_eq!(stripped, request(json!(URL)));
}

#[test]
fn no_session_with_the_url_gives_no_session_key() {
    let snap = run(
        vec![on("s-a", OTHER, Some("idle"), None)],
        vec![request(json!(URL))],
    );
    assert!(snap["review_requests"][0].get("session").is_none());
    assert_eq!(snap["review_requests"][0], request(json!(URL)));
}

#[test]
fn request_without_a_string_url_gets_no_session_and_passes_through() {
    let mut without = request(json!(URL));
    without.as_object_mut().unwrap().remove("url");
    let snap = run(
        vec![on("s-a", URL, Some("idle"), None)],
        vec![without.clone(), request(json!(null)), request(json!(7))],
    );
    assert_eq!(snap["review_requests"][0], without);
    assert_eq!(snap["review_requests"][1], request(json!(null)));
    assert_eq!(snap["review_requests"][2], request(json!(7)));
}

#[test]
fn url_must_match_exactly() {
    let longer = format!("{URL}/");
    let snap = run(
        vec![on("s-a", &longer, Some("idle"), None)],
        vec![request(json!(URL))],
    );
    assert!(snap["review_requests"][0].get("session").is_none());
}

#[test]
fn done_session_is_matched_but_not_listed() {
    let mut done = on("s-a", URL, Some("done"), None);
    done["running"] = json!(false);
    let snap = run(vec![done], vec![request(json!(URL))]);
    assert_eq!(
        session_of(&snap),
        &json!({"name": "s-a", "status": "done", "running": false})
    );
    assert_eq!(snap["sessions"], json!([]));
}

#[test]
fn reaped_session_is_matched_as_not_running_but_not_listed() {
    let mut reaped = on("s-a", URL, Some("idle"), None);
    reaped["reaped"] = json!(1700000000);
    let snap = run(vec![reaped], vec![request(json!(URL))]);
    assert_eq!(
        session_of(&snap),
        &json!({"name": "s-a", "status": "idle", "running": false})
    );
    assert_eq!(snap["sessions"], json!([]));
}

#[test]
fn newest_status_at_wins() {
    let snap = run(
        vec![
            on("s-a", URL, Some("done"), Some(100.0)),
            on("s-b", URL, Some("busy"), Some(200.0)),
        ],
        vec![request(json!(URL))],
    );
    assert_eq!(session_of(&snap)["name"], "s-b");
    let snap = run(
        vec![
            on("s-b", URL, Some("busy"), Some(200.0)),
            on("s-a", URL, Some("done"), Some(300.0)),
        ],
        vec![request(json!(URL))],
    );
    assert_eq!(session_of(&snap)["name"], "s-a");
}

#[test]
fn missing_status_at_counts_as_newest() {
    let snap = run(
        vec![
            on("s-a", URL, Some("idle"), Some(300.0)),
            on("s-b", URL, Some("idle"), None),
        ],
        vec![request(json!(URL))],
    );
    assert_eq!(session_of(&snap)["name"], "s-b");
    let snap = run(
        vec![
            on("s-b", URL, Some("idle"), None),
            on("s-a", URL, Some("idle"), Some(300.0)),
        ],
        vec![request(json!(URL))],
    );
    assert_eq!(session_of(&snap)["name"], "s-b");
}

#[test]
fn both_missing_status_at_picks_the_greatest_name() {
    for sessions in [
        vec![
            on("s-a", URL, Some("idle"), None),
            on("s-b", URL, Some("idle"), None),
        ],
        vec![
            on("s-b", URL, Some("idle"), None),
            on("s-a", URL, Some("idle"), None),
        ],
    ] {
        let snap = run(sessions, vec![request(json!(URL))]);
        assert_eq!(session_of(&snap)["name"], "s-b");
    }
}

#[test]
fn equal_status_at_picks_the_greatest_name() {
    let snap = run(
        vec![
            on("s-b", URL, Some("idle"), Some(100.0)),
            on("s-a", URL, Some("idle"), Some(100.0)),
        ],
        vec![request(json!(URL))],
    );
    assert_eq!(session_of(&snap)["name"], "s-b");
}

#[test]
fn session_without_status_omits_the_status_key() {
    let snap = run(vec![on("s-a", URL, None, None)], vec![request(json!(URL))]);
    assert_eq!(session_of(&snap), &json!({"name": "s-a", "running": true}));
}

#[test]
fn session_matching_no_request_changes_nothing_else() {
    let with = run(vec![on("s-a", URL, Some("idle"), None)], vec![]);
    let mut plain = on("s-a", URL, Some("idle"), None);
    plain.as_object_mut().unwrap().remove("url");
    let without = run(vec![plain], vec![]);
    assert_eq!(with["sessions"], without["sessions"]);
    assert_eq!(with["unowned_mrs"], without["unowned_mrs"]);
    assert_eq!(with["review_requests"], json!([]));
}
