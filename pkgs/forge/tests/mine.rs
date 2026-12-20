mod common;

use common::Env;
use serde_json::{json, Value};

const GL: &str = "gitlab.example.com";
const GL_LIST: &str =
    "GET merge_requests?scope=created_by_me&state=opened&order_by=updated_at&per_page=100";
const GH_SEARCH: &str =
    "GET search/issues?q=is:pr%20is:open%20author:%40me&sort=updated&order=desc&per_page=100";
const GH_STATUS: &str = "POST graphql PullStatus";
const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const GH_URL: &str = "https://github.com/o/r/pull/3";
const LIST: [&str; 4] = ["pr", "list", "--mine", "--host"];

fn gl_item(iid: u64, pid: u64, updated: &str) -> Value {
    json!({
        "iid": iid, "project_id": pid, "title": format!("t{iid}"),
        "web_url": format!("https://{GL}/g/p/-/merge_requests/{iid}"),
        "draft": false, "work_in_progress": false, "updated_at": updated,
        "references": {"short": format!("!{iid}"), "full": format!("g/p!{iid}")},
        "detailed_merge_status": "conflict", "target_branch": "main"
    })
}

fn gl_project(e: &mut Env, pid: u64, default_branch: Value, archived: bool) {
    e.route(
        &format!("GET projects/{pid}"),
        json!({"default_branch": default_branch, "archived": archived}),
    );
}

fn gl_routes(e: &mut Env, pid: u64, iid: u64, pipeline: Value, approvals: Value, disc: Value) {
    gl_routes_status(e, pid, iid, pipeline, "mergeable", approvals, disc);
}

fn gl_routes_status(
    e: &mut Env,
    pid: u64,
    iid: u64,
    pipeline: Value,
    status: &str,
    approvals: Value,
    disc: Value,
) {
    gl_project(e, pid, json!("main"), false);
    e.route(
        &format!("GET projects/{pid}/merge_requests/{iid}"),
        json!({"iid": iid, "head_pipeline": pipeline, "detailed_merge_status": status}),
    );
    e.route(
        &format!("GET projects/{pid}/merge_requests/{iid}/approvals"),
        approvals,
    );
    e.route(
        &format!("GET projects/{pid}/merge_requests/{iid}/discussions?per_page=100"),
        disc,
    );
}

fn no_approvals() -> Value {
    json!({"approved": false, "approvals_left": 1, "approved_by": []})
}

fn mine(e: &Env, hosts: &[&str]) -> Value {
    let mut args: Vec<&str> = vec!["pr", "list", "--mine"];
    for h in hosts {
        args.push("--host");
        args.push(h);
    }
    e.forge(&args).json()
}

fn numbers(v: &Value) -> Vec<u64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|i| i["number"].as_u64().unwrap())
        .collect()
}

fn gl_pipeline(pipeline: Value) -> Value {
    let mut e = Env::outside().cred(&[GL]);
    e.route(GL_LIST, json!([gl_item(7, 5, "2026-01-01T00:00:00Z")]));
    gl_routes(&mut e, 5, 7, pipeline, no_approvals(), json!([]));
    mine(&e, &[GL])[0]["status"]["pipeline"].clone()
}

#[test]
fn gitlab_maps_item() {
    let mut e = Env::outside().cred(&[GL]);
    let mut item = gl_item(7, 5, "2026-01-01T00:00:00Z");
    item["draft"] = json!(true);
    e.route(GL_LIST, json!([item]));
    gl_routes(
        &mut e,
        5,
        7,
        json!({"id": 1, "status": "success"}),
        json!({"approved": true, "approvals_left": 0,
               "approved_by": [{"user": {"username": "bob"}}, {"user": {"username": "eve"}}]}),
        json!([]),
    );
    assert_eq!(
        mine(&e, &[GL]),
        json!([{
            "forge": "gitlab", "host": GL, "project": "g/p", "number": 7, "ref": "!7",
            "url": format!("https://{GL}/g/p/-/merge_requests/7"), "title": "t7",
            "draft": true, "updated_at": "2026-01-01T00:00:00Z",
            "base": "main", "default_branch": "main", "archived": false,
            "status": {
                "pipeline": "success",
                "approvals": {"approved": true, "given": ["bob", "eve"], "left": 0},
                "unresolved_threads": 0,
                "mergeable": true
            }
        }])
    );
}

