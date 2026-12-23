mod common;

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use common::{now, outbox, Env};
use serde_json::{json, Value};

const SESSION: &str = "sess-1";
const ASK_IN: &str = r#"{"questions": [{"question": "Merge now?", "options": ["yes", "no"]}]}"#;
const FORM: &str = "application/x-www-form-urlencoded";

struct Resp {
    status: u16,
    content_type: String,
    body: String,
}

impl Resp {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("{e}: {}", self.body))
    }
}

fn request(
    addr: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    content_type: &str,
    body: &str,
) -> Resp {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let host = if headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        String::new()
    } else {
        format!("Host: {addr}\r\n")
    };
    let extra: String = headers
        .iter()
        .map(|(k, v)| format!("{k}: {v}\r\n"))
        .collect();
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nConnection: close\r\n{host}{extra}Content-Type: {content_type}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).unwrap();
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let content_type = head
        .lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| v.trim().to_string())
        .unwrap_or_default();
    Resp {
        status,
        content_type,
        body: body.to_string(),
    }
}

fn get(addr: &str, path: &str) -> Resp {
    request(addr, "GET", path, &[], "application/json", "")
}

fn seqs(v: &Value) -> Vec<u64> {
    v["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|ev| ev["seq"].as_u64().unwrap())
        .collect()
}

fn types(v: &Value) -> Vec<String> {
    v["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|ev| ev["type"].as_str().unwrap().to_string())
        .collect()
}

fn tell(e: &Env, text: &str) -> Resp {
    request(
        &e.addr,
        "POST",
        "/action",
        &[("Origin", &e.origin())],
        FORM,
        &format!("kind=tell&text={text}"),
    )
}

fn tell_many(e: &Env, n: usize) {
    (0..n).for_each(|i| assert_eq!(tell(e, &format!("task{i}")).status, 200));
}

fn publish_one(e: &Env) -> (String, String) {
    e.write_plan("plan.html", "<html>x</html>");
    assert_eq!(e.publish("plan.html", "My plan").code, 0);
    let id = e.ids()[0].clone();
    let token = e.meta(&id)["token"].as_str().unwrap().to_string();
    (id, token)
}

#[test]
fn empty_outbox_has_no_events_and_last_zero() {
    let e = Env::new();
    let r = get(&e.addr, "/api/outbox");
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.content_type.starts_with("application/json"));
    assert_eq!(r.json(), json!({"events": [], "last": 0}));
}

#[test]
fn empty_outbox_with_after_has_no_events_and_last_zero() {
    let e = Env::new();
    assert_eq!(outbox(&e, "?after=0"), json!({"events": [], "last": 0}));
    assert_eq!(outbox(&e, "?after=7"), json!({"events": [], "last": 0}));
}

#[test]
fn events_are_ascending_with_seq_type_and_payload() {
    let e = Env::new();
    tell_many(&e, 3);
    let v = outbox(&e, "");
    assert_eq!(v["last"], 3);
    assert_eq!(v["events"], json!([]));
    let v = outbox(&e, "?after=0");
    assert_eq!(v["last"], 3);
    assert_eq!(seqs(&v), vec![1, 2, 3]);
    assert_eq!(types(&v), vec!["mate.task"; 3]);
    assert_eq!(
        v["events"][1],
        json!({"seq": 2, "type": "mate.task", "payload": {"prompt": "task1", "images": []}})
    );
}

#[test]
fn without_after_events_are_empty_but_last_is_given() {
    let e = Env::new();
    tell_many(&e, 2);
    assert_eq!(outbox(&e, ""), json!({"events": [], "last": 2}));
}

#[test]
fn after_returns_only_greater_seqs() {
    let e = Env::new();
    tell_many(&e, 5);
    assert_eq!(seqs(&outbox(&e, "?after=2")), vec![3, 4, 5]);
    assert_eq!(seqs(&outbox(&e, "?after=4")), vec![5]);
    assert_eq!(seqs(&outbox(&e, "?after=5")), Vec::<u64>::new());
}

#[test]
fn after_equal_to_last_is_empty_with_last() {
    let e = Env::new();
    tell_many(&e, 2);
    assert_eq!(outbox(&e, "?after=2"), json!({"events": [], "last": 2}));
}

#[test]
fn after_greater_than_last_is_empty_with_last() {
    let e = Env::new();
    tell_many(&e, 2);
    assert_eq!(outbox(&e, "?after=99"), json!({"events": [], "last": 2}));
    assert_eq!(
        outbox(&e, "?after=18446744073709551615"),
        json!({"events": [], "last": 2})
    );
}

#[test]
fn at_most_100_events_per_answer() {
    let e = Env::new();
    tell_many(&e, 105);
    let first = outbox(&e, "?after=0");
    assert_eq!(first["last"], 105);
    assert_eq!(seqs(&first), (1..=100).collect::<Vec<u64>>());
    let rest = outbox(&e, "?after=100");
    assert_eq!(rest["last"], 105);
    assert_eq!(seqs(&rest), (101..=105).collect::<Vec<u64>>());
    assert_eq!(
        seqs(&outbox(&e, "?after=5")),
        (6..=105).collect::<Vec<u64>>()
    );
}

#[test]
fn exactly_100_events_are_all_returned() {
    let e = Env::new();
    tell_many(&e, 100);
    let v = outbox(&e, "?after=0");
    assert_eq!(seqs(&v), (1..=100).collect::<Vec<u64>>());
    assert_eq!(v["last"], 100);
}

#[test]
fn after_not_a_number_is_400_with_json_error() {
    let e = Env::new();
    tell_many(&e, 1);
    ["x", "abc", "1x", "1.5"].iter().for_each(|bad| {
        let r = get(&e.addr, &format!("/api/outbox?after={bad}"));
        assert_eq!(r.status, 400, "after={bad}: {}", r.body);
        assert!(r.content_type.starts_with("application/json"), "{bad}");
        assert_eq!(
            r.json(),
            json!({"error": "after must be a number"}),
            "{bad}"
        );
    });
}

#[test]
fn sequence_survives_a_restart_on_the_same_state_dir() {
    let mut e = Env::new();
    tell_many(&e, 2);
    e.restart();
    assert_eq!(outbox(&e, ""), json!({"events": [], "last": 2}));
    assert_eq!(seqs(&outbox(&e, "?after=0")), vec![1, 2]);
    assert_eq!(tell(&e, "again").status, 200);
    let v = outbox(&e, "?after=0");
    assert_eq!(seqs(&v), vec![1, 2, 3]);
    assert_eq!(v["last"], 3);
    assert_eq!(v["events"][2]["payload"]["prompt"], "again");
}

#[test]
fn outbox_is_kept_in_the_state_dir() {
    let e = Env::new();
    tell_many(&e, 1);
    assert!(e.root().join("outbox.jsonl").is_file());
}

fn outbox_line(seq: u64, at: u64) -> String {
    format!(
        "{}\n",
        json!({"seq": seq, "type": "mate.task", "payload": {"prompt": "old", "images": []}, "at": at})
    )
}

fn stored_seqs(e: &Env) -> Vec<u64> {
    fs::read_to_string(e.root().join("outbox.jsonl"))
        .unwrap()
        .lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).unwrap()["seq"]
                .as_u64()
                .unwrap()
        })
        .collect()
}

