use std::process::{Command, Stdio};
use std::time::Duration;

use serde::de::DeserializeOwned;

use crate::cmd::output_timeout;

pub struct Forge {
    dir: Option<String>,
    timeout: Option<Duration>,
}

impl Forge {
    pub fn here() -> Forge {
        Forge {
            dir: None,
            timeout: None,
        }
    }

    pub fn in_dir(dir: &str) -> Forge {
        Forge {
            dir: Some(dir.to_string()),
            timeout: None,
        }
    }

    pub fn timeout(mut self, limit: Duration) -> Forge {
        self.timeout = Some(limit);
        self
    }

    pub fn output(&self, args: &[&str]) -> Result<Vec<u8>, String> {
        let mut cmd = Command::new("forge");
        cmd.args(args).stderr(Stdio::piped());
        if let Some(dir) = &self.dir {
            cmd.current_dir(dir);
        }
        let out = match self.timeout {
            Some(limit) => output_timeout(&mut cmd, None, limit)
                .map_err(|e| format!("forge: {e}"))?
                .ok_or("forge: timed out")?,
            None => cmd
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("forge: {e}"))?,
        };
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let stderr = stderr.trim();
            return Err(if stderr.is_empty() {
                "forge: failed".to_string()
            } else {
                stderr.to_string()
            });
        }
        Ok(out.stdout)
    }

    pub fn json<T: DeserializeOwned>(&self, args: &[&str]) -> Result<T, String> {
        serde_json::from_slice(&self.output(args)?)
            .map_err(|e| format!("forge: invalid output: {e}"))
    }
}