#[test]
fn gitlab_mergeable_comes_from_mr_get_only_when_mergeable() {
    for s in ["mergeable", "ci_still_running", "not_approved", "conflict"] {
        let mut e = Env::outside().cred(&[GL]);
        let mut item = gl_item(7, 5, "2026-01-01T00:00:00Z");
        item["detailed_merge_status"] = json!(if s == "mergeable" {
            "conflict"
        } else {
            "mergeable"
        });
        e.route(GL_LIST, json!([item]));
        gl_routes_status(&mut e, 5, 7, Value::Null, s, no_approvals(), json!([]));
        assert_eq!(
            mine(&e, &[GL])[0]["status"]["mergeable"],
            json!(s == "mergeable"),
            "{s}"
        );
    }
}

#[test]
fn gitlab_draft_or_work_in_progress_is_draft() {
    for (draft, wip, want) in [
        (false, true, true),
        (true, false, true),
        (true, true, true),
        (false, false, false),
    ] {
        let mut e = Env::outside().cred(&[GL]);
        let mut item = gl_item(7, 5, "2026-01-01T00:00:00Z");
        item["draft"] = json!(draft);
        item["work_in_progress"] = json!(wip);
        e.route(GL_LIST, json!([item]));
        gl_routes(&mut e, 5, 7, Value::Null, no_approvals(), json!([]));
        assert_eq!(mine(&e, &[GL])[0]["draft"], json!(want), "{draft} {wip}");
    }
}

#[test]
fn gitlab_pipeline_variants() {
    assert_eq!(gl_pipeline(Value::Null), "none");
    assert_eq!(
        gl_pipeline(json!({"id": 1, "status": "success"})),
        "success"
    );
    assert_eq!(gl_pipeline(json!({"id": 1, "status": "failed"})), "failed");
    assert_eq!(
        gl_pipeline(json!({"id": 1, "status": "canceled"})),
        "canceled"
    );
    assert_eq!(
        gl_pipeline(json!({"id": 1, "status": "skipped"})),
        "canceled"
    );
    assert_eq!(
        gl_pipeline(json!({"id": 1, "status": "running"})),
        "pending"
    );
    assert_eq!(
        gl_pipeline(json!({"id": 1, "status": "created"})),
        "pending"
    );
}

#[test]
fn gitlab_missing_head_pipeline_is_none() {
    let mut e = Env::outside().cred(&[GL]);
    e.route(GL_LIST, json!([gl_item(7, 5, "2026-01-01T00:00:00Z")]));
    gl_project(&mut e, 5, json!("main"), false);
    e.route(
        "GET projects/5/merge_requests/7",
        json!({"iid": 7, "detailed_merge_status": "mergeable"}),
    );
    e.route("GET projects/5/merge_requests/7/approvals", no_approvals());
    e.route(
        "GET projects/5/merge_requests/7/discussions?per_page=100",
        json!([]),
    );
    assert_eq!(mine(&e, &[GL])[0]["status"]["pipeline"], "none");
}

#[test]
fn gitlab_approvals_left() {
    let mut e = Env::outside().cred(&[GL]);
    e.route(GL_LIST, json!([gl_item(7, 5, "2026-01-01T00:00:00Z")]));
    gl_routes_status(
        &mut e,
        5,
        7,
        Value::Null,
        "not_approved",
        json!({"approved": false, "approvals_left": 2,
               "approved_by": [{"user": {"username": "bob"}}]}),
        json!([]),
    );
    assert_eq!(
        mine(&e, &[GL])[0]["status"]["approvals"],
        json!({"approved": false, "given": ["bob"], "left": 2})
    );
}

