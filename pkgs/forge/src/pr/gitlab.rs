use std::collections::hash_map::Entry;
use std::collections::HashMap;

use serde::Deserialize;

use super::{Approvals, Checks, Comment, FailedJob, Mine, Pr, Requested, Status};
use crate::api::{quote, Api};
use crate::cmd::Result;
use crate::target::{Kind, Target};

#[derive(Deserialize)]
pub struct Mr {
    iid: u64,
    web_url: String,
    state: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    work_in_progress: bool,
    title: String,
    target_branch: String,
    source_branch: String,
    description: Option<String>,
    sha: Option<String>,
    merge_commit_sha: Option<String>,
    squash_commit_sha: Option<String>,
}

impl Mr {
    pub fn is_draft(&self) -> bool {
        self.draft || self.work_in_progress
    }
}

impl From<Mr> for Pr {
    fn from(m: Mr) -> Pr {
        let draft = m.is_draft();
        Pr {
            forge: Kind::GitLab,
            number: m.iid,
            reference: format!("!{}", m.iid),
            url: m.web_url,
            state: if matches!(m.state.as_str(), "opened" | "locked") {
                "open".into()
            } else {
                m.state
            },
            draft,
            title: if draft {
                strip_draft(&m.title).to_string()
            } else {
                m.title
            }
            .replace("\r\n", "\n"),
            body: m.description.unwrap_or_default().replace("\r\n", "\n"),
            base: m.target_branch,
            head: m.source_branch,
            head_sha: m.sha.filter(|s| !s.is_empty()),
            landed: [m.merge_commit_sha, m.squash_commit_sha]
                .into_iter()
                .flatten()
                .filter(|s| !s.is_empty())
                .collect(),
        }
    }
}

pub(super) fn strip_draft(title: &str) -> &str {
    let trimmed = title.trim_start();
    for prefix in ["[draft]", "(draft)", "draft:"] {
        let matches = trimmed
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix));
        if matches {
            return trimmed[prefix.len()..].trim_start();
        }
    }
    title
}

pub fn list_path(project: &str, head: Option<&str>, limit: u8) -> String {
    let project = quote(project);
    match head {
        Some(branch) => format!(
            "projects/{project}/merge_requests?source_branch={}&state=all&order_by=created_at&sort=desc&per_page={limit}",
            quote(branch)
        ),
        None => format!(
            "projects/{project}/merge_requests?state=all&order_by=updated_at&sort=desc&per_page={limit}"
        ),
    }
}

pub fn create_path(project: &str) -> String {
    format!("projects/{}/merge_requests", quote(project))
}

pub fn view_path(project: &str, number: u64) -> String {
    format!("projects/{}/merge_requests/{number}", quote(project))
}

#[derive(Deserialize)]
struct HeadPipeline {
    id: u64,
    sha: Option<String>,
    status: String,
    web_url: Option<String>,
}

#[derive(Deserialize)]
struct MrPipeline {
    sha: Option<String>,
    head_pipeline: Option<HeadPipeline>,
    detailed_merge_status: Option<String>,
}

#[derive(Deserialize)]
struct Job {
    id: u64,
    name: String,
    web_url: Option<String>,
    #[serde(default)]
    allow_failure: bool,
}

fn pipeline_state(status: &str) -> &'static str {
    match status {
        "success" => "success",
        "failed" => "failed",
        "canceled" | "skipped" => "canceled",
        _ => "pending",
    }
}

pub fn checks(api: &Api, project: &str, number: u64) -> Result<Checks> {
    let mr: MrPipeline = api.get(&view_path(project, number))?;
    match mr.head_pipeline {
        Some(pipeline) => pipeline_checks(api, project, pipeline),
        None => Ok(no_checks(mr.sha)),
    }
}

fn no_checks(sha: Option<String>) -> Checks {
    Checks {
        sha: sha.filter(|s| !s.is_empty()),
        state: "none".into(),
        url: None,
        failed: Vec::new(),
    }
}

pub fn pipeline_checks_by_id(api: &Api, project: &str, id: u64) -> Result<Checks> {
    let pipeline: HeadPipeline = api.get(&format!("projects/{}/pipelines/{id}", quote(project)))?;
    pipeline_checks(api, project, pipeline)
}

