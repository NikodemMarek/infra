mod common;

use common::Env;
use serde::Serialize;
use serde_json::{json, Value};

const GL_URL: &str = "https://gitlab.example.com/g/p/-/merge_requests/7";
const GH_URL: &str = "https://github.com/o/r/pull/3";
const GL_DRAFTS: &str = "projects/g%2Fp/merge_requests/7/draft_notes";
const GL_STATE: &str = "gitlab.example.com/g/p/7.json";
const GH_STATE: &str = "github.com/o/r/3.json";
const NOT_OWNED: &str = "not created by forge or was edited since";

fn gl() -> Env {
    Env::outside().cred(&["gitlab.example.com"])
}

fn gh() -> Env {
    Env::outside().cred(&["github.com"])
}

#[derive(Serialize)]
struct Draft {
    id: String,
    body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<u64>,
}

fn draft(id: &str, body: &str) -> Draft {
    Draft {
        id: id.into(),
        body: body.into(),
        path: None,
        line: None,
    }
}

impl Draft {
    fn at(mut self, path: &str, line: u64) -> Draft {
        self.path = Some(path.into());
        self.line = Some(line);
        self
    }
}

fn fnv1a(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

fn expected_own(mut drafts: Vec<Draft>, own: &[&str]) -> Value {
    drafts.sort_by(|a, b| a.id.cmp(&b.id));
    let list = serde_json::to_string(&drafts).unwrap();
    let digest = fnv1a(list.as_bytes());
    let mut v: Value = serde_json::from_str(&list).unwrap();
    for d in v.as_array_mut().unwrap() {
        let is_own = own.contains(&d["id"].as_str().unwrap());
        d["own"] = json!(is_own);
    }
    json!({"digest": digest, "drafts": v})
}

fn body(call: &Value) -> Value {
    serde_json::from_str(call["body"].as_str().unwrap()).unwrap()
}

fn body_op(call: &Value) -> Option<String> {
    let b: Value = serde_json::from_str(call["body"].as_str()?).ok()?;
    b.get("operationName")?.as_str().map(String::from)
}

fn writes(e: &Env) -> Vec<Value> {
    e.api_calls()
        .into_iter()
        .filter(|c| c["method"] != "GET")
        .filter(|c| body_op(c).as_deref() != Some("Review"))
        .collect()
}

fn ops_of(e: &Env, op: &str) -> Vec<Value> {
    writes(e)
        .into_iter()
        .filter(|c| body_op(c).as_deref() == Some(op))
        .collect()
}

fn no_publish(e: &Env) {
    for c in e.api_calls() {
        let text = format!("{} {}", c["path"], c["body"]);
        assert!(!text.contains("publish"), "publish call: {text}");
        assert!(
            !text.contains("submitPullRequestReview"),
            "submit call: {text}"
        );
    }
}

fn state_path(e: &Env, rel: &str) -> std::path::PathBuf {
    e.dir.join("home/.local/state/forge/drafts").join(rel)
}

fn state(e: &Env, rel: &str) -> Value {
    match std::fs::read_to_string(state_path(e, rel)) {
        Ok(s) => serde_json::from_str(&s).unwrap(),
        Err(_) => Value::Null,
    }
}

fn seed(e: &Env, rel: &str, v: Value) {
    seed_raw(e, rel, &v.to_string());
}

fn seed_raw(e: &Env, rel: &str, content: &str) {
    let p = state_path(e, rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, content).unwrap();
}

fn drafts_of(e: &Env, url: &str) -> Value {
    e.forge(&["pr", "drafts", url]).json()
}

fn gl_notes(notes: &[(u64, &str)]) -> Value {
    Value::Array(
        notes
            .iter()
            .map(|(i, n)| json!({"id": i, "note": n}))
            .collect(),
    )
}

fn gl_env() -> Env {
    let mut e = gl();
    e.route(&format!("GET {GL_DRAFTS}"), json!([]));
    e.route(
        &format!("POST {GL_DRAFTS}"),
        json!({"id": 1, "note": "mine"}),
    );
    let out = e.forge_stdin(&["pr", "review", GL_URL], r#"{"summary":"mine"}"#);
    assert_eq!(out.json(), json!({"url": GL_URL, "drafts": 1}));
    e.route(
        &format!("GET {GL_DRAFTS}"),
        gl_notes(&[(1, "mine"), (2, "user")]),
    );
    e
}

fn gl_edit(e: &Env, id: &str, input: &str) -> common::Out {
    e.forge_stdin(&["pr", "draft", "edit", GL_URL, id], input)
}

fn gl_delete(e: &Env, id: &str) -> common::Out {
    e.forge(&["pr", "draft", "delete", GL_URL, id])
}

#[test]
fn gitlab_review_records_created_draft() {
    let e = gl_env();
    assert_eq!(state(&e, GL_STATE), json!({"1": "mine"}));
}

#[test]
fn gitlab_drafts_marks_own() {
    let e = gl_env();
    let want = expected_own(vec![draft("1", "mine"), draft("2", "user")], &["1"]);
    assert_eq!(drafts_of(&e, GL_URL), want);
}

#[test]
fn gitlab_drafts_prunes_vanished_records() {
    let mut e = gl();
    seed(&e, GL_STATE, json!({"1": "mine", "5": "gone"}));
    e.route(&format!("GET {GL_DRAFTS}"), gl_notes(&[(1, "mine")]));
    let want = expected_own(vec![draft("1", "mine")], &["1"]);
    assert_eq!(drafts_of(&e, GL_URL), want);
    assert_eq!(state(&e, GL_STATE), json!({"1": "mine"}));
}

#[test]
fn gitlab_body_changed_since_record_is_not_own() {
    let mut e = gl_env();
    e.route(
        &format!("GET {GL_DRAFTS}"),
        gl_notes(&[(1, "mine changed"), (2, "user")]),
    );
    let want = expected_own(vec![draft("1", "mine changed"), draft("2", "user")], &[]);
    assert_eq!(drafts_of(&e, GL_URL), want);
}

#[test]
fn gitlab_edit_own_draft() {
    let mut e = gl_env();
    e.route(
        &format!("PUT {GL_DRAFTS}/1"),
        json!({"id": 1, "note": "mine edited"}),
    );
    let out = gl_edit(&e, "1", "mine edited");
    assert_eq!(
        out.json(),
        json!({"id": "1", "body": "mine edited", "own": true})
    );
    let w = writes(&e);
    assert_eq!(w.len(), 2);
    assert_eq!(w[1]["method"], "PUT");
    assert_eq!(w[1]["path"], format!("{GL_DRAFTS}/1"));
    assert_eq!(body(&w[1]), json!({"note": "mine edited"}));
    assert_eq!(state(&e, GL_STATE), json!({"1": "mine edited"}));
    no_publish(&e);

    e.route(
        &format!("GET {GL_DRAFTS}"),
        gl_notes(&[(1, "mine edited"), (2, "user")]),
    );
    let want = expected_own(vec![draft("1", "mine edited"), draft("2", "user")], &["1"]);
    assert_eq!(drafts_of(&e, GL_URL), want);
}

#[test]
fn gitlab_edit_escapes_slash_commands() {
    let mut e = gl_env();
    e.route(
        &format!("PUT {GL_DRAFTS}/1"),
        json!({"id": 1, "note": "\\/merge\n```\n/ok\n```"}),
    );
    gl_edit(&e, "1", "/merge\n```\n/ok\n```").json();
    let w = writes(&e);
    assert_eq!(body(&w[1]), json!({"note": "\\/merge\n```\n/ok\n```"}));
    assert_eq!(state(&e, GL_STATE), json!({"1": "\\/merge\n```\n/ok\n```"}));
}

#[test]
fn gitlab_delete_own_draft() {
    let mut e = gl_env();
    e.route(&format!("DELETE {GL_DRAFTS}/1"), json!({"__text": ""}));
    let out = gl_delete(&e, "1");
    assert_eq!(out.json(), json!({"deleted": "1"}));
    let w = writes(&e);
    assert_eq!(w.len(), 2);
    assert_eq!(w[1]["method"], "DELETE");
    assert_eq!(w[1]["path"], format!("{GL_DRAFTS}/1"));
    assert!(
        !state_path(&e, GL_STATE).exists(),
        "empty state file remains"
    );
    no_publish(&e);
}

#[test]
fn gitlab_edit_and_delete_refused_when_body_changed() {
    let mut e = gl_env();
    e.route(
        &format!("GET {GL_DRAFTS}"),
        gl_notes(&[(1, "mine changed"), (2, "user")]),
    );
    let before = writes(&e).len();
    let out = gl_edit(&e, "1", "new");
    out.fails();
    assert!(out.stderr.contains(NOT_OWNED), "{}", out.stderr);
    let out = gl_delete(&e, "1");
    out.fails();
    assert!(out.stderr.contains(NOT_OWNED), "{}", out.stderr);
    assert_eq!(writes(&e).len(), before);
}

#[test]
fn gitlab_edit_and_delete_refused_for_user_draft() {
    let e = gl_env();
    let before = writes(&e).len();
    let out = gl_edit(&e, "2", "new");
    out.fails();
    assert!(out.stderr.contains(NOT_OWNED), "{}", out.stderr);
    let out = gl_delete(&e, "2");
    out.fails();
    assert!(out.stderr.contains(NOT_OWNED), "{}", out.stderr);
    assert_eq!(writes(&e).len(), before);
}

#[test]
fn gitlab_unknown_draft_id() {
    let e = gl_env();
    let before = writes(&e).len();
    let out = gl_edit(&e, "99", "new");
    out.fails();
    assert!(out.stderr.contains("no draft 99"), "{}", out.stderr);
    let out = gl_delete(&e, "99");
    out.fails();
    assert!(out.stderr.contains("no draft 99"), "{}", out.stderr);
    assert_eq!(writes(&e).len(), before);
}

#[test]
fn gitlab_edit_blank_body_fails() {
    let e = gl_env();
    let before = writes(&e).len();
    gl_edit(&e, "1", " \n").fails();
    assert_eq!(writes(&e).len(), before);
}

fn gh_node(summary: &str, comments: &[(&str, &str)]) -> Value {
    let nodes: Vec<Value> = comments
        .iter()
        .map(|(id, b)| json!({"id": id, "body": b, "path": "a.rs", "line": 5, "replyTo": null}))
        .collect();
    let total = nodes.len();
    json!({"id": "PRR_P", "body": summary, "viewerDidAuthor": true,
           "commit": {"oid": "abc"}, "comments": {"totalCount": total, "nodes": nodes}})
}

fn gh_lookup(reviews: Vec<Value>) -> Value {
    json!({"data": {"repository": {"pullRequest": {
    "id": "PR_1",
    "headRefOid": "abc",
    "reviews": {"nodes": reviews},
    "reviewThreads": {"nodes": [
        {"id": "PRRT_a", "comments": {"nodes": [{"fullDatabaseId": "3000000001"}]}},
        {"id": "PRRT_b", "comments": {"nodes": [{"fullDatabaseId": "3000000002"}]}}
    ]}}}}})
}

fn gh_set(e: &mut Env, summary: &str, comments: &[(&str, &str)]) {
    e.route(
        "POST graphql Review",
        gh_lookup(vec![gh_node(summary, comments)]),
    );
}

fn add_review(id: &str) -> Value {
    json!({"data": {"addPullRequestReview": {"pullRequestReview": {"id": id, "body": ""}}}})
}

fn add_thread(id: &str, b: &str) -> Value {
    json!({"data": {"addPullRequestReviewThread": {"thread": {"comments": {"nodes": [{"id": id, "body": b}]}}}}})
}

fn gh_env() -> Env {
    let mut e = gh();
    e.route("POST graphql Review", gh_lookup(vec![]));
    e.route("POST graphql AddReview", add_review("PRR_P"));
    e.route("POST graphql UpdateReview", update_review("sum"));
    e.route("POST graphql AddThread", add_thread("PRRC_1", "mine"));
    let input =
        json!({"summary": "sum", "comments": [{"path": "a.rs", "line": 5, "body": "mine"}]})
            .to_string();
    let out = e.forge_stdin(&["pr", "review", GH_URL], &input);
    assert_eq!(out.json(), json!({"url": GH_URL, "drafts": 2}));
    gh_set(&mut e, "sum", &[("PRRC_1", "mine"), ("PRRC_2", "user")]);
    e
}

fn gh_edit(e: &Env, id: &str, input: &str) -> common::Out {
    e.forge_stdin(&["pr", "draft", "edit", GH_URL, id], input)
}

fn gh_delete(e: &Env, id: &str) -> common::Out {
    e.forge(&["pr", "draft", "delete", GH_URL, id])
}

fn update_comment(id: &str, b: &str) -> Value {
    json!({"data": {"updatePullRequestReviewComment": {"pullRequestReviewComment": {"id": id, "body": b}}}})
}

fn update_review(b: &str) -> Value {
    json!({"data": {"updatePullRequestReview": {"pullRequestReview": {"id": "PRR_P", "body": b}}}})
}

#[test]
fn github_review_create_path_records_mutation_results_only() {
    let mut e = gh();
    e.route("POST graphql Review", gh_lookup(vec![]));
    e.route("POST graphql AddReview", add_review("PRR_P"));
    e.route("POST graphql UpdateReview", update_review("sum"));
    e.route("POST graphql AddThread", add_thread("PRRC_1", "mine"));
    let input =
        json!({"summary": "sum", "comments": [{"path": "a.rs", "line": 5, "body": "mine"}]})
            .to_string();
    e.forge_stdin(&["pr", "review", GH_URL], &input).json();
    let lookups = e
        .api_calls()
        .iter()
        .filter(|c| body_op(c).as_deref() == Some("Review"))
        .count();
    assert_eq!(lookups, 1);
    assert_eq!(
        state(&e, GH_STATE),
        json!({"PRR_P": "sum", "PRRC_1": "mine"})
    );
}

#[test]
fn github_review_append_path_records_mutation_results() {
    let mut e = gh();
    e.route("POST graphql Review", gh_lookup(vec![gh_node("", &[])]));
    e.route("POST graphql UpdateReview", update_review("new"));
    e.route(
        "POST graphql AddThread",
        json!({"data": {"addPullRequestReviewThread": {"thread": {"comments": {"nodes": [{"id": "PRRC_N", "body": "c1"}]}}}}}),
    );
    e.route(
        "POST graphql AddReply",
        json!({"data": {"addPullRequestReviewThreadReply": {"comment": {"id": "PRRC_R", "body": "r"}}}}),
    );
    let input = json!({
        "summary": "new",
        "comments": [{"path": "a.rs", "line": 5, "body": "c1"}],
        "replies": [{"thread": "3000000002", "body": "r"}]
    })
    .to_string();
    let out = e.forge_stdin(&["pr", "review", GH_URL], &input);
    assert_eq!(out.json()["drafts"], 3);
    assert_eq!(
        state(&e, GH_STATE),
        json!({"PRR_P": "new", "PRRC_N": "c1", "PRRC_R": "r"})
    );
}

#[test]
fn github_drafts_marks_own() {
    let e = gh_env();
    let want = expected_own(
        vec![
            draft("PRR_P", "sum"),
            draft("PRRC_1", "mine").at("a.rs", 5),
            draft("PRRC_2", "user").at("a.rs", 5),
        ],
        &["PRR_P", "PRRC_1"],
    );
    assert_eq!(drafts_of(&e, GH_URL), want);
}

#[test]
fn github_drafts_prunes_vanished_records() {
    let mut e = gh();
    seed(&e, GH_STATE, json!({"PRRC_1": "mine", "PRRC_X": "gone"}));
    gh_set(&mut e, "", &[("PRRC_1", "mine")]);
    let want = expected_own(vec![draft("PRRC_1", "mine").at("a.rs", 5)], &["PRRC_1"]);
    assert_eq!(drafts_of(&e, GH_URL), want);
    assert_eq!(state(&e, GH_STATE), json!({"PRRC_1": "mine"}));
}

#[test]
fn github_edit_own_comment() {
    let mut e = gh_env();
    e.route(
        "POST graphql UpdateComment",
        update_comment("PRRC_1", "mine edited"),
    );
    let out = gh_edit(&e, "PRRC_1", "mine edited").json();
    assert_eq!(out["id"], "PRRC_1");
    assert_eq!(out["body"], "mine edited");
    assert_eq!(out["own"], true);
    let calls = ops_of(&e, "UpdateComment");
    assert_eq!(calls.len(), 1);
    let vars = body(&calls[0])["variables"].to_string();
    assert!(
        vars.contains("PRRC_1") && vars.contains("mine edited"),
        "{vars}"
    );
    assert_eq!(
        state(&e, GH_STATE),
        json!({"PRR_P": "sum", "PRRC_1": "mine edited"})
    );
    no_publish(&e);

    gh_set(
        &mut e,
        "sum",
        &[("PRRC_1", "mine edited"), ("PRRC_2", "user")],
    );
    let want = expected_own(
        vec![
            draft("PRR_P", "sum"),
            draft("PRRC_1", "mine edited").at("a.rs", 5),
            draft("PRRC_2", "user").at("a.rs", 5),
        ],
        &["PRR_P", "PRRC_1"],
    );
    assert_eq!(drafts_of(&e, GH_URL), want);
}

#[test]
fn github_edit_own_summary_uses_update_review() {
    let mut e = gh_env();
    let before = ops_of(&e, "UpdateReview").len();
    e.route("POST graphql UpdateReview", update_review("sum edited"));
    let out = gh_edit(&e, "PRR_P", "sum edited").json();
    assert_eq!(out["id"], "PRR_P");
    assert_eq!(out["body"], "sum edited");
    assert_eq!(out["own"], true);
    assert_eq!(ops_of(&e, "UpdateReview").len(), before + 1);
    assert_eq!(ops_of(&e, "UpdateComment").len(), 0);
    assert_eq!(
        state(&e, GH_STATE),
        json!({"PRR_P": "sum edited", "PRRC_1": "mine"})
    );
    no_publish(&e);
}

#[test]
fn github_delete_own_comment() {
    let mut e = gh_env();
    e.route(
        "POST graphql DeleteComment",
        json!({"data": {"deletePullRequestReviewComment": {"pullRequestReviewComment": {"id": "PRRC_1"}}}}),
    );
    let out = gh_delete(&e, "PRRC_1");
    assert_eq!(out.json(), json!({"deleted": "PRRC_1"}));
    let calls = ops_of(&e, "DeleteComment");
    assert_eq!(calls.len(), 1);
    assert!(body(&calls[0])["variables"].to_string().contains("PRRC_1"));
    assert_eq!(state(&e, GH_STATE), json!({"PRR_P": "sum"}));
    no_publish(&e);
}

#[test]
fn github_delete_own_summary_blanks_review_body() {
    let mut e = gh_env();
    let before = ops_of(&e, "UpdateReview").len();
    e.route("POST graphql UpdateReview", update_review(""));
    let out = gh_delete(&e, "PRR_P");
    assert_eq!(out.json(), json!({"deleted": "PRR_P"}));
    let calls = ops_of(&e, "UpdateReview");
    assert_eq!(calls.len(), before + 1);
    let vars = body(&calls[before])["variables"].clone();
    assert_eq!(vars["body"], "");
    assert!(vars.to_string().contains("PRR_P"));
    assert_eq!(ops_of(&e, "DeleteComment").len(), 0);
    assert_eq!(state(&e, GH_STATE), json!({"PRRC_1": "mine"}));
    no_publish(&e);
}

#[test]
fn github_edit_and_delete_refused_when_body_changed() {
    let mut e = gh_env();
    gh_set(
        &mut e,
        "sum",
        &[("PRRC_1", "mine changed"), ("PRRC_2", "user")],
    );
    let before = writes(&e).len();
    let out = gh_edit(&e, "PRRC_1", "new");
    out.fails();
    assert!(out.stderr.contains(NOT_OWNED), "{}", out.stderr);
    let out = gh_delete(&e, "PRRC_1");
    out.fails();
    assert!(out.stderr.contains(NOT_OWNED), "{}", out.stderr);
    assert_eq!(writes(&e).len(), before);
}

#[test]
fn github_edit_and_delete_refused_for_user_draft() {
    let e = gh_env();
    let before = writes(&e).len();
    let out = gh_edit(&e, "PRRC_2", "new");
    out.fails();
    assert!(out.stderr.contains(NOT_OWNED), "{}", out.stderr);
    let out = gh_delete(&e, "PRRC_2");
    out.fails();
    assert!(out.stderr.contains(NOT_OWNED), "{}", out.stderr);
    assert_eq!(writes(&e).len(), before);
}

#[test]
fn github_unknown_draft_id() {
    let e = gh_env();
    let before = writes(&e).len();
    let out = gh_edit(&e, "PRRC_99", "new");
    out.fails();
    assert!(out.stderr.contains("no draft PRRC_99"), "{}", out.stderr);
    let out = gh_delete(&e, "PRRC_99");
    out.fails();
    assert!(out.stderr.contains("no draft PRRC_99"), "{}", out.stderr);
    assert_eq!(writes(&e).len(), before);
}

#[test]
fn github_edit_blank_body_fails() {
    let e = gh_env();
    let before = writes(&e).len();
    gh_edit(&e, "PRRC_1", "\n").fails();
    assert_eq!(writes(&e).len(), before);
}

#[test]
fn state_is_one_file_per_mr() {
    let mut e = gl_env();
    assert!(state_path(&e, GL_STATE).is_file());
    e.route(&format!("GET {GL_DRAFTS}"), json!([]));
    drafts_of(&e, GL_URL);
    assert!(!state_path(&e, GL_STATE).exists());
}

#[test]
fn gitlab_submit_partial_failure_records_created() {
    let mut e = gl();
    e.route(&format!("GET {GL_DRAFTS}"), json!([]));
    e.route_seq(
        &format!("POST {GL_DRAFTS}"),
        vec![json!({"id": 1, "note": "a"}), json!({"__error": "boom"})],
    );
    e.route(
        "GET projects/g%2Fp/merge_requests/7/discussions?per_page=100",
        json!([{"id": "d1", "individual_note": false, "notes": []}]),
    );
    let input = json!({"summary": "a", "replies": [{"thread": "d1", "body": "b"}]}).to_string();
    e.forge_stdin(&["pr", "review", GL_URL], &input).fails();
    assert_eq!(state(&e, GL_STATE), json!({"1": "a"}));
}

#[test]
fn github_submit_partial_failure_records_created() {
    let mut e = gh();
    e.route("POST graphql Review", gh_lookup(vec![]));
    e.route("POST graphql AddReview", add_review("PRR_P"));
    e.route("POST graphql UpdateReview", update_review("sum"));
    e.route("POST graphql AddThread", json!({"__error": "boom"}));
    let input =
        json!({"summary": "sum", "comments": [{"path": "a.rs", "line": 5, "body": "mine"}]})
            .to_string();
    e.forge_stdin(&["pr", "review", GH_URL], &input).fails();
    assert_eq!(state(&e, GH_STATE), json!({"PRR_P": "sum"}));
}

#[test]
fn github_edit_and_delete_refused_for_user_written_summary() {
    let mut e = gh();
    gh_set(&mut e, "user wrote this", &[("PRRC_2", "user")]);
    e.route("POST graphql UpdateReview", update_review("x"));
    let out = gh_edit(&e, "PRR_P", "new");
    out.fails();
    assert!(out.stderr.contains(NOT_OWNED), "{}", out.stderr);
    let out = gh_delete(&e, "PRR_P");
    out.fails();
    assert!(out.stderr.contains(NOT_OWNED), "{}", out.stderr);
    assert_eq!(ops_of(&e, "UpdateReview").len(), 0);
    assert!(writes(&e).is_empty(), "{:?}", writes(&e));
}

fn set_mode(p: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn gitlab_submit_save_failure_says_not_recorded() {
    let mut e = gl();
    e.route(&format!("GET {GL_DRAFTS}"), json!([]));
    e.route(
        &format!("POST {GL_DRAFTS}"),
        json!({"id": 1, "note": "mine"}),
    );
    let dir = state_path(&e, GL_STATE).parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&dir).unwrap();
    set_mode(&dir, 0o555);
    let out = e.forge_stdin(&["pr", "review", GL_URL], r#"{"summary":"mine"}"#);
    set_mode(&dir, 0o755);
    out.fails();
    assert!(
        out.stderr.contains("created but not recorded"),
        "{}",
        out.stderr
    );
}

#[test]
fn gitlab_edit_save_failure_says_not_recorded() {
    let mut e = gl_env();
    e.route(
        &format!("PUT {GL_DRAFTS}/1"),
        json!({"id": 1, "note": "mine edited"}),
    );
    let file = state_path(&e, GL_STATE);
    let dir = file.parent().unwrap().to_path_buf();
    set_mode(&file, 0o444);
    set_mode(&dir, 0o555);
    let out = gl_edit(&e, "1", "mine edited");
    set_mode(&dir, 0o755);
    set_mode(&file, 0o644);
    out.fails();
    assert!(
        out.stderr.contains("edited but not recorded"),
        "{}",
        out.stderr
    );
}

#[test]
fn corrupt_state_fails_before_any_write() {
    let mut e = gl();
    seed_raw(&e, GL_STATE, "not json");
    e.route(&format!("GET {GL_DRAFTS}"), gl_notes(&[(1, "mine")]));
    e.route(&format!("POST {GL_DRAFTS}"), json!({"id": 3, "note": "x"}));
    e.route(
        &format!("PUT {GL_DRAFTS}/1"),
        json!({"id": 1, "note": "new"}),
    );
    e.route(&format!("DELETE {GL_DRAFTS}/1"), json!({"__text": ""}));
    e.forge_stdin(&["pr", "review", GL_URL], r#"{"summary":"x"}"#)
        .fails();
    gl_edit(&e, "1", "new").fails();
    gl_delete(&e, "1").fails();
    assert!(writes(&e).is_empty(), "{:?}", writes(&e));

    let mut e = gh();
    seed_raw(&e, GH_STATE, "not json");
    gh_set(&mut e, "sum", &[("PRRC_1", "mine")]);
    e.route("POST graphql AddReview", add_review("PRR_P"));
    e.route("POST graphql UpdateReview", update_review("x"));
    e.route(
        "POST graphql UpdateComment",
        update_comment("PRRC_1", "new"),
    );
    e.forge_stdin(&["pr", "review", GH_URL], r#"{"summary":"x"}"#)
        .fails();
    gh_edit(&e, "PRRC_1", "new").fails();
    assert!(writes(&e).is_empty(), "{:?}", writes(&e));
}