#[test]
fn events_older_than_seven_days_are_pruned_on_append_and_last_does_not_drop() {
    let mut e = Env::new();
    fs::create_dir_all(e.root()).unwrap();
    let old = now() - 8 * 86_400;
    fs::write(e.root().join("outbox.jsonl"), outbox_line(1, old)).unwrap();
    e.restart();
    assert_eq!(outbox(&e, "")["last"], 1);
    assert_eq!(tell(&e, "fresh").status, 200);
    assert_eq!(stored_seqs(&e), vec![2]);
    let v = outbox(&e, "?after=0");
    assert_eq!(v["last"], 2);
    assert_eq!(seqs(&v), vec![2]);
    e.restart();
    assert_eq!(outbox(&e, "")["last"], 2);
    assert_eq!(tell(&e, "again").status, 200);
    assert_eq!(seqs(&outbox(&e, "?after=0")), vec![2, 3]);
}

#[test]
fn wrong_host_is_403() {
    let e = Env::new();
    ["/api/outbox", "/api/outbox?after=0", "/api/outbox?after=x"]
        .iter()
        .for_each(|path| {
            let r = request(
                &e.addr,
                "GET",
                path,
                &[("Host", "evil.example.com")],
                "application/json",
                "",
            );
            assert_eq!(r.status, 403, "{path}: {}", r.body);
        });
}

