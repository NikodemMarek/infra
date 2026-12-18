use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Local};
use serde_json::{Map, Value};

use crate::beneath::{open_beneath, read_dir_beneath};
use crate::clone;
use crate::clone::SOURCE_GIT_DIR;
use crate::cmd::{output_with_input, stdin_is_tty};
use crate::jj::{Contained, Jj};
use crate::procs::{claude_dir, live_claudes};
use crate::record::{now, valid_name, write_error, Record, Records, MATE_KIND};
use crate::repos::{self, Repo};
use crate::session::session_name;
use crate::shpool::Shpool;
use crate::worker;
use crate::workspace::{
    basename, dirname, is_dir, pick, repo_name, session_dir, session_path, sessions_root,
};
use crate::{AgentArgs, AttachArgs, ResumeArgs};

const TRANSCRIPT_READ_CAP: u64 = 16 * 1024 * 1024;
const SCOPE: [&str; 7] = [
    "systemd-run",
    "--user",
    "--scope",
    "--quiet",
    "-p",
    "Delegate=yes",
    "--",
];

pub fn sh_quote(word: &str) -> String {
    let safe = |b: u8| b.is_ascii_alphanumeric() || b"@%+=:,./-_".contains(&b);
    if !word.is_empty() && word.bytes().all(safe) {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r#"'"'"'"#))
    }
}

fn agent_env() -> BTreeMap<String, String> {
    const DROP: [&str; 7] = [
        "CLAUDECODE",
        "CLAUDE_CONFIG_DIR",
        "CLAUDE_PID",
        "CLAUDE_EFFORT",
        "AI_AGENT",
        "AGENT_SESSION",
        "AGENT_HEADLESS",
    ];
    env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .filter(|(k, _)| !DROP.contains(&k.as_str()) && !k.starts_with("CLAUDE_CODE_"))
        .collect()
}

pub fn runtime_dir() -> String {
    env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|dir| !dir.is_empty())
        .unwrap_or_else(|| format!("/run/user/{}", unsafe { libc::getuid() }))
}

fn task_record(prompt: &str, made: Record, reports_to: Option<&str>, task: Option<&str>) -> Record {
    let mut record = Record {
        kind: Some("task".to_string()),
        reports_to: reports_to.map(str::to_string),
        task: task.map(str::to_string),
        ..made
    };
    if let Some(first) = prompt.lines().map(str::trim).find(|l| !l.is_empty()) {
        record.title = Some(first.chars().take(200).collect());
        record.description = Some(prompt.chars().take(8000).collect());
    }
    record
}

fn cwd_clone() -> Option<(String, String)> {
    let root = Jj::here().workspace_root().ok()?;
    let origin = Jj::in_dir(&root).origin_url()?;
    Some((root, origin))
}

fn default_repo(task: &str) -> Result<Repo, String> {
    if let Some((_, origin)) = cwd_clone() {
        return repos::resolve(&origin, true);
    }
    let named = task
        .split_whitespace()
        .next()
        .and_then(|word| repos::resolve(word, false).ok());
    if let Some(repo) = named {
        return Ok(repo);
    }
    if !stdin_is_tty() {
        return Err("no repo: pass one or start the task with its name".to_string());
    }
    let picked = pick(&repos::names()?, "", "no repos known yet: pass a clone URL")?;
    repos::resolve(&picked, false)
}

