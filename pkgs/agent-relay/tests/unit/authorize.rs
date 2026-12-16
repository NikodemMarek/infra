use super::*;

const S: &str = "s-a";

fn lookup(name: &str) -> Option<Peer> {
    match name {
        "s-a" => Some(Peer {
            reports_to: Some("s-boss".into()),
            mate: false,
        }),
        "s-boss" | "s-x" => Some(Peer {
            reports_to: None,
            mate: false,
        }),
        "s-kid" => Some(Peer {
            reports_to: Some("s-a".into()),
            mate: false,
        }),
        "mate" => Some(Peer {
            reports_to: None,
            mate: true,
        }),
        _ => None,
    }
}

fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(String::from).collect()
}

fn call(program: &str, line: &str, stdin: &str) -> Result<Forward, Denied> {
    authorize(S, program, &words(line), stdin, &lookup)
}

fn jw(line: &str) -> Result<Forward, Denied> {
    call("jw", line, "")
}

fn c() -> Denied {
    Denied::Command(String::new())
}

fn s() -> Denied {
    Denied::Session(String::new())
}

fn p() -> Denied {
    Denied::Path(String::new())
}

fn denial_failures(program: &str, rows: &[(&str, Denied)]) -> Vec<String> {
    rows.iter()
        .filter_map(|(request, expected)| match call(program, request, "") {
            Err(denied) if std::mem::discriminant(&denied) == std::mem::discriminant(expected) => {
                None
            }
            other => Some(format!("{request}: want {expected:?}, got {other:?}")),
        })
        .collect()
}

fn not_forwarded(program: &str, requests: &[&str]) -> Vec<String> {
    requests
        .iter()
        .filter_map(|request| match call(program, request, "") {
            Err(_) => None,
            other => Some(format!("{request}: {other:?}")),
        })
        .collect()
}

fn foreign_from(argv: &[String]) -> bool {
    let head: Vec<&String> = argv.iter().take_while(|word| *word != "--").collect();
    head.iter().enumerate().any(|(index, word)| {
        word.starts_with("--from") && head.get(index + 1).map(|value| value.as_str()) != Some(S)
    })
}

