use std::env;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

use crate::jj::Jj;
use crate::procs::claude_dir;
use crate::record::{now, valid_name, Records};
use crate::session::track_worktree;
use crate::workspace::{basename, dirname, has_agents_suffix, is_dir, layout, realpath};

const LOCK_WAIT: Duration = Duration::from_secs(120);
const NAME_MAX: usize = 100;
const GC_AGE: f64 = 24.0 * 3600.0;
const HOLDS_WORK: &str = "holds work";

#[derive(Serialize, Deserialize)]
struct Entry {
    name: String,
    root: String,
    dir: String,
    #[serde(default)]
    agents: String,
    base: String,
    kind: String,
    #[serde(default)]
    touched: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ws: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    warned: bool,
}

impl Entry {
    fn ws_name(&self) -> &str {
        self.ws.as_deref().unwrap_or(&self.name)
    }
}

struct Registry {
    dir: PathBuf,
}

impl Registry {
    fn new(root: &str) -> Registry {
        let store = Path::new(root).join(".jj/repo");
        let store = match fs::read_to_string(&store) {
            Ok(target) => store.with_file_name(target.trim()),
            Err(_) => store,
        };
        let hash = format!(
            "{:x}",
            Sha256::digest(realpath(store).as_os_str().as_bytes())
        );
        Registry {
            dir: Path::new(&claude_dir()).join("jj-agents").join(&hash[..16]),
        }
    }

    fn all() -> impl Iterator<Item = Registry> {
        fs::read_dir(Path::new(&claude_dir()).join("jj-agents"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|d| Registry { dir: d.path() })
    }

    fn find_agent(agent_id: &str) -> Option<(Registry, Entry)> {
        if !is_hex(agent_id) {
            return None;
        }
        let name = format!("agent-{agent_id}");
        Registry::all().find_map(|reg| {
            let entry = reg.load(&name)?;
            Some((reg, entry))
        })
    }

    fn find_dir(path: &str) -> Option<(Registry, Entry)> {
        let want = realpath(path);
        Registry::all().find_map(|reg| {
            let entry = reg
                .entries()
                .into_iter()
                .find(|e| realpath(&e.dir) == want)?;
            Some((reg, entry))
        })
    }

    fn entries(&self) -> Vec<Entry> {
        let Ok(files) = fs::read_dir(&self.dir) else {
            return vec![];
        };
        let mut names: Vec<String> = files
            .flatten()
            .filter_map(|f| {
                let file = f.file_name().into_string().ok()?;
                file.strip_suffix(".json").map(str::to_string)
            })
            .collect();
        names.sort();
        names.iter().filter_map(|n| self.load(n)).collect()
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.json"))
    }

    fn load(&self, name: &str) -> Option<Entry> {
        let mut entry: Entry = serde_json::from_slice(&fs::read(self.path(name)).ok()?).ok()?;
        if entry.agents.is_empty() {
            entry.agents = dirname(&entry.dir).to_string();
        }
        Some(entry)
    }

    fn save(&self, entry: &Entry) -> io::Result<()> {
        let tmp = self.dir.join(format!("{}.json.tmp", entry.name));
        fs::write(&tmp, serde_json::to_string_pretty(entry)?)?;
        fs::rename(tmp, self.path(&entry.name))
    }

    fn remove(&self, name: &str) {
        let _ = fs::remove_file(self.path(name));
    }

    fn lock(&self, wait: Duration) -> Result<File, String> {
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join(".lock"))
            .map_err(|e| e.to_string())?;
        let deadline = Instant::now() + wait;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(TryLockError::WouldBlock) => {
                    if Instant::now() >= deadline {
                        return Err("timed out waiting for the registry lock".to_string());
                    }
                    thread::sleep(Duration::from_millis(200));
                }
                Err(TryLockError::Error(e)) => return Err(e.to_string()),
            }
        }
    }
}

fn mcp_defaults(dir: &str) {
    if let Err(e) = Command::new("claude-mcp-defaults")
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
    {
        eprintln!("jw: claude-mcp-defaults: {e}");
    }
}

