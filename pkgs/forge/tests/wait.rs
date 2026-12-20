mod common;

use common::{gl_jobs, gl_mr, gl_pipeline, Env, GL_MR_URL as GL_URL, GL_PIPELINE_URL};
use serde_json::{json, Value};

const GH_URL: &str = "https://github.com/o/r/pull/3";
const GL_MR: &str = "GET projects/g%2Fp/merge_requests/7";
const GH_PULL: &str = "GET repos/o/r/pulls/3";
const GL_PIPELINE: &str = "GET projects/g%2Fp/pipelines/55";
const GL_JOBS: &str = "GET projects/g%2Fp/pipelines/55/jobs?scope%5B%5D=failed&per_page=100";
const GL_PROJECT: &str = "GET projects/g%2Fp";
const GH_RUN: &str = "GET repos/o/r/actions/runs/123";
const GH_RUN_JOBS: &str = "GET repos/o/r/actions/runs/123/jobs?filter=latest&per_page=100";
const GH_RUN_URL: &str = "https://github.com/o/r/actions/runs/123";
const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const SHA2: &str = "89abcdef0123456789abcdef0123456789abcdef";
const FAST: [&str; 4] = ["--timeout", "30s", "--interval", "1s"];
const FAILED_BUILD_SLOW: &str = "forge: failed: build, slow";

fn gl() -> Env {
    Env::outside().cred(&["gitlab.example.com"])
}

fn gh() -> Env {
    Env::outside().cred(&["github.com"])
}

fn gl_repo() -> Env {
    Env::in_repo(&[("origin", "git@gitlab.example.com:g/p.git")], "").cred(&["gitlab.example.com"])
}

fn gh_repo() -> Env {
    Env::in_repo(&[("origin", "https://github.com/o/r.git")], "").cred(&["github.com"])
}

fn fast<'a>(head: &[&'a str]) -> Vec<&'a str> {
    head.iter().chain(FAST.iter()).copied().collect()
}

fn paths(e: &Env) -> Vec<String> {
    e.api_calls()
        .iter()
        .map(|c| c["path"].as_str().unwrap().to_string())
        .collect()
}

fn count(e: &Env, path: &str) -> usize {
    paths(e).iter().filter(|p| p.as_str() == path).count()
}

fn stdout_json(out: &common::Out) -> Value {
    serde_json::from_str(out.stdout.trim_end())
        .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {}\n{}", out.stdout, out.stderr))
}

fn has_line(out: &common::Out, line: &str) -> bool {
    out.stderr.lines().any(|l| l == line)
}

fn gl_failed_list() -> Value {
    json!([
        {"id": 101, "name": "lint", "url": "https://gitlab.example.com/j/1"},
        {"id": 103, "name": "test", "url": "https://gitlab.example.com/j/3"}
    ])
}

fn gh_pull(sha: &str) -> Value {
    json!({"number": 3, "state": "open", "html_url": GH_URL, "head": {"ref": "x", "sha": sha}})
}

fn gh_checks_key(sha: &str) -> String {
    format!("GET repos/o/r/commits/{sha}/check-runs?filter=latest&per_page=100")
}

fn gh_runs(runs: Vec<Value>) -> Value {
    json!({"total_count": runs.len(), "check_runs": runs})
}

fn check(name: &str, id: u64, status: &str, conclusion: Value) -> Value {
    json!({"id": id, "name": name, "status": status, "conclusion": conclusion,
           "html_url": format!("https://github.com/o/r/runs/{name}")})
}

fn passing() -> Value {
    gh_runs(vec![check("a", 1, "completed", json!("success"))])
}

fn pending() -> Value {
    gh_runs(vec![check("a", 1, "in_progress", Value::Null)])
}

fn gh_failed_list() -> Value {
    json!([
        {"id": 11, "name": "build", "url": "https://github.com/o/r/runs/build"},
        {"id": 13, "name": "slow", "url": "https://github.com/o/r/runs/slow"}
    ])
}

fn gh_pr_env(runs: Value) -> Env {
    let mut e = gh();
    e.route(GH_PULL, gh_pull(SHA));
    e.route(&gh_checks_key(SHA), runs);
    e.route_no_workflow_runs(SHA);
    e
}

