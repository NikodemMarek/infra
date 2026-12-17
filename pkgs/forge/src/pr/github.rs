use serde::Deserialize;
use serde_json::json;

use super::{Approvals, Checks, Comment, FailedJob, Mine, Pr, Requested, Status};
use crate::api::{graphql, quote, Api};
use crate::cmd::Result;
use crate::target::Kind;

#[derive(Deserialize)]
struct Branch {
    #[serde(rename = "ref")]
    name: String,
    sha: Option<String>,
}

#[derive(Deserialize)]
pub struct Pull {
    number: u64,
    html_url: String,
    state: String,
    merged_at: Option<String>,
    #[serde(default)]
    draft: bool,
    title: String,
    base: Branch,
    head: Branch,
    body: Option<String>,
    merge_commit_sha: Option<String>,
}

impl From<Pull> for Pr {
    fn from(p: Pull) -> Pr {
        let merged = p.merged_at.is_some();
        Pr {
            forge: Kind::GitHub,
            number: p.number,
            reference: format!("#{}", p.number),
            url: p.html_url,
            state: if merged { "merged".into() } else { p.state },
            draft: p.draft,
            title: p.title.replace("\r\n", "\n"),
            body: p.body.unwrap_or_default().replace("\r\n", "\n"),
            base: p.base.name,
            head: p.head.name,
            head_sha: p.head.sha.filter(|s| !s.is_empty()),
            landed: p
                .merge_commit_sha
                .filter(|s| merged && !s.is_empty())
                .into_iter()
                .collect(),
        }
    }
}

pub fn list_path(project: &str, head: Option<&str>, limit: u8) -> String {
    match head {
        Some(branch) => {
            let owner = project.split('/').next().unwrap_or_default();
            let head = quote(&format!("{owner}:{branch}"));
            format!(
                "repos/{project}/pulls?head={head}&state=all&sort=created&direction=desc&per_page={limit}"
            )
        }
        None => {
            format!("repos/{project}/pulls?state=all&sort=updated&direction=desc&per_page={limit}")
        }
    }
}

pub fn create_path(project: &str) -> String {
    format!("repos/{project}/pulls")
}

pub fn view_path(project: &str, number: u64) -> String {
    format!("repos/{project}/pulls/{number}")
}

#[derive(Deserialize)]
struct HeadSha {
    sha: Option<String>,
}

#[derive(Deserialize)]
struct PullHead {
    html_url: String,
    head: HeadSha,
}

#[derive(Deserialize)]
struct CheckRuns {
    check_runs: Vec<CheckRun>,
}

#[derive(Deserialize)]
struct CheckRun {
    id: u64,
    name: String,
    status: String,
    conclusion: Option<String>,
    html_url: Option<String>,
}

pub fn checks(api: &Api, project: &str, number: u64) -> Result<Checks> {
    let pull: PullHead = api.get(&view_path(project, number))?;
    let Some(sha) = pull.head.sha.filter(|s| !s.is_empty()) else {
        return Ok(Checks {
            sha: None,
            state: "none".into(),
            url: None,
            failed: Vec::new(),
        });
    };
    let runs = latest_runs(api, project, &sha)?;
    Ok(Checks {
        sha: Some(sha),
        state: runs_state(&runs).into(),
        url: Some(format!("{}/checks", pull.html_url)),
        failed: runs
            .into_iter()
            .filter(is_failed)
            .map(|r| FailedJob {
                id: r.id,
                name: r.name,
                url: r.html_url,
            })
            .collect(),
    })
}

fn latest_runs(api: &Api, project: &str, sha: &str) -> Result<Vec<CheckRun>> {
    let runs: CheckRuns = api.get(&format!(
        "repos/{project}/commits/{sha}/check-runs?filter=latest&per_page=100"
    ))?;
    Ok(runs.check_runs)
}

fn is_failed(run: &CheckRun) -> bool {
    matches!(run.conclusion.as_deref(), Some("failure" | "timed_out"))
}

fn runs_state(runs: &[CheckRun]) -> &'static str {
    if runs.is_empty() {
        "none"
    } else if runs.iter().any(is_failed) {
        "failed"
    } else if runs.iter().any(|r| r.status != "completed") {
        "pending"
    } else {
        "success"
    }
}

