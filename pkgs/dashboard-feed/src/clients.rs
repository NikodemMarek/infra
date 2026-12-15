use std::io::ErrorKind;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde::de::DeserializeOwned;
use tokio::process::Command;
use tokio::time::timeout;

use crate::snapshot::{ListedSession, Mr, Requested, TmItem, Todo, Usage};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);

async fn run(argv: &[&str]) -> Result<Vec<u8>, String> {
    let label = argv.join(" ");
    let mut command = Command::new(argv[0]);
    command
        .args(&argv[1..])
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let output = timeout(COMMAND_TIMEOUT, command.output())
        .await
        .map_err(|_| format!("{label}: timed out"))?
        .map_err(|e| format!("{label}: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("{label}: {}: {}", output.status, stderr.trim()));
    }
    Ok(output.stdout)
}

fn parse<T: DeserializeOwned>(label: &str, bytes: &[u8]) -> Result<T, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("{label}: invalid output: {e}"))
}

pub struct Jw;

impl Jw {
    pub async fn session_list(&self) -> Result<Vec<ListedSession>, String> {
        let out = run(&["jw", "session", "list"]).await?;
        String::from_utf8_lossy(&out)
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| parse("jw session list", line.as_bytes()))
            .collect()
    }
}

pub struct Tm;

impl Tm {
    pub async fn open_todos(&self) -> Result<Vec<Todo>, String> {
        let out = run(&["tm", "--json", "list", "--status", "open"]).await?;
        let items: Vec<TmItem> = parse("tm list", &out)?;
        Ok(items.into_iter().map(Todo::from).collect())
    }
}

pub struct Forge;

impl Forge {
    pub async fn mine(&self, host: &str) -> Result<Vec<Mr>, String> {
        let out = run(&["forge", "pr", "list", "--mine", "--host", host]).await?;
        parse("forge pr list", &out)
    }

    pub async fn requested(&self, host: &str) -> Result<Vec<Requested>, String> {
        let out = run(&["forge", "pr", "requested", "--host", host]).await?;
        parse("forge pr requested", &out)
    }
}

pub fn read_usage(path: &Path) -> Result<Option<Usage>, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    parse(&path.display().to_string(), &bytes).map(Some)
}