#[test]
fn gitlab_unresolved_threads_counted() {
    let disc = json!([
        {"notes": [{"resolvable": true, "resolved": false}]},
        {"notes": [{"resolvable": true, "resolved": true}, {"resolvable": true, "resolved": true}]},
        {"notes": [{"resolvable": true, "resolved": true}, {"resolvable": true, "resolved": false}]},
        {"notes": [{"resolvable": false}]},
        {"notes": [{"resolvable": false, "resolved": false}, {"resolvable": true, "resolved": false}]},
        {"notes": [{"resolvable": true, "resolved": false}, {"resolvable": true, "resolved": false}]}
    ]);
    let mut e = Env::outside().cred(&[GL]);
    e.route(GL_LIST, json!([gl_item(7, 5, "2026-01-01T00:00:00Z")]));
    gl_routes(&mut e, 5, 7, Value::Null, no_approvals(), disc);
    assert_eq!(mine(&e, &[GL])[0]["status"]["unresolved_threads"], 3);
}

#[test]
fn gitlab_sorted_newest_first() {
    let mut e = Env::outside().cred(&[GL]);
    e.route(
        GL_LIST,
        json!([
            gl_item(1, 5, "2026-01-01T00:00:00Z"),
            gl_item(2, 6, "2026-03-01T00:00:00Z"),
            gl_item(3, 5, "2026-02-01T00:00:00Z")
        ]),
    );
    gl_routes(&mut e, 5, 1, Value::Null, no_approvals(), json!([]));
    gl_routes(&mut e, 6, 2, Value::Null, no_approvals(), json!([]));
    gl_routes(&mut e, 5, 3, Value::Null, no_approvals(), json!([]));
    assert_eq!(numbers(&mine(&e, &[GL])), vec![2, 3, 1]);
}

fn gh_item(n: u64) -> Value {
    json!({
        "number": n, "title": format!("gh{n}"),
        "repository_url": "https://api.github.com/repos/o/r",
        "html_url": format!("https://github.com/o/r/pull/{n}")
    })
}

struct Pull {
    draft: bool,
    updated: &'static str,
    sha: Value,
    merge_state: &'static str,
    decision: Value,
    reviews: Vec<Value>,
    threads: Vec<Value>,
    base: &'static str,
    default_branch: Value,
    archived: bool,
}

impl Pull {
    fn new() -> Pull {
        Pull {
            draft: false,
            updated: "2026-01-01T00:00:00Z",
            sha: Value::Null,
            merge_state: "CLEAN",
            decision: Value::Null,
            reviews: vec![],
            threads: vec![],
            base: "main",
            default_branch: json!({"name": "main"}),
            archived: false,
        }
    }

    fn response(&self) -> Value {
        json!({"data": {"repository": {
            "isArchived": self.archived, "defaultBranchRef": self.default_branch,
            "pullRequest": {
            "baseRefName": self.base, "isDraft": self.draft, "updatedAt": self.updated,
            "headRefOid": self.sha, "mergeStateStatus": self.merge_state,
            "reviewDecision": self.decision,
            "latestOpinionatedReviews": {"nodes": self.reviews},
            "reviewThreads": {"nodes": self.threads}
        }}}})
    }
}

fn opinion(user: &str, state: &str) -> Value {
    json!({"state": state, "author": {"login": user}})
}

fn checks_path(sha: &str) -> String {
    format!("GET repos/o/r/commits/{sha}/check-runs?filter=latest&per_page=100")
}

fn gh_env(pull: &Pull) -> Env {
    let mut e = Env::outside().cred(&["github.com"]);
    e.route(GH_SEARCH, json!({"total_count": 1, "items": [gh_item(3)]}));
    e.route(GH_STATUS, pull.response());
    e
}

