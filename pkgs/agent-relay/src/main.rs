mod authorize;
mod cli;
mod protocol;
mod run;
mod send;
mod serve;
mod stage;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

use cli::{Cli, Command, SendArgs};
use protocol::exit_code;
use send::SendOutcome;

const SOCKET_ENV: &str = "AGENT_RELAY_SOCKET";

enum Failure {
    Error = 1,
    Invalid = 65,
    Unreachable = 69,
    Denied = 77,
}

fn fail(failure: Failure, message: &str) -> ExitCode {
    eprintln!("agent-relay: {message}");
    ExitCode::from(failure as u8)
}

fn exit(code: i32) -> ExitCode {
    ExitCode::from(u8::try_from(code).unwrap_or(Failure::Error as u8))
}

fn send_command(args: SendArgs) -> ExitCode {
    match std::env::var_os(SOCKET_ENV).map(PathBuf::from) {
        None => fail(Failure::Unreachable, &format!("{SOCKET_ENV} is not set")),
        Some(socket) => match send::send(&socket, &args.program, &args.args) {
            SendOutcome::Exited(code) => exit(code),
            SendOutcome::Denied(reason) => fail(Failure::Denied, &format!("denied: {reason}")),
            SendOutcome::Invalid(reason) => fail(Failure::Invalid, &reason),
            SendOutcome::Unreachable(reason) => fail(Failure::Unreachable, &reason),
            SendOutcome::Failed(reason) => fail(Failure::Error, &reason),
        },
    }
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Serve(args) => serve::serve(&args.socket, &args.session)
            .map_or_else(|error| fail(Failure::Error, &error), |()| ExitCode::SUCCESS),
        Command::Run(args) => run::run(&args.socket, &args.session, &args.command).map_or_else(
            |error| fail(Failure::Error, &error),
            |status| exit(exit_code(status)),
        ),
        Command::Send(args) => send_command(args),
    }
}
