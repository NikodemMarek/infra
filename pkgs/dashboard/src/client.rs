use std::env;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Read, Write};
use std::iter;
use std::net::{TcpStream, ToSocketAddrs};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::ask::{self, Open, Question};
use crate::store::{
    oneline, state_dir, valid_id, valid_token, write_atomic, OutboxEvent, OutboxPage, Requested,
    DEFAULT_ADDR, MAX_HTML,
};

const TIMEOUT: Duration = Duration::from_secs(10);
const FOLLOW_EVERY: Duration = Duration::from_secs(2);
const FOLLOWED_EVENTS: [&str; 3] = ["review.requested", "review.submitted", "mate.task"];

fn server_url() -> String {
    env::var("DASHBOARD_SERVER_URL")
        .ok()
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| format!("http://{DEFAULT_ADDR}"))
}

fn server_authority(url: &str) -> Result<&str, String> {
    url.strip_prefix("http://")
        .map(|rest| rest.strip_suffix('/').unwrap_or(rest))
        .filter(|authority| {
            !authority.contains('/')
                && authority
                    .rsplit_once(':')
                    .is_some_and(|(host, port)| !host.is_empty() && port.parse::<u16>().is_ok())
        })
        .ok_or_else(|| format!("invalid DASHBOARD_SERVER_URL: {url} (expected http://host:port)"))
}

pub fn request(method: &str, path: &str, body: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let url = server_url();
    let addr = server_authority(&url)?;
    let fail = |e: io::Error| format!("cannot reach the dashboard server at {addr}: {e}");
    let target = addr
        .to_socket_addrs()
        .map_err(fail)?
        .next()
        .ok_or_else(|| format!("cannot resolve the dashboard server address {addr}"))?;
    let mut stream = TcpStream::connect_timeout(&target, TIMEOUT).map_err(fail)?;
    stream.set_read_timeout(Some(TIMEOUT)).map_err(fail)?;
    stream.set_write_timeout(Some(TIMEOUT)).map_err(fail)?;
    let head = format!(
        "{method} {path} HTTP/1.0\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    stream
        .write_all(head.as_bytes())
        .and_then(|()| stream.write_all(body))
        .map_err(fail)?;
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).map_err(fail)?;
    parse_answer(&answer)
}

fn parse_answer(answer: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let malformed = || "the dashboard server sent a malformed answer".to_string();
    let split = answer
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(malformed)?;
    let head = std::str::from_utf8(&answer[..split]).map_err(|_| malformed())?;
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(malformed)?;
    Ok((status, answer[split + 4..].to_vec()))
}

pub fn api_error(status: u16, body: &[u8]) -> String {
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v.get("error")?.as_str().map(str::to_string))
        .unwrap_or_else(|| format!("the dashboard server answered {status}"))
}

#[derive(Deserialize)]
struct Published {
    url: String,
}

pub fn publish(file: &Path, title: &str) -> Result<(), String> {
    let session = env::var("AGENT_SESSION").unwrap_or_default();
    let file = std::path::absolute(file).map_err(|e| e.to_string())?;
    let not_utf8 = || format!("{} is not valid UTF-8", file.display());
    let path = file.to_str().ok_or_else(not_utf8)?;
    let html = String::from_utf8(read_html(&file)?).map_err(|_| not_utf8())?;
    let body = json!({"session": session, "path": path, "title": title, "html": html});
    let published: Published = post("/api/publish", &body)?;
    println!("{}", published.url);
    Ok(())
}

#[derive(Deserialize)]
struct Asked {
    url: String,
    questions: Vec<Open>,
}

pub fn ask(input: &str) -> Result<(), String> {
    show(&post_ask(&ask::parse(input)?, &[])?);
    Ok(())
}

pub fn remove(ids: &[String]) -> Result<(), String> {
    show(&post_ask(&[], ids)?);
    Ok(())
}

pub fn open() -> Result<(), String> {
    show(&post_ask(&[], &[])?);
    Ok(())
}