fn gh_status(pull: &Pull) -> Value {
    mine(&gh_env(pull), &["github.com"])[0]["status"].clone()
}

#[test]
fn github_maps_item() {
    let mut pull = Pull::new();
    pull.draft = true;
    pull.sha = json!(SHA);
    pull.decision = json!("APPROVED");
    pull.reviews = vec![opinion("bob", "APPROVED")];
    pull.threads = vec![
        json!({"isResolved": false}),
        json!({"isResolved": true}),
        json!({"isResolved": false}),
    ];
    let mut e = gh_env(&pull);
    e.route(
        &checks_path(SHA),
        json!({"total_count": 1, "check_runs": [
            {"id": 1, "name": "build", "status": "completed", "conclusion": "failure",
             "html_url": "https://github.com/o/r/runs/build"}]}),
    );
    e.route_no_workflow_runs(SHA);
    assert_eq!(
        mine(&e, &["github.com"]),
        json!([{
            "forge": "github", "host": "github.com", "project": "o/r", "number": 3,
            "ref": "#3", "url": GH_URL, "title": "gh3", "draft": true,
            "updated_at": "2026-01-01T00:00:00Z",
            "base": "main", "default_branch": "main", "archived": false,
            "status": {
                "pipeline": "failed",
                "approvals": {"approved": true, "given": ["bob"], "left": null},
                "unresolved_threads": 2,
                "mergeable": true
            }
        }])
    );
}

#[test]
fn github_updated_at_comes_from_graphql() {
    let mut pull = Pull::new();
    pull.updated = "2026-05-05T05:05:05Z";
    let e = gh_env(&pull);
    assert_eq!(
        mine(&e, &["github.com"])[0]["updated_at"],
        "2026-05-05T05:05:05Z"
    );
}

#[test]
fn github_mergeable_variants() {
    for (s, want) in [
        ("CLEAN", true),
        ("UNSTABLE", true),
        ("HAS_HOOKS", true),
        ("BLOCKED", false),
        ("DIRTY", false),
        ("BEHIND", false),
        ("DRAFT", false),
        ("UNKNOWN", false),
    ] {
        let mut pull = Pull::new();
        pull.merge_state = s;
        assert_eq!(gh_status(&pull)["mergeable"], json!(want), "{s}");
    }
}

#[test]
fn github_no_head_sha_is_none_pipeline() {
    for sha in [Value::Null, json!("")] {
        let mut pull = Pull::new();
        pull.sha = sha;
        assert_eq!(gh_status(&pull)["pipeline"], "none");
    }
}

#[test]
fn github_pipeline_variants() {
    let cases: [(Vec<(&str, Value)>, &str); 4] = [
        (vec![], "none"),
        (vec![("completed", json!("success"))], "success"),
        (vec![("completed", json!("failure"))], "failed"),
        (vec![("in_progress", Value::Null)], "pending"),
    ];
    for (runs, want) in cases {
        let runs: Vec<Value> = runs
            .into_iter()
            .enumerate()
            .map(|(i, (st, c))| {
                json!({"id": i, "name": format!("r{i}"), "status": st, "conclusion": c,
                       "html_url": "https://github.com/o/r/runs/x"})
            })
            .collect();
        let mut pull = Pull::new();
        pull.sha = json!(SHA);
        let mut e = gh_env(&pull);
        e.route(
            &checks_path(SHA),
            json!({"total_count": runs.len(), "check_runs": runs}),
        );
        e.route_no_workflow_runs(SHA);
        assert_eq!(mine(&e, &["github.com"])[0]["status"]["pipeline"], want);
    }
}

#[test]
fn github_review_decision_null_is_approved() {
    let a = gh_status(&Pull::new())["approvals"].clone();
    assert_eq!(a, json!({"approved": true, "given": [], "left": null}));
}

#[test]
fn github_review_decision_approved() {
    let mut pull = Pull::new();
    pull.decision = json!("APPROVED");
    pull.reviews = vec![opinion("bob", "APPROVED")];
    let a = gh_status(&pull)["approvals"].clone();
    assert_eq!(a, json!({"approved": true, "given": ["bob"], "left": null}));
}

