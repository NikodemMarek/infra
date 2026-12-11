use std::collections::VecDeque;
use std::env;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agent::{latest_transcript, session_repo};
use crate::cmd::event_pub;
use crate::kv::nats_url;
use crate::record::{now, Queued, Record, Records, ResultKind};
use crate::systemd::Systemd;

const DELIVER_WAIT: Duration = Duration::from_secs(10);
const DELIVER_POLL: Duration = Duration::from_millis(200);
const FINISH_WAIT: Duration = Duration::from_secs(60);
const FINISH_RETRY: Duration = Duration::from_secs(2);
const STDERR_TAIL: usize = 20;
const INPUT_CLIP: usize = 200;
/// Below this the context is mostly the system prompt: a summary would save little.
const COMPACT_MIN_TOKENS: u64 = 50_000;
/// Leaves room for an immediate follow-up message, which cancels the compaction.
const COMPACT_DELAY_SECS: u64 = 120;
const COMPACT_INSTRUCTIONS: &str = "/compact Keep the task and its decisions, the uploaded MRs/PRs with their state and open review threads, who this session reports to, and what is left to do.";

/// The transient user unit that runs the turns of headless worker name.
pub fn unit(name: &str) -> String {
    format!("jw-worker-{name}")
}

/// Writes the result of a turn of worker name (see `Records::write_result`) and, if it was written, publishes
/// `session.result` for it.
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

/// `finish` on a fresh connection to the NATS server at url, retried every FINISH_RETRY while that fails for up to
/// FINISH_WAIT; the last error if it never works.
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
    /// An open turn of the worker picks the message up.
    Queued,
    /// A new turn was started for it.
    Started,
}

/// The `jw` that runs the turns: the wrapper beside the executable (wrapProgram renames the binary), else the executable.
fn jw_exe() -> Result<String, String> {
    let exe = env::current_exe().map_err(|e| format!("cannot find the jw executable: {e}"))?;
    let wrapper = exe.with_file_name("jw");
    let jw = if wrapper.is_file() { wrapper } else { exe };
    Ok(jw.to_string_lossy().into_owned())
}

