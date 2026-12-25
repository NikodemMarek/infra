use std::collections::VecDeque;
use std::env;
use std::fmt::Display;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agent::{launch_argv, session_workspace, Role, Sandboxed};
use crate::cmd::event_pub;
use crate::jj::{is_commit_id, Jj};
use crate::kv::nats_url;
use crate::locks::{self, TURN_LOCKS};
use crate::record::{now, Queued, Record, Records, ResultKind, LIMITED};
use crate::repos::state_dir;
use crate::systemd::Systemd;

const DELIVER_WAIT: Duration = Duration::from_secs(10);
const DELIVER_POLL: Duration = Duration::from_millis(200);
const FINISH_WAIT: Duration = Duration::from_secs(60);
const FINISH_RETRY: Duration = Duration::from_secs(2);
const STDERR_TAIL: usize = 20;
const INPUT_CLIP: usize = 200;
const COMPACT_MIN_TOKENS: u64 = 50_000;
const COMPACT_DELAY_SECS: u64 = 120;
const COMPACT_INSTRUCTIONS: &str = "/compact Keep the task and its decisions, the uploaded MRs/PRs with their state and open review threads, who this session reports to, and what is left to do.";
const HEAD_FILE_MAX: u64 = 65;
const UNIT_PROPERTIES: &[&str] = &["RuntimeMaxSec=4h", "Delegate=yes"];

pub fn unit(name: &str) -> String {
    format!("jw-worker-{name}")
}

pub(crate) fn sandbox_launcher() -> Option<String> {
    env::var("JW_SANDBOX").ok().filter(|v| !v.is_empty())
}

