use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::api::Api;
use crate::cmd::Result;
use crate::target::{resolve_host, Kind, Target};

pub(crate) mod github;
pub(crate) mod gitlab;

#[derive(Serialize)]
pub struct Pr {
    forge: Kind,
    number: u64,
    #[serde(rename = "ref")]
    reference: String,
    pub(crate) url: String,
    pub(crate) state: String,
    draft: bool,
    title: String,
    body: String,
    base: String,
    head: String,
    pub(crate) head_sha: Option<String>,
    pub(crate) landed: Vec<String>,
}

#[derive(Serialize)]
pub struct PrView {
    #[serde(flatten)]
    pr: Pr,
    host: String,
    project: String,
}

#[derive(Serialize)]
pub struct Checks {
    pub(crate) sha: Option<String>,
    pub(crate) state: String,
    pub(crate) url: Option<String>,
    pub(crate) failed: Vec<FailedJob>,
}

#[derive(Serialize)]
pub struct FailedJob {
    id: u64,
    pub(crate) name: String,
    url: Option<String>,
}

#[derive(Serialize)]
pub struct Comment {
    id: u64,
    kind: String,
    author: String,
    association: Option<String>,
    created_at: String,
    body: String,
    url: Option<String>,
    path: Option<String>,
    line: Option<u64>,
    review_state: Option<String>,
    thread: Option<String>,
}

#[derive(Serialize)]
pub struct Requested {
    forge: Kind,
    host: String,
    project: String,
    number: u64,
    #[serde(rename = "ref")]
    reference: String,
    url: String,
    title: String,
    author: String,
    draft: bool,
}

#[derive(Serialize)]
pub struct Mine {
    forge: Kind,
    host: String,
    project: String,
    number: u64,
    #[serde(rename = "ref")]
    reference: String,
    url: String,
    title: String,
    draft: bool,
    base: String,
    default_branch: Option<String>,
    archived: bool,
    updated_at: String,
    status: Status,
}

#[derive(Serialize)]
pub struct Status {
    pipeline: &'static str,
    approvals: Approvals,
    unresolved_threads: usize,
    mergeable: bool,
}

#[derive(Serialize)]
pub struct Approvals {
    approved: bool,
    given: Vec<String>,
    left: Option<u64>,
}

pub fn mine(hosts: &[String], limit: u8) -> Result<Vec<Mine>> {
    let mut all = Vec::new();
    for host in hosts {
        let target = resolve_host(host);
        let mut found = fetch_mine(&target, limit).map_err(|e| format!("{host}: {e}"))?;
        found.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        all.append(&mut found);
    }
    Ok(all)
}

fn fetch_mine(target: &Target, limit: u8) -> Result<Vec<Mine>> {
    let api = Api::connect(target)?;
    match target.kind {
        Kind::GitLab => gitlab::mine(&api, &target.host, limit),
        Kind::GitHub => github::mine(&api, &target.host, limit),
    }
}

pub fn requested(target: &Target) -> Result<Vec<Requested>> {
    let api = Api::connect(target)?;
    match target.kind {
        Kind::GitLab => gitlab::requested(&api, &target.host),
        Kind::GitHub => github::requested(&api, &target.host),
    }
}

pub fn checks(target: &Target, number: u64) -> Result<Checks> {
    checks_on(&Api::connect(target)?, target, number)
}

pub(crate) fn checks_on(api: &Api, target: &Target, number: u64) -> Result<Checks> {
    match target.kind {
        Kind::GitLab => gitlab::checks(api, &target.project, number),
        Kind::GitHub => github::checks(api, &target.project, number),
    }
}

pub(crate) fn run_checks(api: &Api, target: &Target, id: u64) -> Result<Checks> {
    match target.kind {
        Kind::GitLab => gitlab::pipeline_checks_by_id(api, &target.project, id),
        Kind::GitHub => github::run_checks(api, &target.project, id),
    }
}

pub(crate) fn commit_poller<'a>(
    api: &'a Api,
    target: &'a Target,
    sha: &'a str,
) -> Result<Box<dyn Fn() -> Result<Checks> + 'a>> {
    Ok(match target.kind {
        Kind::GitLab => {
            let branch = gitlab::default_branch(api, &target.project)?;
            Box::new(move || gitlab::commit_checks(api, &target.project, sha, &branch))
        }
        Kind::GitHub => {
            let url = format!(
                "https://{}/{}/commit/{sha}/checks",
                target.host, target.project
            );
            Box::new(move || github::commit_checks(api, &target.project, sha, url.clone()))
        }
    })
}

pub fn comments(target: &Target, number: u64) -> Result<Vec<Comment>> {
    let api = Api::connect(target)?;
    match target.kind {
        Kind::GitLab => gitlab::comments(&api, target, number),
        Kind::GitHub => github::comments(&api, &target.project, number),
    }
}