fn valid_agent(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn sandbox_launcher_required() -> Result<String, String> {
    worker::sandbox_launcher()
        .ok_or_else(|| "sandbox requested, but JW_SANDBOX is unset: this jw has no sandbox".into())
}

pub fn cmd_agent(a: AgentArgs) -> Result<(), String> {
    if let Some(agent) = &a.agent {
        if !valid_agent(agent) {
            return Err(format!("invalid agent name: '{agent}'"));
        }
        if a.interactive {
            return Err("--agent: workers are headless".to_string());
        }
    } else if a.ask_permissions {
        return Err("--ask-permissions: only with --agent".to_string());
    }
    if a.chrome && (a.agent.is_some() || (a.reports_to.is_some() && !a.interactive)) {
        return Err("--chrome: only for interactive sessions".to_string());
    }
    let interactive = a.interactive;
    let ask_permissions = a.ask_permissions;
    let agent = a.agent.as_deref();
    if a.sandbox {
        sandbox_launcher_required()?;
    }
    let sandboxed = a.sandbox || (agent.is_some() && worker::sandbox_launcher().is_some());
    let supervisor = a.reports_to.or_else(|| {
        agent.and_then(|_| {
            env::var("AGENT_SESSION")
                .ok()
                .filter(|name| !name.is_empty())
        })
    });
    if agent.is_some() && supervisor.is_none() {
        return Err("--agent: needs --reports-to or a jw session".to_string());
    }
    let supervisor = supervisor
        .map(|name| {
            let name = session_name(Some(&name))?;
            match Records::open()?.read(&name)? {
                Some(record) => Ok((name, record)),
                None => Err(format!("no session record {name}")),
            }
        })
        .transpose()?;
    let source = supervisor
        .as_ref()
        .filter(|(_, record)| agent.is_some() && record.sandboxed)
        .map(|(name, record)| source_clone(name, record))
        .transpose()?;
    if agent.is_some() && (a.revision.is_none() || (source.is_none() && cwd_clone().is_none())) {
        return Err("--agent: run it in a clone of the repo with -r <change>".to_string());
    }
    let reports_to = supervisor.map(|(name, _)| name);
    let argv: Vec<String> = env::args().collect();
    let literal = argv
        .iter()
        .position(|w| w == "--")
        .is_some_and(|i| argv.len() - i - 1 == a.args.len());
    let args = a.args.as_slice();
    let first = args
        .first()
        .filter(|f| !literal && !f.is_empty() && source.is_none());
    let named = match first {
        Some(first) if repos::parse(first).is_some() || args.get(1).is_some_and(|s| s == "--") => {
            Some(repos::resolve(first, true)?)
        }
        Some(first) => repos::resolve(first, false).ok(),
        None => None,
    };
    let (repo, prompt) = match (named, &source) {
        (_, Some(source)) => (repos::resolve(&source.repo, true)?, args),
        (Some(repo), None) => {
            let mut prompt = &args[1..];
            match prompt.first().map(String::as_str) {
                Some("--") => prompt = &prompt[1..],
                Some(opt)
                    if matches!(
                        opt,
                        "-r" | "--revision"
                            | "-d"
                            | "--detach"
                            | "--reports-to"
                            | "--agent"
                            | "--task"
                            | "--interactive"
                            | "--ask-permissions"
                            | "--chrome"
                            | "--sandbox"
                            | "--model"
                    ) || opt.starts_with("--revision=")
                        || opt.starts_with("--model=")
                        || opt.starts_with("--reports-to=")
                        || opt.starts_with("--agent=")
                        || opt.starts_with("--task=") =>
                {
                    return Err("options go before the repo".to_string());
                }
                _ => {}
            }
            (repo, prompt)
        }
        (None, None) => (default_repo(&args.join(" "))?, args),
    };
    let start = Start {
        repo,
        revision: a.revision,
        prompt,
        task: a.task.as_deref(),
        model: a.model.as_deref(),
        source,
    };
    match reports_to.as_deref().filter(|_| !interactive) {
        Some(supervisor) => start_headless(start, supervisor, agent, ask_permissions, sandboxed),
        None => start_agent(start, a.detach, reports_to.as_deref(), a.chrome, sandboxed),
    }
}

struct SourceClone {
    dir: String,
    repo: String,
    launcher: String,
}

fn source_clone(name: &str, record: &Record) -> Result<SourceClone, String> {
    Ok(SourceClone {
        launcher: sandbox_launcher_required()?,
        dir: session_dir(name, record).ok_or_else(|| format!("no clone for session {name}"))?,
        repo: record
            .repo
            .clone()
            .ok_or_else(|| format!("the record of {name} names no repo"))?,
    })
}

struct Plan {
    repo: Repo,
    revision: Option<String>,
    start: Option<String>,
    from: Option<(String, String)>,
    offline_launcher: Option<String>,
    trunk: Option<String>,
}

fn single_commit(jj: &Jj, revision: &str, snapshot: bool) -> Result<String, String> {
    let commits = jj.commits(revision, snapshot)?;
    let [commit] = commits.as_slice() else {
        return Err(format!(
            "'{revision}' must be exactly one commit, not {}",
            commits.len()
        ));
    };
    if commit == "root" {
        return Err(format!("{revision} resolves to the root commit"));
    }
    Ok(commit.clone())
}

fn make_plan(
    repo: Repo,
    revision: Option<String>,
    source: Option<&SourceClone>,
) -> Result<Plan, String> {
    let revision = revision.filter(|r| !r.is_empty());
    let mut start = None;
    let mut from = None;
    let mut trunk = None;
    let mut offline_launcher = None;
    if let (Some(revision), Some(source)) = (&revision, source) {
        let contained = Contained::new(&source.launcher, &[("--write", &source.dir)]);
        let sha = single_commit(&Jj::contained(&source.dir, contained), revision, false)?;
        from = Some((format!("{}{SOURCE_GIT_DIR}", source.dir), sha.clone()));
        start = Some(sha);
        offline_launcher = Some(source.launcher.clone());
    } else if let Some(revision) = &revision {
        let here = cwd_clone().filter(|(_, origin)| repos::same(origin, &repo.url));
        if let Some((root, _)) = here {
            let jj = Jj::in_dir(&root);
            let sha = single_commit(&jj, revision, true)?;
            from = Some((jj.git_root()?, sha.clone()));
            start = Some(sha);
            trunk = jj.trunk_alias();
        }
    }
    Ok(Plan {
        repo,
        revision,
        start,
        from,
        offline_launcher,
        trunk,
    })
}

fn checkout(dir: &str, revision: &str) -> Result<String, String> {
    let jj = Jj::in_dir(dir);
    let commit = single_commit(&jj, revision, false)?;
    jj.query(&["new", &commit])?;
    Ok(commit)
}

fn reserve(dir: &Path) -> Result<(), String> {
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::create_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))
}

