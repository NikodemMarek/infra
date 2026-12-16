use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

pub const MAX_LINE: usize = 8 * 1024 * 1024;
pub const RELAY_FAILED: i32 = 125;
pub const RELAY_TIMED_OUT: i32 = 124;
const SIGNAL_EXIT_BASE: i32 = 128;
const TOO_LARGE: &str = "message exceeds 8 MiB";

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub program: String,
    pub argv: Vec<String>,
    pub stdin: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Exited(i32),
    Denied(String),
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Reply {
    pub outcome: Outcome,
    pub stdout: String,
    pub stderr: String,
}

impl Reply {
    pub fn denied(reason: impl Into<String>) -> Self {
        Reply {
            outcome: Outcome::Denied(reason.into()),
            stdout: String::new(),
            stderr: String::new(),
        }
    }

    pub fn failed(message: impl AsRef<str>) -> Self {
        Reply::exited(RELAY_FAILED, message)
    }

    pub fn timed_out(message: impl AsRef<str>) -> Self {
        Reply::exited(RELAY_TIMED_OUT, message)
    }

    fn exited(code: i32, message: impl AsRef<str>) -> Self {
        Reply {
            outcome: Outcome::Exited(code),
            stdout: String::new(),
            stderr: format!("agent-relay: {}\n", message.as_ref()),
        }
    }
}

pub fn exit_code(status: ExitStatus) -> i32 {
    status
        .code()
        .or_else(|| status.signal().map(|signal| SIGNAL_EXIT_BASE + signal))
        .unwrap_or(RELAY_FAILED)
}

pub fn read_message<T: DeserializeOwned>(stream: impl Read) -> Result<T, String> {
    let mut line = Vec::new();
    BufReader::new(stream.take(MAX_LINE as u64 + 1))
        .read_until(b'\n', &mut line)
        .map_err(|e| format!("reading failed: {e}"))?;
    if line.len() > MAX_LINE {
        return Err(TOO_LARGE.to_string());
    }
    serde_json::from_slice(&line).map_err(|e| e.to_string())
}

pub fn encode(message: &impl Serialize) -> Result<Vec<u8>, String> {
    let mut line = serde_json::to_vec(message).map_err(|e| e.to_string())?;
    line.push(b'\n');
    if line.len() > MAX_LINE {
        return Err(TOO_LARGE.to_string());
    }
    Ok(line)
}

pub fn write_line(mut stream: impl Write, line: &[u8]) -> Result<(), String> {
    stream
        .write_all(line)
        .and_then(|()| stream.flush())
        .map_err(|e| format!("writing failed: {e}"))
}

pub fn write_message(stream: impl Write, message: &impl Serialize) -> Result<(), String> {
    encode(message).and_then(|line| write_line(stream, &line))
}
