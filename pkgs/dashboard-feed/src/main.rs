use std::env;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use dashboard_feed::feed::{run, Config};

#[derive(Parser)]
#[command(version)]
#[command(about = "Post snapshots of sessions, MRs, to-dos and usage to the plan-review dashboard")]
struct Cli {
    #[arg(help = "Forge host to read merge/pull requests from (repeatable)")]
    #[arg(long = "host", value_name = "HOST")]
    hosts: Vec<String>,
    #[arg(help = "plan-review server URL")]
    #[arg(long, default_value = "http://127.0.0.1:4388")]
    server: String,
}

fn var(name: &str) -> Option<OsString> {
    env::var_os(name).filter(|value| !value.is_empty())
}

fn usage_file() -> Result<PathBuf, String> {
    let state = match (var("XDG_STATE_HOME"), var("HOME")) {
        (Some(state), _) => PathBuf::from(state),
        (None, Some(home)) => PathBuf::from(home).join(".local/state"),
        (None, None) => return Err("neither XDG_STATE_HOME nor HOME is set".to_string()),
    };
    Ok(state.join("claude-usage.json"))
}

fn config(cli: Cli) -> Result<Config, String> {
    Ok(Config {
        hosts: cli.hosts,
        server: cli.server,
        nats_url: var("NATS_URL")
            .map(|url| url.to_string_lossy().into_owned())
            .unwrap_or_else(|| "nats://127.0.0.1:4222".to_string()),
        tm_file: var("TM_FILE")
            .map(PathBuf::from)
            .ok_or("TM_FILE is not set")?,
        usage_file: usage_file()?,
    })
}

#[tokio::main]
async fn main() -> ExitCode {
    match config(Cli::parse()) {
        Ok(config) => {
            run(config).await;
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("dashboard-feed: {e}");
            ExitCode::FAILURE
        }
    }
}