pub(crate) fn claude_files() -> Option<PathBuf> {
    env::var("JW_CLAUDE_FILES")
        .ok()
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

pub(crate) fn sandbox_dirs() -> PathBuf {
    state_dir().join("workers")
}

pub(crate) fn sandbox_dir(name: &str) -> PathBuf {
    sandbox_dirs().join(name)
}

pub(crate) fn reset_sandbox_dir(dir: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    match fs::remove_file(dir.join("head")) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

pub(crate) fn read_head_file(dir: &Path) -> Result<String, String> {
    let path = dir.join("head");
    let fail = |e: &dyn Display| format!("{}: {e}", path.display());
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
        .map_err(|e| fail(&e))?;
    let meta = file.metadata().map_err(|e| fail(&e))?;
    if !meta.is_file() || meta.len() > HEAD_FILE_MAX {
        return Err(fail(&"not a regular file of a commit id's size"));
    }
    let mut content = String::new();
    (&file)
        .take(HEAD_FILE_MAX)
        .read_to_string(&mut content)
        .map_err(|e| fail(&e))?;
    let head = content.trim();
    if is_commit_id(head) {
        Ok(head.to_string())
    } else {
        Err(fail(&"not a commit id"))
    }
}

pub fn finish(
    records: &Records,
    name: &str,
    kind: ResultKind,
    text: &str,
    guard: impl FnMut(&mut Record) -> bool,
) -> Result<Option<u64>, String> {
    let seq = records.write_result(name, kind, text, guard)?;
    if let Some(seq) = seq {
        let payload = serde_json::json!({"type": "session.result", "session": name, "seq": seq});
        if let Err(e) = event_pub("session.result", &payload.to_string()) {
            let _ = writeln!(io::stderr(), "jw: {name}: {e}");
        }
    }
    Ok(seq)
}

pub fn finish_retrying(
    url: &str,
    name: &str,
    kind: ResultKind,
    text: &str,
    mut guard: impl FnMut(&mut Record) -> bool,
) -> Result<Option<u64>, String> {
    let deadline = Instant::now() + FINISH_WAIT;
    loop {
        let written = Records::connect(url)
            .and_then(|records| finish(&records, name, kind, text, &mut guard));
        match written {
            Err(_) if Instant::now() < deadline => thread::sleep(FINISH_RETRY),
            written => return written,
        }
    }
}

pub enum Delivery {
    Queued,
    Started,
}

fn jw_exe() -> Result<String, String> {
    let exe = env::current_exe().map_err(|e| format!("cannot find the jw executable: {e}"))?;
    let wrapper = exe.with_file_name("jw");
    let jw = if wrapper.is_file() { wrapper } else { exe };
    Ok(jw.to_string_lossy().into_owned())
}

fn wait_for_turn(records: &Records, name: &str) -> Result<Delivery, String> {
    let unit_name = unit(name);
    let argv = vec![
        jw_exe()?,
        "worker".to_string(),
        "turn".to_string(),
        name.to_string(),
    ];
    let deadline = Instant::now() + DELIVER_WAIT;
    loop {
        let record = records.update(name, |_| false)?;
        let open = record.turn_base == Some(record.result_seq);
        let last = match Systemd.is_active(&unit_name) {
            None => return Err(format!("cannot tell whether {name}'s turn runs")),
            Some(true) if open => return Ok(Delivery::Queued),
            Some(true) => format!("the turn of {name} is ending"),
            Some(false) => {
                let workspace = record.workspace.ok_or("the record has no workspace")?;
                match Systemd.run(&unit_name, &workspace, UNIT_PROPERTIES, &argv) {
                    Ok(()) => return Ok(Delivery::Started),
                    Err(e) => e,
                }
            }
        };
        if Instant::now() >= deadline {
            return Err(last);
        }
        thread::sleep(DELIVER_POLL);
    }
}

pub fn deliver(name: &str, text: &str) -> Result<Delivery, String> {
    let records = Records::open()?;
    let (id, revision) = records.enqueue(name, text)?;
    wait_for_turn(&records, name).or_else(|last| {
        let cannot = format!("cannot start a turn of {name}: {last}");
        match records.cancel(name, &id, revision) {
            Ok(false) => Ok(Delivery::Queued),
            Ok(true) => Err(cannot),
            Err(e) => Err(format!("{cannot}; the message may still run: {e}")),
        }
    })
}

struct Turn {
    base: u64,
    claimed: Vec<Queued>,
}

fn claim_queued(records: &Records, name: &str) -> Result<Vec<Queued>, String> {
    let mut claimed = vec![];
    for q in records.queued(name)? {
        if records.claim(name, &q)? {
            claimed.push(q);
        }
    }
    Ok(claimed)
}

fn open_turn(records: &Records, name: &str) -> Result<Option<Turn>, String> {
    loop {
        if records.read(name)?.is_some_and(|r| r.taken.is_some()) {
            return Ok(None);
        }
        let claimed = claim_queued(records, name)?;
        if !claimed.is_empty() {
            let mut base = None;
            records.update(name, |r| {
                base = r.taken.is_none().then_some(r.result_seq);
                if base.is_none() {
                    return false;
                }
                r.turn_base = base;
                if r.status.as_deref() != Some("done") {
                    r.status = Some("busy".to_string());
                    r.status_at = Some(now());
                }
                true
            })?;
            return Ok(base.map(|base| Turn { base, claimed }));
        }
        records.update(name, |r| r.turn_base.take().is_some())?;
        if records.queued(name)?.is_empty() {
            return Ok(None);
        }
    }
}

fn clip(value: Option<&Value>) -> String {
    value
        .map_or_else(|| "null".to_string(), Value::to_string)
        .chars()
        .take(INPUT_CLIP)
        .collect()
}

fn summary(event: &Value) -> String {
    let field = |key: &str| match event.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => "?".to_string(),
    };
    format!(
        "turn: cost_usd={} duration_ms={} num_turns={} is_error={}",
        field("total_cost_usd"),
        field("duration_ms"),
        field("num_turns"),
        field("is_error")
    )
}

fn result_text(event: &Value) -> String {
    let result = event.get("result").and_then(Value::as_str).unwrap_or("");
    let failed = event.get("is_error").and_then(Value::as_bool) == Some(true);
    let mut text = if result.is_empty() && failed {
        let subtype = event.get("subtype").and_then(Value::as_str).unwrap_or("?");
        format!("turn failed ({subtype})")
    } else {
        result.to_string()
    };
    let denials = event
        .get("permission_denials")
        .and_then(Value::as_array)
        .filter(|d| !d.is_empty());
    if let Some(denials) = denials {
        text.push_str("\n\nDenied tool calls (not run):");
        for denial in denials {
            let tool = denial
                .get("tool_name")
                .and_then(Value::as_str)
                .unwrap_or("?");
            let input = clip(denial.get("tool_input"));
            text.push_str(&format!("\n- {tool}: {input}"));
        }
    }
    text
}

fn died_text(name: &str, ended: &str, stderr_tail: &[String]) -> String {
    format!(
        "claude ended without a result ({ended}).\nLast stderr lines:\n{}\nLog: journalctl --user -u {}",
        stderr_tail.join("\n"),
        unit(name)
    )
}

fn context_tokens(event: &Value) -> u64 {
    [
        "input_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
    ]
    .iter()
    .map(|key| {
        event
            .pointer(&format!("/message/usage/{key}"))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    })
    .sum()
}

#[derive(Deserialize)]
struct RateLimitLine {
    #[serde(rename = "type")]
    kind: String,
    rate_limit_info: Option<RateLimitInfo>,
}

#[derive(Deserialize)]
struct RateLimitInfo {
    status: Option<String>,
    #[serde(rename = "resetsAt")]
    resets_at: Option<i64>,
    #[serde(rename = "unifiedWindows", default)]
    windows: UsageWindows,
}

#[derive(Deserialize, Default)]
struct UsageWindows {
    five_hour: Option<UsageWindow>,
    seven_day: Option<UsageWindow>,
}

#[derive(Deserialize)]
struct UsageWindow {
    utilization: f64,
    #[serde(rename = "resetsAt")]
    resets_at: Option<i64>,
    status: Option<String>,
}

impl UsageWindow {
    fn payload(&self) -> WindowPayload {
        WindowPayload {
            used_pct: (self.utilization * 100.0).round() as i64,
            resets_at: self.resets_at,
        }
    }

    fn rejected(&self) -> bool {
        self.status.as_deref() == Some("rejected")
    }
}

#[derive(Serialize)]
struct WindowPayload {
    used_pct: i64,
    resets_at: Option<i64>,
}

#[derive(Serialize)]
struct UsagePayload {
    #[serde(rename = "type")]
    kind: &'static str,
    source: &'static str,
    limited: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    limited_until: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    five_hour: Option<WindowPayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    seven_day: Option<WindowPayload>,
}

pub(crate) fn usage_event(line: &str) -> Option<Value> {
    let parsed: RateLimitLine = serde_json::from_str(line).ok()?;
    if parsed.kind != "rate_limit_event" {
        return None;
    }
    let info = parsed.rate_limit_info?;
    let UsageWindows {
        five_hour,
        seven_day,
    } = info.windows;
    let limited = info.status.as_deref() == Some("rejected")
        || [&five_hour, &seven_day]
            .into_iter()
            .flatten()
            .any(UsageWindow::rejected);
    serde_json::to_value(UsagePayload {
        kind: "usage.updated",
        source: "worker",
        limited,
        limited_until: info.resets_at.filter(|_| limited),
        five_hour: five_hour.as_ref().map(UsageWindow::payload),
        seven_day: seven_day.as_ref().map(UsageWindow::payload),
    })
    .ok()
}

fn run_claude(
    name: &str,
    workspace: &str,
    record: &Record,
    input: String,
) -> (Result<(Value, u64), String>, Option<String>) {
    let role = Role::of(record);
    let launcher = sandbox_launcher().filter(|_| record.sandboxed);
    let dir = sandbox_dir(name);
    let sandbox = launcher.as_deref().map(|launcher| Sandboxed {
        launcher,
        session: name,
        dir: &dir,
    });
    if sandbox.is_some() {
        if let Err(e) = reset_sandbox_dir(&dir) {
            let cannot = format!("cannot prepare {}: {e}", dir.display());
            return (Err(died_text(name, &cannot, &[])), None);
        }
    }
    let argv = launch_argv(
        &role,
        true,
        record.ask_permissions,
        sandbox.as_ref(),
        record.model.as_deref(),
        claude_files().as_deref(),
    );
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    if let Some(id) = &record.claude_session {
        cmd.args(["--resume", id]);
    }
    cmd.current_dir(workspace)
        .env_remove("CLAUDE_CONFIG_DIR")
        .env("AGENT_SESSION", name)
        .env("AGENT_HEADLESS", "1")
        .env("CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    unsafe {
        cmd.pre_exec(|| {
            libc::signal(libc::SIGTERM, libc::SIG_DFL);
            Ok(())
        });
    }
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            return (
                Err(died_text(name, &format!("cannot start: {e}"), &[])),
                None,
            )
        }
    };
    let stdin = child.stdin.take();
    thread::spawn(move || {
        if let Some(mut stdin) = stdin {
            let _ = stdin.write_all(input.as_bytes());
        }
    });
    let stderr = child.stderr.take().map(|pipe| {
        thread::spawn(move || {
            let mut tail = VecDeque::new();
            for line in BufReader::new(pipe).split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line).into_owned();
                let _ = writeln!(io::stderr(), "{line}");
                if tail.len() == STDERR_TAIL {
                    tail.pop_front();
                }
                tail.push_back(line);
            }
            tail
        })
    });
    let mut result = None;
    let mut context = 0;
    let mut usage = None;
    let mut session = None;
    let stdout = child.stdout.take();
    let lines = stdout
        .into_iter()
        .flat_map(|pipe| BufReader::new(pipe).split(b'\n'))
        .map_while(Result::ok);
    for line in lines {
        let Ok(event) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if let Some(id) = event.get("session_id").and_then(Value::as_str) {
            session = Some(id.to_string());
        }
        match event.get("type").and_then(Value::as_str) {
            Some("assistant") => {
                context = context_tokens(&event);
                let blocks = event
                    .pointer("/message/content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten();
                let tool_uses =
                    blocks.filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"));
                for block in tool_uses {
                    let tool = block.get("name").and_then(Value::as_str).unwrap_or("?");
                    let _ = writeln!(io::stdout(), "tool {tool} {}", clip(block.get("input")));
                }
            }
            Some("system")
                if event.get("subtype").and_then(Value::as_str) == Some("compact_boundary") =>
            {
                let tokens = |key: &str| {
                    event
                        .pointer(&format!("/compact_metadata/{key}"))
                        .map_or_else(|| "?".to_string(), Value::to_string)
                };
                let _ = writeln!(
                    io::stdout(),
                    "compact: pre_tokens={} post_tokens={}",
                    tokens("pre_tokens"),
                    tokens("post_tokens")
                );
            }
            Some("result") => {
                let _ = writeln!(io::stdout(), "{}", summary(&event));
                result = Some(event);
            }
            Some("rate_limit_event") => {
                let seen = std::str::from_utf8(&line).ok().and_then(usage_event);
                usage = seen.or(usage);
            }
            _ => {}
        }
    }
    if let Some(usage) = usage {
        if let Err(e) = event_pub("usage.updated", &usage.to_string()) {
            let _ = writeln!(io::stderr(), "jw: {name}: {e}");
        }
    }
    let status = child.wait();
    let tail: Vec<String> = stderr
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default()
        .into();
    let outcome = result.map(|event| (event, context)).ok_or_else(|| {
        let ended = match status {
            Ok(s) => match (s.code(), s.signal()) {
                (Some(code), _) => format!("exit status {code}"),
                (None, Some(signal)) => format!("signal {signal}"),
                (None, None) => "unknown status".to_string(),
            },
            Err(e) => e.to_string(),
        };
        died_text(name, &ended, &tail)
    });
    (outcome, session)
}

