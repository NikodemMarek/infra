use std::process::{Command, Output};

const UNIT_NOT_LOADED: i32 = 5;

pub struct Systemd;

impl Systemd {
    pub fn is_active(&self, unit: &str) -> Option<bool> {
        let out = Command::new("systemctl")
            .args(["--user", "is-active", unit])
            .output()
            .ok()?;
        match String::from_utf8_lossy(&out.stdout).trim() {
            "active" | "activating" | "deactivating" | "reloading" => Some(true),
            "inactive" | "failed" => Some(false),
            _ => None,
        }
    }

    pub fn run(
        &self,
        unit: &str,
        workdir: &str,
        properties: &[&str],
        argv: &[String],
    ) -> Result<(), String> {
        let mut cmd = Self::command(unit);
        cmd.args(["--working-directory", workdir]);
        for &property in properties {
            cmd.args(["--property", property]);
        }
        cmd.arg("--").args(argv);
        Self::exec(cmd)
    }

    pub fn run_later(&self, unit: &str, delay_secs: u64, argv: &[String]) -> Result<(), String> {
        let mut cmd = Self::command(unit);
        cmd.arg(format!("--on-active={delay_secs}"));
        cmd.arg("--").args(argv);
        Self::exec(cmd)
    }

    pub fn stop(&self, unit: &str) -> Result<(), String> {
        let out = Command::new("systemctl")
            .args(["--user", "stop", "--no-block", unit])
            .output()
            .map_err(|e| format!("cannot run systemctl: {e}"))?;
        if out.status.success() || out.status.code() == Some(UNIT_NOT_LOADED) {
            return Ok(());
        }
        Err(Self::failure("systemctl", &out))
    }

    fn command(unit: &str) -> Command {
        let mut cmd = Command::new("systemd-run");
        cmd.args(["--user", "--collect", "--quiet", "--unit", unit]);
        cmd
    }

    fn exec(mut cmd: Command) -> Result<(), String> {
        let out = cmd
            .output()
            .map_err(|e| format!("cannot run systemd-run: {e}"))?;
        if out.status.success() {
            return Ok(());
        }
        Err(Self::failure("systemd-run", &out))
    }

    fn failure(program: &str, out: &Output) -> String {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let last = stderr.lines().rev().map(str::trim).find(|l| !l.is_empty());
        match (last, out.status.code()) {
            (Some(line), _) => line.to_string(),
            (None, Some(code)) => format!("{program} exited with {code}"),
            (None, None) => format!("{program} killed by a signal"),
        }
    }
}
