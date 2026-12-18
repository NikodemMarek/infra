use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::process;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use crate::agent::runtime_dir;
use crate::cmd::which;
use crate::jj::Jj;
use crate::poll::all_mrs_merged;
use crate::procs::{claude_sessions, in_use, live_claudes, session_procs, Claude};
use crate::record::{now, write_error, Record, Records};
use crate::shpool::Shpool;
use crate::worker::sandbox_dir;
use crate::workspace::{
    ask_lost, clone_names, confirm, fetch, owned_name, realpath, recent, session_dir,
    sessions_root, untracked_work,
};
use crate::{PruneArgs, ReapArgs};

const IDLE_LIMIT: f64 = 4.0 * 3600.0;
const FINISHED_IDLE: u64 = 600;
const PRUNE_AGE: Duration = Duration::from_secs(3600);
const ORPHAN_AGE: Duration = Duration::from_secs(7 * 24 * 3600);
const ORPHAN_EVERY: Duration = Duration::from_secs(24 * 3600);
const REAP_DEADLINE: Duration = Duration::from_secs(600);

type Stopped = (String, String);

pub(crate) fn released(worker: &Record, supervisor: Option<&Record>) -> bool {
    worker.taken.is_some()
        || supervisor.is_none_or(|s| s.status.as_deref() == Some("done") || s.reaped.is_some())
}

fn released_clone(records: &[(String, Record)], r: &Record) -> bool {
    let supervisor = r
        .reports_to
        .as_deref()
        .and_then(|name| records.iter().find(|(n, _)| n == name))
        .map(|(_, s)| s);
    match r.agent {
        Some(_) => released(r, supervisor),
        None => r.sandboxed && r.status.as_deref() == Some("done"),
    }
}

struct Kept {
    error: String,
    loud: bool,
    killed: Vec<Stopped>,
}

impl From<String> for Kept {
    fn from(error: String) -> Kept {
        Kept {
            error,
            loud: false,
            killed: vec![],
        }
    }
}

fn kept(error: &str) -> Kept {
    Kept::from(error.to_string())
}

fn loud(error: String) -> Kept {
    Kept {
        loud: true,
        ..Kept::from(error)
    }
}

fn listed(items: &[String], cap: usize) -> String {
    let more = if items.len() > cap {
        format!(", ... (+{} more)", items.len() - cap)
    } else {
        String::new()
    };
    format!("{}{more}", items[..items.len().min(cap)].join("; "))
}

fn check_claudes(d: &str, sessions: &[Claude], idle: u64) -> Result<Vec<String>, String> {
    let mine = session_procs(sessions, Path::new("/proc"));
    if mine.contains(&process::id()) {
        return Err("this session runs jw".to_string());
    }
    if in_use(d, &mine) {
        return Err("in use by other processes".to_string());
    }
    for c in sessions {
        let status = c.status.as_deref();
        if status != Some("idle") {
            return Err(format!("Claude {} is {}", c.pid, status.unwrap_or("None")));
        }
        if c.agent.is_none() {
            return Err(format!("Claude {} is not an agent session", c.pid));
        }
        if !c
            .status_updated_at
            .is_some_and(|at| now() - at / 1000.0 >= idle as f64)
        {
            return Err(format!("Claude {} idle for less than {idle}s", c.pid));
        }
    }
    let names: BTreeSet<&str> = sessions.iter().filter_map(|c| c.agent.as_deref()).collect();
    let state = Shpool.list()?;
    for name in &names {
        let current = state.get(*name).map(String::as_str);
        if current != Some("disconnected") {
            return Err(format!(
                "shpool session {name} is {}",
                current.unwrap_or("unknown")
            ));
        }
    }
    Ok(names.into_iter().map(str::to_string).collect())
}

