use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::Value;

use crate::beneath::{read_beneath, read_dir_beneath};
use crate::cmd::output_timeout;
use crate::record::valid_name;
use crate::worker::sandbox_dirs;
use crate::workspace::realpath;

const STARTTIME_FIELD: usize = 19;
const CONTAINER_PREFIX: &str = "agent-";
const REGISTRY_REL: &str = "claude/sessions";
const REGISTRY_READ_CAP: u64 = 64 * 1024;
const PODMAN_TIMEOUT: Duration = Duration::from_secs(5);

pub struct Claude {
    pub pid: u32,
    pub cwd: String,
    pub agent: Option<String>,
    pub status: Option<String>,
    pub waiting_for: Option<String>,
    pub status_updated_at: Option<f64>,
    pub session_id: Option<String>,
    pub name: Option<String>,
    pub messaging_socket: Option<String>,
    pub socket_root: Option<PathBuf>,
}

pub fn home() -> String {
    env::var("HOME").unwrap_or_default()
}

pub fn claude_dir() -> String {
    match env::var("CLAUDE_CONFIG_DIR") {
        Ok(dir) if !dir.is_empty() => dir,
        _ => format!("{}/.local/share/claude", home()),
    }
}

fn stat_fields(proc: &Path, pid: u32) -> Option<Vec<String>> {
    let stat = fs::read(proc.join(pid.to_string()).join("stat")).ok()?;
    let stat = String::from_utf8_lossy(&stat);
    Some(
        stat.rsplit_once(')')?
            .1
            .split_whitespace()
            .map(str::to_string)
            .collect(),
    )
}

fn has_start(proc: &Path, pid: u32, start: &str) -> bool {
    stat_fields(proc, pid)
        .and_then(|fields| fields.into_iter().nth(STARTTIME_FIELD))
        .is_some_and(|field| field == start)
}

fn parse_entry(data: &[u8]) -> Option<(Value, u32, String)> {
    let entry: Value = serde_json::from_slice(data).ok()?;
    let pid = match entry.get("pid")? {
        Value::Number(n) => n.as_u64()?,
        Value::String(s) => s.trim().parse::<u64>().ok()?,
        _ => return None,
    };
    let pid = u32::try_from(pid).ok()?;
    let start = entry.get("procStart")?.as_str()?.to_string();
    Some((entry, pid, start))
}

fn claude_from_entry(entry: &Value, pid: u32, cwd: &Path, agent: Option<String>) -> Claude {
    let text = |key: &str| entry.get(key).and_then(Value::as_str).map(str::to_string);
    Claude {
        pid,
        cwd: cwd.to_string_lossy().into_owned(),
        agent,
        status: text("status"),
        waiting_for: text("waitingFor"),
        status_updated_at: entry.get("statusUpdatedAt").and_then(Value::as_f64),
        session_id: text("sessionId"),
        name: text("name"),
        messaging_socket: text("messagingSocketPath"),
        socket_root: None,
    }
}

fn parse_claude(path: &Path, proc: &Path) -> Option<Claude> {
    let (entry, pid, start) = parse_entry(&fs::read(path).ok()?)?;
    if !has_start(proc, pid, &start) {
        return None;
    }
    let dir = proc.join(pid.to_string());
    let cwd = fs::read_link(dir.join("cwd")).ok()?;
    let environ = fs::read(dir.join("environ")).ok()?;
    Some(claude_from_entry(&entry, pid, &cwd, agent_var(&environ)))
}

fn nspid_innermost(proc: &Path, pid: u32) -> Option<u32> {
    let status = fs::read(proc.join(pid.to_string()).join("status")).ok()?;
    let status = String::from_utf8_lossy(&status);
    let fields: Vec<&str> = status
        .lines()
        .find_map(|line| line.strip_prefix("NSpid:"))?
        .split_whitespace()
        .collect();
    match fields.as_slice() {
        [_, .., last] => last.parse().ok(),
        _ => None,
    }
}

pub fn host_pid(proc: &Path, inner: u32, start: &str, pid_ns: &str) -> Option<u32> {
    let mut found = fs::read_dir(proc)
        .ok()?
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter(|&pid| {
            fs::read_link(proc.join(pid.to_string()).join("ns").join("pid"))
                .is_ok_and(|ns| ns.to_str() == Some(pid_ns))
                && nspid_innermost(proc, pid) == Some(inner)
                && has_start(proc, pid, start)
        });
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

fn within_run(socket: &str, run: &Path) -> bool {
    let socket = Path::new(socket);
    socket.is_absolute()
        && socket.starts_with(run)
        && socket != run
        && socket.components().all(|c| c != Component::ParentDir)
}

fn sandboxed_claude(
    state: &Path,
    session: &str,
    proc: &Path,
    pid_ns: &str,
    file: &str,
) -> Option<Claude> {
    let rel = Path::new(REGISTRY_REL).join(file);
    let data = read_beneath(state, &rel, REGISTRY_READ_CAP).ok()?;
    let (entry, inner, start) = parse_entry(&data)?;
    let pid = host_pid(proc, inner, &start, pid_ns)?;
    let cwd = fs::read_link(proc.join(pid.to_string()).join("cwd")).ok()?;
    let run = state.join("run");
    let claude = claude_from_entry(&entry, pid, &cwd, Some(session.to_string()));
    Some(Claude {
        messaging_socket: claude
            .messaging_socket
            .filter(|socket| within_run(socket, &run)),
        socket_root: Some(state.to_path_buf()),
        ..claude
    })
}

pub fn load_sandboxed(state: &Path, session: &str, proc: &Path, pid_ns: &str) -> Vec<Claude> {
    let mut files: Vec<String> = read_dir_beneath(state, Path::new(REGISTRY_REL))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|name| name.into_string().ok())
        .filter(|name| name.ends_with(".json"))
        .collect();
    files.sort();
    files
        .iter()
        .filter_map(|file| sandboxed_claude(state, session, proc, pid_ns, file))
        .collect()
}

