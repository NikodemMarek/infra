use super::*;

use crate::ask::Question;
use crate::dashboard::{Snapshot, Waiting};
use crate::ids::short_hash;
use serde_json::{json, Value};

fn session(name: &str, status: &str, running: bool) -> Value {
    json!({"name": name, "kind": "task", "title": null, "status": status,
           "running": running, "reports_to": null, "mrs": [], "task": null})
}

fn busy(name: &str) -> Value {
    session(name, "busy", true)
}

fn idle(name: &str) -> Value {
    session(name, "idle", false)
}

fn with(mut value: Value, key: &str, field: Value) -> Value {
    value[key] = field;
    value
}

fn reporting(value: Value, parent: &str) -> Value {
    with(value, "reports_to", json!(parent))
}

fn tasked(value: Value, task: &str) -> Value {
    with(value, "task", json!(task))
}

fn mate(name: &str) -> Value {
    with(busy(name), "kind", json!("mate"))
}

fn mr_json(url: &str, pipeline: &str, approved: bool, draft: bool) -> Value {
    json!({"ref": "g/p!1", "url": url, "title": "T", "draft": draft,
           "status": {"pipeline": pipeline,
                      "approvals": {"approved": approved, "given": 0, "left": 0},
                      "unresolved_threads": 0, "mergeable": true}})
}

fn failing(url: &str) -> Value {
    mr_json(url, "failed", false, false)
}

fn ready(url: &str) -> Value {
    mr_json(url, "success", true, false)
}

fn owning(value: Value, mrs: Vec<Value>) -> Value {
    with(value, "mrs", json!(mrs))
}

fn todo(text: &str, status: &str) -> Value {
    json!({"status": status, "text": text, "due": null, "tags": []})
}

fn tagged(value: Value, tag: &str) -> Value {
    with(value, "tags", json!([tag]))
}

fn request(url: &str, draft: bool, session: Value) -> Value {
    json!({"ref": "g/o!4", "url": url, "title": "R", "author": "a", "draft": draft,
           "session": session})
}

fn snapshot(parts: Value) -> Snapshot {
    let defaults = json!({"sessions": [], "done_sessions": [], "unowned_mrs": [],
                          "review_requests": [], "todos": [], "done_todos": []});
    let merged = defaults
        .as_object()
        .unwrap()
        .iter()
        .chain(parts.as_object().unwrap())
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect::<serde_json::Map<_, _>>();
    serde_json::from_value(Value::Object(merged)).unwrap()
}

fn question(text: &str, session: Option<&str>) -> Question {
    Question {
        question: text.to_string(),
        session: session.map(str::to_string),
        options: vec!["yes".to_string(), "no".to_string()],
        free_text: false,
    }
}

fn asking(id: &str, session: &str, questions: Vec<Question>) -> Waiting {
    Waiting {
        id: id.to_string(),
        token: "a1b2c3d4e5f60718293a4b5c6d7e8f90".to_string(),
        session: session.to_string(),
        title: "Open questions".to_string(),
        revision: 1,
        questions: Some(questions),
    }
}

fn planning(id: &str, session: &str) -> Waiting {
    Waiting {
        id: id.to_string(),
        token: "a1b2c3d4e5f60718293a4b5c6d7e8f90".to_string(),
        session: session.to_string(),
        title: "A plan".to_string(),
        revision: 1,
        questions: None,
    }
}

fn all<'a>(board: &'a Board<'a>) -> Vec<&'a Card<'a>> {
    board
        .waiting
        .iter()
        .chain(&board.working)
        .chain(&board.done)
        .chain(&board.backlog)
        .collect()
}

fn find<'a>(board: &'a Board<'a>, id: &str) -> &'a Card<'a> {
    all(board)
        .into_iter()
        .find(|c| c.id == id)
        .unwrap_or_else(|| panic!("no card {id}: {:?}", ids(&all(board))))
}