#[test]
fn jw_requests_forwarded_with_expected_argv() {
    let rows = [
        ("session status busy", "session status busy"),
        ("session status idle", "session status idle"),
        ("session status waiting", "session status waiting"),
        (
            "session status waiting --waiting-for s-x --cache-expires-at 99",
            "session status waiting --waiting-for s-x --cache-expires-at 99",
        ),
        (
            "session status busy --cache-expires-at 5",
            "session status busy --cache-expires-at 5",
        ),
        ("session get", "session get -s s-a"),
        ("session get -s s-a", "session get -s s-a"),
        ("session get -s s-kid", "session get -s s-kid"),
        ("session set --title T", "session set --title T"),
        ("session set -s s-a --title T", "session set --title T"),
        (
            "session set -s s-a --mr http://x/1",
            "session set --mr http://x/1",
        ),
        (
            "session set -s s-a --title T --mr http://x/1",
            "session set --title T --mr http://x/1",
        ),
        (
            "session set --mr http://x/1 --title T",
            "session set --mr http://x/1 --title T",
        ),
        ("session list", "session list"),
        ("session list --all", "session list"),
        ("session list -s s-x --json extra", "session list"),
        ("session results", "session results -s s-a"),
        ("session results -s s-a", "session results -s s-a"),
        ("session results -s s-kid", "session results -s s-kid"),
        ("session ack s-kid 3", "session ack s-kid 3"),
        ("done", "done"),
        (
            "msg s-boss hello there",
            "msg --from s-a s-boss -- hello there",
        ),
        (
            "msg --from s-a s-boss hello",
            "msg --from s-a s-boss -- hello",
        ),
        (
            "msg s-boss -- hello there",
            "msg --from s-a s-boss -- hello there",
        ),
        ("msg --from s-a s-boss -- hi", "msg --from s-a s-boss -- hi"),
        ("msg s-kid go", "msg --from s-a s-kid -- go"),
        ("msg mate hi", "msg --from s-a mate -- hi"),
    ];
    let failures: Vec<String> = rows
        .iter()
        .filter_map(|(request, expected)| match jw(request) {
            Ok(forward)
                if forward.program == Program::Jw
                    && forward.argv == words(expected)
                    && !forward.stdin_file =>
            {
                None
            }
            other => Some(format!("{request}: {other:?}")),
        })
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn jw_requests_denied_with_expected_reason() {
    let rows = [
        ("session status done", c()),
        ("session status finished", c()),
        ("session status foo --waiting-for x", c()),
        ("session get -s s-x", s()),
        ("session get -s s-boss", s()),
        ("session get -s nobody", s()),
        ("session set --kind mate", c()),
        ("session set --description d", c()),
        ("session set --workspace w", c()),
        ("session set --url u", c()),
        ("session set --title T --kind mate", c()),
        ("session set -s s-a --title T --description d", c()),
        ("session set -s s-x --title T", s()),
        ("session set -s s-kid --mr http://x/1", s()),
        ("session results -s s-x", s()),
        ("session results -s s-boss", s()),
        ("session ack s-x 1", s()),
        ("session ack s-boss 1", s()),
        ("session ack s-a 1", s()),
        ("msg s-x hi", s()),
        ("msg nobody hi", s()),
        ("msg --from s-x s-boss hi", s()),
        ("msg --from s-boss s-boss hi", s()),
        ("agent do something", c()),
        ("agent", c()),
        ("hook", c()),
        ("info", c()),
        ("reap", c()),
        ("prune", c()),
        ("poll", c()),
        ("resume", c()),
        ("review", c()),
        ("mate", c()),
        ("attach s-a", c()),
        ("cd s-a", c()),
        ("worker list", c()),
        ("bogus", c()),
    ];
    let failures = denial_failures("jw", &rows);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn smuggled_jw_options_are_not_forwarded() {
    let requests = [
        "session get -s=s-x",
        "session get --session s-x",
        "session results --session s-x",
        "session set -ss-x --title T",
        "session get -s s-a -s s-x",
        "session status busy --waiting-for",
        "session set --title -s",
        "session set --mr -s --mr s-x",
        "msg --from=s-x s-boss hi",
        "msg --help",
    ];
    let failures = not_forwarded("jw", &requests);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn msg_flag_like_text_after_target_is_forwarded_as_text() {
    let forward = jw("msg s-boss --from s-x hi").unwrap();
    assert_eq!(forward.program, Program::Jw);
    assert_eq!(
        forward.argv,
        words("msg --from s-a s-boss -- --from s-x hi")
    );
}

#[test]
fn msg_with_leading_double_dash_never_carries_a_foreign_from() {
    match jw("msg -- s-boss hi") {
        Err(_) => {}
        Ok(forward) => {
            assert_eq!(forward.program, Program::Jw);
            assert_eq!(forward.argv.first().map(String::as_str), Some("msg"));
            assert_eq!(forward.argv.get(1).map(String::as_str), Some("--from"));
            assert_eq!(forward.argv.get(2).map(String::as_str), Some(S));
            assert!(!foreign_from(&forward.argv), "{:?}", forward.argv);
        }
    }
}

#[test]
fn list_keeps_only_self_and_reports() {
    let forward = jw("session list --all").unwrap();
    assert_eq!(
        forward.keep_line,
        Some(ListFilter::SelfOrReportsTo(S.to_string()))
    );
}

#[test]
fn other_jw_requests_have_no_filter() {
    let requests = [
        "session get",
        "session status busy",
        "session results",
        "done",
        "msg s-boss hi",
    ];
    let failures: Vec<&str> = requests
        .iter()
        .copied()
        .filter(|request| !matches!(jw(request), Ok(f) if f.keep_line.is_none()))
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn plan_review_publish_from_stdin_uses_temp_file() {
    let forward = call("plan-review", "publish - My_Title", "<html></html>").unwrap();
    assert_eq!(forward.program, Program::PlanReview);
    assert!(forward.stdin_file);
    assert_eq!(forward.stdin, "<html></html>");
    assert_eq!(forward.argv.first().map(String::as_str), Some("publish"));
    assert_eq!(forward.argv.last().map(String::as_str), Some("My_Title"));
}

#[test]
fn plan_review_malformed_requests_are_not_forwarded() {
    let requests = ["ask --remove -x", "publish -", "publish - T extra"];
    let failures = not_forwarded("plan-review", &requests);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn plan_review_denials() {
    let rows = [
        ("publish /etc/passwd T", p()),
        ("publish ./x.html T", p()),
        ("list", c()),
        ("remove 1", c()),
        ("bogus", c()),
    ];
    let failures = denial_failures("plan-review", &rows);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn plan_review_ask_variants_unchanged() {
    let rows = [
        ("ask", "{\"q\":1}"),
        ("ask --list", ""),
        ("ask --remove 1", ""),
        ("ask --remove 1 2 3", ""),
    ];
    let failures: Vec<String> = rows
        .iter()
        .filter_map(
            |(request, stdin)| match call("plan-review", request, stdin) {
                Ok(forward)
                    if forward.program == Program::PlanReview
                        && forward.argv == words(request)
                        && forward.stdin == *stdin
                        && !forward.stdin_file
                        && forward.keep_line.is_none() =>
                {
                    None
                }
                other => Some(format!("{request}: {other:?}")),
            },
        )
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn event_pub_waiting_overwrites_session() {
    let rows = [
        r#"{"session":"s-x","other":1}"#,
        r#"{"other":1}"#,
        r#"{"session":"s-a"}"#,
        r#"{"session":null,"nested":{"session":"s-x"}}"#,
    ];
    let failures: Vec<String> = rows
        .iter()
        .filter_map(|stdin| {
            let mut expected: serde_json::Value = serde_json::from_str(stdin).unwrap();
            expected["session"] = serde_json::Value::String(S.to_string());
            match call("event-pub", "claude.waiting", stdin) {
                Ok(forward)
                    if forward.program == Program::EventPub
                        && forward.argv == words("claude.waiting")
                        && serde_json::from_str::<serde_json::Value>(&forward.stdin).ok()
                            == Some(expected) =>
                {
                    None
                }
                other => Some(format!("{stdin}: {other:?}")),
            }
        })
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn event_pub_waiting_rejects_non_object_stdin() {
    let rows = ["[1,2]", "\"s-x\"", "42", "null", "not json", ""];
    let failures: Vec<String> = rows
        .iter()
        .filter_map(|stdin| match call("event-pub", "claude.waiting", stdin) {
            Err(Denied::Body(_)) => None,
            other => Some(format!("{stdin:?}: {other:?}")),
        })
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn event_pub_other_types_and_programs_denied() {
    let rows = [
        ("event-pub", "claude.done", "{}"),
        ("event-pub", "task.created", "{}"),
        ("rm", "-rf /", ""),
        ("bash", "-c id", ""),
        ("jj", "log", ""),
        ("kubectl", "get pods", ""),
        ("", "", ""),
    ];
    let failures: Vec<String> = rows
        .iter()
        .filter_map(|(program, line, stdin)| match call(program, line, stdin) {
            Err(Denied::Command(_)) => None,
            other => Some(format!("{program} {line}: {other:?}")),
        })
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
}