fn git(cwd: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(["-C", cwd])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "`git {}`: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    eprint!("{stdout}");
    Ok(stdout)
}

fn create_git(cwd: &str, name: &str) -> Result<String, String> {
    let top = git(cwd, &["rev-parse", "--show-toplevel"])?
        .trim()
        .to_string();
    let wt = format!("{top}/.claude/worktrees/{name}");
    if is_dir(&wt) {
        return Ok(wt);
    }
    let branch = format!("worktree-{name}");
    fs::create_dir_all(dirname(&wt)).map_err(|e| e.to_string())?;
    let branch_exists = Command::new("git")
        .args(["-C", top.as_str(), "show-ref", "--verify", "--quiet"])
        .arg(format!("refs/heads/{branch}"))
        .stdin(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if branch_exists {
        git(&top, &["worktree", "add", &wt, &branch])?;
    } else {
        git(&top, &["worktree", "add", "-b", &branch, &wt, "HEAD"])?;
    }
    mcp_defaults(&wt);
    Ok(wt)
}

fn is_hex(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn forget(root: &str, ws: &str) {
    let _ = Jj::repo(root).query(&["--ignore-working-copy", "workspace", "forget", ws]);
}

fn workspace_names(jj: &Jj) -> Result<Vec<String>, String> {
    let out = jj.query(&[
        "--ignore-working-copy",
        "workspace",
        "list",
        "-T",
        r#"name ++ "\n""#,
    ])?;
    Ok(out.split_whitespace().map(str::to_string).collect())
}

fn base_change(jj: &Jj, session: bool) -> Result<String, String> {
    if session {
        let want = env::var("CLAUDE_WORKSPACE_BASE").unwrap_or_default();
        let one_change = !want.is_empty()
            && want.bytes().all(|b| b.is_ascii_lowercase())
            && jj
                .query(&[
                    "--ignore-working-copy",
                    "log",
                    "--no-graph",
                    "-r",
                    &format!("change_id({want})"),
                    "-T",
                    r#"change_id ++ "\n""#,
                ])
                .is_ok_and(|ids| ids.split_whitespace().count() == 1);
        if one_change {
            return Ok(want);
        }
        let trunk = jj
            .query(&[
                "--ignore-working-copy",
                "log",
                "--no-graph",
                "-r",
                "trunk()",
                "-T",
                r#"if(root, "", change_id)"#,
            ])
            .unwrap_or_default();
        if !trunk.trim().is_empty() {
            return Ok(trunk.trim().to_string());
        }
    }
    let id = jj.query(&["log", "--no-graph", "-r", "@", "-T", "change_id"])?;
    Ok(id.trim().to_string())
}

fn create_locked(reg: &Registry, root: &str, name: &str) -> Result<(String, bool), String> {
    let jj = Jj::repo(root);
    let agent_hex = name.strip_prefix("agent-").filter(|h| is_hex(h));
    let (wsname, kind) = match agent_hex {
        Some(hex) => (format!("a-{hex}"), "agent"),
        None => (name.to_string(), "session"),
    };
    if let Some(mut entry) = reg.load(name) {
        if is_dir(&entry.dir) {
            entry.touched = now();
            reg.save(&entry).map_err(|e| e.to_string())?;
            return Ok((entry.dir, false));
        }
        forget(root, entry.ws_name());
        let _ = git(root, &["worktree", "prune"]);
        reg.remove(name);
    } else if workspace_names(&jj)?.contains(&wsname) {
        return Err(format!(
            "a jj workspace named '{wsname}' already exists and isn't managed by this hook"
        ));
    }
    let agents = format!("{}.agents", layout(root).2);
    let dir = format!("{agents}/{wsname}");
    if fs::symlink_metadata(&dir).is_ok() {
        return Err(format!("{dir} already exists"));
    }
    let base = base_change(&jj, kind == "session")?;
    fs::create_dir_all(&agents).map_err(|e| e.to_string())?;
    jj.query(&[
        "workspace",
        "add",
        &format!("--name={wsname}"),
        "-r",
        &format!("change_id({base})"),
        &dir,
    ])?;
    mcp_defaults(&dir);
    let entry = Entry {
        name: name.to_string(),
        root: root.to_string(),
        dir: dir.clone(),
        agents,
        base,
        kind: kind.to_string(),
        touched: now(),
        ws: (wsname != name).then_some(wsname.clone()),
        warned: false,
    };
    if let Err(e) = reg.save(&entry) {
        forget(root, &wsname);
        let _ = fs::remove_dir_all(&dir);
        return Err(e.to_string());
    }
    Ok((dir, true))
}

pub fn create(name: &str, cwd: &str) -> Result<String, String> {
    if !valid_name(name) || name.len() > NAME_MAX {
        return Err(format!("invalid worktree name '{name}'"));
    }
    let Ok(root) = Jj::in_dir(cwd).workspace_root() else {
        return create_git(cwd, name);
    };
    let reg = Registry::new(&root);
    fs::create_dir_all(&reg.dir).map_err(|e| e.to_string())?;
    let (dir, created) = {
        let _lock = reg.lock(LOCK_WAIT)?;
        create_locked(&reg, &root, name)?
    };
    if created {
        if env::var("AGENT_SESSION").is_ok_and(|s| !s.is_empty()) {
            if let Err(e) = Records::open().and_then(|records| track_worktree(&records, &dir)) {
                eprintln!("jw: session worktree {dir}: {e}");
            }
        }
        gc(false);
    }
    Ok(dir)
}

enum Fail {
    Conflict(String),
    Other(String),
}

impl From<String> for Fail {
    fn from(e: String) -> Fail {
        Fail::Other(e)
    }
}

impl From<Fail> for String {
    fn from(fail: Fail) -> String {
        match fail {
            Fail::Conflict(e) | Fail::Other(e) => e,
        }
    }
}

fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

fn refresh(ws: &str) -> Result<(), String> {
    let jj = Jj::repo(ws);
    if let Err(e) = jj.query(&["workspace", "update-stale"]) {
        if !e.contains("not stale") {
            return Err(e);
        }
    }
    let cid = jj.query(&["log", "--no-graph", "-r", "@", "-T", "change_id"])?;
    let twins = format!("change_id({}) ~ @", cid.trim());
    let ids = jj.query(&[
        "log",
        "--no-graph",
        "-r",
        &twins,
        "-T",
        r#"commit_id.short() ++ " ""#,
    ])?;
    let ids: Vec<&str> = ids.split_whitespace().collect();
    if !ids.is_empty() {
        jj.query(&["squash", "--from", &twins, "--into", "@", "-u"])?;
        eprintln!(
            "jw: folded unsaved edits ({}) back into @ of {ws}",
            ids.join(", ")
        );
    }
    jj.query(&["status"])?;
    Ok(())
}

fn check_base(jj: &Jj, base: &str) -> Result<(), String> {
    let states = jj
        .query(&[
            "log",
            "--no-graph",
            "-r",
            &format!("change_id({base})"),
            "-T",
            r#"if(immutable, "immutable", "ok") ++ "\n""#,
        ])
        .unwrap_or_default();
    let states: Vec<&str> = states.split_whitespace().collect();
    let b8 = short(base);
    match states[..] {
        [] => return Err(format!("base change {b8} is gone")),
        ["immutable"] => {
            return Err(format!("base change {b8} is immutable now"));
        }
        [_] => {}
        _ => return Err(format!("base change {b8} is divergent")),
    }
    let stray = jj.query(&[
        "log",
        "--no-graph",
        "-r",
        &format!("(change_id({base})..@) ~ change_id({base})::"),
        "-T",
        r#"change_id.short(8) ++ " ""#,
    ])?;
    let stray: Vec<&str> = stray.split_whitespace().collect();
    if !stray.is_empty() {
        return Err(format!(
            "the agent's @ is no longer on top of base {b8} (also contains {})",
            stray.join(", ")
        ));
    }
    Ok(())
}

fn changed_files(jj: &Jj, base: &str) -> Result<usize, String> {
    let out = jj.query(&[
        "diff",
        "--from",
        &format!("change_id({base})"),
        "--to",
        "@",
        "--name-only",
    ])?;
    Ok(out.lines().filter(|l| !l.is_empty()).count())
}

fn integrate(entry: &Entry) -> Result<Option<String>, Fail> {
    let base = &entry.base;
    refresh(&entry.root)?;
    refresh(&entry.dir)?;
    let agent = Jj::repo(&entry.dir);
    check_base(&agent, base)?;
    let files = changed_files(&agent, base)?;
    if files == 0 {
        return Ok(None);
    }
    agent.query(&[
        "squash",
        "--from",
        &format!("change_id({base})..@"),
        "--into",
        &format!("change_id({base})"),
        "-u",
    ])?;
    refresh(&entry.root)?;
    let caller = Jj::repo(&entry.root);
    let info = caller.query(&[
        "log",
        "--no-graph",
        "-r",
        &format!("change_id({base})"),
        "-T",
        r#"change_id.short(8) ++ "\x1f" ++ description.first_line() ++ "\n""#,
    ])?;
    let [info] = info.lines().collect::<Vec<_>>()[..] else {
        return Err(format!(
            "base change {} became divergent while squashing (a concurrent jj command?); check `jj log -r 'change_id({base})'`",
            short(base)
        )
        .into());
    };
    let (cid, title) = info.split_once('\x1f').unwrap_or((info, ""));
    let title = if title.is_empty() {
        "(no description)"
    } else {
        title
    };
    let msg = format!(
        "jj: squashed {files} file(s) from agent workspace {} into {cid} {title}",
        entry.ws_name()
    );
    let conflicts = caller.query(&[
        "log",
        "--no-graph",
        "-r",
        &format!("change_id({base}):: & conflicts() ~ empty()"),
        "-T",
        r#"change_id.short(8) ++ " ""#,
    ])?;
    let conflicts: Vec<&str> = conflicts.split_whitespace().collect();
    if !conflicts.is_empty() {
        return Err(Fail::Conflict(format!(
            "{msg}, which left CONFLICTS in {} (jj resolve --list -r <change>)",
            conflicts.join(", ")
        )));
    }
    Ok(Some(msg))
}

fn stop_locked(reg: &Registry, name: &str) -> Result<Option<String>, Fail> {
    let _lock = reg.lock(LOCK_WAIT)?;
    let Some(mut entry) = reg.load(name) else {
        return Ok(None);
    };
    if !is_dir(&entry.dir) {
        return Err(format!("workspace {} no longer exists", entry.dir).into());
    }
    let msg = integrate(&entry)?;
    entry.touched = now();
    reg.save(&entry).map_err(|e| e.to_string())?;
    Ok(msg)
}

pub fn stop(agent_id: &str, cwd: &str) -> Result<Vec<String>, String> {
    let Some((reg, entry)) = Registry::find_agent(agent_id) else {
        return Ok(vec![]);
    };
    if !realpath(cwd).starts_with(realpath(&entry.dir)) {
        return Ok(vec![]);
    }
    match stop_locked(&reg, &entry.name) {
        Ok(msg) => {
            let mut notes: Vec<String> = msg.into_iter().collect();
            notes.extend(gc(true));
            Ok(notes)
        }
        Err(Fail::Conflict(e)) => Err(format!("{e}.")),
        Err(Fail::Other(e)) => Err(format!(
            "jj integration problem: {e}. The agent's work is kept in {}.",
            entry.dir
        )),
    }
}

fn delete_workspace(reg: &Registry, entry: &Entry) -> Result<(), String> {
    let agents = realpath(&entry.agents);
    let d = realpath(&entry.dir);
    let d_name = d.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if d.parent() != Some(agents.as_path())
        || !has_agents_suffix(&agents.to_string_lossy())
        || !valid_name(d_name)
    {
        return Err(format!(
            "refusing to delete {}: not a workspace directly under a <repo>.agents directory",
            d.display()
        ));
    }
    let d = d.to_string_lossy().into_owned();
    let forgotten = is_dir(&d)
        && Jj::repo(&d)
            .query(&["--ignore-working-copy", "workspace", "forget"])
            .is_ok();
    if !forgotten {
        forget(&entry.root, entry.ws_name());
    }
    if let Err(e) = fs::remove_dir_all(&d) {
        if e.kind() != io::ErrorKind::NotFound {
            return Err(format!("couldn't delete {d}: {e}"));
        }
    }
    let _ = git(&entry.root, &["worktree", "prune"]);
    reg.remove(&entry.name);
    let _ = fs::remove_dir(&agents);
    Ok(())
}

fn remove_git(path: &str) -> Result<(), String> {
    if Jj::in_dir(path)
        .workspace_root()
        .is_ok_and(|root| realpath(root) == realpath(path))
    {
        return Ok(());
    }
    if git(path, &["status", "--porcelain"])?.trim().is_empty() {
        git(path, &["worktree", "remove", path])?;
    }
    Ok(())
}

fn remove_locked(reg: &Registry, name: &str, path: &str) -> Result<(), String> {
    let _lock = reg.lock(LOCK_WAIT)?;
    let Some(entry) = reg.load(name) else {
        return Ok(());
    };
    if entry.kind == "agent" {
        if let Some(msg) = integrate(&entry)? {
            eprintln!("jw: {msg}");
        }
    } else if changed_files(&Jj::repo(&entry.dir), &entry.base)? > 0 {
        eprintln!("jw: keeping {path}: it has changes");
        return Ok(());
    }
    delete_workspace(reg, &entry)
}

pub fn remove(path: &str) -> Result<(), String> {
    if !is_dir(path) {
        return Ok(());
    }
    match Registry::find_dir(path) {
        Some((reg, entry)) => remove_locked(&reg, &entry.name, path),
        None => remove_git(path),
    }
}

fn has_work(entry: &Entry) -> Result<bool, String> {
    if !is_dir(&entry.dir) {
        return Ok(false);
    }
    refresh(&entry.dir)?;
    let jj = Jj::repo(&entry.dir);
    if jj.snapshot_refused()? {
        return Ok(true);
    }
    let bases = jj.query(&[
        "log",
        "--no-graph",
        "-r",
        &format!("change_id({})", entry.base),
        "-T",
        r#"change_id ++ "\n""#,
    ])?;
    if bases.split_whitespace().count() != 1 {
        let tip = jj.query(&[
            "log",
            "--no-graph",
            "-r",
            "@",
            "-T",
            r#"if(empty, "", "x")"#,
        ])?;
        return Ok(!tip.trim().is_empty());
    }
    Ok(changed_files(&jj, &entry.base)? > 0)
}

fn try_drop(reg: &Registry, entry: &Entry) -> Result<Option<&'static str>, String> {
    if is_dir(&format!("{}/.jj", entry.dir))
        && !workspace_names(&Jj::repo(&entry.dir))?
            .iter()
            .any(|n| n == entry.ws_name())
    {
        return Ok(Some("workspace name not in jj workspace list"));
    }
    if has_work(entry)? {
        return Ok(Some(HOLDS_WORK));
    }
    delete_workspace(reg, entry)?;
    Ok(None)
}

fn drop_locked(reg: &Registry, name: &str, dir: &str) -> Result<Option<&'static str>, String> {
    let _lock = reg.lock(LOCK_WAIT)?;
    let Some(entry) = reg.load(name) else {
        return Ok(is_dir(dir).then_some("registry entry vanished"));
    };
    try_drop(reg, &entry)
}

