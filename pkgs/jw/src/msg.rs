use std::env;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use crate::beneath::connect_beneath;
use crate::procs::{live_claudes, Claude};
use crate::record::Records;
use crate::worker::{self, Delivery};
use crate::workspace::basename;
use crate::MsgArgs;

const MSG_WAIT: Duration = Duration::from_secs(10);
pub(crate) const MSG_MAX: usize = 32000;

fn sender() -> String {
    if let Some(name) = env::var("AGENT_SESSION")
        .ok()
        .filter(|name| !name.is_empty())
    {
        return name;
    }
    if env::var_os("CLAUDECODE").is_none() {
        "user".to_string()
    } else {
        "unknown".to_string()
    }
}

fn message_sessions(
    claudes: Vec<Claude>,
    name: &str,
) -> Vec<(u32, String, String, Option<PathBuf>)> {
    let (mut matching, others): (Vec<Claude>, Vec<Claude>) = claudes
        .into_iter()
        .filter(|c| c.messaging_socket.is_some())
        .partition(|c| c.agent.as_deref() == Some(name));
    if matching.is_empty() {
        matching = others
            .into_iter()
            .filter(|c| c.name.as_deref() == Some(name) || basename(&c.cwd) == name)
            .collect();
    }
    matching
        .into_iter()
        .filter_map(|c| {
            let socket = c.messaging_socket?;
            let label = c
                .name
                .filter(|n| !n.is_empty())
                .or(c.agent)
                .unwrap_or_else(|| "?".to_string());
            Some((c.pid, label, socket, c.socket_root))
        })
        .collect()
}

pub(crate) fn message_content(text: &str, origin: &str) -> String {
    let text = text
        .replace("\r\n", "\n")
        .replace(['\r', '\u{2028}', '\u{2029}', '\u{85}'], "\n");
    let text: String = text
        .trim_end_matches('\n')
        .chars()
        .filter(|&c| c == '\t' || c == '\n' || !c.is_control())
        .collect();
    let origin: String = origin
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c))
        .take(64)
        .collect();
    let origin = if origin.is_empty() {
        "unknown"
    } else {
        origin.as_str()
    };
    let quoted: Vec<String> = text.split('\n').map(|l| format!("> {l}")).collect();
    let content = format!("Message from {origin}:\n\n{}", quoted.join("\n"));
    if content.chars().count() <= MSG_MAX {
        content
    } else {
        let head: String = content.chars().take(MSG_MAX).collect();
        format!("{head}\n[truncated]")
    }
}

fn connect(socket: &str, root: Option<&Path>) -> io::Result<UnixStream> {
    match root {
        Some(root) => {
            let rel = Path::new(socket)
                .strip_prefix(root)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
            connect_beneath(root, rel)
        }
        None => UnixStream::connect(socket),
    }
}

fn send(socket: &str, root: Option<&Path>, line: &str) -> io::Result<()> {
    let mut stream = connect(socket, root)?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(line.as_bytes())
}

fn deliver(name: &str, text: &str, origin: &str, wait: Duration) -> Result<String, String> {
    let message = serde_json::json!({
        "type": "user",
        "message": {"role": "user", "content": message_content(text, origin)},
    });
    let line = format!("{message}\n");
    let deadline = Instant::now() + wait;
    loop {
        let matches = message_sessions(live_claudes(), name);
        if matches.len() > 1 {
            let several: Vec<String> = matches
                .iter()
                .map(|(pid, label, _, _)| format!("{label} (pid {pid})"))
                .collect();
            return Err(format!(
                "several sessions match {name}: {}",
                several.join(", ")
            ));
        }
        let mut error = format!("no running session {name}");
        if let Some((_, label, socket, root)) = matches.first() {
            match send(socket, root.as_deref(), &line) {
                Ok(()) => return Ok(label.clone()),
                Err(e) => error = format!("cannot reach session {name}: {e}"),
            }
        }
        if Instant::now() >= deadline {
            return Err(error);
        }
        thread::sleep(Duration::from_millis(500));
    }
}

pub fn cmd_msg(a: MsgArgs) -> Result<(), String> {
    let words = match a.text.first().map(String::as_str) {
        Some("--") => &a.text[1..],
        _ => &a.text[..],
    };
    let text = if words.is_empty() {
        let mut stdin = String::new();
        std::io::stdin()
            .read_to_string(&mut stdin)
            .map_err(|e| e.to_string())?;
        stdin
    } else {
        words.join(" ")
    };
    if text.trim().is_empty() {
        return Err("empty message".to_string());
    }
    let origin = a.sender.unwrap_or_else(sender);
    if let Some(record) = Records::open()?.read(&a.name)?.filter(|r| r.headless) {
        if record.reaped.is_some() {
            return Err(format!("session {} is reaped", a.name));
        }
        if record.taken.is_some() {
            return Err(format!("session {} is taken", a.name));
        }
        match worker::deliver(&a.name, &message_content(&text, &origin))? {
            Delivery::Queued => eprintln!("jw: queued for {}", a.name),
            Delivery::Started => eprintln!("jw: started a turn of {}", a.name),
        }
        return Ok(());
    }
    let session = deliver(&a.name, &text, &origin, MSG_WAIT)?;
    eprintln!("jw: sent to {session}");
    Ok(())
}

#[cfg(test)]
#[path = "../tests/unit/msg.rs"]
mod unit_tests;