fn ids(cards: &[&Card<'_>]) -> Vec<String> {
    cards.iter().map(|c| c.id.clone()).collect()
}

fn column_ids(cards: &[Card<'_>]) -> Vec<String> {
    cards.iter().map(|c| c.id.clone()).collect()
}

fn member_names(card: &Card<'_>) -> Vec<String> {
    card.members
        .iter()
        .map(|m| m.session.name.to_string())
        .collect()
}

fn mr_urls(card: &Card<'_>) -> Vec<String> {
    card.mrs().into_iter().map(|m| m.url.to_string()).collect()
}

fn has(card: &Card<'_>, why: Why) -> bool {
    card.why.contains(&why)
}

fn in_waiting(board: &Board, id: &str) -> bool {
    board.waiting.iter().any(|c| c.id == id)
}

fn in_working(board: &Board, id: &str) -> bool {
    board.working.iter().any(|c| c.id == id)
}

fn in_done(board: &Board, id: &str) -> bool {
    board.done.iter().any(|c| c.id == id)
}

fn in_backlog(board: &Board, id: &str) -> bool {
    board.backlog.iter().any(|c| c.id == id)
}

fn rendered(parts: Value) -> String {
    let sections = crate::dashboard::render(Some(&snapshot(parts)), &[], 0);
    [
        sections.waiting,
        sections.working,
        sections.backlog,
        sections.done,
    ]
    .concat()
}

fn anchors(html: &str, name: &str) -> usize {
    html.matches(&format!("id=\"session-{name}\"")).count()
}

#[test]
fn worker_member_row_carries_its_session_anchor() {
    let html = rendered(json!({"sessions": [
        busy("s-root"),
        reporting(busy("s-worker"), "s-root"),
    ]}));
    assert_eq!(anchors(&html, "s-worker"), 1);
    assert_eq!(anchors(&html, "s-root"), 1);
}

#[test]
fn root_of_a_todo_card_carries_its_session_anchor() {
    let html = rendered(json!({
        "todos": [todo("write docs", "doing")],
        "sessions": [tasked(busy("s-root"), "write docs")],
    }));
    assert_eq!(anchors(&html, "s-root"), 1);
    assert!(html.contains(&format!("id=\"todo-{}\"", short_hash("write docs"))));
}

#[test]
fn root_of_a_request_card_carries_its_session_anchor() {
    let url = "https://x.example.com/g/o/-/merge_requests/4";
    let html = rendered(json!({
        "review_requests": [request(url, false, busy("s-root"))],
        "sessions": [busy("s-root")],
    }));
    assert_eq!(anchors(&html, "s-root"), 1);
    assert!(html.contains(&format!("id=\"request-{}\"", short_hash(url))));
}

#[test]
fn subject_session_of_a_session_card_has_its_anchor_once() {
    let html = rendered(json!({"sessions": [busy("s-solo")]}));
    assert_eq!(anchors(&html, "s-solo"), 1);
}

#[test]
fn short_hash_is_eight_hex_digits_of_fnv_1a() {
    assert_eq!(short_hash(""), "cbf29ce4");
    [
        "a",
        "Which database",
        "https://x.example.com/g/p/-/merge_requests/1",
    ]
    .iter()
    .for_each(|text| {
        let hash = short_hash(text);
        assert_eq!(hash.len(), 8, "{hash}");
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit()), "{hash}");
        assert!(!hash.chars().any(|c| c.is_ascii_uppercase()), "{hash}");
    });
    assert_ne!(short_hash("a"), short_hash("b"));
}

#[test]
fn short_hash_matches_the_hash_inside_question_ids() {
    let text = "Which database";
    assert_eq!(question(text, None).id(), short_hash(text));
    assert_eq!(
        question(text, Some("s-1")).id(),
        format!("s-1.{}", short_hash(text))
    );
}