fn gl_pr_env(pipeline: Value) -> Env {
    let mut e = gl();
    e.route(GL_MR, gl_mr(pipeline));
    e.route(GL_JOBS, gl_jobs());
    e
}

#[test]
fn github_pr_checks_outcome_table() {
    let cases = [
        (
            vec![
                check("a", 1, "completed", json!("success")),
                check("b", 2, "completed", json!("skipped")),
            ],
            0,
            "passed",
            json!([]),
        ),
        (
            vec![
                check("build", 11, "completed", json!("failure")),
                check("ok", 12, "completed", json!("success")),
                check("slow", 13, "completed", json!("timed_out")),
                check("other", 14, "in_progress", Value::Null),
            ],
            3,
            "failed",
            gh_failed_list(),
        ),
        (
            vec![
                check("a", 1, "completed", json!("success")),
                check("b", 2, "completed", json!("cancelled")),
            ],
            4,
            "cancelled",
            json!([]),
        ),
    ];
    for (runs, code, outcome, failed) in cases {
        let e = gh_pr_env(gh_runs(runs));
        let out = e.forge(&fast(&["pr", "wait", GH_URL]));
        assert_eq!(out.code, code, "{outcome}: {}", out.stderr);
        let v = stdout_json(&out);
        assert_eq!(v["outcome"], outcome);
        assert_eq!(v["sha"], SHA);
        assert_eq!(v["url"], format!("{GH_URL}/checks"));
        assert_eq!(v["failed"], failed);
        assert_eq!(
            has_line(&out, FAILED_BUILD_SLOW),
            outcome == "failed",
            "{}",
            out.stderr
        );
        assert_eq!(
            out.stderr.contains("forge: failed"),
            outcome == "failed",
            "{}",
            out.stderr
        );
    }
}

#[test]
fn gitlab_pr_checks_outcome_table() {
    let cases = [
        ("success", 0, "passed", json!([])),
        ("failed", 3, "failed", gl_failed_list()),
        ("canceled", 4, "cancelled", json!([])),
        ("skipped", 4, "cancelled", json!([])),
    ];
    for (status, code, outcome, failed) in cases {
        let e = gl_pr_env(gl_pipeline(status));
        let out = e.forge(&fast(&["pr", "wait", GL_URL]));
        assert_eq!(out.code, code, "{status}: {}", out.stderr);
        let v = stdout_json(&out);
        assert_eq!(v["outcome"], outcome, "{status}");
        assert_eq!(v["sha"], "plsha1");
        assert_eq!(v["url"], GL_PIPELINE_URL);
        assert_eq!(v["failed"], failed, "{status}");
        assert_eq!(
            has_line(&out, "forge: failed: lint, test"),
            outcome == "failed",
            "{}",
            out.stderr
        );
        assert_eq!(
            out.stderr.contains("forge: failed"),
            outcome == "failed",
            "{}",
            out.stderr
        );
    }
}

#[test]
fn failed_without_jobs_prints_bare_failed_line() {
    let mut e = gl();
    e.route(GL_MR, gl_mr(gl_pipeline("failed")));
    e.route(GL_JOBS, json!([]));
    let out = e.forge(&fast(&["pr", "wait", GL_URL]));
    assert_eq!(out.code, 3, "{}", out.stderr);
    assert_eq!(stdout_json(&out)["failed"], json!([]));
    assert!(has_line(&out, "forge: failed"), "{}", out.stderr);
}

#[test]
fn github_pending_and_none_keep_waiting() {
    let mut e = gh();
    e.route(GH_PULL, gh_pull(SHA));
    e.route_seq(
        &gh_checks_key(SHA),
        vec![
            gh_runs(vec![]),
            gh_runs(vec![check("a", 1, "queued", Value::Null)]),
            passing(),
        ],
    );
    e.route_no_workflow_runs(SHA);
    let out = e.forge(&fast(&["pr", "wait", GH_URL]));
    assert_eq!(out.json()["outcome"], "passed");
    assert_eq!(count(&e, "repos/o/r/pulls/3"), 3);
}