#[derive(Deserialize)]
struct User {
    login: String,
}

#[derive(Deserialize)]
struct Review {
    id: u64,
    state: String,
    body: Option<String>,
    submitted_at: Option<String>,
    html_url: Option<String>,
    user: Option<User>,
    author_association: Option<String>,
}

#[derive(Deserialize)]
struct Note {
    id: u64,
    pull_request_review_id: Option<u64>,
    in_reply_to_id: Option<u64>,
    body: Option<String>,
    created_at: String,
    html_url: Option<String>,
    user: Option<User>,
    author_association: Option<String>,
    path: Option<String>,
    line: Option<u64>,
    original_line: Option<u64>,
}

pub fn job_log_path(project: &str, id: u64) -> String {
    format!("repos/{project}/actions/jobs/{id}/logs")
}

fn login(user: Option<User>) -> String {
    user.map_or_else(|| "ghost".into(), |u| u.login)
}

pub fn comments(api: &Api, project: &str, number: u64) -> Result<Vec<Comment>> {
    let reviews: Vec<Review> = api.get_pages(&format!(
        "repos/{project}/pulls/{number}/reviews?per_page=100"
    ))?;
    let issue_comments: Vec<Note> = api.get_pages(&format!(
        "repos/{project}/issues/{number}/comments?per_page=100"
    ))?;
    let inline_comments: Vec<Note> = api.get_pages(&format!(
        "repos/{project}/pulls/{number}/comments?per_page=100"
    ))?;

    let pending: Vec<u64> = reviews
        .iter()
        .filter(|r| r.state == "PENDING")
        .map(|r| r.id)
        .collect();
    let mut comments = Vec::new();
    for r in reviews {
        let blank = r.body.as_deref().unwrap_or_default().trim().is_empty();
        if matches!(r.state.as_str(), "PENDING" | "DISMISSED") || (r.state == "COMMENTED" && blank)
        {
            continue;
        }
        comments.push(Comment {
            id: r.id,
            kind: "review".into(),
            author: login(r.user),
            association: r.author_association,
            created_at: r.submitted_at.unwrap_or_default(),
            body: r.body.unwrap_or_default(),
            url: r.html_url,
            path: None,
            line: None,
            review_state: Some(r.state.to_lowercase()),
            thread: None,
        });
    }
    for n in issue_comments {
        comments.push(Comment {
            id: n.id,
            kind: "comment".into(),
            author: login(n.user),
            association: n.author_association,
            created_at: n.created_at,
            body: n.body.unwrap_or_default(),
            url: n.html_url,
            path: None,
            line: None,
            review_state: None,
            thread: None,
        });
    }
    for n in inline_comments {
        if n.pull_request_review_id
            .is_some_and(|id| pending.contains(&id))
        {
            continue;
        }
        comments.push(Comment {
            id: n.id,
            kind: "inline".into(),
            author: login(n.user),
            association: n.author_association,
            created_at: n.created_at,
            body: n.body.unwrap_or_default(),
            url: n.html_url,
            path: n.path,
            line: n.line.or(n.original_line),
            review_state: None,
            thread: Some(n.in_reply_to_id.unwrap_or(n.id).to_string()),
        });
    }
    comments.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    Ok(comments)
}

#[derive(Deserialize)]
struct SearchResults {
    items: Vec<SearchItem>,
}

#[derive(Deserialize)]
struct SearchItem {
    number: u64,
    html_url: String,
    repository_url: String,
    #[serde(default)]
    draft: bool,
    title: String,
    user: Option<User>,
}

impl SearchItem {
    fn project(&self) -> Result<String> {
        self.repository_url
            .split_once("/repos/")
            .map(|(_, project)| project.to_string())
            .ok_or_else(|| format!("unexpected repository URL '{}'", self.repository_url))
    }
}