#[test]
fn any_origin_is_403() {
    let e = Env::new();
    [
        e.origin(),
        "http://evil.example.com".to_string(),
        "null".to_string(),
    ]
    .iter()
    .for_each(|origin| {
        let r = request(
            &e.addr,
            "GET",
            "/api/outbox?after=0",
            &[("Origin", origin)],
            "application/json",
            "",
        );
        assert_eq!(r.status, 403, "origin {origin}: {}", r.body);
    });
}

#[test]
fn publish_queues_review_requested_with_the_published_payload() {
    let e = Env::new();
    let (id, token) = publish_one(&e);
    let v = outbox(&e, "?after=0");
    assert_eq!(types(&v), vec!["review.requested"]);
    assert_eq!(
        v["events"][0]["payload"],
        json!({"review": id, "revision": 1, "session": SESSION, "title": "My plan", "token": token, "url": format!("{}/r/{id}?t={token}", e.origin())})
    );
    assert_eq!(e.log("event-pub.log"), "");
}

#[test]
fn republishing_queues_another_review_requested_with_the_next_revision() {
    let e = Env::new();
    let (id, _) = publish_one(&e);
    e.write_plan("plan.html", "<html>v2</html>");
    assert_eq!(e.publish("plan.html", "Second").code, 0);
    let v = outbox(&e, "?after=0");
    assert_eq!(seqs(&v), vec![1, 2]);
    assert_eq!(types(&v), vec!["review.requested"; 2]);
    assert_eq!(v["events"][1]["payload"]["review"], id);
    assert_eq!(v["events"][1]["payload"]["revision"], 2);
    assert_eq!(v["events"][1]["payload"]["title"], "Second");
}

#[test]
fn ask_with_new_questions_queues_review_requested() {
    let e = Env::new();
    assert_eq!(e.ask(ASK_IN).code, 0);
    let id = e.ids()[0].clone();
    let token = e.meta(&id)["token"].as_str().unwrap().to_string();
    let v = outbox(&e, "?after=0");
    assert_eq!(types(&v), vec!["review.requested"]);
    assert_eq!(
        v["events"][0]["payload"],
        json!({"review": id, "revision": 1, "session": SESSION, "title": "Open questions", "token": token, "url": format!("{}/r/{id}?t={token}", e.origin())})
    );
    assert_eq!(e.log("event-pub.log"), "");
}

#[test]
fn submit_queues_review_submitted_with_review_and_revision() {
    let e = Env::new();
    let (id, token) = publish_one(&e);
    let body = json!({"notes": [{"selector": "#a", "excerpt": "x", "cell": null, "text": "fix this"}],
                      "answers": {}, "message": ""});
    let r = request(
        &e.addr,
        "POST",
        &format!("/r/{id}/1/submit?t={token}"),
        &[("Origin", &e.origin())],
        "application/json",
        &body.to_string(),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    let v = outbox(&e, "?after=0");
    assert_eq!(types(&v), vec!["review.requested", "review.submitted"]);
    assert_eq!(
        v["events"][1]["payload"],
        json!({"review": id, "revision": 1})
    );
    assert_eq!(e.log("event-pub.log"), "");
}

#[test]
fn tell_queues_mate_task_with_prompt_and_empty_images() {
    let e = Env::new();
    assert_eq!(tell(&e, "please+do+it").status, 200);
    let v = outbox(&e, "?after=0");
    assert_eq!(types(&v), vec!["mate.task"]);
    assert_eq!(
        v["events"][0]["payload"],
        json!({"prompt": "please do it", "images": []})
    );
    assert_eq!(e.log("event-pub.log"), "");
}

#[test]
fn events_of_all_three_kinds_keep_their_order() {
    let e = Env::new();
    let (id, token) = publish_one(&e);
    let body = json!({"notes": [{"selector": "#a", "excerpt": "x", "cell": null, "text": "t"}],
                      "answers": {}, "message": ""});
    request(
        &e.addr,
        "POST",
        &format!("/r/{id}/1/submit?t={token}"),
        &[("Origin", &e.origin())],
        "application/json",
        &body.to_string(),
    );
    tell(&e, "hi");
    assert_eq!(
        types(&outbox(&e, "?after=0")),
        vec!["review.requested", "review.submitted", "mate.task"]
    );
}

#[test]
fn rejected_actions_queue_nothing() {
    let e = Env::new();
    assert_eq!(tell(&e, "").status, 400);
    assert_eq!(
        request(&e.addr, "POST", "/action", &[], FORM, "kind=tell&text=hi").status,
        403
    );
    assert_eq!(outbox(&e, "?after=0"), json!({"events": [], "last": 0}));
}