#[test]
fn github_pr_checks_follow_new_head_sha() {
    let mut e = gh();
    e.route_seq(GH_PULL, vec![gh_pull(SHA), gh_pull(SHA2)]);
    e.route(&gh_checks_key(SHA), pending());
    e.route(
        &gh_checks_key(SHA2),
        gh_runs(vec![check("a", 2, "completed", json!("success"))]),
    );
    e.route_no_workflow_runs(SHA);
    e.route_no_workflow_runs(SHA2);
    let v = e.forge(&fast(&["pr", "wait", GH_URL])).json();
    assert_eq!(v["outcome"], "passed");
    assert_eq!(v["sha"], SHA2);
    assert_eq!(count(&e, &gh_checks_key(SHA2)[4..]), 1);
}

#[test]
fn gitlab_pending_and_none_keep_waiting_and_follow_new_pipeline() {
    let mut e = gl();
    e.route_seq(
        GL_MR,
        vec![
            gl_mr(Value::Null),
            gl_mr(gl_pipeline("running")),
            gl_mr(json!({"id": 56, "sha": "new", "status": "success", "web_url": GL_PIPELINE_URL})),
        ],
    );
    let v = e.forge(&fast(&["pr", "wait", GL_URL])).json();
    assert_eq!(v["outcome"], "passed");
    assert_eq!(v["sha"], "new");
    assert_eq!(count(&e, "projects/g%2Fp/merge_requests/7"), 3);
}

#[test]
fn pr_wait_defaults_to_checks_and_accepts_number() {
    let mut e = gh_repo();
    e.route(GH_PULL, gh_pull(SHA));
    e.route(&gh_checks_key(SHA), passing());
    e.route_no_workflow_runs(SHA);
    let by_number = e.forge(&["pr", "wait", "3"]).json();
    let explicit = e.forge(&["pr", "wait", GH_URL, "--for", "checks"]).json();
    assert_eq!(by_number, explicit);
    assert_eq!(by_number["outcome"], "passed");
    assert!(paths(&e).iter().all(|p| p.contains("check-runs")
        || p.starts_with("repos/o/r/actions/runs?")
        || p == "repos/o/r/pulls/3"));
}

#[test]
fn timeout_polls_once_more_at_deadline() {
    let e = gh_pr_env(pending());
    let out = e.forge(&["pr", "wait", GH_URL, "--timeout", "2s", "--interval", "1s"]);
    assert_eq!(out.code, 5, "{}", out.stderr);
    let v = stdout_json(&out);
    assert_eq!(v["outcome"], "timed_out");
    assert_eq!(v["sha"], SHA);
    assert_eq!(v["failed"], json!([]));
    assert_eq!(count(&e, "repos/o/r/pulls/3"), 3);
    assert_eq!(count(&e, &gh_checks_key(SHA)[4..]), 3);
}

#[test]
fn sleep_is_clamped_to_remaining_time() {
    let mut e = gl_repo();
    e.route(GL_PIPELINE, gl_pipeline("running"));
    let out = e.forge(&["run", "wait", "55", "--timeout", "1s", "--interval", "10s"]);
    assert_eq!(out.code, 5, "{}", out.stderr);
    assert_eq!(stdout_json(&out)["outcome"], "timed_out");
    assert_eq!(count(&e, "projects/g%2Fp/pipelines/55"), 2);
}

#[test]
fn auth_is_checked_once_per_wait() {
    let single = gh_pr_env(passing());
    single.forge(&fast(&["pr", "wait", GH_URL])).json();

    let mut e = gh();
    e.route(GH_PULL, gh_pull(SHA));
    e.route_seq(&gh_checks_key(SHA), vec![pending(), pending(), passing()]);
    e.route_no_workflow_runs(SHA);
    e.forge(&fast(&["pr", "wait", GH_URL])).json();
    assert_eq!(count(&e, "repos/o/r/pulls/3"), 3);
    assert_eq!(e.auth_calls().len(), single.auth_calls().len());
}

