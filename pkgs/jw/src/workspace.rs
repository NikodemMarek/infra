use std::collections::{BTreeSet, HashMap, HashSet};
use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use serde::Serialize;

use crate::cmd::output_with_input;
use crate::jj::Jj;
use crate::procs::home;
use crate::record::{valid_name, Record};
use crate::repos;
use crate::CdArgs;

pub fn sessions_root() -> Result<PathBuf, String> {
    let root = env::var("JW_SESSIONS_ROOT")
        .ok()
        .filter(|root| !root.is_empty())
        .ok_or("JW_SESSIONS_ROOT is not set")?;
    Ok(match root.strip_prefix("~/") {
        Some(rest) => Path::new(&home()).join(rest),
        None => PathBuf::from(root),
    })
}

pub fn session_path(name: &str, record: &Record) -> Option<String> {
    session_path_in(&sessions_root().ok()?, name, record)
}

fn session_path_in(root: &Path, name: &str, record: &Record) -> Option<String> {
    let workspace = record_workspace(record)?;
    if !valid_name(name)
        || workspace.file_name().and_then(|n| n.to_str()) != Some(name)
        || realpath(workspace.parent()?) != realpath(root)
    {
        return None;
    }
    Some(root.join(name).to_string_lossy().into_owned())
}

pub fn session_dir(name: &str, record: &Record) -> Option<String> {
    session_dir_in(&sessions_root().ok()?, name, record)
}

pub fn session_dir_in(root: &Path, name: &str, record: &Record) -> Option<String> {
    let dir = session_path_in(root, name, record)?;
    is_clone(Path::new(&dir)).then_some(dir)
}

pub fn session_workdir(name: &str, record: &Record) -> Option<String> {
    session_dir(name, record).or_else(|| legacy_workdir(name, record))
}

fn record_workspace(record: &Record) -> Option<&Path> {
    record
        .workspace
        .as_deref()
        .filter(|w| !w.contains('\0') && Path::new(w).is_absolute())
        .map(Path::new)
}

fn legacy_workdir(name: &str, record: &Record) -> Option<String> {
    if record.agent.is_some() {
        return None;
    }
    let path = record_workspace(record)?;
    let agents = path.parent()?;
    let repo = agents
        .file_name()?
        .to_str()?
        .strip_suffix(".agents")
        .filter(|repo| valid_name(repo))?;
    let valid = valid_name(name)
        && path.file_name().and_then(|n| n.to_str()) == Some(name)
        && agents.parent()?.join(repo).join(".jj").is_dir()
        && is_clone(path);
    valid.then(|| path.to_string_lossy().into_owned())
}

fn is_clone(dir: &Path) -> bool {
    fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) && dir.join(".jj").is_dir()
}

fn digits(s: &str, len: Option<usize>) -> bool {
    !s.is_empty() && len.is_none_or(|n| s.len() == n) && s.bytes().all(|b| b.is_ascii_digit())
}

pub fn is_session_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("s-") else {
        return false;
    };
    let mut parts = rest.split('-');
    parts.next().is_some_and(|d| digits(d, Some(4)))
        && parts.next().is_some_and(|t| digits(t, Some(6)))
        && parts.next().is_none_or(|n| digits(n, None))
        && parts.next().is_none()
}

pub fn review_name(repo: &str, number: u64) -> String {
    format!("r-{repo}-{number}")
}

fn is_review_name(name: &str) -> bool {
    name.strip_prefix("r-")
        .and_then(|rest| rest.rsplit_once('-'))
        .is_some_and(|(repo, n)| valid_name(repo) && digits(n, None))
}

// Only directories jw named itself: the root may also hold the mate, dotfiles or the
// user's own checkouts, which reap and prune must never remove.
pub fn owned_name(name: &str) -> bool {
    is_session_name(name) || is_review_name(name)
}

pub fn clone_names() -> Vec<String> {
    let Ok(root) = sessions_root() else {
        return vec![];
    };
    let Ok(entries) = fs::read_dir(&root) else {
        return vec![];
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| owned_name(n) && is_clone(&root.join(n)))
        .collect();
    names.sort();
    names
}

pub fn basename(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
}

pub fn dirname(path: &str) -> &str {
    Path::new(path)
        .parent()
        .and_then(|p| p.to_str())
        .unwrap_or("")
}