#[test]
fn why_orders_by_priority_and_has_labels() {
    let order = [
        Why::Question,
        Why::PlanReview,
        Why::CiFailing,
        Why::ReadyToMerge,
        Why::ReviewRequested,
        Why::ManualStep,
    ];
    assert!(order.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(
        order.iter().copied().map(Why::label).collect::<Vec<_>>(),
        [
            "question",
            "plan review",
            "CI failing",
            "ready to merge",
            "review requested",
            "manual step"
        ]
    );
}

#[test]
fn no_snapshot_and_nothing_waiting_is_an_empty_board() {
    let board = board(None, &[]);
    assert!(all(&board).is_empty());
}

#[test]
fn no_snapshot_gives_only_orphan_cards() {
    let waiting = [
        asking("q1", "s-ask", vec![question("Which", None)]),
        planning("p1", "s-plan"),
    ];
    let board = board(None, &waiting);
    assert_eq!(
        column_ids(&board.waiting),
        ["orphan-s-ask", "orphan-s-plan"]
    );
    assert!(board.working.is_empty() && board.done.is_empty() && board.backlog.is_empty());
    assert!(matches!(
        find(&board, "orphan-s-ask").subject,
        Subject::Orphan("s-ask")
    ));
    assert!(has(find(&board, "orphan-s-ask"), Why::Question));
    assert!(has(find(&board, "orphan-s-plan"), Why::PlanReview));
}

#[test]
fn a_busy_session_alone_is_a_working_session_card() {
    let s = snapshot(json!({"sessions": [busy("s-1")]}));
    let board = board(Some(&s), &[]);
    assert_eq!(column_ids(&board.working), ["session-s-1"]);
    let card = find(&board, "session-s-1");
    assert!(matches!(card.subject, Subject::Session(_)));
    assert!(card.column == Column::Working);
    assert!(card.why.is_empty());
    assert!(!card.idle);
    assert_eq!(member_names(card), ["s-1"]);
    assert!(!card.members[0].done && !card.members[0].worker);
}

#[test]
fn worker_whose_parent_has_a_task_lands_on_the_todo_card() {
    let s = snapshot(json!({
        "sessions": [
            mate("mate-1"),
            reporting(tasked(busy("s-parent"), "Build it"), "mate-1"),
            reporting(busy("s-worker"), "s-parent")
        ],
        "todos": [todo("Build it", "doing")]
    }));
    let board = board(Some(&s), &[]);
    let id = format!("todo-{}", short_hash("Build it"));
    let card = find(&board, &id);
    assert!(matches!(card.subject, Subject::Todo(_)));
    assert!(in_working(&board, &id));
    assert_eq!(member_names(card), ["s-parent", "s-worker"]);
    assert_eq!(
        card.members.iter().map(|m| m.worker).collect::<Vec<_>>(),
        [false, true]
    );
    assert!(all(&board).iter().all(|c| c.id != "session-s-worker"));
    assert!(all(&board).iter().all(|c| c.id != "session-s-parent"));
}

#[test]
fn a_root_with_a_task_matching_a_done_todo_uses_that_todo_card() {
    let s = snapshot(json!({
        "sessions": [tasked(busy("s-1"), "Old job")],
        "done_todos": [todo("Old job", "done")]
    }));
    let board = board(Some(&s), &[]);
    let id = format!("todo-{}", short_hash("Old job"));
    assert_eq!(member_names(find(&board, &id)), ["s-1"]);
    assert!(in_working(&board, &id));
}

#[test]
fn a_task_matching_no_todo_gives_the_session_its_own_card() {
    let s = snapshot(json!({
        "sessions": [tasked(busy("s-1"), "Unlisted")],
        "todos": [todo("Something else", "todo")]
    }));
    let board = board(Some(&s), &[]);
    assert!(in_working(&board, "session-s-1"));
    assert!(in_backlog(
        &board,
        &format!("todo-{}", short_hash("Something else"))
    ));
}

#[test]
fn a_child_of_the_mate_gets_its_own_card() {
    let s = snapshot(json!({
        "sessions": [
            mate("mate-1"),
            reporting(busy("s-a"), "mate-1"),
            reporting(busy("s-b"), "mate-1")
        ]
    }));
    let board = board(Some(&s), &[]);
    assert_eq!(member_names(find(&board, "session-s-a")), ["s-a"]);
    assert_eq!(member_names(find(&board, "session-s-b")), ["s-b"]);
    assert_eq!(member_names(find(&board, "session-mate-1")), ["mate-1"]);
    assert!(find(&board, "session-s-a")
        .members
        .iter()
        .all(|m| !m.worker));
}

#[test]
fn a_chain_of_reports_makes_the_top_the_root_and_the_rest_workers() {
    let s = snapshot(json!({
        "sessions": [
            mate("mate-1"),
            reporting(busy("s-top"), "mate-1"),
            reporting(busy("s-mid"), "s-top"),
            reporting(busy("s-leaf"), "s-mid")
        ]
    }));
    let board = board(Some(&s), &[]);
    let card = find(&board, "session-s-top");
    let mut names = member_names(card);
    names.sort();
    assert_eq!(names, ["s-leaf", "s-mid", "s-top"]);
    assert_eq!(card.members.iter().filter(|m| m.worker).count(), 2);
    assert!(all(&board).iter().all(|c| c.id != "session-s-leaf"));
}

#[test]
fn a_parent_missing_from_the_board_makes_the_session_a_root() {
    let s = snapshot(json!({"sessions": [reporting(busy("s-1"), "ghost")]}));
    let board = board(Some(&s), &[]);
    assert!(in_working(&board, "session-s-1"));
    assert!(!find(&board, "session-s-1").members[0].worker);
}

#[test]
fn a_reporting_cycle_terminates_and_makes_every_session_its_own_card() {
    let s = snapshot(json!({
        "sessions": [reporting(busy("s-a"), "s-b"), reporting(busy("s-b"), "s-a")]
    }));
    let board = board(Some(&s), &[]);
    let cards = all(&board);
    assert_eq!(cards.len(), 2);
    assert!(cards.iter().all(|c| c.members.len() == 1));
    assert_eq!(member_names(find(&board, "session-s-a")), ["s-a"]);
    assert_eq!(member_names(find(&board, "session-s-b")), ["s-b"]);
}

#[test]
fn a_done_parent_still_collects_its_workers() {
    let s = snapshot(json!({
        "sessions": [reporting(busy("s-worker"), "s-parent")],
        "done_sessions": [session("s-parent", "done", false)]
    }));
    let board = board(Some(&s), &[]);
    let card = find(&board, "session-s-parent");
    assert_eq!(member_names(card), ["s-parent", "s-worker"]);
    assert!(card.members[0].done && !card.members[1].done);
    assert!(in_working(&board, "session-s-parent"));
}

#[test]
fn a_session_in_both_lists_counts_as_active() {
    let s = snapshot(json!({
        "sessions": [busy("s-1")],
        "done_sessions": [session("s-1", "done", false)]
    }));
    let board = board(Some(&s), &[]);
    let card = find(&board, "session-s-1");
    assert_eq!(card.members.len(), 1);
    assert!(!card.members[0].done);
    assert!(in_working(&board, "session-s-1"));
}

#[test]
fn a_session_done_today_alone_is_in_done() {
    let s = snapshot(json!({"done_sessions": [session("s-old", "done", false)]}));
    let board = board(Some(&s), &[]);
    assert_eq!(column_ids(&board.done), ["session-s-old"]);
    let card = find(&board, "session-s-old");
    assert!(card.column == Column::Done);
    assert!(card.members[0].done);
    assert!(card.why.is_empty());
}

#[test]
fn an_idle_session_that_is_not_done_is_working_and_idle_after_live_cards() {
    let s = snapshot(json!({"sessions": [idle("s-idle"), busy("s-live")]}));
    let board = board(Some(&s), &[]);
    assert_eq!(
        column_ids(&board.working),
        ["session-s-live", "session-s-idle"]
    );
    assert!(find(&board, "session-s-idle").idle);
    assert!(!find(&board, "session-s-live").idle);
}

#[test]
fn a_running_session_or_a_busy_one_is_live() {
    let s = snapshot(json!({
        "sessions": [
            idle("s-stopped"),
            session("s-running", "idle", true),
            session("s-busy-stopped", "busy", false)
        ]
    }));
    let board = board(Some(&s), &[]);
    assert!(find(&board, "session-s-stopped").idle);
    assert!(!find(&board, "session-s-running").idle);
    assert!(!find(&board, "session-s-busy-stopped").idle);
    assert_eq!(
        board.working.last().map(|c| c.id.as_str()),
        Some("session-s-stopped")
    );
}

#[test]
fn a_failing_mr_on_a_card_without_a_live_member_is_ci_failing() {
    let s = snapshot(json!({
        "sessions": [owning(idle("s-1"), vec![failing("https://x.example.com/1")])]
    }));
    let board = board(Some(&s), &[]);
    let card = find(&board, "session-s-1");
    assert!(in_waiting(&board, "session-s-1"));
    assert_eq!(card.why.iter().filter(|w| **w == Why::CiFailing).count(), 1);
    assert!(card.column == Column::Waiting);
}

#[test]
fn a_failing_mr_on_a_card_with_a_busy_member_is_working_without_ci_failing() {
    let s = snapshot(json!({
        "sessions": [owning(busy("s-1"), vec![failing("https://x.example.com/1")])]
    }));
    let board = board(Some(&s), &[]);
    let card = find(&board, "session-s-1");
    assert!(!has(card, Why::CiFailing));
    assert!(card.why.is_empty());
    assert!(in_working(&board, "session-s-1"));
}

#[test]
fn a_failing_mr_of_a_done_session_is_ci_failing() {
    let s = snapshot(json!({
        "done_sessions": [owning(
            session("s-1", "done", false),
            vec![failing("https://x.example.com/1")]
        )]
    }));
    let board = board(Some(&s), &[]);
    assert!(has(find(&board, "session-s-1"), Why::CiFailing));
    assert!(in_waiting(&board, "session-s-1"));
}

#[test]
fn a_failing_mr_that_is_draft_archived_or_stacked_is_not_ci_failing() {
    let draft = mr_json("https://x.example.com/1", "failed", false, true);
    let archived = with(failing("https://x.example.com/2"), "archived", json!(true));
    let stacked = with(
        with(failing("https://x.example.com/3"), "base", json!("feature")),
        "default_branch",
        json!("main"),
    );
    let s = snapshot(json!({"unowned_mrs": [draft, archived, stacked]}));
    let board = board(Some(&s), &[]);
    assert!(board.waiting.is_empty());
    assert_eq!(board.backlog.len(), 3);
    assert!(all(&board).iter().all(|c| c.why.is_empty()));
}

#[test]
fn an_unowned_failing_mr_is_its_own_waiting_card() {
    let url = "https://x.example.com/9";
    let s = snapshot(json!({"unowned_mrs": [failing(url)]}));
    let board = board(Some(&s), &[]);
    let id = format!("mr-{}", short_hash(url));
    let card = find(&board, &id);
    assert!(matches!(card.subject, Subject::Mr(_)));
    assert!(in_waiting(&board, &id));
    assert!(has(card, Why::CiFailing));
    assert!(card.members.is_empty());
    assert_eq!(mr_urls(card), [url]);
}

#[test]
fn a_ready_mr_makes_ready_to_merge_even_with_a_live_member() {
    let url = "https://x.example.com/1";
    let s = snapshot(json!({"sessions": [owning(busy("s-1"), vec![ready(url)])]}));
    let board = board(Some(&s), &[]);
    let card = find(&board, "session-s-1");
    assert!(has(card, Why::ReadyToMerge));
    assert!(in_waiting(&board, "session-s-1"));
}

#[test]
fn an_unready_mr_is_not_ready_to_merge() {
    let s = snapshot(json!({
        "unowned_mrs": [mr_json("https://x.example.com/1", "success", false, false)]
    }));
    let board = board(Some(&s), &[]);
    assert!(board.waiting.is_empty());
    assert_eq!(board.backlog.len(), 1);
}

#[test]
fn a_manual_todo_with_a_busy_session_is_waiting() {
    let s = snapshot(json!({
        "sessions": [tasked(busy("s-1"), "Pay the bill")],
        "todos": [tagged(todo("Pay the bill", "doing"), "manual")]
    }));
    let board = board(Some(&s), &[]);
    let id = format!("todo-{}", short_hash("Pay the bill"));
    let card = find(&board, &id);
    assert!(in_waiting(&board, &id));
    assert!(has(card, Why::ManualStep));
    assert!(board.working.is_empty());
}

#[test]
fn a_manual_todo_that_is_done_is_not_a_manual_step() {
    let s = snapshot(json!({
        "done_todos": [tagged(todo("Pay the bill", "done"), "manual")]
    }));
    let board = board(Some(&s), &[]);
    let id = format!("todo-{}", short_hash("Pay the bill"));
    assert!(find(&board, &id).why.is_empty());
    assert!(in_done(&board, &id));
}

#[test]
fn a_todo_without_the_manual_tag_is_not_a_manual_step() {
    let s = snapshot(json!({"todos": [tagged(todo("Plain", "todo"), "later")]}));
    let board = board(Some(&s), &[]);
    assert!(board.waiting.is_empty());
    assert_eq!(board.backlog.len(), 1);
}

#[test]
fn todos_sort_in_backlog_with_doing_first_and_dedup_by_text() {
    let s = snapshot(json!({
        "todos": [
            todo("first", "todo"),
            todo("second", "doing"),
            todo("first", "todo"),
            todo("third", "todo")
        ],
        "done_todos": [todo("third", "done")]
    }));
    let board = board(Some(&s), &[]);
    let hash = |t: &str| format!("todo-{}", short_hash(t));
    assert_eq!(
        column_ids(&board.backlog),
        [hash("second"), hash("first"), hash("third")]
    );
}

#[test]
fn a_done_todo_without_sessions_is_in_done_in_creation_order() {
    let s = snapshot(json!({
        "done_todos": [todo("one", "done"), todo("two", "done")],
        "done_sessions": [session("s-3", "done", false)]
    }));
    let board = board(Some(&s), &[]);
    let hash = |t: &str| format!("todo-{}", short_hash(t));
    assert_eq!(
        column_ids(&board.done),
        [hash("one"), hash("two"), "session-s-3".to_string()]
    );
}

#[test]
fn a_card_with_a_done_member_and_a_live_one_is_working() {
    let s = snapshot(json!({
        "sessions": [reporting(busy("s-worker"), "s-parent")],
        "done_sessions": [session("s-parent", "done", false)],
        "todos": [todo("job", "doing")]
    }));
    let board = board(Some(&s), &[]);
    assert_eq!(board.working.len(), 1);
    assert!(board.done.is_empty());
}

#[test]
fn a_question_with_no_session_from_the_mate_lands_on_the_mate_card() {
    let s = snapshot(json!({"sessions": [mate("mate-1"), reporting(busy("s-a"), "mate-1")]}));
    let waiting = [asking("q1", "mate-1", vec![question("Which", None)])];
    let board = board(Some(&s), &waiting);
    let card = find(&board, "session-mate-1");
    assert!(in_waiting(&board, "session-mate-1"));
    assert!(has(card, Why::Question));
    assert_eq!(card.asked.len(), 1);
    assert_eq!(card.asked[0].question.question, "Which");
    assert_eq!(card.asked[0].waiting.id, "q1");
    assert!(find(&board, "session-s-a").asked.is_empty());
}

#[test]
fn a_question_with_a_session_goes_to_that_sessions_card() {
    let s = snapshot(json!({"sessions": [busy("s-a"), busy("s-b")]}));
    let waiting = [asking("q1", "s-a", vec![question("Which", Some("s-b"))])];
    let board = board(Some(&s), &waiting);
    assert_eq!(find(&board, "session-s-b").asked.len(), 1);
    assert!(find(&board, "session-s-a").asked.is_empty());
    assert!(in_waiting(&board, "session-s-b"));
}

#[test]
fn a_question_for_a_worker_lands_on_the_root_card() {
    let s = snapshot(json!({
        "sessions": [busy("s-parent"), reporting(busy("s-worker"), "s-parent")]
    }));
    let waiting = [asking("q1", "s-worker", vec![question("Which", None)])];
    let board = board(Some(&s), &waiting);
    assert_eq!(find(&board, "session-s-parent").asked.len(), 1);
    assert!(all(&board).iter().all(|c| c.id != "session-s-worker"));
}

#[test]
fn a_question_for_an_unknown_session_gets_an_orphan_card() {
    let s = snapshot(json!({"sessions": [busy("s-a")]}));
    let waiting = [asking("q1", "s-a", vec![question("Which", Some("ghost"))])];
    let board = board(Some(&s), &waiting);
    let card = find(&board, "orphan-ghost");
    assert!(matches!(card.subject, Subject::Orphan("ghost")));
    assert!(in_waiting(&board, "orphan-ghost"));
    assert_eq!(card.asked.len(), 1);
    assert!(card.members.is_empty());
}

#[test]
fn several_questions_for_one_owner_share_a_card() {
    let s = snapshot(json!({"sessions": [busy("s-a")]}));
    let waiting = [
        asking(
            "q1",
            "s-a",
            vec![question("One", None), question("Two", None)],
        ),
        asking("q2", "s-a", vec![question("Three", None)]),
    ];
    let board = board(Some(&s), &waiting);
    assert_eq!(find(&board, "session-s-a").asked.len(), 3);
    assert_eq!(board.waiting.len(), 1);
}

#[test]
fn a_plan_review_lands_on_its_sessions_card_or_an_orphan() {
    let s = snapshot(json!({"sessions": [busy("s-a")]}));
    let waiting = [planning("p1", "s-a"), planning("p2", "ghost")];
    let board = board(Some(&s), &waiting);
    let card = find(&board, "session-s-a");
    assert!(has(card, Why::PlanReview));
    assert_eq!(
        card.plans.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(),
        ["p1"]
    );
    assert!(in_waiting(&board, "session-s-a"));
    let orphan = find(&board, "orphan-ghost");
    assert!(has(orphan, Why::PlanReview));
    assert_eq!(orphan.plans.len(), 1);
}

#[test]
fn a_card_with_a_question_and_a_plan_lists_why_in_priority_order() {
    let s = snapshot(json!({"sessions": [busy("s-a")]}));
    let waiting = [
        planning("p1", "s-a"),
        asking("q1", "s-a", vec![question("Which", None)]),
    ];
    let board = board(Some(&s), &waiting);
    let card = find(&board, "session-s-a");
    assert!(has(card, Why::Question) && has(card, Why::PlanReview));
    assert!(card.why.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn a_review_request_with_its_reviewing_session_is_one_card() {
    let url = "https://x.example.com/g/o/-/merge_requests/4";
    let s = snapshot(json!({
        "sessions": [busy("s-rev")],
        "review_requests": [request(url, false, busy("s-rev"))]
    }));
    let board = board(Some(&s), &[]);
    let id = format!("request-{}", short_hash(url));
    let card = find(&board, &id);
    assert_eq!(all(&board).len(), 1);
    assert!(matches!(card.subject, Subject::Request(_)));
    assert_eq!(member_names(card), ["s-rev"]);
    assert!(has(card, Why::ReviewRequested));
    assert!(in_waiting(&board, &id));
}

#[test]
fn a_review_request_without_a_session_is_waiting_and_a_draft_one_is_not() {
    let live = "https://x.example.com/g/o/-/merge_requests/4";
    let draft = "https://x.example.com/g/o/-/merge_requests/5";
    let s = snapshot(json!({
        "review_requests": [
            request(live, false, Value::Null),
            request(draft, true, Value::Null)
        ]
    }));
    let board = board(Some(&s), &[]);
    let live_id = format!("request-{}", short_hash(live));
    let draft_id = format!("request-{}", short_hash(draft));
    assert!(in_waiting(&board, &live_id));
    assert!(in_backlog(&board, &draft_id));
    assert!(find(&board, &draft_id).why.is_empty());
}

#[test]
fn mrs_list_the_subject_mr_first_then_the_members_mrs_in_member_order() {
    let s = snapshot(json!({
        "sessions": [
            owning(tasked(busy("s-parent"), "job"), vec![ready("https://x.example.com/1"), ready("https://x.example.com/2")]),
            owning(reporting(busy("s-worker"), "s-parent"), vec![ready("https://x.example.com/3")])
        ],
        "todos": [todo("job", "doing")]
    }));
    let board = board(Some(&s), &[]);
    let card = find(&board, &format!("todo-{}", short_hash("job")));
    assert_eq!(
        mr_urls(card),
        [
            "https://x.example.com/1",
            "https://x.example.com/2",
            "https://x.example.com/3"
        ]
    );
}

#[test]
fn ids_follow_the_subject_kind() {
    let mr_url = "https://x.example.com/mr";
    let req_url = "https://x.example.com/req";
    let s = snapshot(json!({
        "sessions": [busy("s-1")],
        "unowned_mrs": [ready(mr_url)],
        "review_requests": [request(req_url, false, Value::Null)],
        "todos": [todo("a todo", "todo")]
    }));
    let board = board(Some(&s), &[]);
    let mut got = ids(&all(&board));
    got.sort();
    let mut want = vec![
        format!("todo-{}", short_hash("a todo")),
        "session-s-1".to_string(),
        format!("request-{}", short_hash(req_url)),
        format!("mr-{}", short_hash(mr_url)),
    ];
    want.sort();
    assert_eq!(got, want);
}

#[test]
fn waiting_cards_sort_by_their_lowest_why() {
    let s = snapshot(json!({
        "unowned_mrs": [ready("https://x.example.com/1")],
        "review_requests": [request("https://x.example.com/2", false, Value::Null)],
        "sessions": [busy("s-a")]
    }));
    let waiting = [asking("q1", "s-a", vec![question("Which", None)])];
    let board = board(Some(&s), &waiting);
    let lowest = board
        .waiting
        .iter()
        .map(|c| c.why.iter().min().copied().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(board.waiting.len(), 3);
    assert!(lowest.windows(2).all(|w| w[0] <= w[1]));
    assert_eq!(board.waiting[0].id, "session-s-a");
}

#[test]
fn equal_why_keeps_creation_order() {
    let s = snapshot(json!({
        "unowned_mrs": [ready("https://x.example.com/1"), ready("https://x.example.com/2")]
    }));
    let board = board(Some(&s), &[]);
    let id = |u: &str| format!("mr-{}", short_hash(u));
    assert_eq!(
        column_ids(&board.waiting),
        [id("https://x.example.com/1"), id("https://x.example.com/2")]
    );
}

#[test]
fn waiting_cards_of_every_subject_sort_by_why_then_creation_order() {
    let req = "https://x.example.com/req";
    let mr = "https://x.example.com/mr";
    let s = snapshot(json!({
        "todos": [tagged(todo("manual job", "todo"), "manual")],
        "sessions": [owning(idle("s-1"), vec![failing("https://x.example.com/own")])],
        "review_requests": [request(req, false, Value::Null)],
        "unowned_mrs": [failing(mr)]
    }));
    let waiting = [planning("p1", "ghost")];
    let board = board(Some(&s), &waiting);
    let lowest = board
        .waiting
        .iter()
        .map(|c| c.why.iter().min().copied().unwrap())
        .collect::<Vec<_>>();
    assert!(lowest.windows(2).all(|w| w[0] <= w[1]));
    assert_eq!(
        column_ids(&board.waiting).len(),
        5,
        "{:?}",
        column_ids(&board.waiting)
    );
    assert_eq!(
        column_ids(&board.waiting),
        [
            "orphan-ghost".to_string(),
            "session-s-1".to_string(),
            format!("mr-{}", short_hash(mr)),
            format!("request-{}", short_hash(req)),
            format!("todo-{}", short_hash("manual job")),
        ]
    );
}
