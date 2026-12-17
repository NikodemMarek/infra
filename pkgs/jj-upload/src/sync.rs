use std::collections::{BTreeMap, HashMap, HashSet};

use crate::cmd::Result;
use crate::forge::{description_of, mr_text, strip_stack, Forge, Mr};
use crate::jj::{choose_bookmark, trunc, Commit, Jj, DEFAULT_REVSET, REMOTE_TITLE};

fn first_line(text: &str) -> &str {
    text.split('\n').next().unwrap_or_default()
}

fn names_of(commits: &[Commit], prefix: &str) -> HashMap<String, String> {
    commits
        .iter()
        .filter(|c| !c.bookmarks.is_empty())
        .map(|c| (c.change.clone(), choose_bookmark(c, prefix).0))
        .collect()
}

pub struct Reconciled {
    pub pulled: bool,
    pub outgoing: HashMap<String, Mr>,
}

pub fn reconcile_descriptions(
    commits: &[Commit],
    fg: &Forge,
    prefix: &str,
    pushed: &BTreeMap<String, String>,
    dry_run: bool,
) -> Result<Reconciled> {
    let mut reconciled = Reconciled {
        pulled: false,
        outgoing: HashMap::new(),
    };
    for c in commits {
        let (branch, _) = choose_bookmark(c, prefix);
        if !pushed.contains_key(&branch) {
            continue;
        }
        let Some(mr) = fg.find(&branch)?.filter(|m| m.state != "merged") else {
            continue;
        };
        let local = mr_text(&c.description);
        let remote = (mr.title.trim().to_string(), strip_stack(&mr.body));
        if local == remote {
            continue;
        }
        let known: Vec<(String, String)> = Jj::evolog_descriptions(&c.commit)?
            .iter()
            .map(|d| mr_text(d))
            .collect();
        if known.contains(&remote) {
            if dry_run {
                eprintln!(
                    "  would send title/description of {} to {}",
                    c.short(),
                    mr.reference
                );
            }
            reconciled.outgoing.insert(c.change.clone(), mr);
            continue;
        }
        let remote_desc = description_of(&remote.0, &remote.1);
        if dry_run {
            eprintln!(
                "  would pull title/description of {} into {}",
                mr.reference,
                c.short()
            );
        } else {
            Jj::describe(&c.change, &remote_desc)?;
            reconciled.pulled = true;
            eprintln!(
                "  pulled title/description of {} into {}",
                mr.reference,
                c.short()
            );
        }
    }
    Ok(reconciled)
}

fn merged_bottom(
    remote: &str,
    prefix: &str,
    commits: &[Commit],
    names: &HashMap<String, String>,
    branch: &HashMap<String, (String, String)>,
) -> Vec<Commit> {
    let lookup = || -> Result<Vec<Commit>> {
        let mut merged = Vec::new();
        let mut fg = Forge::new(remote);
        for c in commits {
            let name = match branch.get(&c.change) {
                Some((b, _)) => Some(b.as_str()),
                None => names.get(&c.change).map(String::as_str),
            };
            let mr = find_mr(&mut fg, c, name, prefix)?;
            let state = change_state(c, mr.as_ref())?;
            if let Some(mr) = &mr {
                if state == "changed" {
                    eprintln!(
                        "warning: {} is merged but {} has changes since its last push (or the pushed commit is unknown here); keeping it",
                        mr.reference,
                        c.short()
                    );
                } else if state == "elsewhere" {
                    eprintln!(
                        "warning: {} is merged but not into {} here; keeping it",
                        mr.reference,
                        Jj::trunk_branch(remote)?
                    );
                }
            }
            if state != "merged" {
                break;
            }
            merged.push(c.clone());
        }
        Ok(merged)
    };
    lookup().unwrap_or_else(|e| {
        let message = e.split_whitespace().collect::<Vec<_>>().join(" ");
        eprintln!("warning: cannot look up merged MRs, not dropping any: {message}");
        vec![]
    })
}