fn gh_view_raw(state: &str, merged_at: Value, merge_commit_sha: Value) -> Value {
    json!({
        "number": 3, "state": state, "merged_at": merged_at, "draft": false,
        "title": "feat: x", "body": "body",
        "base": {"ref": "main"}, "head": {"ref": "nm/x", "sha": SHA},
        "merge_commit_sha": merge_commit_sha, "html_url": GH_URL
    })
}

fn gl_view_raw(state: &str, merge_commit_sha: Value, squash_commit_sha: Value) -> Value {
    json!({
        "iid": 7, "state": state, "draft": false, "work_in_progress": false,
        "title": "feat: x", "description": "body",
        "source_branch": "nm/x", "target_branch": "main", "sha": "abc123",
        "merge_commit_sha": merge_commit_sha, "squash_commit_sha": squash_commit_sha,
        "web_url": GL_URL
    })
}

fn wait_merge(e: &Env, url: &str) -> common::Out {
    e.forge(&fast(&["pr", "wait", url, "--for", "merge"]))
}

#[test]
fn github_merge_reports_merge_commit_sha_with_head_fallback() {
    let merged_at = json!("2026-01-01T00:00:00Z");
    for (landed, sha) in [(json!("mc1"), "mc1"), (Value::Null, SHA)] {
        let mut e = gh();
        e.route(GH_PULL, gh_view_raw("closed", merged_at.clone(), landed));
        let out = wait_merge(&e, GH_URL);
        assert_eq!(out.code, 0, "{}", out.stderr);
        let v = out.json();
        assert_eq!(v["outcome"], "merged");
        assert_eq!(v["sha"], sha);
        assert_eq!(v["url"], GH_URL);
        assert_eq!(v["failed"], json!([]));
        assert!(paths(&e).iter().all(|p| !p.contains("check-runs")));
    }
}

#[test]
fn gitlab_merge_reports_first_landed_sha_with_head_fallback() {
    let cases = [
        (json!("mc1"), json!("sq1"), "mc1"),
        (Value::Null, json!("sq1"), "sq1"),
        (Value::Null, Value::Null, "abc123"),
    ];
    for (merge, squash, sha) in cases {
        let mut e = gl();
        e.route(GL_MR, gl_view_raw("merged", merge, squash));
        let out = wait_merge(&e, GL_URL);
        assert_eq!(out.code, 0, "{}", out.stderr);
        let v = out.json();
        assert_eq!(v["outcome"], "merged");
        assert_eq!(v["sha"], sha);
        assert_eq!(v["url"], GL_URL);
    }
}

#[test]
fn merge_closed_exit_6_keeps_head_sha() {
    let mut e = gh();
    e.route(GH_PULL, gh_view_raw("closed", Value::Null, json!("mc1")));
    let out = wait_merge(&e, GH_URL);
    assert_eq!(out.code, 6, "{}", out.stderr);
    let v = stdout_json(&out);
    assert_eq!(v["outcome"], "closed");
    assert_eq!(v["sha"], SHA);
    assert_eq!(v["url"], GH_URL);

    let mut e = gl();
    e.route(GL_MR, gl_view_raw("closed", json!("mc1"), json!("sq1")));
    let out = wait_merge(&e, GL_URL);
    assert_eq!(out.code, 6, "{}", out.stderr);
    let v = stdout_json(&out);
    assert_eq!(v["outcome"], "closed");
    assert_eq!(v["sha"], "abc123");
}

#[test]
fn merge_waits_while_open_then_merges() {
    let mut e = gl();
    e.route_seq(
        GL_MR,
        vec![
            gl_view_raw("opened", Value::Null, Value::Null),
            gl_view_raw("merged", json!("mc1"), Value::Null),
        ],
    );
    let out = wait_merge(&e, GL_URL);
    assert_eq!(out.json()["outcome"], "merged");
    assert_eq!(count(&e, "projects/g%2Fp/merge_requests/7"), 2);
}

#[test]
fn merge_timed_out_keeps_head_sha() {
    let mut e = gh();
    e.route(GH_PULL, gh_view_raw("open", Value::Null, Value::Null));
    let out = e.forge(&[
        "pr",
        "wait",
        GH_URL,
        "--for",
        "merge",
        "--timeout",
        "1s",
        "--interval",
        "1s",
    ]);
    assert_eq!(out.code, 5, "{}", out.stderr);
    let v = stdout_json(&out);
    assert_eq!(v["outcome"], "timed_out");
    assert_eq!(v["sha"], SHA);
    assert_eq!(v["url"], GH_URL);
    assert_eq!(count(&e, "repos/o/r/pulls/3"), 2);
}