/// Waits until a turn of worker name runs or is started; Err is the last reason it could not.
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
            // the runner is starting or exiting
            Some(true) => format!("the turn of {name} is ending"),
            Some(false) => {
                let workspace = record.workspace.ok_or("the record has no workspace")?;
                match Systemd.run(&unit_name, &workspace, &["RuntimeMaxSec=4h"], &argv) {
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

/// Queues text for worker name and makes sure a turn will run it. A turn that opened before the message was queued
/// takes it before it closes, unless the turn dies: then the message waits for the next one. One that claimed it
/// already is Queued too.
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
    /// The result_seq the turn starts at.
    base: u64,
    /// The queued messages the turn runs, by age.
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

/// Opens a turn on the queued messages of worker name; None, and no open turn, if the queue is empty. A message
/// queued between the last claim and closing the turn is seen by the check after it.
fn open_turn(records: &Records, name: &str) -> Result<Option<Turn>, String> {
    loop {
        let claimed = claim_queued(records, name)?;
        if !claimed.is_empty() {
            let mut base = 0;
            records.update(name, |r| {
                base = r.result_seq;
                r.turn_base = Some(base);
                if r.status.as_deref() != Some("done") {
                    r.status = Some("busy".to_string());
                    r.status_at = Some(now());
                }
                true
            })?;
            return Ok(Some(Turn { base, claimed }));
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

/// The tokens of the context an assistant event was generated from.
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

/// The `usage.updated` payload for a `rate_limit_event` line of claude's stream; None for any other line.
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

/// Runs claude on input as a turn of worker name in workspace and returns its result event and the size of its last
/// context in tokens; Err is the text of a result that says it ended without one.
fn run_claude(
    name: &str,
    workspace: &str,
    resume: Option<&str>,
    ask_permissions: bool,
    input: String,
) -> Result<(Value, u64), String> {
    let mut cmd = Command::new("direnv");
    cmd.args(["exec", ".", "claude", "-p"]);
    if let Some(id) = resume {
        cmd.args(["--resume", id]);
    }
    cmd.args(["--output-format", "stream-json", "--verbose"]);
    if ask_permissions {
        cmd.args(["--permission-prompts", "none"]);
    } else {
        cmd.args(["--permission-mode", "bypassPermissions"]);
    }
    cmd.args(["--disallowedTools", "AskUserQuestion"])
        .current_dir(workspace)
        .env("AGENT_SESSION", name)
        .env("AGENT_HEADLESS", "1")
        // -p kills background subagents after a 10 min idle wait unless the ceiling is 0
        .env("CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // an ignored signal stays ignored across exec: claude must die on the unit's SIGTERM
    unsafe {
        cmd.pre_exec(|| {
            libc::signal(libc::SIGTERM, libc::SIG_DFL);
            Ok(())
        });
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| died_text(name, &format!("cannot start: {e}"), &[]))?;
    // written and read concurrently: a large input or output cannot deadlock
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
    let stdout = child.stdout.take();
    let lines = stdout
        .into_iter()
        .flat_map(|pipe| BufReader::new(pipe).split(b'\n'))
        .map_while(Result::ok);
    for line in lines {
        let Ok(event) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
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
    result.map(|event| (event, context)).ok_or_else(|| {
        let ended = match status {
            Ok(s) => match (s.code(), s.signal()) {
                (Some(code), _) => format!("exit status {code}"),
                (None, Some(signal)) => format!("signal {signal}"),
                (None, None) => "unknown status".to_string(),
            },
            Err(e) => e.to_string(),
        };
        died_text(name, &ended, &tail)
    })
}

/// The workspace of worker name and the transcript its claude resumes.
fn prepare(name: &str) -> Result<(String, Option<String>), String> {
    let (home, workspace) = session_repo(name)?;
    let resume = latest_transcript(&home, &workspace)?;
    Ok((workspace, resume))
}

/// Whether the worker with this record is idle at result seq: not done, no open turn, nothing queued.
fn idle_at(record: &Record, seq: u64, nothing_queued: bool) -> bool {
    record.result_seq == seq
        && record.turn_base != Some(record.result_seq)
        && record.status.as_deref() != Some("done")
        && nothing_queued
}

/// Compacts the session of worker name if it is still idle at result seq, as an open turn that writes no result. The
/// status stays what it was: claude's status hooks run during the compaction too.
fn compact_session(records: &Records, name: &str, seq: u64) -> Result<(), String> {
    let nothing_queued = records.queued(name)?.is_empty();
    let mut idle = false;
    let mut ask_permissions = false;
    let mut status = None;
    let mut status_at = None;
    records.update(name, |r| {
        idle = idle_at(r, seq, nothing_queued);
        ask_permissions = r.ask_permissions;
        if idle {
            r.turn_base = Some(seq);
            status = r.status.clone();
            status_at = r.status_at;
        }
        idle
    })?;
    if !idle {
        return Ok(());
    }
    let compacted = prepare(name).and_then(|(workspace, resume)| {
        run_claude(
            name,
            &workspace,
            resume.as_deref(),
            ask_permissions,
            COMPACT_INSTRUCTIONS.to_string(),
        )
    });
    records.update(name, |r| {
        let ours =
            r.turn_base == Some(seq) && r.result_seq == seq && r.status.as_deref() != Some("done");
        if ours {
            r.status = status.clone();
            r.status_at = status_at;
        }
        ours
    })?;
    compacted.map(|_| ())
}

enum TurnEnd {
    /// The result was written; the size of claude's last context in tokens.
    Result(u64),
    /// The turn was closed elsewhere and the result dropped.
    Dropped,
    /// A died result was written.
    Died,
}

/// Runs the open turn of worker name on its claimed messages and closes it with a result.
fn run_turn(
    records: &Records,
    name: &str,
    ask_permissions: bool,
    Turn { base, claimed }: Turn,
) -> Result<TurnEnd, String> {
    let input = claimed
        .iter()
        .map(|q| q.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let (kind, text, tokens) = match prepare(name) {
        Ok((workspace, resume)) => {
            match run_claude(name, &workspace, resume.as_deref(), ask_permissions, input) {
                Ok((event, tokens)) => (ResultKind::Result, result_text(&event), tokens),
                Err(text) => (ResultKind::Died, text, 0),
            }
        }
        Err(e) => (
            ResultKind::Died,
            format!("{e}\nLog: journalctl --user -u {}", unit(name)),
            0,
        ),
    };
    let written = finish_retrying(&nats_url(), name, kind, &text, |r| {
        if r.turn_base != Some(base) {
            return false;
        }
        if r.status.as_deref() != Some("done") {
            r.status = Some("idle".to_string());
        }
        r.status_at = Some(now());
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
        // after a death the messages stay: the next turn runs them again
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

/// Runs the queued messages of headless worker name as turns of claude, one result per turn, until the queue is empty.
/// With compact, first compacts the session if it is still idle at that result.
pub fn cmd_worker_turn(name: &str, compact: Option<u64>) -> Result<(), String> {
    let records = Records::open()?;
    let Some(record) = records.read(name)?.filter(|r| r.headless) else {
        return Err(format!("{name} is not a headless worker"));
    };
    let ask_permissions = record.ask_permissions;
    // a unit stop signals the whole cgroup: only claude dies, so the result is still written
    unsafe { libc::signal(libc::SIGTERM, libc::SIG_IGN) };
    if let Some(seq) = compact {
        if let Err(e) = compact_session(&records, name, seq) {
            let _ = writeln!(io::stderr(), "jw: {name}: compaction failed: {e}");
        }
    }
    let mut context = None;
    while let Some(turn) = open_turn(&records, name)? {
        context = match run_turn(&records, name, ask_permissions, turn)? {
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

/// Starts the compaction of worker name's session shortly, if it only waits for events on its open MRs.
fn schedule_compact(records: &Records, name: &str) -> Result<(), String> {
    let Some(record) = records.read(name)?.filter(|r| {
        r.status.as_deref() != Some("done") && r.mrs.iter().any(|mr| !r.merged_mrs.contains(mr))
    }) else {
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

/// Starts the turn that compacts the session of headless worker name, unless it has had a result, a message, a turn
/// or an end since result seq.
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
    // a message that started a turn meanwhile holds the unit: nothing to compact
    if let Err(e) = Systemd.run(&unit(name), workspace, &["RuntimeMaxSec=4h"], &argv) {
        let _ = writeln!(io::stderr(), "jw: {name}: compaction not started: {e}");
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/unit/worker.rs"]
mod unit_tests;
