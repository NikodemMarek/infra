use std::io::{self, IsTerminal, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;

use crate::protocol::{encode, read_message, write_line, Outcome, Reply, Request, MAX_LINE};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendOutcome {
    Exited(i32),
    Denied(String),
    Invalid(String),
    Unreachable(String),
    Failed(String),
}

pub fn send(socket: &Path, program: &str, argv: &[String]) -> SendOutcome {
    let request = read_stdin().and_then(|stdin| {
        encode(&Request {
            program: program.to_string(),
            argv: argv.to_vec(),
            stdin,
        })
    });
    match request {
        Err(reason) => SendOutcome::Invalid(reason),
        Ok(line) => match UnixStream::connect(socket) {
            Err(error) => {
                SendOutcome::Unreachable(format!("cannot connect to {}: {error}", socket.display()))
            }
            Ok(stream) => exchange(&stream, &line),
        },
    }
}

fn exchange(stream: &UnixStream, line: &[u8]) -> SendOutcome {
    match write_line(stream, line).and_then(|()| read_message::<Reply>(stream)) {
        Ok(reply) => print_reply(reply),
        Err(error) => SendOutcome::Failed(error),
    }
}

fn read_stdin() -> Result<String, String> {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return Ok(String::new());
    }
    let mut bytes = Vec::new();
    stdin
        .lock()
        .take(MAX_LINE as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("reading stdin failed: {e}"))?;
    let bytes = Some(bytes)
        .filter(|bytes| bytes.len() <= MAX_LINE)
        .ok_or("stdin exceeds 8 MiB")?;
    String::from_utf8(bytes).map_err(|_| "stdin is not valid UTF-8".to_string())
}

fn print_reply(reply: Reply) -> SendOutcome {
    let mut stdout = io::stdout();
    let _ = stdout
        .write_all(reply.stdout.as_bytes())
        .and_then(|()| stdout.flush());
    let _ = io::stderr().write_all(reply.stderr.as_bytes());
    match reply.outcome {
        Outcome::Exited(code) => SendOutcome::Exited(code),
        Outcome::Denied(reason) => SendOutcome::Denied(reason),
    }
}