fn gh_run_body(status: &str, conclusion: Value) -> Value {
    json!({"id": 123, "status": status, "conclusion": conclusion,
           "head_sha": SHA, "html_url": GH_RUN_URL})
}

fn gh_run_env(conclusion: Value) -> Env {
    let mut e = gh_repo();
    e.route(GH_RUN, gh_run_body("completed", conclusion));
    e.route(
        GH_RUN_JOBS,
        json!({"jobs": [
            {"id": 21, "name": "build", "status": "completed", "conclusion": "failure", "html_url": "https://github.com/o/r/actions/runs/123/job/21"},
            {"id": 22, "name": "ok", "status": "completed", "conclusion": "success", "html_url": "https://github.com/o/r/actions/runs/123/job/22"},
            {"id": 23, "name": "slow", "status": "completed", "conclusion": "timed_out", "html_url": "https://github.com/o/r/actions/runs/123/job/23"},
            {"id": 24, "name": "skipped", "status": "completed", "conclusion": "skipped", "html_url": "https://github.com/o/r/actions/runs/123/job/24"}
        ]}),
    );
    e
}

#[test]
fn github_run_conclusion_table() {
    let failed = json!([
        {"id": 21, "name": "build", "url": "https://github.com/o/r/actions/runs/123/job/21"},
        {"id": 23, "name": "slow", "url": "https://github.com/o/r/actions/runs/123/job/23"}
    ]);
    let cases = [
        (json!("success"), 0, "passed"),
        (json!("neutral"), 0, "passed"),
        (json!("skipped"), 0, "passed"),
        (json!("cancelled"), 4, "cancelled"),
        (json!("failure"), 3, "failed"),
        (json!("timed_out"), 3, "failed"),
        (json!("action_required"), 3, "failed"),
        (json!("startup_failure"), 3, "failed"),
        (json!("stale"), 3, "failed"),
        (Value::Null, 3, "failed"),
        (json!("something_new"), 3, "failed"),
    ];
    for (conclusion, code, outcome) in cases {
        let e = gh_run_env(conclusion.clone());
        let out = e.forge(&fast(&["run", "wait", "123"]));
        assert_eq!(out.code, code, "{conclusion}: {}", out.stderr);
        let v = stdout_json(&out);
        assert_eq!(v["outcome"], outcome, "{conclusion}");
        assert_eq!(v["sha"], SHA);
        assert_eq!(v["url"], GH_RUN_URL);
        assert_eq!(
            v["failed"],
            if outcome == "failed" {
                failed.clone()
            } else {
                json!([])
            },
            "{conclusion}"
        );
        assert_eq!(
            has_line(&out, FAILED_BUILD_SLOW),
            outcome == "failed",
            "{}",
            out.stderr
        );
        assert_eq!(
            count(&e, &GH_RUN_JOBS[4..]),
            usize::from(outcome == "failed"),
            "{conclusion}"
        );
    }
}

#[test]
fn github_run_not_completed_keeps_waiting() {
    let mut e = gh_repo();
    e.route_seq(
        GH_RUN,
        vec![
            gh_run_body("queued", Value::Null),
            gh_run_body("completed", json!("success")),
        ],
    );
    let out = e.forge(&fast(&["run", "wait", "123"]));
    assert_eq!(out.json()["outcome"], "passed");
    assert_eq!(count(&e, "repos/o/r/actions/runs/123"), 2);
}

#[test]
fn github_run_url_forms() {
    for url in [
        GH_RUN_URL.to_string(),
        format!("{GH_RUN_URL}/job/21"),
        format!("{GH_RUN_URL}/attempts/2"),
    ] {
        let mut e = gh();
        e.route(GH_RUN, gh_run_body("completed", json!("success")));
        let out = e.forge(&fast(&["run", "wait", &url]));
        assert_eq!(out.json()["outcome"], "passed", "{url}");
        assert_eq!(count(&e, "repos/o/r/actions/runs/123"), 1, "{url}");
    }
}

