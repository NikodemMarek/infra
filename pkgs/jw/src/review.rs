use std::fs;
use std::path::Path;
use std::thread;

use serde::Deserialize;

use crate::forge::Forge;
use crate::jj::Jj;
use crate::workspace::{add_workspace, basename, fetch_or_continue, repos, rmdir_agents, root};
use crate::ReviewArgs;

#[derive(Deserialize)]
struct PrView {
    host: String,
    project: String,
    number: u64,
    head_sha: Option<String>,
}

#[derive(Deserialize)]
struct Target {
    host: String,
    project: String,
}

fn is_commit_id(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn find_clone(host: &str, project: &str) -> Result<String, String> {
    let needle = project.to_ascii_lowercase();
    let homes: Vec<String> = repos()
        .into_iter()
        .map(|repo| format!("{}/{repo}", root()))
        .collect();
    let candidates: Vec<&String> = thread::scope(|s| {
        let handles: Vec<_> = homes
            .iter()
            .map(|home| {
                s.spawn(|| {
                    Jj::in_dir(home)
                        .remotes()
                        .is_ok_and(|r| r.to_ascii_lowercase().contains(&needle))
                })
            })
            .collect();
        homes
            .iter()
            .zip(handles)
            .filter_map(|(home, h)| h.join().unwrap_or(false).then_some(home))
            .collect()
    });
    let mut found = vec![];
    for home in candidates {
        let Ok(t) = Forge::in_dir(home).json::<Target>(&["repo"]) else {
            continue;
        };
        if t.host.eq_ignore_ascii_case(host) && t.project.eq_ignore_ascii_case(project) {
            found.push(basename(home).to_string());
        }
    }
    if found.len() > 1 {
        let last = project.rsplit('/').next().unwrap_or(project);
        if let Some(repo) = found.iter().find(|r| r.eq_ignore_ascii_case(last)) {
            found = vec![repo.clone()];
        }
    }
    match found.as_slice() {
        [] => Err(format!(
            "no clone of {host}/{project} under {}; jw clone https://{host}/{project}.git",
            root()
        )),
        [repo] => Ok(format!("{}/{repo}", root())),
        _ => Err(format!(
            "several clones of {host}/{project}: {}",
            found.join(", ")
        )),
    }
}

fn discard(home: &str, name: &str) {
    let _ = Jj::in_dir(home).workspace_forget(Some(name));
    let _ = fs::remove_dir_all(format!("{home}.agents/{name}"));
    rmdir_agents(home);
}

pub fn cmd_review(a: ReviewArgs) -> Result<(), String> {
    let pr: PrView = Forge::here().json(&["pr", "view", &a.url])?;
    let head = pr
        .head_sha
        .filter(|sha| is_commit_id(sha))
        .ok_or_else(|| format!("no head commit for {}", a.url))?;
    let home = find_clone(&pr.host, &pr.project)?;
    fetch_or_continue(&home);
    if !Jj::in_dir(&home).is_commit(&head) {
        return Err(format!(
            "head {} of {} is not in {} (fork, or branch deleted?)",
            &head[..8],
            a.url,
            basename(&home)
        ));
    }
    let name = format!("r-{}", pr.number);
    let dir = format!("{home}.agents/{name}");
    if Path::new(&dir).exists() {
        let jj = Jj::in_dir(&dir);
        if jj.untouched()? {
            jj.query(&["new", &head])?;
        } else {
            eprintln!(
                "jw: {dir} holds work, left as it is (MR head {})",
                &head[..8]
            );
        }
        println!("{dir}");
        return Ok(());
    }
    if let Err(e) = add_workspace(&home, &head, &name, None) {
        discard(&home, &name);
        return Err(if e.is_empty() {
            "jj workspace add failed".to_string()
        } else {
            e
        });
    }
    println!("{dir}");
    Ok(())
}
