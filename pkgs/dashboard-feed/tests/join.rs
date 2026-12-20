use dashboard_feed::snapshot::{join, Day, Input, ListedSession, Mr, TmItem};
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

fn today() -> Day {
    Day {
        date: "2026-12-20".to_string(),
        start: 1000,
    }
}

fn run(sessions: Vec<Value>, requests: Vec<Value>) -> Value {
    run_all(sessions, requests, vec![], vec![])
}

fn run_all(
    sessions: Vec<Value>,
    requests: Vec<Value>,
    mrs: Vec<Value>,
    todos: Vec<Value>,
) -> Value {
    let input = Input {
        sessions: sessions.into_iter().map(listed).collect(),
        requested: requests
            .into_iter()
            .map(|r| r.as_object().unwrap().clone())
            .collect(),
        mrs: mrs
            .into_iter()
            .map(|m| serde_json::from_value::<Mr>(m).unwrap())
            .collect(),
        todos: todos
            .into_iter()
            .map(|t| serde_json::from_value::<TmItem>(t).unwrap())
            .collect(),
        ..Input::default()
    };
    serde_json::to_value(join(1, &today(), input)).unwrap()
}

fn plain(name: &str, status: &str, status_at: Option<f64>) -> Value {
    let mut v = json!({"name": name, "running": false, "status": status, "mrs": []});
    if let Some(at) = status_at {
        v["status_at"] = json!(at);
    }
    v
}

fn names(snap: &Value, key: &str) -> Vec<String> {
    snap[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap().to_string())
        .collect()
}

fn item(line: u64, status: &str, tags: &[&str], done_on: Option<&str>) -> Value {
    let mut v = json!({"line": line, "status": status, "description": format!("item {line}"), "due": null, "tags": tags});
    if let Some(d) = done_on {
        v["done_on"] = json!(d);
    }
    v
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

#[test]
fn done_session_finished_today_is_in_done_sessions_only() {
    let mut reaped = plain("s-b", "done", Some(1000.0));
    reaped["reaped"] = json!(1700000000);
    let snap = run(
        vec![
            plain("s-c", "done", Some(5000.5)),
            reaped,
            plain("s-a", "done", Some(1500.0)),
        ],
        vec![],
    );
    assert_eq!(names(&snap, "done_sessions"), vec!["s-a", "s-b", "s-c"]);
    assert_eq!(snap["sessions"], json!([]));
}

#[test]
fn done_session_finished_before_today_or_undated_is_nowhere() {
    let snap = run(
        vec![
            plain("s-old", "done", Some(999.0)),
            plain("s-none", "done", None),
        ],
        vec![],
    );
    assert_eq!(snap["done_sessions"], json!([]));
    assert_eq!(snap["sessions"], json!([]));
}

#[test]
fn reaped_session_that_is_not_done_is_nowhere() {
    let mut reaped = plain("s-a", "idle", Some(5000.0));
    reaped["reaped"] = json!(1700000000);
    let snap = run(vec![reaped], vec![]);
    assert_eq!(snap["done_sessions"], json!([]));
    assert_eq!(snap["sessions"], json!([]));
}

#[test]
fn listed_and_done_sessions_pass_task_status_at_and_merged_mrs() {
    let mut listed = plain("s-a", "busy", Some(2000.5));
    listed["task"] = json!("do the thing");
    listed["merged_mrs"] = json!([OTHER]);
    let mut done = plain("s-b", "done", Some(3000.0));
    done["task"] = json!("done thing");
    done["merged_mrs"] = json!([URL, OTHER]);
    let snap = run(vec![listed, done], vec![]);
    let s = &snap["sessions"][0];
    assert_eq!(s["task"], "do the thing");
    assert_eq!(s["status_at"], 2000.5);
    assert_eq!(s["merged_mrs"], json!([OTHER]));
    let d = &snap["done_sessions"][0];
    assert_eq!(d["task"], "done thing");
    assert_eq!(d["status_at"], 3000.0);
    assert_eq!(d["merged_mrs"], json!([URL, OTHER]));
}

#[test]
fn open_mr_of_a_done_today_session_is_owned_by_it() {
    let mut done = plain("s-a", "done", Some(2000.0));
    done["mrs"] = json!([URL]);
    let snap = run_all(
        vec![done],
        vec![],
        vec![json!({"url": URL}), json!({"url": OTHER})],
        vec![],
    );
    assert_eq!(snap["done_sessions"][0]["mrs"], json!([{"url": URL}]));
    assert_eq!(snap["unowned_mrs"], json!([{"url": OTHER}]));
}

#[test]
fn open_todos_keep_tm_order_and_tags() {
    let snap = run_all(
        vec![],
        vec![],
        vec![],
        vec![
            item(9, "todo", &["home", "urgent"], None),
            item(3, "doing", &[], None),
        ],
    );
    assert_eq!(
        snap["todos"],
        json!([
            {"line": 9, "status": "todo", "text": "item 9", "due": null, "tags": ["home", "urgent"]},
            {"line": 3, "status": "doing", "text": "item 3", "due": null, "tags": []}
        ])
    );
    assert_eq!(snap["done_todos"], json!([]));
}

#[test]
fn todos_done_today_go_to_done_todos_and_others_are_dropped() {
    let snap = run_all(
        vec![],
        vec![],
        vec![],
        vec![
            item(1, "done", &["x"], Some("2026-12-20")),
            item(2, "done", &[], Some("2026-12-19")),
            item(3, "done", &[], None),
            item(4, "todo", &[], None),
        ],
    );
    assert_eq!(
        snap["done_todos"],
        json!([{"line": 1, "status": "done", "text": "item 1", "due": null, "tags": ["x"]}])
    );
    let lines: Vec<u64> = snap["todos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["line"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, vec![4]);
}

#[test]
fn reaped_done_today_session_is_not_running() {
    let mut done = plain("s-a", "done", Some(2000.0));
    done["running"] = json!(true);
    done["reaped"] = json!(2500.0);
    let snap = run(vec![done], vec![]);
    assert_eq!(snap["done_sessions"][0]["running"], json!(false));
}

#[test]
fn review_requests_are_unchanged_with_a_done_today_session() {
    let mut done = plain("s-a", "done", Some(2000.0));
    done["url"] = json!(URL);
    let snap = run(vec![done], vec![request(json!(URL))]);
    assert_eq!(
        session_of(&snap),
        &json!({"name": "s-a", "status": "done", "running": false})
    );
}

#[test]
fn serialization_always_has_done_lists_and_tags_and_omits_empty_optionals() {
    let snap = run_all(
        vec![
            plain("s-a", "idle", None),
            plain("s-b", "done", Some(2000.0)),
        ],
        vec![],
        vec![],
        vec![item(1, "todo", &[], None)],
    );
    assert_eq!(snap["todos"][0]["tags"], json!([]));
    assert_eq!(snap["done_todos"], json!([]));
    let s = &snap["sessions"][0];
    assert!(s.get("task").is_none());
    assert!(s.get("status_at").is_none());
    assert!(s.get("merged_mrs").is_none());
    let d = &snap["done_sessions"][0];
    assert!(d.get("task").is_none());
    assert_eq!(d["status_at"], 2000.0);
    let empty = run(vec![], vec![]);
    assert_eq!(empty["done_sessions"], json!([]));
    assert_eq!(empty["done_todos"], json!([]));
}