#[test]
fn gitlab_run_by_url_and_by_id_read_the_pipeline() {
    let mut e = gl();
    e.route(GL_PIPELINE, gl_pipeline("success"));
    let v = e.forge(&fast(&["run", "wait", GL_PIPELINE_URL])).json();
    assert_eq!(v["outcome"], "passed");
    assert_eq!(v["sha"], "plsha1");
    assert_eq!(v["url"], GL_PIPELINE_URL);

    let mut e = gl_repo();
    e.route(GL_PIPELINE, gl_pipeline("success"));
    assert_eq!(
        e.forge(&fast(&["run", "wait", "55"])).json()["outcome"],
        "passed"
    );
}

#[test]
fn gitlab_run_failed_lists_jobs() {
    let mut e = gl_repo();
    e.route(GL_PIPELINE, gl_pipeline("failed"));
    e.route(GL_JOBS, gl_jobs());
    let out = e.forge(&fast(&["run", "wait", "55"]));
    assert_eq!(out.code, 3, "{}", out.stderr);
    let v = stdout_json(&out);
    assert_eq!(v["outcome"], "failed");
    assert_eq!(v["failed"], gl_failed_list());
    assert!(
        has_line(&out, "forge: failed: lint, test"),
        "{}",
        out.stderr
    );
}

#[test]
fn github_commit_reads_check_runs_and_workflow_runs() {
    let mut e = gh_repo();
    e.route(&gh_checks_key(SHA), passing());
    e.route_no_workflow_runs(SHA);
    let v = e.forge(&fast(&["run", "wait", "--commit", SHA])).json();
    assert_eq!(v["outcome"], "passed");
    assert_eq!(v["sha"], SHA);
    let mut got = paths(&e);
    got.sort();
    let mut want = vec![
        gh_checks_key(SHA)[4..].to_string(),
        common::gh_workflow_runs_path(SHA),
    ];
    want.sort();
    assert_eq!(got, want);
}

fn workflow_run(name: &str, status: &str, conclusion: Value) -> Value {
    json!({"id": 700, "name": name, "status": status, "conclusion": conclusion,
           "html_url": "https://github.com/o/r/actions/runs/700"})
}

#[test]
fn github_pr_checks_workflow_run_not_completed_is_pending() {
    for status in ["queued", "in_progress"] {
        let mut e = gh();
        e.route(GH_PULL, gh_pull(SHA));
        e.route(&gh_checks_key(SHA), passing());
        e.route_workflow_runs(SHA, vec![workflow_run("ci", status, Value::Null)]);
        let v = e.forge(&["pr", "checks", GH_URL]).json();
        assert_eq!(v["state"], "pending", "{status}");
        assert_eq!(v["failed"], json!([]), "{status}");
    }
}

#[test]
fn github_pr_checks_null_conclusion_check_run_is_failed() {
    let mut e = gh();
    e.route(GH_PULL, gh_pull(SHA));
    e.route(
        &gh_checks_key(SHA),
        gh_runs(vec![check("a", 1, "completed", Value::Null)]),
    );
    e.route_no_workflow_runs(SHA);
    let v = e.forge(&["pr", "checks", GH_URL]).json();
    assert_eq!(v["state"], "failed");
    assert_eq!(v["failed"].as_array().unwrap().len(), 1);
}