pub fn default_branch(api: &Api, project: &str) -> Result<String> {
    let info: Project = api.get(&format!("projects/{}", quote(project)))?;
    info.default_branch
        .ok_or_else(|| format!("project {project} has no default branch"))
}

pub fn commit_checks(api: &Api, project: &str, sha: &str, branch: &str) -> Result<Checks> {
    let pipelines: Vec<HeadPipeline> = api.get(&format!(
        "projects/{}/pipelines?sha={}&ref={}&order_by=id&sort=desc&per_page=1",
        quote(project),
        quote(sha),
        quote(branch)
    ))?;
    match pipelines.into_iter().next() {
        Some(pipeline) => pipeline_checks(api, project, pipeline),
        None => Ok(no_checks(Some(sha.to_string()))),
    }
}

fn pipeline_checks(api: &Api, project: &str, pipeline: HeadPipeline) -> Result<Checks> {
    let state = pipeline_state(&pipeline.status);
    let failed = if state == "failed" {
        let path = format!(
            "projects/{}/pipelines/{}/jobs?scope%5B%5D=failed&per_page=100",
            quote(project),
            pipeline.id
        );
        api.get::<Vec<Job>>(&path)?
            .into_iter()
            .filter(|j| !j.allow_failure)
            .map(|j| FailedJob {
                id: j.id,
                name: j.name,
                url: j.web_url,
            })
            .collect()
    } else {
        Vec::new()
    };
    Ok(Checks {
        sha: pipeline.sha.filter(|s| !s.is_empty()),
        state: state.into(),
        url: pipeline.web_url,
        failed,
    })
}

#[derive(Deserialize)]
struct User {
    username: String,
}

#[derive(Deserialize)]
struct NotePosition {
    new_path: Option<String>,
    old_path: Option<String>,
    new_line: Option<u64>,
    old_line: Option<u64>,
}

#[derive(Deserialize)]
struct Note {
    id: u64,
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    system: bool,
    body: Option<String>,
    created_at: String,
    author: User,
    position: Option<NotePosition>,
}

#[derive(Deserialize)]
struct Discussion {
    id: String,
    #[serde(default)]
    individual_note: bool,
    notes: Vec<Note>,
}

pub fn job_log_path(project: &str, id: u64) -> String {
    format!("projects/{}/jobs/{id}/trace", quote(project))
}

pub fn comments(api: &Api, target: &Target, number: u64) -> Result<Vec<Comment>> {
    let path = format!(
        "{}/discussions?per_page=100",
        view_path(&target.project, number)
    );
    let mut comments: Vec<Comment> = api
        .get_ndjson::<Discussion>(&path)?
        .into_iter()
        .flat_map(|d| {
            let thread = (!d.individual_note).then_some(d.id);
            d.notes
                .into_iter()
                .filter(|n| !n.system)
                .map(move |n| (thread.clone(), n))
        })
        .map(|(thread, n)| {
            let inline = n.kind.as_deref() == Some("DiffNote");
            let position = n.position.filter(|_| inline);
            Comment {
                id: n.id,
                kind: if inline { "inline" } else { "comment" }.into(),
                author: n.author.username,
                association: None,
                created_at: n.created_at,
                body: n.body.unwrap_or_default(),
                url: Some(format!(
                    "https://{}/{}/-/merge_requests/{number}#note_{}",
                    target.host, target.project, n.id
                )),
                path: position
                    .as_ref()
                    .and_then(|p| p.new_path.clone().or_else(|| p.old_path.clone())),
                line: position.as_ref().and_then(|p| p.new_line.or(p.old_line)),
                review_state: None,
                thread,
            }
        })
        .collect();
    comments.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    Ok(comments)
}

#[derive(Deserialize)]
struct References {
    full: String,
}

impl References {
    fn project(&self) -> Result<String> {
        self.full
            .rsplit_once('!')
            .map(|(project, _)| project.to_string())
            .ok_or_else(|| format!("unexpected MR reference '{}'", self.full))
    }
}

#[derive(Deserialize)]
struct RequestedMr {
    iid: u64,
    web_url: String,
    #[serde(default)]
    draft: bool,
    title: String,
    author: User,
    references: References,
}