fn show(asked: &Asked) {
    println!("{}", asked.url);
    for question in &asked.questions {
        println!("{}", question.line());
    }
}

fn post_ask(questions: &[Question], remove: &[String]) -> Result<Asked, String> {
    let session = env::var("AGENT_SESSION").unwrap_or_default();
    let body = json!({"session": session, "questions": questions, "remove": remove});
    post("/api/ask", &body)
}

fn post<T: DeserializeOwned>(path: &str, body: &Value) -> Result<T, String> {
    let (status, answer) = request("POST", path, body.to_string().as_bytes())?;
    if status != 200 {
        return Err(api_error(status, &answer));
    }
    serde_json::from_slice(&answer)
        .map_err(|_| "the dashboard server sent a malformed answer".to_string())
}

pub fn list() -> Result<(), String> {
    let (status, body) = request("GET", "/api/reviews", b"")?;
    if status != 200 {
        return Err(api_error(status, &body));
    }
    io::stdout()
        .write_all(&body)
        .map_err(|e| format!("writing stdout: {e}"))
}

fn fetch_outbox(after: Option<u64>) -> Result<OutboxPage, String> {
    let path = match after {
        Some(after) => format!("/api/outbox?after={after}"),
        None => "/api/outbox".to_string(),
    };
    let (status, body) = request("GET", &path, b"")?;
    if status != 200 {
        return Err(api_error(status, &body));
    }
    serde_json::from_slice(&body)
        .map_err(|_| "the dashboard server sent a malformed answer".to_string())
}

fn deliver(
    event: &OutboxEvent,
    publish: &mut impl FnMut(&str, &Value) -> Result<(), String>,
) -> Result<(), String> {
    if FOLLOWED_EVENTS.contains(&event.kind.as_str()) {
        publish(&event.kind, &event.payload)
    } else {
        eprintln!(
            "dashboard: skipping event {} of unknown type {}",
            event.seq, event.kind
        );
        Ok(())
    }
}

pub fn follow_step(
    cursor: Option<u64>,
    fetch: impl FnOnce(Option<u64>) -> Result<OutboxPage, String>,
    mut publish: impl FnMut(&str, &Value) -> Result<(), String>,
) -> Result<u64, String> {
    let outbox = fetch(cursor)?;
    let Some(cursor) = cursor else {
        return Ok(outbox.last);
    };
    if outbox.events.is_empty() && outbox.last < cursor {
        return Ok(0);
    }
    let delivered = outbox.events.iter().try_fold(cursor, |reached, event| {
        deliver(event, &mut publish)
            .map(|()| event.seq)
            .map_err(|e| (reached, e))
    });
    match delivered {
        Ok(reached) => Ok(reached),
        Err((reached, e)) if reached == cursor => Err(e),
        Err((reached, e)) => {
            eprintln!("dashboard: warning: {e}");
            Ok(reached)
        }
    }
}

fn event_pub(kind: &str, payload: &Value) -> Result<(), String> {
    let mut child = Command::new("event-pub")
        .arg(kind)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => "event-pub not found".to_string(),
            _ => format!("event-pub: {e}"),
        })?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(payload.to_string().as_bytes());
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("event-pub: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    Err(
        match stderr.lines().rev().map(str::trim).find(|l| !l.is_empty()) {
            Some(line) => line.to_string(),
            None => format!("event-pub failed: {}", out.status),
        },
    )
}

fn cursor_file() -> Result<PathBuf, String> {
    Ok(state_dir()?.join("dashboard-follow").join("cursor"))
}

