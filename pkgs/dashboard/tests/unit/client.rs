use super::*;

use serde_json::json;

fn ev(seq: u64, ty: &str) -> OutboxEvent {
    OutboxEvent {
        seq,
        kind: ty.to_string(),
        payload: json!({"n": seq}),
    }
}

fn page(events: Vec<OutboxEvent>, last: u64) -> Result<OutboxPage, String> {
    Ok(OutboxPage { events, last })
}

struct Run {
    result: Result<u64, String>,
    sent: Vec<(String, Value)>,
    asked: Vec<Option<u64>>,
}

fn collect(cursor: Option<u64>, fetched: Result<OutboxPage, String>, fail_on: &[u64]) -> Run {
    let mut sent: Vec<(String, Value)> = Vec::new();
    let mut asked = Vec::new();
    let result = follow_step(
        cursor,
        |after| {
            asked.push(after);
            fetched
        },
        |ty: &str, payload: &Value| {
            if payload["n"].as_u64().is_some_and(|n| fail_on.contains(&n)) {
                Err("cannot write the outbox: failed".to_string())
            } else {
                sent.push((ty.to_string(), payload.clone()));
                Ok(())
            }
        },
    );
    Run {
        result,
        sent,
        asked,
    }
}

fn seqs(sent: &[(String, Value)]) -> Vec<u64> {
    sent.iter().map(|(_, p)| p["n"].as_u64().unwrap()).collect()
}

#[test]
fn follow_step_without_cursor_returns_last_and_publishes_nothing() {
    let run = collect(None, page(vec![ev(8, "review.requested")], 8), &[]);
    assert_eq!(run.result, Ok(8));
    assert!(run.sent.is_empty());
    assert_eq!(run.asked, vec![None]);
}

#[test]
fn follow_step_without_cursor_on_an_empty_outbox_returns_zero() {
    let run = collect(None, page(vec![], 0), &[]);
    assert_eq!(run.result, Ok(0));
    assert!(run.sent.is_empty());
}

#[test]
fn follow_step_with_cursor_asks_for_events_after_it() {
    let run = collect(Some(5), page(vec![], 5), &[]);
    assert_eq!(run.asked, vec![Some(5)]);
}

#[test]
fn follow_step_publishes_events_in_order_with_type_and_payload() {
    let run = collect(
        Some(2),
        page(
            vec![
                ev(3, "review.requested"),
                ev(4, "review.submitted"),
                ev(5, "mate.task"),
            ],
            5,
        ),
        &[],
    );
    assert_eq!(run.result, Ok(5));
    assert_eq!(
        run.sent,
        vec![
            ("review.requested".to_string(), json!({"n": 3})),
            ("review.submitted".to_string(), json!({"n": 4})),
            ("mate.task".to_string(), json!({"n": 5})),
        ]
    );
}

#[test]
fn follow_step_skips_unknown_types_and_advances_past_them() {
    let run = collect(
        Some(0),
        page(
            vec![
                ev(1, "something.else"),
                ev(2, "review.requested"),
                ev(3, "review.other"),
                ev(4, "mate.task"),
                ev(5, ""),
            ],
            5,
        ),
        &[],
    );
    assert_eq!(run.result, Ok(5));
    assert_eq!(seqs(&run.sent), vec![2, 4]);
}

#[test]
fn follow_step_with_only_unknown_types_publishes_nothing_and_advances() {
    let run = collect(Some(6), page(vec![ev(7, "x.y"), ev(8, "z")], 8), &[]);
    assert_eq!(run.result, Ok(8));
    assert!(run.sent.is_empty());
}

#[test]
fn follow_step_stops_at_a_failed_publish_and_returns_the_cursor_reached() {
    let run = collect(
        Some(4),
        page(
            vec![
                ev(5, "review.requested"),
                ev(6, "review.submitted"),
                ev(7, "mate.task"),
            ],
            7,
        ),
        &[6],
    );
    assert_eq!(run.result, Ok(5));
    assert_eq!(seqs(&run.sent), vec![5]);
}

#[test]
fn follow_step_partial_failure_counts_skipped_events_as_advanced() {
    let run = collect(
        Some(0),
        page(vec![ev(1, "other.thing"), ev(2, "review.requested")], 2),
        &[2],
    );
    assert_eq!(run.result, Ok(1));
    assert!(run.sent.is_empty());
}