pub fn find_mr(
    fg: &mut Forge,
    c: &Commit,
    branch: Option<&str>,
    prefix: &str,
) -> Result<Option<Mr>> {
    let branch = branch.filter(|b| !b.is_empty());
    if let Some(mr) = branch.map(|b| fg.find(b)).transpose()?.flatten() {
        return Ok(Some(mr));
    }
    let suffix = format!("-{}", c.short());
    if let Some(mr) = fg
        .recent()?
        .iter()
        .find(|m| m.head.starts_with(prefix) && m.head.ends_with(&suffix))
    {
        return Ok(Some(mr.clone()));
    }
    if c.description.is_empty() && c.bookmarks.is_empty() {
        return Ok(None);
    }
    let slug = choose_bookmark(c, prefix).0;
    if Some(slug.as_str()) == branch {
        return Ok(None);
    }
    fg.find(&slug)
}

pub fn change_state(c: &Commit, mr: Option<&Mr>) -> Result<String> {
    let Some(mr) = mr else {
        return Ok("no-mr".to_string());
    };
    if mr.state != "merged" {
        return Ok(mr.state.clone());
    }
    let unchanged = match mr.head_sha.as_deref() {
        Some(head) if !Jj::commit_ids(&format!("present({head})"))?.is_empty() => {
            head == c.commit || Jj::interdiff_is_empty(head, &c.commit)?
        }
        _ => false,
    };
    if !unchanged {
        return Ok("changed".to_string());
    }
    for s in mr
        .landed
        .iter()
        .map(String::as_str)
        .chain(mr.head_sha.as_deref())
    {
        if !Jj::commit_ids(&format!("present({s}) & ::trunk()"))?.is_empty() {
            return Ok("merged".to_string());
        }
    }
    Ok("elsewhere".to_string())
}

fn stack_lines(remote: &str, prefix: &str) -> Result<(Vec<String>, bool)> {
    let before = Jj::commits(DEFAULT_REVSET)?;
    if before.is_empty() {
        return Ok((vec![], true));
    }
    let names = names_of(&before, prefix);
    Jj::fetch()?;
    let commits = Jj::commits(DEFAULT_REVSET)?;
    let mut fg = Forge::new(remote);
    let mut lines = Vec::new();
    let mut merged = true;
    for c in &commits {
        let mr = find_mr(&mut fg, c, names.get(&c.change).map(String::as_str), prefix)?;
        let state = change_state(c, mr.as_ref())?;
        merged &= state == "merged";
        let title = first_line(&c.description).replace(['\t', '\r', '\n'], " ");
        lines.push(format!(
            "{}\t{state}\t{}\t{title}",
            c.short(),
            mr.as_ref().map_or("-", |m| m.url.as_str())
        ));
    }
    Ok((lines, merged))
}

pub fn stack_status(remote: &str, prefix: &str) -> i32 {
    match stack_lines(remote, prefix) {
        Err(e) => {
            println!("unknown");
            eprintln!("error: {e}");
            2
        }
        Ok((lines, merged)) => {
            for line in lines {
                println!("{line}");
            }
            if merged {
                println!("merged");
                0
            } else {
                println!("not merged");
                1
            }
        }
    }
}