fn pid_namespace(line: &str) -> Option<(String, String)> {
    let (name, pid) = line.split_once(' ')?;
    let session = name.strip_prefix(CONTAINER_PREFIX)?;
    let pid = pid.trim().parse::<u32>().ok().filter(|&pid| pid != 0)?;
    let ns = fs::read_link(format!("/proc/{pid}/ns/pid")).ok()?;
    Some((session.to_string(), ns.to_string_lossy().into_owned()))
}

fn container_pid_namespaces(sessions: &[&str]) -> HashMap<String, String> {
    if sessions.is_empty() {
        return HashMap::new();
    }
    let mut cmd = Command::new("podman");
    cmd.args(["inspect", "--type", "container", "--format"])
        .arg("{{.Name}} {{.State.Pid}}")
        .args(sessions.iter().map(|s| format!("{CONTAINER_PREFIX}{s}")))
        .stderr(Stdio::null());
    output_timeout(&mut cmd, None, PODMAN_TIMEOUT)
        .ok()
        .flatten()
        .map(|out| {
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .filter_map(pid_namespace)
                .collect()
        })
        .unwrap_or_default()
}

fn agent_state_dirs() -> Vec<(String, PathBuf)> {
    let mut dirs: Vec<(String, PathBuf)> = fs::read_dir(sandbox_dirs())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
        .filter(|(name, _)| valid_name(name))
        .collect();
    dirs.sort();
    dirs
}

fn sandboxed_claudes() -> Vec<Claude> {
    let dirs = agent_state_dirs();
    let names: Vec<&str> = dirs.iter().map(|(name, _)| name.as_str()).collect();
    let namespaces = container_pid_namespaces(&names);
    dirs.iter()
        .filter_map(|(name, dir)| {
            let ns = namespaces.get(name)?;
            Some(load_sandboxed(dir, name, Path::new("/proc"), ns))
        })
        .flatten()
        .collect()
}

pub fn live_claudes() -> Vec<Claude> {
    let mut claudes = load_claudes(
        &Path::new(&claude_dir()).join("sessions"),
        Path::new("/proc"),
    );
    claudes.extend(sandboxed_claudes());
    claudes
}

pub fn load_claudes(sessions: &Path, proc: &Path) -> Vec<Claude> {
    let Ok(entries) = fs::read_dir(sessions) else {
        return vec![];
    };
    let mut files: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    files.sort();
    files.iter().filter_map(|f| parse_claude(f, proc)).collect()
}

pub fn claude_sessions(d: &str) -> Vec<Claude> {
    let d = realpath(d);
    live_claudes()
        .into_iter()
        .filter(|c| Path::new(&c.cwd).starts_with(&d))
        .collect()
}

fn agent_var(environ: &[u8]) -> Option<String> {
    environ
        .split(|b| *b == 0)
        .find_map(|var| var.strip_prefix(b"AGENT_SESSION="))
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .filter(|name| valid_name(name))
}

pub fn session_procs(claudes: &[Claude], proc: &Path) -> HashSet<u32> {
    let mut parents: HashMap<u32, u32> = HashMap::new();
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for entry in fs::read_dir(proc).into_iter().flatten().flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        let ppid = stat_fields(proc, pid).and_then(|f| f.get(1)?.parse::<u32>().ok());
        if let Some(ppid) = ppid {
            parents.insert(pid, ppid);
            children.entry(ppid).or_default().push(pid);
        }
    }
    let mut found = HashSet::new();
    for c in claudes {
        found.extend(subtree(&children, c.pid));
        let Some(agent) = &c.agent else {
            continue;
        };
        let mut walked = HashSet::from([c.pid]);
        let mut next = parents.get(&c.pid).copied();
        while let Some(pid) = next {
            if pid == 0 || !walked.insert(pid) {
                break;
            }
            if process_agent(proc, pid).as_ref() != Some(agent) {
                break;
            }
            found.insert(pid);
            next = parents.get(&pid).copied();
        }
        if c.socket_root.is_some() {
            found.extend(
                parents
                    .keys()
                    .filter(|&&pid| process_agent(proc, pid).as_ref() == Some(agent))
                    .flat_map(|&pid| subtree(&children, pid)),
            );
        }
    }
    found
}

fn process_agent(proc: &Path, pid: u32) -> Option<String> {
    agent_var(&fs::read(proc.join(pid.to_string()).join("environ")).ok()?)
}

fn subtree(children: &HashMap<u32, Vec<u32>>, root: u32) -> HashSet<u32> {
    let mut tree = HashSet::new();
    let mut todo = vec![root];
    while let Some(pid) = todo.pop() {
        if tree.insert(pid) {
            todo.extend(children.get(&pid).into_iter().flatten());
        }
    }
    tree
}

pub fn in_use(d: &str, ignore: &HashSet<u32>) -> bool {
    let d = realpath(d);
    for entry in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        if ignore.contains(&pid) {
            continue;
        }
        if fs::read_link(format!("/proc/{pid}/cwd")).is_ok_and(|cwd| cwd.starts_with(&d)) {
            return true;
        }
    }
    false
}

#[cfg(test)]
#[path = "../tests/unit/procs.rs"]
mod unit_tests;