#[derive(Deserialize)]
struct Reviewer {
    user: User,
    state: String,
}

pub fn requested(api: &Api, host: &str) -> Result<Vec<Requested>> {
    let me: User = api.get("user")?;
    let mrs: Vec<RequestedMr> = api.get(&format!(
        "merge_requests?scope=all&state=opened&reviewer_username={}&per_page=100",
        quote(&me.username)
    ))?;
    let mut waiting = Vec::new();
    for mr in mrs {
        let project = mr.references.project()?;
        let reviewers: Vec<Reviewer> =
            api.get(&format!("{}/reviewers", view_path(&project, mr.iid)))?;
        let pending = reviewers.iter().any(|r| {
            r.user.username == me.username
                && matches!(r.state.as_str(), "unreviewed" | "review_started")
        });
        if pending {
            waiting.push(Requested {
                forge: Kind::GitLab,
                host: host.to_string(),
                project,
                number: mr.iid,
                reference: format!("!{}", mr.iid),
                url: mr.web_url,
                title: mr.title,
                author: mr.author.username,
                draft: mr.draft,
            });
        }
    }
    Ok(waiting)
}

#[derive(Deserialize)]
struct MineMr {
    iid: u64,
    project_id: u64,
    web_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    work_in_progress: bool,
    title: String,
    target_branch: String,
    updated_at: String,
    references: References,
}

#[derive(Deserialize)]
struct Project {
    default_branch: Option<String>,
    #[serde(default)]
    archived: bool,
}

#[derive(Deserialize)]
struct MrApprovals {
    approved: bool,
    approvals_left: u64,
    approved_by: Vec<Approver>,
}

#[derive(Deserialize)]
struct Approver {
    user: User,
}

#[derive(Deserialize)]
struct Thread {
    notes: Vec<ThreadNote>,
}

#[derive(Deserialize)]
struct ThreadNote {
    #[serde(default)]
    resolvable: bool,
    resolved: Option<bool>,
}

impl Thread {
    fn is_unresolved(&self) -> bool {
        self.notes.first().is_some_and(|n| n.resolvable)
            && self.notes.iter().any(|n| n.resolved == Some(false))
    }
}

pub fn mine(api: &Api, host: &str, limit: u8) -> Result<Vec<Mine>> {
    let mrs: Vec<MineMr> = api.get(&format!(
        "merge_requests?scope=created_by_me&state=opened&order_by=updated_at&per_page={limit}"
    ))?;
    let mut projects: HashMap<u64, Project> = HashMap::new();
    mrs.into_iter()
        .map(|mr| -> Result<Mine> {
            let project = mr.references.project()?;
            let info = match projects.entry(mr.project_id) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    entry.insert(api.get(&format!("projects/{}", mr.project_id))?)
                }
            };
            let path = view_path(&mr.project_id.to_string(), mr.iid);
            let detail: MrPipeline = api.get(&path)?;
            let pipeline = detail
                .head_pipeline
                .map_or("none", |p| pipeline_state(&p.status));
            let approvals: MrApprovals = api.get(&format!("{path}/approvals"))?;
            let threads: Vec<Thread> =
                api.get_ndjson(&format!("{path}/discussions?per_page=100"))?;
            Ok(Mine {
                forge: Kind::GitLab,
                host: host.to_string(),
                project,
                number: mr.iid,
                reference: format!("!{}", mr.iid),
                url: mr.web_url,
                title: mr.title,
                draft: mr.draft || mr.work_in_progress,
                base: mr.target_branch,
                default_branch: info.default_branch.clone(),
                archived: info.archived,
                updated_at: mr.updated_at,
                status: Status {
                    pipeline,
                    approvals: Approvals {
                        approved: approvals.approved,
                        given: approvals
                            .approved_by
                            .into_iter()
                            .map(|a| a.user.username)
                            .collect(),
                        left: Some(approvals.approvals_left),
                    },
                    unresolved_threads: threads.iter().filter(|t| t.is_unresolved()).count(),
                    mergeable: detail.detailed_merge_status.as_deref() == Some("mergeable"),
                },
            })
        })
        .collect()
}
