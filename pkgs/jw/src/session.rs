use std::collections::BTreeMap;
use std::env;
use std::fmt::Display;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::procs::home;
use crate::record::{now, parse_record, queue_id_of, valid_name, Record, Records, TurnResult};
use crate::shpool::Shpool;
use crate::systemd::Systemd;
use crate::worker;
use crate::{
    SessionAckArgs, SessionGetArgs, SessionImportArgs, SessionListArgs, SessionResultsArgs,
    SessionSetArgs, SessionStatusArgs,
};

const URL_MAX: usize = 2048;

/// name, else the session this process runs in.
pub fn session_name(name: Option<&str>) -> Result<String, String> {
    let name = match name {
        Some(name) => name.to_string(),
        None => env::var("AGENT_SESSION")
            .ok()
            .filter(|name| !name.is_empty())
            .ok_or("no session: pass -s NAME or run in an agent session")?,
    };
    if !valid_name(&name) {
        return Err(format!("invalid session name: '{name}'"));
    }
    Ok(name)
}

fn agent_session_name() -> Result<String, String> {
    let name = env::var("AGENT_SESSION")
        .ok()
        .filter(|name| !name.is_empty())
        .ok_or("not in an agent session")?;
    if !valid_name(&name) {
        return Err(format!("invalid session name: {name}"));
    }
    Ok(name)
}

fn is_https(url: &str) -> bool {
    url.strip_prefix("https://")
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| (b'!'..=b'~').contains(&b)))
}

pub fn cmd_session_get(a: SessionGetArgs) -> Result<(), String> {
    let name = session_name(a.session.as_deref())?;
    let record = Records::open()?
        .read(&name)?
        .ok_or_else(|| format!("no session record {name}"))?;
    println!(
        "{}",
        serde_json::to_string(&record).map_err(|e| e.to_string())?
    );
    Ok(())
}

#[derive(Serialize)]
struct Listed<'a> {
    name: &'a str,
    running: bool,
    /// The numbers of the results the supervisor has not acked.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unacked: Vec<u64>,
    #[serde(flatten)]
    record: &'a Record,
}

pub fn cmd_session_list(a: SessionListArgs) -> Result<(), String> {
    if let Some(name) = a.reports_to.as_deref().filter(|name| !valid_name(name)) {
        return Err(format!("invalid session name: '{name}'"));
    }
    let running = Shpool.list()?;
    let records = Records::open()?;
    let mut unacked = records.unacked()?;
    for (name, record) in records.load_all()? {
        if a.reports_to.is_some() && record.reports_to != a.reports_to {
            continue;
        }
        let listed = Listed {
            name: &name,
            running: if record.headless {
                Systemd.is_active(&worker::unit(&name)) == Some(true)
            } else {
                running.contains_key(&name)
            },
            unacked: unacked.remove(&name).unwrap_or_default(),
            record: &record,
        };
        println!(
            "{}",
            serde_json::to_string(&listed).map_err(|e| e.to_string())?
        );
    }
    Ok(())
}

pub fn cmd_session_results(a: SessionResultsArgs) -> Result<(), String> {
    let name = session_name(a.session.as_deref())?;
    for result in Records::open()?.results(&name)? {
        println!(
            "{}",
            serde_json::to_string(&result).map_err(|e| e.to_string())?
        );
    }
    Ok(())
}

pub fn cmd_session_ack(a: SessionAckArgs) -> Result<(), String> {
    Records::open()?.ack(&a.name, a.seq)
}

pub fn cmd_session_set(a: SessionSetArgs) -> Result<(), String> {
    let name = session_name(a.session.as_deref())?;
    for url in a.url.iter().chain(&a.mr) {
        if url.chars().count() > URL_MAX || !is_https(url) {
            return Err(format!("not an https url: {url}"));
        }
    }
    let restarted = a.workspace.as_deref().is_some_and(|w| !w.is_empty());
    let fields = Record {
        kind: a.kind,
        title: a.title,
        description: a.description,
        url: a.url,
        workspace: a.workspace,
        ..Record::default()
    };
    Records::open()?.update(&name, |r| {
        r.merge(fields.clone());
        if restarted {
            r.clear_marks();
        }
        for url in &a.mr {
            if !r.mrs.contains(url) {
                r.mrs.push(url.clone());
            }
        }
        true
    })?;
    Ok(())
}

pub fn cmd_session_status(a: SessionStatusArgs) -> Result<(), String> {
    let name = agent_session_name()?;
    let state = a.state;
    if a.waiting_for.is_some() && state != "waiting" {
        return Err("--waiting-for needs waiting".to_string());
    }
    let waiting_for: String = a
        .waiting_for
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let waiting_for: String = waiting_for.trim().chars().take(200).collect();
    Records::open()?.set_status(
        &name,
        &state,
        (!waiting_for.is_empty()).then_some(waiting_for),
        a.cache_expires_at,
    )
}