#[test]
fn github_review_decision_changes_requested_is_not_approved() {
    let mut pull = Pull::new();
    pull.decision = json!("CHANGES_REQUESTED");
    pull.reviews = vec![
        opinion("bob", "APPROVED"),
        opinion("eve", "CHANGES_REQUESTED"),
    ];
    let a = gh_status(&pull)["approvals"].clone();
    assert_eq!(
        a,
        json!({"approved": false, "given": ["bob"], "left": null})
    );
}

#[test]
fn github_review_required_is_not_approved() {
    let mut pull = Pull::new();
    pull.decision = json!("REVIEW_REQUIRED");
    let a = gh_status(&pull)["approvals"].clone();
    assert_eq!(a, json!({"approved": false, "given": [], "left": null}));
}

#[test]
fn github_given_lists_only_approved_in_response_order() {
    let mut pull = Pull::new();
    pull.decision = json!("APPROVED");
    pull.reviews = vec![
        opinion("zed", "APPROVED"),
        opinion("amy", "COMMENTED"),
        opinion("bob", "APPROVED"),
        opinion("eve", "CHANGES_REQUESTED"),
    ];
    assert_eq!(
        gh_status(&pull)["approvals"]["given"],
        json!(["zed", "bob"])
    );
}

#[test]
fn github_unresolved_threads_counted() {
    let mut pull = Pull::new();
    pull.threads = vec![
        json!({"isResolved": true}),
        json!({"isResolved": false}),
        json!({"isResolved": false}),
    ];
    assert_eq!(gh_status(&pull)["unresolved_threads"], 2);
    assert_eq!(gh_status(&Pull::new())["unresolved_threads"], 0);
}

#[test]
fn github_sorted_newest_first_by_updated_at() {
    let mut e = Env::outside().cred(&["github.com"]);
    e.route(
        GH_SEARCH,
        json!({"total_count": 2, "items": [gh_item(3), gh_item(4)]}),
    );
    let mut old = Pull::new();
    old.updated = "2026-01-01T00:00:00Z";
    let mut new = Pull::new();
    new.updated = "2026-02-01T00:00:00Z";
    e.route_seq(GH_STATUS, vec![old.response(), new.response()]);
    assert_eq!(numbers(&mine(&e, &["github.com"])), vec![4, 3]);
}

#[test]
fn github_graphql_errors_fail_with_host_prefix() {
    let mut e = gh_env(&Pull::new());
    e.route(
        GH_STATUS,
        json!({"data": null, "errors": [{"type": "NOT_FOUND", "message": "Could not resolve"}]}),
    );
    let out = e.forge(&["pr", "list", "--mine", "--host", "github.com"]);
    out.fails();
    assert!(
        out.stderr.starts_with("forge: github.com: "),
        "{}",
        out.stderr
    );
}

#[test]
fn github_empty_errors_array_is_not_an_error() {
    let mut e = gh_env(&Pull::new());
    let mut r = Pull::new().response();
    r["errors"] = json!([]);
    e.route(GH_STATUS, r);
    assert_eq!(numbers(&mine(&e, &["github.com"])), vec![3]);
}

fn two_hosts() -> Env {
    let mut e = Env::outside().cred(&[GL, "github.com"]);
    e.route(
        GL_LIST,
        json!([
            gl_item(1, 5, "2026-01-01T00:00:00Z"),
            gl_item(2, 5, "2026-02-01T00:00:00Z")
        ]),
    );
    gl_routes(&mut e, 5, 1, Value::Null, no_approvals(), json!([]));
    gl_routes(&mut e, 5, 2, Value::Null, no_approvals(), json!([]));
    e.route(GH_SEARCH, json!({"total_count": 1, "items": [gh_item(3)]}));
    let mut pull = Pull::new();
    pull.updated = "2026-12-01T00:00:00Z";
    e.route(GH_STATUS, pull.response());
    e
}