fn make_clone(plan: &Plan, path: &Path) -> Result<Record, String> {
    let from = plan.from.as_ref().map(|(git_dir, sha)| clone::Source {
        git_dir,
        sha,
        offline_launcher: plan.offline_launcher.as_deref(),
    });
    clone::create(path, &plan.repo.url, from)?;
    let dir = path.to_string_lossy().into_owned();
    let finish = || -> Result<Option<String>, String> {
        if let Some(alias) = &plan.trunk {
            clone::set_trunk(&dir, alias)?;
        }
        match (&plan.from, &plan.revision) {
            (None, Some(revision)) => checkout(&dir, revision).map(Some),
            _ => Ok(plan.start.clone()),
        }
    };
    let start = finish().inspect_err(|_| {
        let _ = fs::remove_dir_all(&dir);
    })?;
    Ok(Record {
        repo: Some(plan.repo.url.clone()),
        start,
        ..Record::default()
    })
}

struct Start<'a> {
    repo: Repo,
    revision: Option<String>,
    prompt: &'a [String],
    task: Option<&'a str>,
    model: Option<&'a str>,
    source: Option<SourceClone>,
}

fn start_headless(
    Start {
        repo,
        revision,
        prompt,
        task,
        model,
        source,
    }: Start,
    reports_to: &str,
    agent: Option<&str>,
    ask_permissions: bool,
    sandboxed: bool,
) -> Result<(), String> {
    let text = prompt.join(" ");
    if text.trim().is_empty() {
        return Err("a headless session needs a prompt".to_string());
    }
    let plan = make_plan(repo, revision, source.as_ref())?;
    if agent.is_some() && plan.from.is_none() {
        return Err("--agent: run it in a clone of the repo with -r <change>".to_string());
    }
    let records = Records::open()?;
    let root = sessions_root()?;
    let name = {
        let _lock = naming_lock(&runtime_dir())?;
        let name = fresh_name(|name| Ok(records.read(name)?.is_some()))?;
        reserve(&root.join(&name))?;
        name
    };
    let path = root.join(&name);
    let made = Record {
        workspace: Some(path.to_string_lossy().into_owned()),
        agent: agent.map(str::to_string),
        ..make_clone(&plan, &path)?
    };
    records
        .update(&name, |r| {
            r.merge(task_record(&text, made.clone(), Some(reports_to), task));
            r.clear_marks();
            r.headless = true;
            r.ask_permissions = ask_permissions;
            r.model = model.map(str::to_string);
            r.sandboxed = sandboxed;
            true
        })
        .map_err(|e| write_error(&e))?;
    if let Err(e) = worker::deliver(&name, &text) {
        let marked = records.update(&name, |r| {
            r.status = Some("done".to_string());
            r.status_at = Some(now());
            r.waiting_for = None;
            true
        });
        return Err(match marked {
            Ok(_) => format!("{e}; record {name} marked done"),
            Err(m) => format!("{e}; record {name} not marked done: {m}"),
        });
    }
    eprintln!("jw: started {name} in {}", plan.repo.name);
    Ok(())
}