fn prepare(records: &Records, name: &str) -> Result<(String, Record), String> {
    let workspace = session_workspace(name)?;
    let record = records
        .read(name)?
        .ok_or_else(|| format!("no session record {name}"))?;
    let worker = matches!(Role::of(&record), Role::Worker(_));
    match (record.sandboxed, sandbox_launcher().is_some()) {
        (true, false) => return Err("session started sandboxed, this jw has no sandbox".into()),
        (false, true) if worker => {
            return Err("worker started unsandboxed, this jw is sandboxed".into())
        }
        _ => {}
    }
    Ok((workspace, record))
}

fn read_head(workspace: &str) -> Result<String, String> {
    let out = Jj::in_dir(workspace).query(&["log", "--no-graph", "-r", "@", "-T", "commit_id"])?;
    let head = out.trim();
    if is_commit_id(head) {
        Ok(head.to_string())
    } else {
        Err(format!("not a commit id: {head}"))
    }
}

fn idle_at(record: &Record, seq: u64, nothing_queued: bool) -> bool {
    record.result_seq == seq
        && record.turn_base != Some(record.result_seq)
        && record.status.as_deref() != Some("done")
        && record.status.as_deref() != Some(LIMITED)
        && nothing_queued
}

fn compact_session(records: &Records, name: &str, seq: u64) -> Result<(), String> {
    let nothing_queued = records.queued(name)?.is_empty();
    let mut idle = false;
    let mut status = None;
    let mut status_at = None;
    records.update(name, |r| {
        idle = idle_at(r, seq, nothing_queued);
        if idle {
            r.turn_base = Some(seq);
            status = r.status.clone();
            status_at = r.status_at;
            r.status_at = Some(now());
        }
        idle
    })?;
    if !idle {
        return Ok(());
    }
    let (compacted, session) = match prepare(records, name) {
        Ok((workspace, record)) => {
            run_claude(name, &workspace, &record, COMPACT_INSTRUCTIONS.to_string())
        }
        Err(e) => (Err(e), None),
    };
    records.update(name, |r| {
        let ours =
            r.turn_base == Some(seq) && r.result_seq == seq && r.status.as_deref() != Some("done");
        if ours {
            r.status = status.clone();
            r.status_at = status_at;
        }
        let new_session = session.is_some() && r.claude_session != session;
        if new_session {
            r.claude_session = session.clone();
        }
        ours || new_session
    })?;
    compacted.map(|_| ())
}