fn kill_shpool(d: &str, names: &[String]) -> Result<(), String> {
    for name in names {
        if !Shpool.kill(name)? {
            return Err(format!("shpool kill {name} failed"));
        }
    }
    for _ in 0..50 {
        if !in_use(d, &HashSet::new()) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err(format!(
        "still in use after killing shpool session {}",
        names.join(", ")
    ))
}

fn stop_sessions(d: &str, idle: u64) -> Result<Vec<Stopped>, String> {
    let sessions = claude_sessions(d);
    if sessions.is_empty() {
        if in_use(d, &HashSet::new()) {
            return Err("in use by other processes".to_string());
        }
        return Ok(vec![]);
    }
    kill_shpool(d, &check_claudes(d, &sessions, idle)?)?;
    Ok(sessions
        .into_iter()
        .map(|c| {
            (
                c.agent.unwrap_or_default(),
                c.session_id.unwrap_or_else(|| "?".to_string()),
            )
        })
        .collect())
}

fn clone_dir(name: &str) -> Result<String, String> {
    Ok(sessions_root()?.join(name).to_string_lossy().into_owned())
}

fn retire(
    name: &str,
    yes: bool,
    idle: u64,
    merged_only: bool,
    dry_run: bool,
) -> Result<Vec<Stopped>, Kept> {
    let d = clone_dir(name)?;
    if in_use(&d, &HashSet::new()) {
        let sessions = claude_sessions(&d);
        if sessions.is_empty() {
            return Err(kept("in use by other processes"));
        }
        check_claudes(&d, &sessions, idle)?;
    }
    let jj = Jj::in_dir(&d);
    if jj
        .snapshot_refused()
        .map_err(|e| loud(format!("couldn't snapshot: {e}")))?
    {
        return Err(loud("files too large to snapshot".to_string()));
    }
    let before = jj
        .commit_id()
        .map_err(|e| loud(format!("couldn't read @: {e}")))?;
    let unpushed = jj
        .unpushed(false)
        .map_err(|e| loud(format!("couldn't list unpushed work: {e}")))?;
    if merged_only || !unpushed.is_empty() {
        match jj.stack_merged() {
            Some(true) => {}
            Some(false) if merged_only => return Err(kept("unmerged work")),
            Some(false) => return Err(loud(format!("unpushed work: {}", listed(&unpushed, 5)))),
            None => return Err(loud("couldn't check the stack".to_string())),
        }
        let rest = jj
            .unpushed(true)
            .map_err(|e| loud(format!("couldn't list unpushed work: {e}")))?;
        if !rest.is_empty() {
            return Err(loud(format!("unpushed work: {}", listed(&rest, 5))));
        }
    }
    let lost =
        untracked_work(&d).map_err(|e| loud(format!("couldn't list untracked files: {e}")))?;
    if !lost.is_empty() {
        return Err(loud(format!("untracked files: {}", listed(&lost, 5))));
    }
    if dry_run {
        return Ok(vec![]);
    }
    let asked = if yes {
        vec![]
    } else {
        ask_lost(&d, false, false, &[])?
    };
    let killed = stop_sessions(&d, idle)?;
    match remove_retired(&d, &jj, &before, yes, &asked) {
        Ok(()) => Ok(killed),
        Err(mut e) => {
            e.killed = killed;
            Err(e)
        }
    }
}

fn remove_retired(d: &str, jj: &Jj, before: &str, yes: bool, asked: &[String]) -> Result<(), Kept> {
    if yes {
        jj.status()?;
        let lost = untracked_work(d)?;
        if !lost.is_empty() {
            return Err(loud(format!("untracked files: {}", listed(&lost, 5))));
        }
    } else {
        ask_lost(d, false, true, asked)?;
    }
    if jj.commit_id()? != before {
        return Err(kept("changed while removing"));
    }
    fs::remove_dir_all(d).map_err(|e| loud(e.to_string()))
}

fn killed_note(killed: &[Stopped]) -> String {
    if killed.is_empty() {
        return String::new();
    }
    let names: BTreeSet<&str> = killed.iter().map(|(name, _)| name.as_str()).collect();
    format!(
        " (killed shpool session {})",
        names.into_iter().collect::<Vec<_>>().join(", ")
    )
}

fn kept_sessions(records: &[(String, Record)]) -> HashSet<String> {
    records
        .iter()
        .filter(|(_, r)| {
            r.long_lived()
                && r.reaped.is_none()
                && r.status.as_deref() != Some("done")
                && !released_clone(records, r)
        })
        .map(|(name, _)| name.clone())
        .collect()
}

fn not_candidates(records: &[(String, Record)]) -> HashSet<String> {
    let mut names = kept_sessions(records);
    names.extend(
        records
            .iter()
            .filter(|(_, r)| r.untrusted_clone())
            .map(|(name, _)| name.clone()),
    );
    names
}

fn live_workspaces(records: &[(String, Record)]) -> HashSet<PathBuf> {
    records
        .iter()
        .filter(|(_, r)| r.reaped.is_none() && r.status.as_deref() != Some("done"))
        .filter_map(|(_, r)| {
            let ws = r
                .workspace
                .as_deref()
                .filter(|w| Path::new(w).is_absolute())?;
            Some(realpath(ws))
        })
        .collect()
}

struct Candidate {
    name: String,
    dir: String,
    loads: bool,
}

fn candidates(
    excluded: &HashSet<String>,
    skip: &HashSet<PathBuf>,
    age: Duration,
) -> Vec<Candidate> {
    let Ok(root) = sessions_root() else {
        return vec![];
    };
    let mut found = vec![];
    for name in clone_names() {
        let dir = root.join(&name).to_string_lossy().into_owned();
        if excluded.contains(&name)
            || sandbox_dir(&name).exists()
            || skip.contains(&realpath(&dir))
            || recent(&dir, age)
        {
            continue;
        }
        found.push(Candidate {
            loads: Jj::in_dir(&dir).loads(),
            name,
            dir,
        });
    }
    found
}

fn fetched(name: &str, dir: &str) -> bool {
    let ok = fetch(dir);
    if !ok {
        eprintln!("jw: fetch failed in {name}, keeping it");
    }
    ok
}

pub fn cmd_prune(a: PruneArgs) -> Result<(), String> {
    let records = Records::open()?.load_all()?;
    let live = live_workspaces(&records);
    let mut broken: Vec<Candidate> = vec![];
    for c in candidates(&not_candidates(&records), &HashSet::new(), PRUNE_AGE) {
        if !c.loads && !in_use(&c.dir, &HashSet::new()) {
            broken.push(c);
            continue;
        }
        let merged_only = live.contains(&realpath(&c.dir));
        if !merged_only && !fetched(&c.name, &c.dir) {
            continue;
        }
        match retire(&c.name, a.yes, 3600, merged_only, false) {
            Ok(killed) => {
                eprintln!("jw: removed {}{}", c.name, killed_note(&killed));
            }
            Err(e) => {
                let why = if e.error.is_empty() {
                    String::new()
                } else {
                    format!(": {}", e.error)
                };
                eprintln!("jw: kept {}{why}{}", c.name, killed_note(&e.killed));
            }
        }
    }
    if broken.is_empty() {
        return Ok(());
    }
    if a.yes {
        for c in &broken {
            eprintln!(
                "jw: kept {}: jj can't load it; run jw prune interactively to delete",
                c.name
            );
        }
        return Ok(());
    }
    eprintln!("jw: broken clones (jj cannot read them, so it cannot tell what is in them):");
    for c in &broken {
        eprintln!("  {}", c.name);
    }
    if let Err(e) = confirm(&format!("Delete these {}? [y/N] ", broken.len()), false) {
        eprintln!("jw: kept them: {e}");
        return Ok(());
    }
    for c in &broken {
        fs::remove_dir_all(&c.dir).map_err(|e| format!("{}: {e}", c.dir))?;
        eprintln!("jw: removed {}", c.name);
    }
    Ok(())
}

fn report_stopped(killed: &[Stopped], path: &str, seen: &mut HashSet<String>) {
    for (name, _) in killed {
        seen.insert(name.clone());
        println!("stopped {name} in {path}: jw resume --session {name}");
    }
}

fn mark_record(name: &str, mut mark: impl FnMut(&mut Record)) {
    let updated = Records::open().and_then(|records| {
        records.update(name, |r| {
            mark(r);
            true
        })
    });
    if let Err(e) = updated {
        eprintln!("jw: {name}: {}", write_error(&e));
    }
}

fn removal(dry_run: bool) -> &'static str {
    if dry_run {
        "would remove"
    } else {
        "removed"
    }
}