fn start_agent(
    Start {
        repo,
        revision,
        prompt,
        task,
        model,
        ..
    }: Start,
    detach: bool,
    reports_to: Option<&str>,
    chrome: bool,
    sandboxed: bool,
) -> Result<(), String> {
    let plan = make_plan(repo, revision, None)?;
    let text = prompt.join(" ");
    let args: Vec<&str> = if prompt.is_empty() {
        vec![]
    } else {
        vec!["--", &text]
    };
    launch(
        &plan.repo.name,
        detach,
        &args,
        &text,
        reports_to,
        task,
        Place::Clone(&plan),
        Naming::New,
        &Role::Coordinator,
        chrome,
        sandboxed,
        model,
    )
}

enum Place<'a> {
    Existing(String),
    Clone(&'a Plan),
    Reclone { dir: String, url: String },
}

#[derive(Clone, Copy)]
enum Naming<'a> {
    New,
    Resume(&'a str),
}

fn naming_lock(rundir: &str) -> Result<fs::File, String> {
    let lock_path = format!("{rundir}/jw-agent.lock");
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&lock_path)
        .map_err(|e| format!("{lock_path}: {e}"))?;
    lock.lock().map_err(|e| format!("{lock_path}: {e}"))?;
    Ok(lock)
}

fn fresh_name(in_use: impl Fn(&str) -> Result<bool, String>) -> Result<String, String> {
    let root = sessions_root()?;
    let base = Local::now().format("s-%m%d-%H%M%S").to_string();
    let mut name = base.clone();
    let mut i = 2;
    while in_use(&name)? || fs::symlink_metadata(root.join(&name)).is_ok() {
        name = format!("{base}-{i}");
        i += 1;
    }
    Ok(name)
}

pub(crate) enum Role<'a> {
    Mate,
    Coordinator,
    Worker(&'a str),
}

impl<'a> Role<'a> {
    pub(crate) fn of(record: &'a Record) -> Role<'a> {
        if record.kind.as_deref() == Some(MATE_KIND) {
            Role::Mate
        } else if let Some(agent) = &record.agent {
            Role::Worker(agent)
        } else {
            Role::Coordinator
        }
    }
}

pub(crate) struct Sandboxed<'a> {
    pub launcher: &'a str,
    pub session: &'a str,
    pub dir: &'a Path,
}

pub(crate) fn launch_argv(
    role: &Role,
    headless: bool,
    ask_permissions: bool,
    sandbox: Option<&Sandboxed>,
    chrome: bool,
    model: Option<&str>,
) -> Vec<String> {
    let dir = sandbox.map_or_else(String::new, |s| s.dir.to_string_lossy().into_owned());
    let scope: &[&str] = if headless || sandbox.is_none() {
        &[]
    } else {
        &SCOPE
    };
    let mut argv: Vec<&str> = scope.to_vec();
    argv.extend(match (role, sandbox) {
        (Role::Worker(_), Some(s)) => {
            vec![
                s.launcher,
                "--session",
                s.session,
                "--dir",
                &dir,
                "--",
                "claude",
            ]
        }
        (Role::Coordinator, Some(s)) => vec![
            s.launcher,
            "--session",
            s.session,
            "--dir",
            &dir,
            "--coordinator",
            "--",
            "claude",
        ],
        (Role::Worker(_), None) => vec!["direnv", "exec", ".", "claude"],
        (Role::Coordinator, None) => vec!["claude"],
        (Role::Mate, _) => vec!["claude-mate"],
    });
    if headless {
        argv.extend([
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--disallowedTools",
            "AskUserQuestion",
        ]);
    }
    match role {
        Role::Worker(agent) => {
            argv.extend(["--agent", *agent]);
            if !ask_permissions {
                argv.extend(["--permission-mode", "bypassPermissions"]);
            } else if headless {
                argv.extend(["--permission-prompts", "none"]);
            }
        }
        Role::Coordinator => {
            argv.extend(["--permission-mode", "dontAsk", "--setting-sources", "user"]);
        }
        Role::Mate => {}
    }
    if chrome {
        argv.push("--chrome");
    }
    if let Some(model) = model {
        argv.extend(["--model", model]);
    }
    argv.into_iter().map(str::to_string).collect()
}