pub fn realpath(path: impl AsRef<Path>) -> PathBuf {
    let path = path.as_ref();
    if let Ok(real) = fs::canonicalize(path) {
        return real;
    }
    match (path.parent().map(fs::canonicalize), path.file_name()) {
        (Some(Ok(parent)), Some(name)) => parent.join(name),
        _ => path.to_path_buf(),
    }
}

pub fn is_dir(path: &str) -> bool {
    Path::new(path).is_dir()
}

extern "C" fn ignore_sigint(_: libc::c_int) {}

pub fn pick(items: &[String], query: &str, empty: &str) -> Result<String, String> {
    if items.is_empty() {
        return Err(empty.to_string());
    }
    unsafe {
        libc::signal(
            libc::SIGINT,
            ignore_sigint as *const () as libc::sighandler_t,
        )
    };
    let out = output_with_input(
        Command::new("fzf")
            .args(["--select-1", "--exit-0", "--query", query])
            .stderr(Stdio::inherit()),
        &items.join("\n"),
    );
    unsafe { libc::signal(libc::SIGINT, libc::SIG_DFL) };
    let out = out.map_err(|e| format!("fzf: {e}"))?;
    match out.status.code() {
        Some(0) => Ok(String::from_utf8_lossy(&out.stdout).trim().to_string()),
        Some(1) => Err("no match".to_string()),
        Some(130) => Err("cancelled".to_string()),
        code => Err(format!(
            "fzf failed (exit {})",
            code.unwrap_or_else(|| -out.status.signal().unwrap_or(0))
        )),
    }
}

pub fn fetch(dir: &str) -> bool {
    let jj = Jj::in_dir(dir);
    jj.has_remotes() == Ok(false) || jj.fetch().is_ok()
}

pub fn fetch_or_continue(dir: &str) {
    if !fetch(dir) {
        eprintln!("jw: fetch failed, continuing");
    }
}

pub fn cmd_cd(a: CdArgs) -> Result<(), String> {
    let root = sessions_root()?;
    let name = a.name.filter(|n| !n.is_empty());
    if let Some(name) = name.as_deref().filter(|n| owned_name(n)) {
        let dir = root.join(name);
        if is_clone(&dir) {
            println!("{}", dir.display());
            return Ok(());
        }
    }
    let picked = pick(&clone_names(), name.as_deref().unwrap_or(""), "no sessions")?;
    println!("{}", root.join(picked).display());
    Ok(())
}

fn walk(base: &Path, dir: &Path, found: &mut BTreeSet<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if dir == base && name == ".git" {
            continue;
        }
        if file_type.is_dir() {
            if name != ".jj" {
                walk(base, &path, found);
            }
        } else if let Ok(rel) = path.strip_prefix(base) {
            found.insert(rel.to_string_lossy().into_owned());
        }
    }
}

fn untracked(d: &str) -> Result<Vec<String>, String> {
    let mut on_disk = BTreeSet::new();
    walk(Path::new(d), Path::new(d), &mut on_disk);
    let tracked: HashSet<String> = Jj::in_dir(d).file_list()?.into_iter().collect();
    Ok(on_disk
        .into_iter()
        .filter(|f| !tracked.contains(f))
        .collect())
}

const BUILD_OUTPUT: [&str; 14] = [
    "target",
    "build",
    "node_modules",
    ".devenv",
    ".direnv",
    "result",
    "dist",
    "out",
    ".gradle",
    "__pycache__",
    ".venv",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
];

pub fn untracked_work(d: &str) -> Result<Vec<String>, String> {
    Ok(untracked(d)?
        .into_iter()
        .filter(|f| {
            let path = Path::new(f);
            let in_output = path.parent().is_some_and(|p| {
                p.components()
                    .any(|c| BUILD_OUTPUT.iter().any(|b| c.as_os_str() == *b))
            });
            let symlink = fs::symlink_metadata(Path::new(d).join(path))
                .is_ok_and(|m| m.file_type().is_symlink());
            !in_output && !symlink
        })
        .collect())
}