pub fn job_log(target: &Target, id: u64, tail: usize) -> Result<String> {
    let api = Api::connect(target)?;
    let path = match target.kind {
        Kind::GitLab => gitlab::job_log_path(&target.project, id),
        Kind::GitHub => github::job_log_path(&target.project, id),
    };
    let log = plain_text(&api.get_text(&path)?);
    let lines: Vec<&str> = log.lines().collect();
    Ok(lines[lines.len().saturating_sub(tail)..].join("\n"))
}

fn plain_text(log: &str) -> String {
    let mut out = String::with_capacity(log.len());
    let mut chars = log.chars();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {}
            '\x1b' => {
                if chars.next() == Some('[') {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
            }
            c => out.push(c),
        }
    }
    out
}

pub fn list(target: &Target, head: Option<&str>, limit: u8) -> Result<Vec<Pr>> {
    let api = Api::connect(target)?;
    let project = &target.project;
    Ok(match target.kind {
        Kind::GitLab => api
            .get::<Vec<gitlab::Mr>>(&gitlab::list_path(project, head, limit))?
            .into_iter()
            .map(Pr::from)
            .collect(),
        Kind::GitHub => api
            .get::<Vec<github::Pull>>(&github::list_path(project, head, limit))?
            .into_iter()
            .map(Pr::from)
            .collect(),
    })
}

pub fn create(
    target: &Target,
    head: &str,
    base: &str,
    title: &str,
    body: Option<&str>,
    draft: bool,
) -> Result<Pr> {
    let api = Api::connect(target)?;
    let project = &target.project;
    let body = body.unwrap_or_default();
    Ok(match target.kind {
        Kind::GitLab => {
            let title = if draft {
                format!("Draft: {title}")
            } else {
                title.to_string()
            };
            api.send::<gitlab::Mr>(
                "POST",
                &gitlab::create_path(project),
                &json!({
                    "source_branch": head,
                    "target_branch": base,
                    "title": title,
                    "description": body,
                    "remove_source_branch": true,
                }),
            )?
            .into()
        }
        Kind::GitHub => api
            .send::<github::Pull>(
                "POST",
                &github::create_path(project),
                &json!({
                    "head": head,
                    "base": base,
                    "title": title,
                    "body": body,
                    "draft": draft,
                }),
            )?
            .into(),
    })
}

pub fn edit(
    target: &Target,
    number: u64,
    title: Option<&str>,
    base: Option<&str>,
    body: Option<&str>,
) -> Result<Pr> {
    let api = Api::connect(target)?;
    if title.is_none() && base.is_none() && body.is_none() {
        return fetch(&api, target, number);
    }
    let project = &target.project;
    Ok(match target.kind {
        Kind::GitLab => {
            let path = gitlab::view_path(project, number);
            let title = match title {
                Some(t) => Some(if api.get::<gitlab::Mr>(&path)?.is_draft() {
                    format!("Draft: {}", gitlab::strip_draft(t))
                } else {
                    t.to_string()
                }),
                None => None,
            };
            let fields = given(&[
                ("title", title.as_deref()),
                ("target_branch", base),
                ("description", body),
            ]);
            api.send::<gitlab::Mr>("PUT", &path, &fields)?.into()
        }
        Kind::GitHub => {
            let fields = given(&[("title", title), ("base", base), ("body", body)]);
            api.send::<github::Pull>("PATCH", &github::view_path(project, number), &fields)?
                .into()
        }
    })
}

pub fn close(target: &Target, number: u64) -> Result<Pr> {
    set_state(target, number, false)
}

pub fn reopen(target: &Target, number: u64) -> Result<Pr> {
    set_state(target, number, true)
}

fn set_state(target: &Target, number: u64, open: bool) -> Result<Pr> {
    let api = Api::connect(target)?;
    let project = &target.project;
    Ok(match target.kind {
        Kind::GitLab => api
            .send::<gitlab::Mr>(
                "PUT",
                &gitlab::view_path(project, number),
                &json!({ "state_event": if open { "reopen" } else { "close" } }),
            )?
            .into(),
        Kind::GitHub => api
            .send::<github::Pull>(
                "PATCH",
                &github::view_path(project, number),
                &json!({ "state": if open { "open" } else { "closed" } }),
            )?
            .into(),
    })
}

fn given(fields: &[(&str, Option<&str>)]) -> Value {
    fields
        .iter()
        .filter_map(|(key, value)| value.map(|v| (key.to_string(), Value::from(v))))
        .collect::<Map<_, _>>()
        .into()
}

pub fn view(target: &Target, number: u64) -> Result<PrView> {
    Ok(PrView {
        pr: fetch(&Api::connect(target)?, target, number)?,
        host: target.host.clone(),
        project: target.project.clone(),
    })
}

pub(crate) fn fetch(api: &Api, target: &Target, number: u64) -> Result<Pr> {
    let project = &target.project;
    Ok(match target.kind {
        Kind::GitLab => api
            .get::<gitlab::Mr>(&gitlab::view_path(project, number))?
            .into(),
        Kind::GitHub => api
            .get::<github::Pull>(&github::view_path(project, number))?
            .into(),
    })
}