struct Run {
    dry_run: bool,
    deadline: Instant,
    seen: HashSet<String>,
}

fn reap_worker(name: &str, r: &Record, now: f64, run: &mut Run) -> Option<String> {
    let path = session_dir(name, r);
    if let Some(path) = path.as_deref() {
        if in_use(path, &HashSet::new()) {
            println!("kept {path}: in use by other processes");
            return Some(path.to_string());
        }
    }
    if !run.dry_run {
        if let Some(path) = path.as_deref() {
            if let Err(e) = fs::remove_dir_all(path) {
                println!("kept {path}: {e}");
                return Some(path.to_string());
            }
        }
        let state = sandbox_dir(name);
        match fs::remove_dir_all(&state) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                println!("kept {}: {e}", state.display());
                return path;
            }
            _ => {}
        }
    }
    if path.is_some() {
        println!("{} {name}", removal(run.dry_run));
    }
    if !run.dry_run {
        mark_record(name, |r| r.reaped = Some(now));
    }
    path
}

fn reap_record(
    name: &str,
    r: &Record,
    now: f64,
    records: &[(String, Record)],
    run: &mut Run,
) -> Option<String> {
    let done = r.status.as_deref() == Some("done");
    if !owned_name(name) || r.reaped.is_some() {
        return None;
    }
    if r.untrusted_clone() {
        if !released_clone(records, r) {
            return None;
        }
        if r.agent.is_none() {
            if let Some(path) = session_dir(name, r) {
                if !all_mrs_merged(r) {
                    println!("kept {path}: MRs not merged");
                    return Some(path);
                }
                let finished_at = r.status_at.unwrap_or(now);
                if r.mrs.is_empty() && now - finished_at < ORPHAN_AGE.as_secs_f64() {
                    println!("kept {path}: no MRs, any unpushed work stays for 7 days");
                    return Some(path);
                }
                if !run.dry_run {
                    match stop_sessions(&path, FINISHED_IDLE) {
                        Ok(killed) => report_stopped(&killed, &path, &mut run.seen),
                        Err(_) => return Some(path),
                    }
                }
            }
        }
        return reap_worker(name, r, now, run);
    }
    let path = session_dir(name, r)?;
    if !(done || !r.mrs.is_empty()) {
        return None;
    }
    let removed = format!("{} {name}", removal(run.dry_run));
    if done {
        if !fetched(name, &path) {
            return Some(path);
        }
        if !run.dry_run {
            match stop_sessions(&path, FINISHED_IDLE) {
                Ok(killed) => report_stopped(&killed, &path, &mut run.seen),
                Err(_) => return Some(path),
            }
        }
        match retire(name, true, FINISHED_IDLE, false, run.dry_run) {
            Ok(killed) => {
                report_stopped(&killed, &path, &mut run.seen);
                println!("{removed}");
            }
            Err(e) => {
                report_stopped(&e.killed, &path, &mut run.seen);
                if e.error.is_empty() {
                    println!("kept {path}");
                } else {
                    println!("kept {path}: {}", e.error);
                }
            }
        }
        if !run.dry_run {
            mark_record(name, |r| r.reaped = Some(now));
        }
        return Some(path);
    }
    if !claude_sessions(&path).is_empty() {
        return Some(path);
    }
    match retire(name, true, FINISHED_IDLE, true, run.dry_run) {
        Ok(killed) => {
            report_stopped(&killed, &path, &mut run.seen);
            println!("{removed}");
            if !run.dry_run {
                mark_record(name, |r| r.reaped = Some(now));
            }
        }
        Err(e) => {
            report_stopped(&e.killed, &path, &mut run.seen);
            if e.loud {
                eprintln!("jw: {name}: {}", e.error);
            }
        }
    }
    Some(path)
}