fn read_cursor(file: &Path) -> Result<Option<u64>, String> {
    match fs::read_to_string(file) {
        Ok(text) => text
            .trim()
            .parse()
            .map(Some)
            .map_err(|_| format!("{} does not hold a number", file.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", file.display())),
    }
}

fn write_cursor(file: &Path, cursor: u64) -> Result<(), String> {
    if let Some(dir) = file.parent() {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    write_atomic(file, cursor.to_string().as_bytes())
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Follower {
    cursor: Option<u64>,
    failing: bool,
}

#[derive(Debug, PartialEq)]
struct Transition {
    follower: Follower,
    report: Option<String>,
    store: Option<u64>,
}

fn transition(follower: Follower, step: Result<u64, String>) -> Transition {
    match step {
        Ok(next) => Transition {
            follower: Follower {
                cursor: Some(next),
                failing: false,
            },
            report: None,
            store: (follower.cursor != Some(next)).then_some(next),
        },
        Err(e) => Transition {
            follower: Follower {
                failing: true,
                ..follower
            },
            report: (!follower.failing).then_some(e),
            store: None,
        },
    }
}

fn follow_once(file: &Path, follower: Follower) -> Follower {
    let done = transition(
        follower,
        follow_step(follower.cursor, fetch_outbox, event_pub),
    );
    done.report.iter().for_each(|e| eprintln!("dashboard: {e}"));
    done.store
        .and_then(|cursor| write_cursor(file, cursor).err())
        .iter()
        .for_each(|e| eprintln!("dashboard: warning: {e}"));
    done.follower
}

pub fn follow() -> Result<(), String> {
    let file = cursor_file()?;
    let start = Follower {
        cursor: read_cursor(&file)?,
        failing: false,
    };
    iter::repeat(())
        .try_fold(start, |follower, ()| {
            let next = follow_once(&file, follower);
            thread::sleep(FOLLOW_EVERY);
            Ok::<_, String>(next)
        })
        .map(|_| ())
}

pub fn intake(event: &str) -> Result<(), String> {
    let fields: Map<String, Value> =
        serde_json::from_str(event).map_err(|_| "the event is not a JSON object")?;
    let url = fields
        .get("url")
        .and_then(Value::as_str)
        .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
        .map(str::to_string);
    let Some((requested, url)) = serde_json::from_value::<Requested>(Value::Object(fields))
        .ok()
        .filter(|r| valid_id(&r.review) && r.revision >= 1 && valid_token(&r.token))
        .zip(url)
    else {
        return Ok(());
    };
    if let Err(e) = open_on_request(&requested, &url) {
        eprintln!("dashboard: warning: {e}");
    }
    Ok(())
}

fn read_html(path: &Path) -> Result<Vec<u8>, String> {
    let fail = |e: io::Error| format!("cannot read {}: {e}", path.display());
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(fail)?;
    let meta = file.metadata().map_err(fail)?;
    if !meta.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    if meta.uid() != unsafe { libc::geteuid() } {
        return Err(format!("{} is not owned by you", path.display()));
    }
    let too_big = || format!("{} is larger than {MAX_HTML} bytes", path.display());
    if meta.len() > MAX_HTML {
        return Err(too_big());
    }
    let mut data = Vec::new();
    file.take(MAX_HTML + 1)
        .read_to_end(&mut data)
        .map_err(fail)?;
    if data.len() as u64 > MAX_HTML {
        return Err(too_big());
    }
    Ok(data)
}

fn open_on_request(requested: &Requested, url: &str) -> Result<(), String> {
    let out = Command::new("notify-send")
        .args(["-a", "dashboard", "-A", "open=Open", "--"])
        .arg(format!("Plan review: {}", oneline(&requested.title)))
        .arg(escape(&format!(
            "{} · r{}",
            oneline(&requested.session),
            requested.revision
        )))
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("notify-send: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(
            match stderr.lines().rev().map(str::trim).find(|l| !l.is_empty()) {
                Some(line) => format!("notify-send failed: {} ({line})", out.status),
                None => format!("notify-send failed: {}", out.status),
            },
        );
    }
    if String::from_utf8_lossy(&out.stdout).trim() != "open" {
        return Ok(());
    }
    let status = Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("xdg-open: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("xdg-open failed: {status}"))
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
#[path = "../tests/unit/client.rs"]
mod tests;
