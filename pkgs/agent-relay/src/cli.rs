use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

#[derive(Parser)]
#[command(name = "agent-relay")]
#[command(
    about = "agent-relay: lets a sandboxed agent session reach jw records, events and plan-review; the session identity comes from the socket a request arrives on"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    #[command(about = "listen on a socket and run the allowed requests as the session")]
    Serve(ServeArgs),
    #[command(
        about = "serve on a socket while running a command, then stop and remove the socket"
    )]
    Run(RunArgs),
    #[command(about = "send a request to the relay socket in AGENT_RELAY_SOCKET")]
    Send(SendArgs),
}

#[derive(Args)]
pub struct ServeArgs {
    #[arg(long, help = "session the socket speaks for")]
    pub session: String,
    #[arg(long, help = "socket path to listen on")]
    pub socket: PathBuf,
}

#[derive(Args)]
pub struct RunArgs {
    #[arg(long, help = "session the socket speaks for")]
    pub session: String,
    #[arg(long, help = "socket path to listen on")]
    pub socket: PathBuf,
    #[arg(last = true, required = true, help = "command to run while serving")]
    pub command: Vec<String>,
}

#[derive(Args)]
pub struct SendArgs {
    #[arg(help = "program to run on the host (jw, plan-review, event-pub)")]
    pub program: String,
    #[arg(
        trailing_var_arg = true,
        allow_hyphen_values = true,
        help = "arguments for the program"
    )]
    pub args: Vec<String>,
}