#[allow(clippy::too_many_arguments)]
fn launch(
    place: &str,
    detach: bool,
    args: &[&str],
    text: &str,
    reports_to: Option<&str>,
    task: Option<&str>,
    place_dir: Place,
    naming: Naming,
    role: &Role,
    chrome: bool,
    sandboxed: bool,
    model: Option<&str>,
) -> Result<(), String> {
    let launcher = sandboxed.then(sandbox_launcher_required).transpose()?;
    let rundir = runtime_dir();
    let records = Records::open()?;
    let (name, dir) = {
        let _lock = naming_lock(&rundir)?;
        let taken = Shpool.list()?;
        let name = match naming {
            Naming::Resume(name) if !valid_name(name) => {
                return Err(format!("invalid session name: '{name}'"))
            }
            Naming::Resume(name) if taken.contains_key(name) => {
                return Err(format!("session {name} is running"))
            }
            Naming::Resume(name) => name.to_string(),
            Naming::New => {
                fresh_name(|name| Ok(taken.contains_key(name) || records.read(name)?.is_some()))?
            }
        };
        let dir = match &place_dir {
            Place::Existing(dir) => dir.clone(),
            Place::Clone(_) => sessions_root()?.join(&name).to_string_lossy().into_owned(),
            Place::Reclone { dir, .. } => dir.clone(),
        };
        if !matches!(place_dir, Place::Existing(_)) {
            reserve(Path::new(&dir))?;
        }
        (name, dir)
    };
    let made = match place_dir {
        Place::Existing(_) => Record::default(),
        Place::Clone(plan) => make_clone(plan, Path::new(&dir))?,
        Place::Reclone { url, .. } => {
            clone::create(Path::new(&dir), &url, None)?;
            eprintln!("jw: {dir} was gone, recreated it on trunk");
            Record::default()
        }
    };
    let made = Record {
        workspace: Some(dir.clone()),
        ..made
    };
    let name = {
        let _lock = naming_lock(&rundir)?;
        if matches!(naming, Naming::Resume(_)) && Shpool.list()?.contains_key(&name) {
            return Err(format!("session {name} is running"));
        }
        let existing = records.read(&name)?.is_some();
        let mut fields = match naming {
            Naming::Resume(_) if existing => Record {
                workspace: Some(dir.clone()),
                ..Record::default()
            },
            _ => task_record(text, made, reports_to, task),
        };
        let mate = matches!(role, Role::Mate);
        if mate {
            fields.kind = Some(MATE_KIND.to_string());
        }
        let sandbox_dir = worker::sandbox_dir(&name);
        let sandbox = launcher.as_deref().map(|launcher| Sandboxed {
            launcher,
            session: &name,
            dir: &sandbox_dir,
        });
        if sandbox.is_some() {
            worker::reset_sandbox_dir(&sandbox_dir)
                .map_err(|e| format!("{}: {e}", sandbox_dir.display()))?;
        }
        let recorded = records.update(&name, |r| {
            r.merge(fields.clone());
            r.clear_marks();
            r.chrome = chrome;
            r.sandboxed = sandboxed;
            r.model = model.map(str::to_string);
            true
        });
        if let Err(e) = recorded {
            eprintln!("jw: {}", write_error(&e));
        }
        let mut argv = launch_argv(role, false, false, sandbox.as_ref(), chrome, model);
        argv.extend(args.iter().map(|a| a.to_string()));
        let job = write_job(&rundir, &name, &dir, &argv)?;
        let started = Shpool.start(&name, &dir, &job, (!mate).then_some("1d"));
        if !matches!(started, Ok(true)) {
            let _ = fs::remove_file(&job);
            let e = match started {
                Err(e) => e,
                Ok(_) => format!("shpool attach failed for session {name}"),
            };
            if !matches!(naming, Naming::New) {
                return Err(e);
            }
            let marked = records.update(&name, |r| {
                r.status = Some("done".to_string());
                r.status_at = Some(now());
                r.waiting_for = None;
                true
            });
            return Err(match marked {
                Ok(_) => format!("{e}; record {name} marked done"),
                Err(m) => format!("{e}; record {name} not marked done: {m}"),
            });
        }
        name
    };
    if detach {
        eprintln!("jw: started {name} in {place}");
        eprintln!("jw attach {name}");
        return Ok(());
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let state = loop {
        let state = Shpool.list()?.get(&name).cloned();
        if state.as_deref() == Some("attached") && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(100));
        } else {
            break state;
        }
    };
    if state.is_none() {
        return Err(format!("session {name} ended before attaching"));
    }
    Err(Shpool.attach(&name))
}