#[test]
fn follow_step_fails_when_the_first_publish_fails() {
    let run = collect(
        Some(4),
        page(vec![ev(5, "review.requested"), ev(6, "mate.task")], 6),
        &[5],
    );
    assert!(run.result.is_err(), "{:?}", run.result);
    assert!(run.sent.is_empty());
}

#[test]
fn follow_step_does_not_publish_after_a_failure() {
    let run = collect(
        Some(4),
        page(vec![ev(5, "review.requested"), ev(6, "mate.task")], 6),
        &[5, 6],
    );
    assert!(run.sent.is_empty());
}

#[test]
fn follow_step_with_nothing_new_keeps_the_cursor() {
    let run = collect(Some(5), page(vec![], 5), &[]);
    assert_eq!(run.result, Ok(5));
    assert!(run.sent.is_empty());
}

#[test]
fn follow_step_after_a_server_reset_replays_from_the_start() {
    let run = collect(Some(10), page(vec![], 3), &[]);
    assert_eq!(run.result, Ok(0));
    assert!(run.sent.is_empty());
}

#[test]
fn follow_step_reset_to_an_empty_outbox_returns_zero() {
    let run = collect(Some(4), page(vec![], 0), &[]);
    assert_eq!(run.result, Ok(0));
}

#[test]
fn follow_step_fails_when_the_server_is_unreachable() {
    let unreachable = || Err("cannot reach the dashboard server".to_string());
    let with_cursor = collect(Some(1), unreachable(), &[]);
    assert!(with_cursor.result.is_err(), "{:?}", with_cursor.result);
    assert!(with_cursor.sent.is_empty());
    assert!(collect(None, unreachable(), &[]).result.is_err());
}

fn follower(cursor: Option<u64>, failing: bool) -> Follower {
    Follower { cursor, failing }
}

#[test]
fn transition_on_success_moves_the_cursor_and_stores_it() {
    assert_eq!(
        transition(follower(Some(1), false), Ok(4)),
        Transition {
            follower: follower(Some(4), false),
            report: None,
            store: Some(4),
        }
    );
}

#[test]
fn transition_on_success_without_a_stored_cursor_stores_it() {
    assert_eq!(
        transition(follower(None, false), Ok(0)),
        Transition {
            follower: follower(Some(0), false),
            report: None,
            store: Some(0),
        }
    );
}

#[test]
fn transition_on_an_unchanged_cursor_stores_nothing() {
    assert_eq!(
        transition(follower(Some(4), false), Ok(4)),
        Transition {
            follower: follower(Some(4), false),
            report: None,
            store: None,
        }
    );
}

#[test]
fn transition_on_the_first_failure_reports_it_and_keeps_the_cursor() {
    assert_eq!(
        transition(follower(Some(4), false), Err("down".to_string())),
        Transition {
            follower: follower(Some(4), true),
            report: Some("down".to_string()),
            store: None,
        }
    );
}

#[test]
fn transition_on_a_repeated_failure_reports_nothing() {
    assert_eq!(
        transition(follower(Some(4), true), Err("down".to_string())),
        Transition {
            follower: follower(Some(4), true),
            report: None,
            store: None,
        }
    );
}

#[test]
fn transition_on_success_after_failures_clears_the_failing_flag() {
    assert_eq!(
        transition(follower(Some(4), true), Ok(4)),
        Transition {
            follower: follower(Some(4), false),
            report: None,
            store: None,
        }
    );
}

#[test]
fn server_authority_takes_host_and_port_of_an_http_url() {
    [
        ("http://127.0.0.1:4388", "127.0.0.1:4388"),
        (
            "http://dashboard.example.com:4388/",
            "dashboard.example.com:4388",
        ),
    ]
    .into_iter()
    .for_each(|(url, authority)| assert_eq!(server_authority(url), Ok(authority), "{url}"));
}

#[test]
fn server_authority_rejects_anything_but_http_host_port() {
    [
        "https://example.com:4388",
        "127.0.0.1:4388",
        "http://",
        "http://example.com",
        "http://:4388",
        "http://example.com:x",
        "http://example.com:99999",
        "http://example.com:4388/path",
    ]
    .into_iter()
    .for_each(|url| {
        assert_eq!(
            server_authority(url),
            Err(format!(
                "invalid DASHBOARD_SERVER_URL: {url} (expected http://host:port)"
            )),
            "{url}"
        )
    });
}

#[test]
fn transition_reports_a_failure_again_after_a_success() {
    let recovered = transition(follower(Some(4), true), Ok(4)).follower;
    assert_eq!(
        transition(recovered, Err("down".to_string())).report,
        Some("down".to_string())
    );
}
