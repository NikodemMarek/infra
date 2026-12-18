use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::authorize::{authorize, is_value, Forward, ListFilter, Peer, Program, STDIN_MARKER};
use crate::protocol::{exit_code, read_message, write_message, Outcome, Reply, Request};
use crate::stage::stage;

const CONNECTION_TIMEOUT: Duration = Duration::from_secs(10);
const PROGRAM_TIMEOUT: Duration = Duration::from_secs(120);
const ACCEPT_BACKOFF: Duration = Duration::from_millis(200);
const POLL_INTERVAL: Duration = Duration::from_millis(20);

enum Finished {
    Exited(Output),
    TimedOut,
}

impl Finished {
    fn exited(self) -> Option<Output> {
        match self {
            Finished::Exited(output) => Some(output),
            Finished::TimedOut => None,
        }
    }
}

pub fn serve(socket: &Path, session: &str) -> Result<(), String> {
    bind(socket).map(|listener| accept(&listener, session))
}

pub fn bind(socket: &Path) -> Result<UnixListener, String> {
    fs::remove_file(socket)
        .or_else(|e| match e.kind() {
            io::ErrorKind::NotFound => Ok(()),
            _ => Err(e),
        })
        .map_err(|e| format!("cannot remove {}: {e}", socket.display()))?;
    UnixListener::bind(socket).map_err(|e| format!("cannot listen on {}: {e}", socket.display()))
}

pub fn accept(listener: &UnixListener, session: &str) {
    listener.incoming().for_each(|stream| match stream {
        Ok(stream) => handle(&stream, session),
        Err(error) => {
            eprintln!("agent-relay: accept failed: {error}");
            thread::sleep(ACCEPT_BACKOFF);
        }
    });
}

fn handle(stream: &UnixStream, session: &str) {
    let reply = set_timeouts(stream)
        .map_err(|e| format!("cannot set timeouts: {e}"))
        .and_then(|()| read_message::<Request>(stream))
        .map_or_else(
            |error| Reply::denied(format!("malformed request: {error}")),
            |request| respond(session, request),
        );
    let _ = write_message(stream, &reply)
        .or_else(|_| write_message(stream, &Reply::failed("reply exceeds 8 MiB")));
}

fn set_timeouts(stream: &UnixStream) -> io::Result<()> {
    stream
        .set_read_timeout(Some(CONNECTION_TIMEOUT))
        .and_then(|()| stream.set_write_timeout(Some(CONNECTION_TIMEOUT)))
}

fn respond(session: &str, request: Request) -> Reply {
    match authorize(
        session,
        &request.program,
        &request.argv,
        &request.stdin,
        &|name| peer(session, name),
    ) {
        Ok(forward) => execute(session, forward),
        Err(denied) => Reply::denied(denied.reason()),
    }
}

fn peer(session: &str, name: &str) -> Option<Peer> {
    let output = Some(name)
        .filter(|name| is_value(name))
        .and_then(|name| {
            let argv = ["session", "get", "-s", name].map(str::to_string);
            spawn(session, Program::Jw, &argv, "").ok()
        })
        .and_then(Finished::exited)
        .filter(|output| output.status.success())?;
    let record: Value = serde_json::from_slice(&output.stdout).ok()?;
    Some(Peer {
        reports_to: record["reports_to"].as_str().map(str::to_string),
        mate: record["kind"] == "mate",
        agent: record["agent"].as_str().map(str::to_string),
    })
}

fn execute(session: &str, forward: Forward) -> Reply {
    let finished = if forward.stdin_file {
        staged_argv(session, &forward).and_then(|argv| spawn(session, forward.program, &argv, ""))
    } else {
        spawn(session, forward.program, &forward.argv, &forward.stdin)
    };
    let name = forward.program.name();
    match finished {
        Ok(Finished::Exited(output)) => reply(&output, forward.keep_line.as_ref()),
        Ok(Finished::TimedOut) => Reply::timed_out(format!(
            "{name} timed out after {} s",
            PROGRAM_TIMEOUT.as_secs()
        )),
        Err(error) => Reply::failed(format!("cannot run {name}: {error}")),
    }
}

fn staged_argv(session: &str, forward: &Forward) -> io::Result<Vec<String>> {
    match forward.argv.as_slice() {
        [verb, marker, title] if marker == STDIN_MARKER => {
            let path = stage(session, title, &forward.stdin)?;
            Ok(vec![
                verb.clone(),
                path.to_string_lossy().into_owned(),
                title.clone(),
            ])
        }
        _ => Err(io::ErrorKind::InvalidInput.into()),
    }
}

fn spawn(session: &str, program: Program, argv: &[String], stdin: &str) -> io::Result<Finished> {
    let mut child = Command::new(program.name())
        .args(argv)
        .env("AGENT_SESSION", session)
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let input = child.stdin.take();
    let text = stdin.to_string();
    thread::spawn(move || {
        input.into_iter().for_each(|mut input| {
            let _ = input.write_all(text.as_bytes());
        });
    });
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    match wait_within(&mut child, PROGRAM_TIMEOUT)? {
        Some(status) => Ok(Finished::Exited(Output {
            status,
            stdout: stdout.join().unwrap_or_default(),
            stderr: stderr.join().unwrap_or_default(),
        })),
        None => {
            let _ = child.kill();
            let _ = child.wait();
            Ok(Finished::TimedOut)
        }
    }
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.into_iter().for_each(|mut pipe| {
            let _ = pipe.read_to_end(&mut bytes);
        });
        bytes
    })
}

fn wait_within(child: &mut Child, limit: Duration) -> io::Result<Option<ExitStatus>> {
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait()? {
            Some(status) => return Ok(Some(status)),
            None if Instant::now() >= deadline => return Ok(None),
            None => thread::sleep(POLL_INTERVAL),
        }
    }
}

fn reply(output: &Output, keep: Option<&ListFilter>) -> Reply {
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    Reply {
        outcome: Outcome::Exited(exit_code(output.status)),
        stdout: match keep {
            Some(ListFilter::SelfOrReportsTo(session)) => keep_lines(&stdout, session),
            None => stdout,
        },
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

fn keep_lines(stdout: &str, session: &str) -> String {
    stdout
        .lines()
        .filter(|line| belongs_to(line, session))
        .map(|line| format!("{line}\n"))
        .collect()
}

fn belongs_to(line: &str, session: &str) -> bool {
    serde_json::from_str::<Value>(line)
        .is_ok_and(|record| record["name"] == session || record["reports_to"] == session)
}