fn orphan_stamp() -> String {
    format!("{}/jw-reap-orphans.stamp", runtime_dir())
}

fn orphans_due() -> bool {
    fs::metadata(orphan_stamp())
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_none_or(|age| age >= ORPHAN_EVERY)
}

fn stamp_orphans() {
    let stamp = orphan_stamp();
    let stamped = fs::File::create(&stamp).and_then(|f| f.set_modified(SystemTime::now()));
    if let Err(e) = stamped {
        eprintln!("jw: {stamp}: {e}");
    }
}

fn reap_orphans(skip: &HashSet<PathBuf>, excluded: &HashSet<String>, run: &mut Run) -> bool {
    for c in candidates(excluded, skip, ORPHAN_AGE) {
        if !c.loads {
            continue;
        }
        if Instant::now() > run.deadline {
            eprintln!("jw: reap: out of time, clones left for the next run");
            return false;
        }
        if !fetched(&c.name, &c.dir) {
            continue;
        }
        match retire(&c.name, true, FINISHED_IDLE, false, run.dry_run) {
            Ok(killed) => {
                report_stopped(&killed, &c.dir, &mut run.seen);
                println!("{} {}", removal(run.dry_run), c.name);
            }
            Err(e) => {
                report_stopped(&e.killed, &c.dir, &mut run.seen);
                if e.loud {
                    println!("kept {}: {}", c.name, e.error);
                }
            }
        }
    }
    true
}

