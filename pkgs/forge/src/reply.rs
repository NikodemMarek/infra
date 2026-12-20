use std::process::ExitCode;

use serde::Serialize;

use crate::cmd::Result;
use crate::wait::{Outcome, Waited};

#[derive(Clone, Copy)]
enum Exit {
    Success = 0,
    Error = 1,
    Failed = 3,
    Cancelled = 4,
    TimedOut = 5,
    Closed = 6,
}

impl Exit {
    fn of(outcome: Outcome) -> Exit {
        match outcome {
            Outcome::Passed | Outcome::Merged => Exit::Success,
            Outcome::Failed => Exit::Failed,
            Outcome::Cancelled => Exit::Cancelled,
            Outcome::TimedOut => Exit::TimedOut,
            Outcome::Closed => Exit::Closed,
        }
    }

    fn code(self) -> ExitCode {
        ExitCode::from(self as u8)
    }
}

pub struct Reply {
    stdout: String,
    exit: Exit,
    note: Option<String>,
}

impl Reply {
    pub fn text(stdout: String) -> Reply {
        Reply {
            stdout,
            exit: Exit::Success,
            note: None,
        }
    }

    pub fn json<T: Serialize>(value: &T) -> Result<Reply> {
        serde_json::to_string(value)
            .map(Reply::text)
            .map_err(|e| e.to_string())
    }
}

impl TryFrom<&Waited> for Reply {
    type Error = String;

    fn try_from(waited: &Waited) -> Result<Reply> {
        let names = waited
            .snapshot
            .failed
            .iter()
            .map(|job| job.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let note = match (waited.outcome, names.is_empty()) {
            (Outcome::Failed, true) => Some("failed".to_string()),
            (Outcome::Failed, false) => Some(format!("failed: {names}")),
            _ => None,
        };
        Ok(Reply {
            stdout: serde_json::to_string(waited).map_err(|e| e.to_string())?,
            exit: Exit::of(waited.outcome),
            note,
        })
    }
}

pub fn report(result: Result<Reply>) -> ExitCode {
    match result {
        Ok(reply) => {
            println!("{}", reply.stdout);
            if let Some(note) = reply.note {
                eprintln!("forge: {note}");
            }
            reply.exit.code()
        }
        Err(e) => {
            eprintln!("forge: {e}");
            Exit::Error.code()
        }
    }
}
