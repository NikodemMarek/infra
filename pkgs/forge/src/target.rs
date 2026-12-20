use serde::Serialize;

use crate::cmd::Result;
use crate::jj;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    GitLab,
    GitHub,
}

impl Kind {
    pub fn bin(self) -> &'static str {
        match self {
            Kind::GitLab => "glab",
            Kind::GitHub => "gh",
        }
    }
}

#[derive(Serialize)]
pub struct Target {
    #[serde(rename = "forge")]
    pub kind: Kind,
    pub host: String,
    pub project: String,
}

pub fn resolve(remote: Option<&str>) -> Result<Target> {
    jj::root()?;
    let kind = match jj::config("forge.kind")?.as_deref() {
        None => None,
        Some("gitlab") => Some(Kind::GitLab),
        Some("github") => Some(Kind::GitHub),
        Some(other) => {
            return Err(format!(
                "unknown forge.kind '{other}'; known: gitlab, github"
            ))
        }
    };
    let host = jj::config("forge.host")?;
    let project = jj::config("forge.project")?;
    let (host, project) = match (host, project) {
        (Some(host), Some(project)) => (host, project),
        (host, project) => {
            let name = remote.unwrap_or("origin");
            let url = jj::remote_url(name)?.ok_or_else(|| format!("remote '{name}' not found"))?;
            let (url_host, url_project) = parse_remote_url(&url)?;
            (host.unwrap_or(url_host), project.unwrap_or(url_project))
        }
    };
    let kind = kind.unwrap_or_else(|| kind_of_host(&host));
    Ok(Target {
        kind,
        host,
        project,
    })
}

pub fn resolve_host(host: &str) -> Target {
    Target {
        kind: kind_of_host(host),
        host: host.to_string(),
        project: String::new(),
    }
}

fn kind_of_host(host: &str) -> Kind {
    if host.to_lowercase().contains("github") {
        Kind::GitHub
    } else {
        Kind::GitLab
    }
}

type UrlPath = for<'a> fn(&'a str) -> Option<(Kind, String, &'a str)>;

pub fn resolve_pr(remote: Option<&str>, arg: &str) -> Result<(Target, u64)> {
    resolve_numbered(remote, arg, "merge/pull request number or URL", pr_path)
}

pub fn resolve_run(remote: Option<&str>, arg: &str) -> Result<(Target, u64)> {
    resolve_numbered(remote, arg, "run or pipeline id or URL", run_path)
}

fn resolve_numbered(
    remote: Option<&str>,
    arg: &str,
    noun: &str,
    url_path: UrlPath,
) -> Result<(Target, u64)> {
    let bad = || format!("'{arg}' is not a {noun}");
    if !arg.is_empty() && arg.bytes().all(|b| b.is_ascii_digit()) {
        let number = arg.parse().map_err(|_| bad())?;
        return Ok((resolve(remote)?, number));
    }
    let (host, path) = split_https_url(arg).ok_or_else(bad)?;
    let (kind, project, number) = url_path(path).ok_or_else(bad)?;
    let number = number.parse().map_err(|_| bad())?;
    if host.is_empty() || project.is_empty() {
        return Err(bad());
    }
    let target = Target {
        kind,
        host: host.to_string(),
        project,
    };
    Ok((target, number))
}

fn split_https_url(arg: &str) -> Option<(&str, &str)> {
    let (host, path) = arg.strip_prefix("https://")?.split_once('/')?;
    Some((host, path.split(['?', '#']).next().unwrap_or_default()))
}

fn pr_path(path: &str) -> Option<(Kind, String, &str)> {
    if let Some((project, tail)) = path.split_once("/-/merge_requests/") {
        Some((Kind::GitLab, project.to_string(), tail.split('/').next()?))
    } else if let [owner, repo, "pull", number, ..] = path.split('/').collect::<Vec<_>>()[..] {
        Some((Kind::GitHub, github_project(owner, repo)?, number))
    } else {
        None
    }
}

fn run_path(path: &str) -> Option<(Kind, String, &str)> {
    if let Some((project, tail)) = path.split_once("/-/pipelines/") {
        Some((Kind::GitLab, project.to_string(), tail.split('/').next()?))
    } else if let [owner, repo, "actions", "runs", id, tail @ ..] =
        &path.split('/').collect::<Vec<_>>()[..]
    {
        let tail_ok = match tail {
            [] => true,
            ["job" | "attempts", n] => !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()),
            _ => false,
        };
        tail_ok.then_some(())?;
        Some((Kind::GitHub, github_project(owner, repo)?, *id))
    } else {
        None
    }
}

fn github_project(owner: &str, repo: &str) -> Option<String> {
    [owner, repo]
        .into_iter()
        .all(valid_github_segment)
        .then(|| format!("{owner}/{repo}"))
}

fn valid_github_segment(s: &str) -> bool {
    !matches!(s, "" | "." | "..") && !s.contains(':')
}

fn parse_remote_url(url: &str) -> Result<(String, String)> {
    split_remote_url(url)
        .filter(|(host, project)| !host.is_empty() && !project.is_empty())
        .map(|(host, project)| (host.to_string(), project.to_string()))
        .ok_or_else(|| format!("cannot parse remote URL '{url}'; set forge.host and forge.project"))
}

fn split_remote_url(url: &str) -> Option<(&str, &str)> {
    let (host, path) = match ["ssh://", "https://", "http://", "git://"]
        .iter()
        .find_map(|scheme| url.strip_prefix(scheme))
    {
        Some(rest) => {
            let (authority, path) = rest.split_once('/')?;
            let hostport = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
            (hostport.split(':').next()?, path)
        }
        None => {
            let (head, path) = url.split_once(':')?;
            let host = head.split_once('@').map_or(head, |(_, h)| h);
            if head.contains('/') {
                return None;
            }
            (host, path)
        }
    };
    let path = path.strip_suffix('/').unwrap_or(path);
    let path = path.strip_suffix(".git").unwrap_or(path);
    Some((host, path))
}