pub fn drop(dir: &str) -> Option<String> {
    let Some((reg, entry)) = Registry::find_dir(dir) else {
        return Some("not a hook-created workspace".to_string());
    };
    match drop_locked(&reg, &entry.name, dir) {
        Ok(kept) => kept.map(str::to_string),
        Err(e) => Some(e.split_whitespace().collect::<Vec<_>>().join(" ")),
    }
}

pub fn is_agent(dir: &str) -> bool {
    Registry::find_dir(dir).is_some_and(|(_, entry)| entry.kind == "agent")
}

fn last_activity(entry: &Entry) -> f64 {
    let transcript = format!("subagents/{}.jsonl", entry.name);
    fs::read_dir(Path::new(&claude_dir()).join("projects"))
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|project| fs::read_dir(project.path()).into_iter().flatten().flatten())
        .filter_map(|session| {
            let written = fs::metadata(session.path().join(&transcript))
                .ok()?
                .modified()
                .ok()?;
            Some(written.duration_since(UNIX_EPOCH).ok()?.as_secs_f64())
        })
        .fold(entry.touched, f64::max)
}

fn gc_entry(reg: &Registry, entry: &mut Entry, report: bool) -> Result<Option<String>, String> {
    if !is_dir(&entry.dir) {
        delete_workspace(reg, entry)?;
        eprintln!("jw: forgot workspace {}: its directory is gone", entry.name);
        return Ok(None);
    }
    if entry.kind != "agent"
        || now() - entry.touched < GC_AGE
        || now() - last_activity(entry) < GC_AGE
    {
        return Ok(None);
    }
    match try_drop(reg, entry)? {
        None => eprintln!("jw: cleaned up idle workspace {}", entry.name),
        Some(HOLDS_WORK) => {
            if report && !entry.warned {
                entry.warned = true;
                reg.save(entry).map_err(|e| e.to_string())?;
                return Ok(Some(format!(
                    "jj: idle agent workspace {} holds changes that aren't integrated; integrate them or delete it",
                    entry.dir
                )));
            }
        }
        Some(why) => eprintln!("jw: gc {}: {why}", entry.name),
    }
    Ok(None)
}