pub fn requested(api: &Api, host: &str) -> Result<Vec<Requested>> {
    let query = quote("is:pr is:open user-review-requested:@me");
    let results: SearchResults = api.get(&format!("search/issues?q={query}&per_page=100"))?;
    results
        .items
        .into_iter()
        .map(|item| -> Result<Requested> {
            let project = item.project()?;
            Ok(Requested {
                forge: Kind::GitHub,
                host: host.to_string(),
                project,
                number: item.number,
                reference: format!("#{}", item.number),
                url: item.html_url,
                title: item.title,
                author: login(item.user),
                draft: item.draft,
            })
        })
        .collect()
}

#[derive(Deserialize)]
struct PullStatusData {
    repository: PullStatusRepository,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullStatusRepository {
    is_archived: bool,
    default_branch_ref: Option<DefaultBranch>,
    pull_request: PullStatus,
}

#[derive(Deserialize)]
struct DefaultBranch {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullStatus {
    is_draft: bool,
    base_ref_name: String,
    updated_at: String,
    head_ref_oid: Option<String>,
    merge_state_status: String,
    review_decision: Option<String>,
    latest_opinionated_reviews: Nodes<ReviewOpinion>,
    review_threads: Nodes<ThreadState>,
}

#[derive(Deserialize)]
struct Nodes<T> {
    nodes: Vec<T>,
}

#[derive(Deserialize)]
struct ReviewOpinion {
    state: String,
    author: Option<User>,
}

#[derive(Deserialize)]
struct ThreadState {
    #[serde(rename = "isResolved")]
    is_resolved: bool,
}

fn pull_status(api: &Api, project: &str, number: u64) -> Result<PullStatusRepository> {
    let (owner, name) = project
        .split_once('/')
        .ok_or_else(|| format!("unexpected project '{project}'"))?;
    let data: PullStatusData = graphql(
        api,
        &json!({
            "operationName": "PullStatus",
            "query": "query PullStatus($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){isArchived defaultBranchRef{name} pullRequest(number:$number){isDraft baseRefName updatedAt headRefOid mergeStateStatus reviewDecision latestOpinionatedReviews(first:100){nodes{state author{login}}} reviewThreads(first:100){nodes{isResolved}}}}}",
            "variables": {"owner": owner, "name": name, "number": number},
        }),
    )?;
    Ok(data.repository)
}

pub fn mine(api: &Api, host: &str, limit: u8) -> Result<Vec<Mine>> {
    let query = quote("is:pr is:open author:@me");
    let results: SearchResults = api.get(&format!(
        "search/issues?q={query}&sort=updated&order=desc&per_page={limit}"
    ))?;
    results
        .items
        .into_iter()
        .map(|item| -> Result<Mine> {
            let project = item.project()?;
            let number = item.number;
            let repository = pull_status(api, &project, number)?;
            let pull = repository.pull_request;
            let pipeline = match pull.head_ref_oid.filter(|s| !s.is_empty()) {
                Some(sha) => runs_state(&latest_runs(api, &project, &sha)?),
                None => "none",
            };
            Ok(Mine {
                forge: Kind::GitHub,
                host: host.to_string(),
                project,
                number,
                reference: format!("#{number}"),
                url: item.html_url,
                title: item.title,
                draft: pull.is_draft,
                base: pull.base_ref_name,
                default_branch: repository.default_branch_ref.map(|b| b.name),
                archived: repository.is_archived,
                updated_at: pull.updated_at,
                status: Status {
                    pipeline,
                    approvals: Approvals {
                        approved: pull
                            .review_decision
                            .as_deref()
                            .is_none_or(|d| d == "APPROVED"),
                        given: pull
                            .latest_opinionated_reviews
                            .nodes
                            .into_iter()
                            .filter(|r| r.state == "APPROVED")
                            .filter_map(|r| r.author)
                            .map(|a| a.login)
                            .collect(),
                        left: None,
                    },
                    unresolved_threads: pull
                        .review_threads
                        .nodes
                        .iter()
                        .filter(|t| !t.is_resolved)
                        .count(),
                    mergeable: matches!(
                        pull.merge_state_status.as_str(),
                        "CLEAN" | "UNSTABLE" | "HAS_HOOKS"
                    ),
                },
            })
        })
        .collect()
}