/// Where jw kept the session records, results and queues as files before they moved to NATS KV.
fn files_dir() -> PathBuf {
    let state = match env::var("XDG_STATE_HOME") {
        Ok(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => Path::new(&home()).join(".local/state"),
    };
    state.join("agent-sessions")
}

struct Import {
    store: Records,
    acked_through: BTreeMap<String, u64>,
    failures: usize,
    imported_records: usize,
    imported_results: usize,
    imported_queued: usize,
}

impl Import {
    fn fail(&mut self, subject: impl Display, reason: impl Display) {
        eprintln!("jw: {subject}: {reason}");
        self.failures += 1;
    }

    /// The entries of dir sorted by path; none if it is missing.
    fn entries(&mut self, dir: &Path) -> Vec<PathBuf> {
        let listed = fs::read_dir(dir).and_then(|read| {
            read.map(|e| e.map(|e| e.path()))
                .collect::<Result<Vec<_>, _>>()
        });
        match listed {
            Ok(mut paths) => {
                paths.sort();
                paths
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => vec![],
            Err(e) => {
                self.fail(dir.display(), e);
                vec![]
            }
        }
    }

    /// The files in dir/<session>/ with the session name; a directory with an invalid name is a failure.
    fn session_files(&mut self, dir: &Path) -> Vec<(String, PathBuf)> {
        let mut files = vec![];
        for session in self.entries(dir) {
            let Some(name) = session
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|n| valid_name(n))
                .map(str::to_string)
            else {
                self.fail(session.display(), "invalid session name");
                continue;
            };
            files.extend(
                self.entries(&session)
                    .into_iter()
                    .filter(|f| f.extension().and_then(|e| e.to_str()) != Some("tmp"))
                    .map(|f| (name.clone(), f)),
            );
        }
        files
    }

    fn records(&mut self, dir: &Path) {
        for path in self.entries(dir) {
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Some(name) = path
                .file_stem()
                .and_then(|n| n.to_str())
                .filter(|n| valid_name(n))
            else {
                self.fail(path.display(), "invalid session name");
                continue;
            };
            let old = fs::read(&path).map_err(|e| e.to_string()).and_then(|data| {
                parse_record(&data).ok_or_else(|| "not a session record".to_string())
            });
            let old = match old {
                Ok(old) => old,
                Err(e) => {
                    self.fail(path.display(), e);
                    continue;
                }
            };
            let mut changed = false;
            let mut open = false;
            let written = self.store.update(name, |r| {
                let before = r.clone();
                let mut old = old.clone();
                if r.workspace.is_some() {
                    old.clear_marks();
                }
                open = r.turn_base == Some(r.result_seq) && old.result_seq > r.result_seq;
                if open {
                    old.result_seq = r.result_seq;
                }
                r.fill_from(old);
                changed = *r != before;
                changed
            });
            if open {
                self.fail(name, "turn open, rerun later");
            }
            match written {
                Ok(_) if changed => {
                    println!("record {name}");
                    self.imported_records += 1;
                }
                Ok(_) => {}
                Err(e) => self.fail(path.display(), e),
            }
        }
    }

    /// The result in file and whether it was created; None if it was acked before the import.
    fn result_file(
        &self,
        name: &str,
        file: &Path,
        unacked: &BTreeMap<String, Vec<u64>>,
    ) -> Result<Option<(TurnResult, bool)>, String> {
        let data = fs::read(file).map_err(|e| e.to_string())?;
        let result: TurnResult = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
        let numbered = file.file_stem().and_then(|n| n.to_str());
        if numbered != Some(result.seq.to_string().as_str()) {
            return Err("the file name is not the result number".to_string());
        }
        let kept = unacked
            .get(name)
            .is_some_and(|seqs| seqs.contains(&result.seq));
        if !kept && result.seq <= self.acked_through.get(name).copied().unwrap_or_default() {
            eprintln!("jw: {}: already acked", file.display());
            return Ok(None);
        }
        let created = self.store.import_result(name, &result)?;
        Ok(Some((result, created)))
    }

    fn results(&mut self, dir: &Path) {
        let unacked = match self.store.unacked() {
            Ok(unacked) => unacked,
            Err(e) => {
                self.fail(dir.display(), e);
                return;
            }
        };
        let mut highest: BTreeMap<String, u64> = BTreeMap::new();
        for (name, file) in self.session_files(dir) {
            match self.result_file(&name, &file, &unacked) {
                Ok(Some((result, created))) => {
                    let seq = highest.entry(name.clone()).or_default();
                    *seq = (*seq).max(result.seq);
                    if created {
                        println!("result {name} {}", result.seq);
                        self.imported_results += 1;
                    }
                }
                Ok(None) => {}
                Err(e) => self.fail(file.display(), e),
            }
        }
        for (name, seq) in highest {
            let mut open = false;
            let raised = self.store.update(&name, |r| {
                open = r.result_seq < seq && r.turn_base == Some(r.result_seq);
                let raise = r.result_seq < seq && !open;
                if raise {
                    r.result_seq = seq;
                }
                raise
            });
            match raised {
                Ok(_) if open => self.fail(name, "turn open, rerun later"),
                Ok(_) => {}
                Err(e) => self.fail(name, e),
            }
        }
    }

    fn queue_file(&self, name: &str, file: &Path) -> Result<Option<String>, String> {
        let (nanos, pid) = Some(file)
            .filter(|f| f.extension().and_then(|e| e.to_str()) == Some("txt"))
            .and_then(|f| f.file_stem()?.to_str()?.split_once('-'))
            .and_then(|(nanos, pid)| Some((nanos.parse::<u128>().ok()?, pid.parse::<u32>().ok()?)))
            .ok_or("not a queued message file name")?;
        let id = queue_id_of(nanos, pid);
        let text = fs::read_to_string(file).map_err(|e| e.to_string())?;
        if text.is_empty() {
            return Ok(None);
        }
        Ok(self.store.import_queued(name, &id, &text)?.then_some(id))
    }

    fn queue(&mut self, dir: &Path) {
        for (name, file) in self.session_files(dir) {
            match self.queue_file(&name, &file) {
                Ok(Some(id)) => {
                    println!("queued {name} {id}");
                    self.imported_queued += 1;
                }
                Ok(None) => {}
                Err(e) => self.fail(file.display(), e),
            }
        }
    }
}

pub fn cmd_session_import(a: SessionImportArgs) -> Result<(), String> {
    let dir = a.dir.unwrap_or_else(files_dir);
    if !dir.exists() {
        return Err(format!(
            "nothing to import: {} does not exist",
            dir.display()
        ));
    }
    let store = Records::open()?;
    let acked_through = store
        .load_all()?
        .into_iter()
        .map(|(name, r)| (name, r.result_seq))
        .collect();
    let mut import = Import {
        store,
        acked_through,
        failures: 0,
        imported_records: 0,
        imported_results: 0,
        imported_queued: 0,
    };
    import.records(&dir);
    import.results(&dir.join("results"));
    import.queue(&dir.join("queue"));
    println!(
        "imported {} records, {} results, {} queued messages",
        import.imported_records, import.imported_results, import.imported_queued
    );
    if import.failures > 0 {
        return Err(format!(
            "import incomplete: {} failures, {} left in place",
            import.failures,
            dir.display()
        ));
    }
    let migrated = dir
        .file_name()
        .map(|name| {
            let mut name = name.to_os_string();
            name.push(".migrated");
            dir.with_file_name(name)
        })
        .ok_or_else(|| format!("cannot name the directory next to {}", dir.display()))?;
    if migrated.exists() {
        return Err(format!(
            "{} already exists: {} is not renamed",
            migrated.display(),
            dir.display()
        ));
    }
    fs::rename(&dir, &migrated).map_err(|e| {
        format!(
            "cannot rename {} to {}: {e}",
            dir.display(),
            migrated.display()
        )
    })?;
    println!("renamed {} to {}", dir.display(), migrated.display());
    Ok(())
}

/// Records dir in the worktrees of this agent session.
pub fn track_worktree(records: &Records, dir: &str) -> Result<(), String> {
    let name = agent_session_name()?;
    let real = Some(Path::new(dir))
        .filter(|d| d.is_absolute())
        .and_then(|d| fs::canonicalize(d).ok())
        .filter(|d| d.is_dir())
        .and_then(|d| d.into_os_string().into_string().ok())
        .ok_or_else(|| format!("not an absolute directory: {dir}"))?;
    records.update(&name, |r| {
        let known = r.worktrees.len();
        r.worktrees.retain(|w| Path::new(w).exists());
        let pruned = r.worktrees.len() != known;
        if r.worktrees.contains(&real) {
            return pruned;
        }
        r.worktrees.push(real.clone());
        true
    })?;
    Ok(())
}

pub fn cmd_done() -> Result<(), String> {
    let name = agent_session_name()?;
    Records::open()?.update(&name, |r| {
        r.status = Some("done".to_string());
        r.status_at = Some(now());
        r.waiting_for = None;
        true
    })?;
    eprintln!("jw: {name} is done; it is stopped once it is idle and detached, and the worktrees it created are removed");
    Ok(())
}

#[cfg(test)]
#[path = "../tests/unit/session.rs"]
mod tests;