fn stuck(c: &Claude) -> bool {
    c.status.as_deref() == Some("idle")
        || (c.status.as_deref() == Some("waiting")
            && c.waiting_for.as_deref() == Some("permission prompt"))
}

fn idle_sessions(
    claudes: &[Claude],
    state: &HashMap<String, String>,
    kept: &HashSet<String>,
    now: f64,
) -> Vec<(String, String, String)> {
    let mut groups: BTreeMap<&str, Vec<&Claude>> = BTreeMap::new();
    for c in claudes {
        if let Some(name) = c.agent.as_deref() {
            groups.entry(name).or_default().push(c);
        }
    }
    let mut found = vec![];
    for (name, members) in groups {
        if kept.contains(name) || state.get(name).map(String::as_str) != Some("disconnected") {
            continue;
        }
        let all_idle = members.iter().all(|c| {
            stuck(c)
                && c.status_updated_at
                    .is_some_and(|at| now - at / 1000.0 >= IDLE_LIMIT)
        });
        if all_idle {
            let first = members[0];
            found.push((
                name.to_string(),
                first.cwd.clone(),
                first.session_id.clone().unwrap_or_else(|| "?".to_string()),
            ));
        }
    }
    found
}

fn prune_records(store: &Records) {
    if let Err(e) = store.prune(now(), |name| println!("pruned {name}")) {
        eprintln!("jw: prune: {e}");
    }
}

pub fn cmd_reap(a: ReapArgs) -> Result<(), String> {
    let lock_path = format!("{}/jw-reap.lock", runtime_dir());
    let lock = OpenOptions::new()
        .append(true)
        .create(true)
        .open(&lock_path)
        .map_err(|e| format!("{lock_path}: {e}"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            eprintln!("jw: reap already running");
            return Ok(());
        }
        Err(TryLockError::Error(e)) => return Err(format!("{lock_path}: {e}")),
    }
    let missing: Vec<&str> = ["jj", "git"].into_iter().filter(|t| !which(t)).collect();
    if !missing.is_empty() {
        eprintln!("jw: missing on PATH: {}", missing.join(" "));
    }
    let started = now();
    let store = Records::open()?;
    let records = store.load_all()?;
    let kept = kept_sessions(&records);
    let mut run = Run {
        dry_run: a.dry_run,
        deadline: Instant::now() + REAP_DEADLINE,
        seen: HashSet::new(),
    };
    let mut skip = live_workspaces(&records);
    for (i, (name, record)) in records.iter().enumerate() {
        if Instant::now() > run.deadline {
            eprintln!(
                "jw: reap: out of time, {} record(s) left for the next run",
                records.len() - i
            );
            break;
        }
        if !kept.contains(name) {
            let examined = reap_record(name, record, started, &records, &mut run);
            skip.extend(examined.map(realpath));
        }
    }
    if a.dry_run || orphans_due() {
        let finished = reap_orphans(&skip, &not_candidates(&records), &mut run);
        if finished && !a.dry_run {
            stamp_orphans();
        }
    }
    if a.dry_run {
        return Ok(());
    }
    let mut failed = false;
    let idle = idle_sessions(&live_claudes(), &Shpool.list()?, &kept, now());
    for (name, cwd, id) in idle {
        if run.seen.contains(&name) {
            continue;
        }
        if Shpool.kill(&name).unwrap_or(false) {
            report_stopped(&[(name, id)], &cwd, &mut run.seen);
        } else {
            eprintln!("jw: shpool kill {name} failed");
            failed = true;
        }
    }
    prune_records(&store);
    if failed {
        return Err(String::new());
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/unit/reap.rs"]
mod idle_tests;