fn gc(report: bool) -> Vec<String> {
    let mut warnings = vec![];
    for reg in Registry::all() {
        let Ok(_lock) = reg.lock(Duration::ZERO) else {
            continue;
        };
        for mut entry in reg.entries() {
            match gc_entry(&reg, &mut entry, report) {
                Ok(warning) => warnings.extend(warning),
                Err(e) => eprintln!("jw: gc {}: {e}", entry.name),
            }
        }
    }
    warnings
}

pub fn slug(title: &str) -> String {
    let mut out = String::new();
    for c in title
        .replace('ł', "l")
        .replace('Ł', "L")
        .nfkd()
        .filter(char::is_ascii)
    {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-');
    out[..out.len().min(40)].trim_end_matches('-').to_string()
}

fn is_session_name(name: &str) -> bool {
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    matches!(
        name.split('-').collect::<Vec<_>>()[..],
        ["s", a, b, n] if a.len() == 4 && b.len() == 6 && all_digits(a) && all_digits(b) && all_digits(n)
    )
}

pub fn title(session_name: &str, dir: &str) {
    let t = slug(session_name);
    if t.is_empty() || dir.is_empty() {
        return;
    }
    let mut root = realpath(dir);
    while !root.join(".jj").is_dir() {
        if !root.pop() {
            return;
        }
    }
    let root = root.to_string_lossy().into_owned();
    let name = basename(&root);
    if !is_session_name(name) {
        return;
    }
    let reg = Registry::new(&root);
    if !reg.load(name).is_some_and(|e| {
        e.kind == "session" && e.ws.is_none() && realpath(&e.dir) == Path::new(&root)
    }) {
        return;
    }
    let Ok(_lock) = reg.lock(Duration::ZERO) else {
        return;
    };
    let Some(mut entry) = reg.load(name).filter(|e| e.ws.is_none()) else {
        return;
    };
    let jj = Jj::repo(&root);
    let Ok(taken) = workspace_names(&jj) else {
        return;
    };
    let mut new = format!("s-{t}");
    let mut n = 2;
    while taken.contains(&new) {
        new = format!("s-{t}-{n}");
        n += 1;
    }
    entry.ws = Some(if jj.query(&["workspace", "rename", &new]).is_ok() {
        new
    } else {
        name.to_string()
    });
    let _ = reg.save(&entry);
}

#[cfg(test)]
#[path = "../tests/unit/worktree.rs"]
mod unit_tests;