pub fn confirm(question: &str, yes: bool) -> Result<(), String> {
    if yes {
        eprintln!("{question}y (--yes)");
        return Ok(());
    }
    eprint!("{question}");
    let _ = io::stderr().flush();
    let tty = fs::File::open("/dev/tty")
        .map_err(|_| "nothing removed (no terminal to confirm)".to_string())?;
    let mut answer = String::new();
    let _ = BufReader::new(tty).read_line(&mut answer);
    if answer.trim().to_lowercase() != "y" {
        return Err("nothing removed".to_string());
    }
    Ok(())
}

fn collapse(paths: &[String]) -> Vec<String> {
    fn top(path: &str) -> &str {
        path.split('/').next().unwrap_or(path)
    }
    let mut count: HashMap<&str, usize> = HashMap::new();
    for p in paths {
        *count.entry(top(p)).or_default() += 1;
    }
    let mut shown: Vec<String> = vec![];
    for p in paths {
        let t = top(p);
        let item = if count[t] > 10 && t != p {
            format!("{t}/ ({} files)", count[t])
        } else {
            p.clone()
        };
        if !shown.contains(&item) {
            shown.push(item);
        }
    }
    shown
}

pub fn ask_lost(
    d: &str,
    yes: bool,
    snapshot: bool,
    asked: &[String],
) -> Result<Vec<String>, String> {
    if snapshot {
        Jj::in_dir(d).status()?;
    }
    let lost = untracked(d)?;
    if lost.iter().any(|f| !asked.contains(f)) {
        let listed = if yes {
            collapse(&lost).join(", ")
        } else {
            let more = if lost.len() > 5 {
                format!(", ... (+{} more)", lost.len() - 5)
            } else {
                String::new()
            };
            format!("{}{more}", lost[..lost.len().min(5)].join(", "))
        };
        confirm(
            &format!(
                "jw: {} file(s) in {d} are not tracked by jj (ignored or too large) and will be lost: {listed}. Delete? [y/N] ",
                lost.len()
            ),
            yes,
        )?;
    }
    Ok(lost)
}

pub fn recent(d: &str, age: Duration) -> bool {
    [d.to_string(), format!("{d}/.jj/working_copy/tree_state")]
        .iter()
        .filter_map(|p| fs::metadata(p).ok()?.modified().ok())
        .max()
        .is_some_and(|t| {
            SystemTime::now()
                .duration_since(t)
                .map_or(true, |since| since < age)
        })
}

#[derive(Serialize)]
struct Stack {
    index: usize,
    size: usize,
}

#[derive(Serialize)]
struct Info {
    repo: String,
    workspace: String,
    root: String,
    subdir: String,
    change: Option<String>,
    stack: Option<Stack>,
}

pub fn repo_name(url: &str) -> Option<String> {
    repos::resolve(url, false)
        .map(|repo| repo.name)
        .ok()
        .or_else(|| {
            let (_, path) = repos::parse(url)?;
            path.rsplit('/').next().map(str::to_string)
        })
}

pub fn cmd_info() -> Result<(), String> {
    let cwd = env::current_dir()
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .into_owned();
    let mut root = cwd.as_str();
    while !is_dir(&format!("{root}/.jj")) {
        if root == "/" || root.is_empty() {
            return Err(String::new());
        }
        root = dirname(root);
    }
    let jj = Jj::in_dir(root);
    let mut info = Info {
        repo: jj
            .origin_url()
            .and_then(|url| repo_name(&url))
            .unwrap_or_else(|| basename(root).to_string()),
        workspace: basename(root).to_string(),
        root: root.to_string(),
        subdir: cwd[root.len()..].trim_start_matches('/').to_string(),
        change: None,
        stack: None,
    };
    if let Some(out) = jj.stack_rows() {
        let rows: Vec<Vec<&str>> = out.lines().map(|l| l.split('\t').collect()).collect();
        info.change = rows.iter().find(|r| r[0] != "-").map(|r| r[0].to_string());
        info.stack = Some(Stack {
            index: rows.iter().filter(|r| r.get(1) == Some(&"y")).count(),
            size: rows.len(),
        });
    }
    println!(
        "{}",
        serde_json::to_string(&info).map_err(|e| e.to_string())?
    );
    Ok(())
}

#[cfg(test)]
#[path = "../tests/unit/workspace.rs"]
mod unit_tests;