fn write_job(rundir: &str, name: &str, dir: &str, argv: &[String]) -> Result<String, String> {
    let mut env = agent_env();
    env.insert("AGENT_SESSION".to_string(), name.to_string());
    if env.get("TERM").map_or("dumb", String::as_str) == "dumb" {
        env.insert("TERM".to_string(), "xterm-256color".to_string());
    }
    env.entry("COLORTERM".to_string())
        .or_insert_with(|| "truecolor".to_string());
    env.insert("SHPOOL_SESSION_NAME".to_string(), name.to_string());
    let is_var = |k: &str| {
        k.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !["UID", "EUID", "PPID", "SHELLOPTS", "BASHOPTS"].contains(&k)
    };
    let mut lines: Vec<String> = env
        .iter()
        .filter(|(k, _)| is_var(k.as_str()))
        .map(|(k, v)| format!("export {k}={}", sh_quote(v)))
        .collect();
    lines.push(r#"rm -f -- "$0""#.to_string());
    lines.push(format!("cd -- {} || exit 1", sh_quote(dir)));
    let words: Vec<String> = argv.iter().map(|w| sh_quote(w)).collect();
    lines.push(format!("exec {}", words.join(" ")));
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let path = format!("{rundir}/jw-agent-{}-{nanos}", process::id());
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .and_then(|mut f| f.write_all(format!("{}\n", lines.join("\n")).as_bytes()))
        .map_err(|e| format!("{path}: {e}"))?;
    Ok(path)
}

fn project_key(dir: &str) -> Result<String, String> {
    let key: String = dir
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    if key.len() <= 64 {
        return Ok(key);
    }
    let out =
        output_with_input(&mut Command::new("cksum"), dir).map_err(|e| format!("cksum: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let crc = stdout.split_whitespace().next().ok_or("cksum failed")?;
    Ok(format!("{}-{crc}", &key[key.len() - 50..]))
}

fn user_text(entry: &Map<String, Value>) -> String {
    let text = match entry.get("message").and_then(|m| m.get("content")) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|b| b.get("text")?.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        _ => return String::new(),
    };
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn transcript_title(base: &str, id: &str) -> Option<String> {
    let mut data = Vec::new();
    open_beneath(Path::new(base), Path::new(&format!("{id}.jsonl")))
        .ok()?
        .take(TRANSCRIPT_READ_CAP)
        .read_to_end(&mut data)
        .ok()?;
    let (mut ai, mut custom) = (None, None);
    let mut first = String::new();
    for line in String::from_utf8_lossy(&data).lines() {
        let Ok(Value::Object(entry)) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let text = |key: &str| {
            entry
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let meta = entry.get("isMeta").and_then(Value::as_bool) == Some(true);
        match entry.get("type").and_then(Value::as_str) {
            Some("ai-title") => ai = text("aiTitle").or(ai),
            Some("custom-title") => custom = text("customTitle").or(custom),
            Some("user") if first.is_empty() && !meta => first = user_text(&entry),
            _ => {}
        }
    }
    if first.is_empty() {
        return None;
    }
    let title = custom.or(ai).unwrap_or(first);
    let title: String = title.chars().take(100).collect();
    Some(title.split_whitespace().collect::<Vec<_>>().join(" "))
}

struct Row {
    name: String,
    id: String,
    mtime: SystemTime,
    title: String,
}

impl Row {
    fn label(&self) -> String {
        let when = DateTime::<Local>::from(self.mtime).format("%m-%d %H:%M");
        let short: String = self.id.chars().take(8).collect();
        format!("{when}\t{}\t{}\t{short}", self.name, self.title)
    }
}

fn newest_transcript(
    name: &str,
    dir: &str,
    sandboxed: bool,
    skip_live: bool,
) -> Result<Option<Row>, String> {
    let config = if sandboxed {
        worker::sandbox_dir(name).join("claude")
    } else {
        PathBuf::from(claude_dir())
    };
    let rel = Path::new("projects").join(project_key(dir)?);
    let base = config.join(&rel).to_string_lossy().into_owned();
    let mut files: Vec<(SystemTime, String)> = read_dir_beneath(&config, &rel)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|file| {
            let id = file.into_string().ok()?.strip_suffix(".jsonl")?.to_string();
            let mtime = fs::symlink_metadata(Path::new(&base).join(format!("{id}.jsonl")))
                .ok()
                .filter(fs::Metadata::is_file)?
                .modified()
                .ok()?;
            Some((mtime, id))
        })
        .collect();
    files.sort_by(|a, b| b.cmp(a));
    let live: HashSet<String> = if skip_live {
        live_claudes()
            .into_iter()
            .filter_map(|c| c.session_id)
            .collect()
    } else {
        HashSet::new()
    };
    for (mtime, id) in files {
        if live.contains(&id) {
            continue;
        }
        let Some(title) = transcript_title(&base, &id) else {
            continue;
        };
        return Ok(Some(Row {
            name: name.to_string(),
            id,
            mtime,
            title,
        }));
    }
    Ok(None)
}

fn mate_path() -> Result<String, String> {
    Ok(sessions_root()?.join("mate").to_string_lossy().into_owned())
}

fn existing_dir(name: &str, record: &Record) -> Option<String> {
    session_dir(name, record).or_else(|| {
        let mate = mate_path().ok()?;
        let is_mate = record.kind.as_deref() == Some(MATE_KIND)
            && record.workspace.as_deref() == Some(mate.as_str());
        (is_mate && is_dir(&format!("{mate}/.jj"))).then_some(mate)
    })
}

pub(crate) fn session_workspace(name: &str) -> Result<String, String> {
    let record = Records::open()?
        .read(name)?
        .ok_or_else(|| format!("no session record {name}"))?;
    existing_dir(name, &record).ok_or_else(|| format!("no workspace for session {name}"))
}

fn not_headless(name: &str) -> Result<(), String> {
    if Records::open()?.read(name)?.is_some_and(|r| r.headless) {
        return Err(format!("{name} is a headless worker; use jw msg"));
    }
    Ok(())
}

pub fn cmd_resume(a: ResumeArgs) -> Result<(), String> {
    let session = a.session.filter(|s| !s.is_empty());
    let repo = a.repo.filter(|r| !r.is_empty());
    if session.is_some() && repo.is_some() {
        return Err("--session takes no repo".to_string());
    }
    let (row, dir) = if let Some(session) = session {
        let name = session_name(Some(&session))?;
        not_headless(&name)?;
        let record = Records::open()?
            .read(&name)?
            .ok_or_else(|| format!("no session record {name}"))?;
        let dir = existing_dir(&name, &record)
            .or_else(|| session_path(&name, &record))
            .ok_or_else(|| format!("no workspace for session {name}"))?;
        if Shpool.list()?.contains_key(&name) {
            return Err(format!("session {name} is running"));
        }
        let Some(row) = newest_transcript(&name, &dir, record.sandboxed, false)? else {
            return Err(format!("no sessions to resume for {name}"));
        };
        if live_claudes()
            .iter()
            .any(|c| c.session_id.as_deref() == Some(row.id.as_str()))
        {
            return Err(format!("session {name} is running"));
        }
        (row, dir)
    } else {
        let url = match &repo {
            Some(repo) => Some(repos::resolve(repo, false)?.url),
            None => cwd_clone().map(|(_, origin)| origin),
        };
        let running = Shpool.list()?;
        let mut rows = vec![];
        for (name, record) in Records::open()?.load_all()? {
            let wanted = url.as_deref().is_none_or(|url| {
                record
                    .repo
                    .as_deref()
                    .is_some_and(|repo| repos::same(repo, url))
            });
            if running.contains_key(&name) || !wanted {
                continue;
            }
            let Some(dir) = existing_dir(&name, &record) else {
                continue;
            };
            if let Some(row) = newest_transcript(&name, &dir, record.sandboxed, true)? {
                rows.push((row, dir));
            }
        }
        rows.sort_by_key(|row| std::cmp::Reverse(row.0.mtime));
        let labels: Vec<String> = rows.iter().map(|(row, _)| row.label()).collect();
        let label = pick(&labels, "", "no sessions to resume")?;
        let picked = rows
            .into_iter()
            .find(|(row, _)| row.label() == label)
            .ok_or("no such session")?;
        not_headless(&picked.0.name)?;
        picked
    };
    let Row {
        name, id, title, ..
    } = row;
    let record = Records::open()?.read(&name)?;
    let role = record.as_ref().map_or(Role::Coordinator, Role::of);
    let chrome = record.as_ref().is_some_and(|r| r.chrome);
    let sandboxed = record.as_ref().is_some_and(|r| r.sandboxed);
    let model = record.as_ref().and_then(|r| r.model.clone());
    let url = record.as_ref().and_then(|r| r.repo.clone());
    let place = url
        .as_deref()
        .and_then(repo_name)
        .unwrap_or_else(|| basename(&dir).to_string());
    let place_dir = if fs::symlink_metadata(&dir).is_ok() {
        Place::Existing(dir)
    } else {
        let url = url.ok_or_else(|| format!("{dir} is gone and its record names no repo"))?;
        Place::Reclone { dir, url }
    };
    launch(
        &place,
        a.detach,
        &["--resume", id.as_str()],
        &title,
        None,
        None,
        place_dir,
        Naming::Resume(&name),
        &role,
        chrome,
        sandboxed,
        model.as_deref(),
    )
}

pub fn cmd_mate() -> Result<(), String> {
    let existing = Records::open()?
        .load_all()?
        .into_iter()
        .filter(|(_, r)| {
            r.kind.as_deref() == Some(MATE_KIND)
                && r.status.as_deref() != Some("done")
                && r.reaped.is_none()
        })
        .map(|(name, _)| name)
        .min();
    if let Some(name) = existing {
        let hint = if Shpool.list()?.contains_key(&name) {
            format!("attach to it with `jw attach {name}`")
        } else {
            format!("resume it with `jw resume --session {name}`")
        };
        return Err(format!("a first mate already exists: {name}; {hint}"));
    }
    let dir = mate_path()?;
    let jj = Jj::in_dir(&dir);
    if !is_dir(&format!("{dir}/.jj")) {
        fs::create_dir_all(&dir).map_err(|e| format!("{dir}: {e}"))?;
        jj.git_init()?;
    }
    jj.ensure_main()?;
    launch(
        "mate",
        false,
        &[],
        "",
        None,
        None,
        Place::Existing(dir),
        Naming::New,
        &Role::Mate,
        false,
        false,
        None,
    )
}

fn match_session(names: &[&String], prefix: &str) -> Result<String, String> {
    if names.iter().any(|n| *n == prefix) {
        return Ok(prefix.to_string());
    }
    let mut matches: Vec<&String> = names
        .iter()
        .copied()
        .filter(|n| n.starts_with(prefix))
        .collect();
    matches.sort();
    match matches.as_slice() {
        [] => Err(format!("no Claude shpool session {prefix}")),
        [only] => Ok(only.to_string()),
        _ => Err(format!(
            "{prefix} is ambiguous: {}",
            matches
                .iter()
                .map(|n| n.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

fn session_rows(found: &BTreeMap<String, String>, state: &HashMap<String, String>) -> Vec<String> {
    let mut rows = vec![];
    for (name, cwd) in found {
        let Some(shpool_state) = state.get(name) else {
            continue;
        };
        let mut d = cwd.as_str();
        while d != "/" && !d.is_empty() && !is_dir(&format!("{d}/.jj")) {
            d = dirname(d);
        }
        let where_ = if is_dir(&format!("{d}/.jj")) {
            basename(d)
        } else {
            cwd.as_str()
        };
        rows.push(format!("{name}\t{where_}\t{shpool_state}"));
    }
    rows
}

pub fn cmd_attach(a: AttachArgs) -> Result<(), String> {
    let found: BTreeMap<String, String> = live_claudes()
        .into_iter()
        .filter_map(|c| Some((c.agent?, c.cwd)))
        .collect();
    let state = Shpool.list()?;
    let name = a.name.filter(|n| !n.is_empty());
    if let Some(name) = &name {
        if state.contains_key(name) {
            return Err(Shpool.attach(name));
        }
        let names: Vec<&String> = found.keys().filter(|n| state.contains_key(*n)).collect();
        return Err(Shpool.attach(&match_session(&names, name)?));
    }
    let rows = session_rows(&found, &state);
    let picked = pick(&rows, "", "no Claude shpool sessions")?;
    Err(Shpool.attach(picked.split('\t').next().unwrap_or("")))
}