#[test]
fn hosts_keep_argument_order() {
    let e = two_hosts();
    assert_eq!(numbers(&mine(&e, &[GL, "github.com"])), vec![2, 1, 3]);
    assert_eq!(numbers(&mine(&e, &["github.com", GL])), vec![3, 2, 1]);
}

#[test]
fn limit_sets_per_page() {
    let mut e = Env::outside().cred(&[GL, "github.com"]);
    e.route(
        "GET merge_requests?scope=created_by_me&state=opened&order_by=updated_at&per_page=5",
        json!([]),
    );
    e.route(
        "GET search/issues?q=is:pr%20is:open%20author:%40me&sort=updated&order=desc&per_page=5",
        json!({"total_count": 0, "items": []}),
    );
    let out = e.forge(&[
        "pr",
        "list",
        "--mine",
        "--host",
        GL,
        "--host",
        "github.com",
        "--limit",
        "5",
    ]);
    assert_eq!(out.json(), json!([]));
}

#[test]
fn empty_result_is_empty_array() {
    let mut e = Env::outside().cred(&[GL, "github.com"]);
    e.route(GL_LIST, json!([]));
    e.route(GH_SEARCH, json!({"total_count": 0, "items": []}));
    assert_eq!(mine(&e, &[GL, "github.com"]), json!([]));
}

#[test]
fn failing_host_fails_all_and_names_host() {
    let mut e = two_hosts();
    e.route_error(GH_SEARCH, "HTTP 500");
    let out = e.forge(
        &LIST
            .iter()
            .copied()
            .chain([GL, "--host", "github.com"])
            .collect::<Vec<_>>(),
    );
    out.fails();
    assert!(
        out.stderr.starts_with("forge: github.com: "),
        "{}",
        out.stderr
    );
}

#[test]
fn failing_gitlab_detail_request_fails_and_names_host() {
    let mut e = two_hosts();
    e.route_error("GET projects/5/merge_requests/2/approvals", "HTTP 500");
    let out = e.forge(
        &LIST
            .iter()
            .copied()
            .chain([GL, "--host", "github.com"])
            .collect::<Vec<_>>(),
    );
    out.fails();
    assert!(
        out.stderr.starts_with(&format!("forge: {GL}: ")),
        "{}",
        out.stderr
    );
}

#[test]
fn failing_gitlab_project_request_fails_and_names_host() {
    let mut e = two_hosts();
    e.route_error("GET projects/5", "HTTP 500");
    let out = e.forge(
        &LIST
            .iter()
            .copied()
            .chain([GL, "--host", "github.com"])
            .collect::<Vec<_>>(),
    );
    out.fails();
    assert!(
        out.stderr.starts_with(&format!("forge: {GL}: ")),
        "{}",
        out.stderr
    );
}

#[test]
fn failing_github_graphql_fails_and_names_host() {
    let mut e = two_hosts();
    e.route_error(GH_STATUS, "boom");
    let out = e.forge(
        &LIST
            .iter()
            .copied()
            .chain([GL, "--host", "github.com"])
            .collect::<Vec<_>>(),
    );
    out.fails();
    assert!(
        out.stderr.starts_with("forge: github.com: "),
        "{}",
        out.stderr
    );
}

#[test]
fn mine_without_host_is_usage_error() {
    Env::outside()
        .forge(&["pr", "list", "--mine"])
        .usage_error();
}

#[test]
fn host_without_mine_is_usage_error() {
    Env::outside()
        .cred(&[GL])
        .forge(&["pr", "list", "--host", GL])
        .usage_error();
}

#[test]
fn mine_with_head_is_usage_error() {
    Env::outside()
        .cred(&[GL])
        .forge(&["pr", "list", "--mine", "--host", GL, "--head", "x"])
        .usage_error();
}