pub fn sync(remote: &str, prefix: &str, revset: &str) -> Result<Vec<String>> {
    let before = Jj::commits(revset)?;
    let names = names_of(&before, prefix);
    Jj::fetch()?;
    let tips = Jj::remote_branches(remote)?;
    let mut branch: HashMap<String, (String, String)> = HashMap::new();
    for c in &before {
        let known = names.get(&c.change).filter(|b| tips.contains_key(*b));
        let found = match known {
            Some(b) => Some(b.clone()),
            None => {
                let suffix = format!("-{}", c.short());
                tips.keys()
                    .find(|n| n.starts_with(prefix) && n.ends_with(&suffix))
                    .cloned()
            }
        };
        if let Some(b) = found {
            let tip = tips[&b].clone();
            branch.insert(c.change.clone(), (b, tip));
        }
    }

    if !branch.is_empty() {
        let remote_tips = before
            .iter()
            .filter_map(|c| branch.get(&c.change))
            .map(|(_, r)| r.as_str())
            .collect::<Vec<_>>()
            .join(" | ");
        let mine = before
            .iter()
            .map(|c| c.commit.as_str())
            .collect::<Vec<_>>()
            .join(" | ");
        let revived = format!("((::({remote_tips}) ~ ::trunk() ~ ::({mine})) & ::visible_heads())");
        if !Jj::commit_ids(&revived)?.is_empty() {
            Jj::abandon(&revived)?;
        }
    }

    let dropped = merged_bottom(remote, prefix, &before, &names, &branch);
    let mut also = None;
    if !dropped.is_empty() {
        for c in &dropped {
            eprintln!("merged: {} {}", c.short(), first_line(&c.description));
        }
        let all = dropped
            .iter()
            .map(|c| c.commit.as_str())
            .collect::<Vec<_>>()
            .join(" | ");
        let landed: HashSet<String> = Jj::commit_ids(&format!("::trunk() & ({all})"))?
            .into_iter()
            .collect();
        let gone: Vec<&str> = dropped
            .iter()
            .map(|c| c.commit.as_str())
            .filter(|c| !landed.contains(*c))
            .collect();
        if !gone.is_empty() {
            Jj::abandon_all(&gone)?;
        }
        if !Jj::commit_ids("@ & ::trunk()")?.is_empty() {
            Jj::new_on("trunk()")?;
        }
        if dropped.len() < before.len() {
            also = Some(before[dropped.len()].change.as_str());
        }
    }
    Jj::rebase_onto_trunk(also)?;

    let mut failures = Vec::new();
    let mut current = Jj::commits(revset)?;
    current.reverse();
    for c in &current {
        let Some((b, r)) = branch.get(&c.change) else {
            continue;
        };
        let (l, l8) = (c.commit.as_str(), c.short());
        Jj::bookmark_set(b, l)?;
        if r == l {
            continue;
        }
        let marker = format!(r#"description(substring:"{REMOTE_TITLE}{b}")"#);
        if let Some(left) = Jj::change_ids(&format!("{l}:: & {marker}"))?.first() {
            failures.push(format!(
                "unresolved {} for {b}; squash or abandon it first",
                trunc(left, 8)
            ));
            continue;
        }
        let remote_only = Jj::commit_ids(&format!("::{r} ~ ::trunk()"))?;
        if remote_only.is_empty() {
            continue;
        }
        let evolog = Jj::evolog_commit_ids(l)?;
        let evo: HashSet<&str> = evolog.iter().map(String::as_str).collect();
        let x = remote_only.iter().find(|i| evo.contains(i.as_str()));
        if x.is_some_and(|x| x == r) {
            continue;
        }

        let base = x.map_or(l, String::as_str);
        let r12 = trunc(r, 12);
        let what = if x.is_some() {
            format!("Commits on {remote}/{b} that are not in this change, squashed (remote {r12}).")
        } else {
            format!(
                "{remote}/{b} shares no version with this change; this is the whole-tree \
                 difference to it (remote {r12}) and may revert newer trunk changes."
            )
        };
        Jj::new_detached(base, &format!("{REMOTE_TITLE}{b}\n\n{what}"))?;
        let t = Jj::change_ids(&format!("latest(children({base}) & {marker})"))?
            .into_iter()
            .next()
            .ok_or("cannot find the new remote changes commit")?;
        Jj::restore(r, &t)?;
        if base != l {
            Jj::rebase_onto(&t, l)?;
            Jj::abandon(base)?;
        }

        let t8 = trunc(&t, 8);
        if Jj::is_empty(&t)? {
            Jj::abandon(&t)?;
            continue;
        }
        let conflicted = Jj::has_conflict(&t)?;
        if let Some(x) = x {
            if !conflicted && Jj::interdiff_is_empty(x, l)? {
                Jj::squash_into(&t, l)?;
                eprintln!("pulled remote commits of {b} into {l8}");
                continue;
            }
        }
        Jj::rebase_after(&t, l)?;
        let msg = if x.is_some() {
            format!(
                "{b}: the remote has commits not in {l8}; they are in {t8} after it. \
                 Take them: `jj squash -r {t8} -u`. \
                 Discard them: `jj abandon {t8}; jj git push --remote {remote} -b exact:{b}` \
                 (overwrites the remote)."
            )
        } else {
            format!(
                "{b}: {remote}/{b} differs and shares no version with {l8} (rewritten on the \
                 forge, or amended by someone else). Inspect {t8} (whole-tree difference, may \
                 revert newer trunk). Move what you need into {l8} by hand, then \
                 `jj abandon {t8}` and push with `jj git push --remote {remote} -b exact:{b}`."
            )
        };
        failures.push(msg + if conflicted { " (has conflicts)" } else { "" });
    }
    Ok(failures)
}