enum TurnEnd {
    Result(u64),
    Dropped,
    Died,
}

fn run_turn(
    records: &Records,
    name: &str,
    Turn { base, claimed }: Turn,
) -> Result<TurnEnd, String> {
    let input = claimed
        .iter()
        .map(|q| q.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut head = None;
    let (kind, text, tokens, session) = match prepare(records, name) {
        Ok((workspace, record)) => {
            let (outcome, session) = run_claude(name, &workspace, &record, input);
            let (kind, mut text, tokens) = match outcome {
                Ok((event, tokens)) => (ResultKind::Result, result_text(&event), tokens),
                Err(text) => (ResultKind::Died, text, 0),
            };
            if matches!(Role::of(&record), Role::Worker(_)) {
                let read = if sandbox_launcher().is_some() {
                    read_head_file(&sandbox_dir(name))
                } else {
                    read_head(&workspace)
                };
                head = Some(match read {
                    Ok(commit) => Some(commit),
                    Err(e) => {
                        text.push_str(&format!("\n\njw: could not read the head: {e}"));
                        None
                    }
                });
            }
            (kind, text, tokens, session)
        }
        Err(e) => (
            ResultKind::Died,
            format!("{e}\nLog: journalctl --user -u {}", unit(name)),
            0,
            None,
        ),
    };
    let written = finish_retrying(&nats_url(), name, kind, &text, |r| {
        if r.turn_base != Some(base) {
            return false;
        }
        if session.is_some() {
            r.claude_session = session.clone();
        }
        if let Some(head) = &head {
            r.head = head.clone();
        }
        match r.status.as_deref() {
            Some(LIMITED) => {}
            Some("done") => r.status_at = Some(now()),
            _ => {
                r.status = Some("idle".to_string());
                r.status_at = Some(now());
            }
        }
        true
    })?;
    match written {
        None => {
            let _ = writeln!(
                io::stderr(),
                "jw: {name}: turn closed elsewhere, result dropped"
            );
            Ok(TurnEnd::Dropped)
        }
        Some(_) if kind == ResultKind::Died => Ok(TurnEnd::Died),
        Some(_) => {
            for q in &claimed {
                if let Err(e) = records.dequeue(name, &q.id) {
                    let _ = writeln!(
                        io::stderr(),
                        "jw: {name}: cannot delete a queued message: {e}"
                    );
                }
            }
            Ok(TurnEnd::Result(tokens))
        }
    }
}

pub fn cmd_worker_turn(name: &str, compact: Option<u64>) -> Result<(), String> {
    let records = Records::open()?;
    if !records.read(name)?.is_some_and(|r| r.headless) {
        return Err(format!("{name} is not a headless worker"));
    }
    unsafe { libc::signal(libc::SIGTERM, libc::SIG_IGN) };
    let _turn_lock = locks::acquire(TURN_LOCKS, name)?;
    if let Some(seq) = compact {
        if let Err(e) = compact_session(&records, name, seq) {
            let _ = writeln!(io::stderr(), "jw: {name}: compaction failed: {e}");
        }
    }
    let mut context = None;
    while let Some(turn) = open_turn(&records, name)? {
        context = match run_turn(&records, name, turn)? {
            TurnEnd::Result(tokens) => Some(tokens),
            TurnEnd::Dropped => None,
            TurnEnd::Died => return Ok(()),
        };
    }
    if context.is_some_and(|tokens| tokens >= COMPACT_MIN_TOKENS) {
        if let Err(e) = schedule_compact(&records, name) {
            let _ = writeln!(io::stderr(), "jw: {name}: cannot schedule compaction: {e}");
        }
    }
    Ok(())
}

fn schedule_compact(records: &Records, name: &str) -> Result<(), String> {
    let Some(record) = records.read(name)?.filter(Record::awaits_merge) else {
        return Ok(());
    };
    let seq = record.result_seq;
    let argv = vec![
        jw_exe()?,
        "worker".to_string(),
        "compact".to_string(),
        name.to_string(),
        seq.to_string(),
    ];
    Systemd.run_later(
        &format!("jw-compact-{name}-{seq}"),
        COMPACT_DELAY_SECS,
        &argv,
    )
}

pub fn cmd_worker_compact(name: &str, seq: u64) -> Result<(), String> {
    let records = Records::open()?;
    let Some(record) = records.read(name)? else {
        return Ok(());
    };
    let Some(workspace) = record.workspace.as_deref() else {
        return Ok(());
    };
    if !record.headless || record.reaped.is_some() {
        return Ok(());
    }
    let nothing_queued = records.queued(name)?.is_empty();
    if !idle_at(&record, seq, nothing_queued) || Systemd.is_active(&unit(name)) != Some(false) {
        return Ok(());
    }
    let argv = vec![
        jw_exe()?,
        "worker".to_string(),
        "turn".to_string(),
        name.to_string(),
        "--compact".to_string(),
        seq.to_string(),
    ];
    if let Err(e) = Systemd.run(&unit(name), workspace, UNIT_PROPERTIES, &argv) {
        let _ = writeln!(io::stderr(), "jw: {name}: compaction not started: {e}");
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/unit/worker.rs"]
mod unit_tests;
