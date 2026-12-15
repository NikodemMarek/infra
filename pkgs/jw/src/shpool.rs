use std::collections::HashMap;
use std::os::unix::process::CommandExt;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use crate::cmd::output_timeout;

const TIMEOUT: Duration = Duration::from_secs(10);

pub struct Shpool;

impl Shpool {
    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new("shpool");
        cmd.arg("--no-daemonize").args(args);
        cmd
    }

    fn run(&self, cmd: &mut Command) -> Result<Output, String> {
        output_timeout(cmd, None, TIMEOUT)
            .map_err(|e| format!("shpool: {e}"))?
            .ok_or_else(|| {
                format!(
                    "shpool not responding after {}s; restart shpool.service",
                    TIMEOUT.as_secs()
                )
            })
    }

    pub fn list(&self) -> Result<HashMap<String, String>, String> {
        let out = self.run(self.command(&["list"]).stderr(Stdio::inherit()))?;
        if !out.status.success() {
            return Err("shpool list failed (is shpool.socket running?)".to_string());
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        Ok(stdout
            .lines()
            .skip(1)
            .filter_map(|line| {
                let fields: Vec<&str> = line.split_whitespace().collect();
                Some((fields.first()?.to_string(), fields.last()?.to_string()))
            })
            .collect())
    }

    pub fn kill(&self, name: &str) -> Result<bool, String> {
        Ok(self
            .run(&mut self.command(&["kill", name]))?
            .status
            .success())
    }

    pub fn start(
        &self,
        name: &str,
        dir: &str,
        job: &str,
        ttl: Option<&str>,
    ) -> Result<bool, String> {
        let script = format!("/bin/sh {}", crate::agent::sh_quote(job));
        let mut args = vec!["attach", "-b"];
        if let Some(ttl) = ttl {
            args.extend(["--ttl", ttl]);
        }
        args.extend(["-d", dir, "-c", script.as_str(), name]);
        Ok(self.run(&mut self.command(&args))?.status.success())
    }

    pub fn attach(&self, name: &str) -> String {
        let err = self.command(&["attach", name]).exec();
        format!("shpool: {err}")
    }
}