fn project_gets(e: &Env, pid: u64) -> usize {
    let p = format!("projects/{pid}");
    e.api_calls()
        .iter()
        .filter(|c| c["method"] == "GET" && c["path"] == p.as_str())
        .count()
}

#[test]
fn gitlab_base_comes_from_the_list_item_and_default_branch_from_the_project() {
    let mut e = Env::outside().cred(&[GL]);
    let mut item = gl_item(7, 5, "2026-01-01T00:00:00Z");
    item["target_branch"] = json!("feature/x");
    e.route(GL_LIST, json!([item]));
    gl_routes(&mut e, 5, 7, Value::Null, no_approvals(), json!([]));
    gl_project(&mut e, 5, json!("develop"), false);
    let v = mine(&e, &[GL]);
    assert_eq!(v[0]["base"], "feature/x");
    assert_eq!(v[0]["default_branch"], "develop");
    assert_eq!(v[0]["archived"], false);
}

#[test]
fn gitlab_archived_project() {
    let mut e = Env::outside().cred(&[GL]);
    e.route(GL_LIST, json!([gl_item(7, 5, "2026-01-01T00:00:00Z")]));
    gl_routes(&mut e, 5, 7, Value::Null, no_approvals(), json!([]));
    gl_project(&mut e, 5, json!("main"), true);
    assert_eq!(mine(&e, &[GL])[0]["archived"], true);
}

#[test]
fn gitlab_null_default_branch_is_null() {
    let mut e = Env::outside().cred(&[GL]);
    e.route(GL_LIST, json!([gl_item(7, 5, "2026-01-01T00:00:00Z")]));
    gl_routes(&mut e, 5, 7, Value::Null, no_approvals(), json!([]));
    gl_project(&mut e, 5, Value::Null, false);
    assert_eq!(mine(&e, &[GL])[0]["default_branch"], Value::Null);
}

#[test]
fn gitlab_fetches_one_project_request_per_distinct_project() {
    let mut e = Env::outside().cred(&[GL]);
    e.route(
        GL_LIST,
        json!([
            gl_item(1, 5, "2026-01-01T00:00:00Z"),
            gl_item(2, 6, "2026-03-01T00:00:00Z"),
            gl_item(3, 5, "2026-02-01T00:00:00Z")
        ]),
    );
    gl_routes(&mut e, 5, 1, Value::Null, no_approvals(), json!([]));
    gl_routes(&mut e, 6, 2, Value::Null, no_approvals(), json!([]));
    gl_routes(&mut e, 5, 3, Value::Null, no_approvals(), json!([]));
    gl_project(&mut e, 5, json!("main"), false);
    gl_project(&mut e, 6, json!("trunk"), true);
    let v = mine(&e, &[GL]);
    let by = |n: u64| {
        v.as_array()
            .unwrap()
            .iter()
            .find(|i| i["number"] == n)
            .unwrap()
            .clone()
    };
    assert_eq!(by(2)["default_branch"], "trunk");
    assert_eq!(by(2)["archived"], true);
    assert_eq!(by(1)["default_branch"], "main");
    assert_eq!(by(3)["archived"], false);
    assert_eq!(project_gets(&e, 5), 1);
    assert_eq!(project_gets(&e, 6), 1);
}

#[test]
fn github_base_default_branch_and_archived() {
    let mut pull = Pull::new();
    pull.base = "feature";
    pull.default_branch = json!({"name": "trunk"});
    pull.archived = true;
    let v = mine(&gh_env(&pull), &["github.com"]);
    assert_eq!(v[0]["base"], "feature");
    assert_eq!(v[0]["default_branch"], "trunk");
    assert_eq!(v[0]["archived"], true);
}

#[test]
fn github_null_default_branch_ref_is_null() {
    let mut pull = Pull::new();
    pull.default_branch = Value::Null;
    assert_eq!(
        mine(&gh_env(&pull), &["github.com"])[0]["default_branch"],
        Value::Null
    );
}
