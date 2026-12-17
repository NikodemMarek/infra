use std::fs;

use serde::Deserialize;

use crate::clone;
use crate::forge::Forge;
use crate::jj::{is_commit_id, Jj};
use crate::repos;
use crate::workspace::{fetch_or_continue, review_name, sessions_root};
use crate::ReviewArgs;

#[derive(Deserialize)]
struct PrView {
    host: String,
    project: String,
    number: u64,
    head_sha: Option<String>,
}

pub fn cmd_review(a: ReviewArgs) -> Result<(), String> {
    let pr: PrView = Forge::here().json(&["pr", "view", &a.url])?;
    let head = pr
        .head_sha
        .filter(|sha| is_commit_id(sha))
        .ok_or_else(|| format!("no head commit for {}", a.url))?;
    let repo = repos::resolve(
        &format!("https://{}/{}.git", pr.host, pr.project),
        !repos::sandboxed(),
    )?;
    let dir = sessions_root()?.join(review_name(&repo.name, pr.number));
    let path = dir.to_string_lossy().into_owned();
    let created = match fs::symlink_metadata(&dir) {
        Err(_) => true,
        Ok(m) if m.is_dir() => false,
        Ok(_) => return Err(format!("{path} is not a directory")),
    };
    if created {
        clone::create(&dir, &repo.url, None)?;
    } else {
        fetch_or_continue(&path);
    }
    let jj = Jj::in_dir(&path);
    if !jj.is_commit(&head) {
        if created {
            let _ = fs::remove_dir_all(&dir);
        }
        return Err(format!(
            "head {} of {} is not in {} (fork, or branch deleted?)",
            &head[..8],
            a.url,
            repo.name
        ));
    }
    if jj.untouched()? {
        jj.query(&["new", &head])?;
    } else {
        eprintln!(
            "jw: {path} holds work, left as it is (MR head {})",
            &head[..8]
        );
    }
    println!("{path}");
    Ok(())
}