#[test]
fn github_commit_waits_for_workflow_run_to_complete() {
    let mut e = gh_repo();
    e.route(&gh_checks_key(SHA), passing());
    e.route_seq(
        &format!("GET {}", common::gh_workflow_runs_path(SHA)),
        vec![
            common::gh_workflow_runs(vec![workflow_run("ci", "queued", Value::Null)]),
            common::gh_workflow_runs(vec![workflow_run("ci", "in_progress", Value::Null)]),
            common::gh_workflow_runs(vec![workflow_run("ci", "completed", json!("success"))]),
        ],
    );
    let out = e.forge(&[
        "run",
        "wait",
        "--commit",
        SHA,
        "--timeout",
        "30s",
        "--interval",
        "1s",
    ]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(stdout_json(&out)["outcome"], "passed");
    assert_eq!(count(&e, &common::gh_workflow_runs_path(SHA)), 3);
}

#[test]
fn github_commit_only_cancelled_workflow_run_is_cancelled() {
    let mut e = gh_repo();
    e.route(&gh_checks_key(SHA), gh_runs(vec![]));
    e.route_workflow_runs(
        SHA,
        vec![workflow_run("ci", "completed", json!("cancelled"))],
    );
    let out = e.forge(&fast(&["run", "wait", "--commit", SHA]));
    assert_eq!(out.code, 4, "{}", out.stderr);
    let v = stdout_json(&out);
    assert_eq!(v["outcome"], "cancelled");
    assert_eq!(v["failed"], json!([]));
}

#[test]
fn github_commit_failed_workflow_run_without_failed_check_runs_has_empty_failed_list() {
    for conclusion in [
        json!("startup_failure"),
        Value::Null,
        json!("something_new"),
    ] {
        let mut e = gh_repo();
        e.route(&gh_checks_key(SHA), gh_runs(vec![]));
        e.route_workflow_runs(
            SHA,
            vec![workflow_run("ci", "completed", conclusion.clone())],
        );
        let out = e.forge(&fast(&["run", "wait", "--commit", SHA]));
        assert_eq!(out.code, 3, "{conclusion}: {}", out.stderr);
        let v = stdout_json(&out);
        assert_eq!(v["outcome"], "failed", "{conclusion}");
        assert_eq!(v["failed"], json!([]), "{conclusion}");
        assert!(has_line(&out, "forge: failed"), "{}", out.stderr);
    }
}

#[test]
fn github_commit_waits_through_none_and_pending() {
    let mut e = gh_repo();
    e.route_seq(
        &gh_checks_key(SHA),
        vec![
            gh_runs(vec![]),
            pending(),
            gh_runs(vec![check("a", 1, "completed", json!("failure"))]),
        ],
    );
    e.route_no_workflow_runs(SHA);
    let out = e.forge(&fast(&["run", "wait", "--commit", SHA]));
    assert_eq!(out.code, 3, "{}", out.stderr);
    assert_eq!(count(&e, &gh_checks_key(SHA)[4..]), 3);
}

#[test]
fn github_commit_sha_is_url_quoted_in_path() {
    let mut e = gh_repo();
    e.route(
        "GET repos/o/r/commits/a%2Fb/check-runs?filter=latest&per_page=100",
        passing(),
    );
    e.route_no_workflow_runs("a%2Fb");
    let out = e.forge(&fast(&["run", "wait", "--commit", "a/b"]));
    assert_eq!(out.json()["outcome"], "passed");
}

fn gl_pipelines_key(sha: &str) -> String {
    format!("GET projects/g%2Fp/pipelines?sha={sha}&ref=main&order_by=id&sort=desc&per_page=1")
}

const GL_COMMIT_SHA: &str = "fedcba9876543210fedcba9876543210fedcba98";

fn gl_commit_env() -> Env {
    let mut e = gl_repo();
    e.route(GL_PROJECT, json!({"default_branch": "main"}));
    e
}

#[test]
fn gitlab_commit_looks_up_pipeline_by_sha_on_default_branch() {
    let mut e = gl_commit_env();
    e.route(
        &gl_pipelines_key(GL_COMMIT_SHA),
        json!([gl_pipeline("success")]),
    );
    let out = e.forge(&fast(&["run", "wait", "--commit", GL_COMMIT_SHA]));
    let v = out.json();
    assert_eq!(v["outcome"], "passed");
    assert_eq!(v["sha"], "plsha1");
    assert_eq!(v["url"], GL_PIPELINE_URL);
    assert_eq!(
        paths(&e),
        vec![
            "projects/g%2Fp".to_string(),
            gl_pipelines_key(GL_COMMIT_SHA)[4..].to_string()
        ]
    );
}

#[test]
fn gitlab_commit_sha_is_query_encoded() {
    let mut e = gl_commit_env();
    e.route(&gl_pipelines_key("a%2Fb"), json!([gl_pipeline("success")]));
    let out = e.forge(&fast(&["run", "wait", "--commit", "a/b"]));
    assert_eq!(out.json()["outcome"], "passed");
    assert_eq!(count(&e, &gl_pipelines_key("a%2Fb")[4..]), 1);
}

#[test]
fn gitlab_commit_empty_list_keeps_waiting_and_reads_project_once() {
    let mut e = gl_commit_env();
    e.route_seq(
        &gl_pipelines_key(GL_COMMIT_SHA),
        vec![
            json!([]),
            json!([gl_pipeline("running")]),
            json!([gl_pipeline("failed")]),
        ],
    );
    e.route(GL_JOBS, gl_jobs());
    let out = e.forge(&fast(&["run", "wait", "--commit", GL_COMMIT_SHA]));
    assert_eq!(out.code, 3, "{}", out.stderr);
    let v = stdout_json(&out);
    assert_eq!(v["outcome"], "failed");
    assert_eq!(v["failed"], gl_failed_list());
    assert_eq!(count(&e, "projects/g%2Fp"), 1);
    assert_eq!(count(&e, &gl_pipelines_key(GL_COMMIT_SHA)[4..]), 3);
    assert!(paths(&e).iter().all(|p| !p.contains("repository/commits")));
}

#[test]
fn run_wait_needs_exactly_one_of_run_and_commit() {
    let e = gh_repo();
    e.forge(&["run", "wait"]).usage_error();
    e.forge(&["run", "wait", "123", "--commit", SHA])
        .usage_error();
    assert!(e.api_calls().is_empty());
}

#[test]
fn default_timeout_is_nine_minutes() {
    let out = gh().forge(&["pr", "wait", "--help"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stdout.contains("[default: 9m]"), "{}", out.stdout);
}

#[test]
fn invalid_durations_are_usage_errors_without_api_calls() {
    let e = gh_pr_env(passing());
    let huge = "18446744073709551615h";
    let cases = [
        ["--timeout", "abc"],
        ["--timeout", "0s"],
        ["--timeout", "10d"],
        ["--timeout", huge],
        ["--interval", "0s"],
        ["--interval", "0"],
        ["--interval", "1.5s"],
        ["--interval", huge],
    ];
    for case in cases {
        let out = e.forge(&["pr", "wait", GH_URL, case[0], case[1]]);
        assert_eq!(out.code, 2, "{case:?}: {}", out.stderr);
    }
    assert!(e.api_calls().is_empty());
}

#[test]
fn duration_suffixes_and_bare_seconds_are_accepted() {
    for (timeout, interval) in [("1m", "1"), ("5", "1h")] {
        let e = gh_pr_env(passing());
        let out = e.forge(&[
            "pr",
            "wait",
            GH_URL,
            "--timeout",
            timeout,
            "--interval",
            interval,
        ]);
        assert_eq!(out.json()["outcome"], "passed", "{timeout} {interval}");
        assert_eq!(count(&e, "repos/o/r/pulls/3"), 1);
    }
}

#[test]
fn api_error_on_first_poll_exits_1() {
    let mut e = gh();
    e.route_error(GH_PULL, "HTTP 404: Not Found");
    let out = e.forge(&fast(&["pr", "wait", GH_URL]));
    out.fails();
    assert!(out.stderr.contains("HTTP 404: Not Found"), "{}", out.stderr);
}

#[test]
fn api_error_mid_poll_aborts_without_retry() {
    let mut e = gh_repo();
    e.route_seq(
        GH_RUN,
        vec![
            gh_run_body("in_progress", Value::Null),
            json!({"__error": "HTTP 502: Bad Gateway"}),
            gh_run_body("completed", json!("success")),
        ],
    );
    e.forge(&fast(&["run", "wait", "123"])).fails();
    assert_eq!(count(&e, "repos/o/r/actions/runs/123"), 2);
}

#[test]
fn api_error_listing_failed_jobs_exits_1() {
    let mut e = gh_repo();
    e.route(GH_RUN, gh_run_body("completed", json!("failure")));
    e.route_error(GH_RUN_JOBS, "HTTP 500: Server Error");
    e.forge(&fast(&["run", "wait", "123"])).fails();
}
