use std::process::{Command, Stdio};
use std::time::Duration;

use crate::cmd::output_timeout;

const FETCH_TIMEOUT: Duration = Duration::from_secs(120);
const FOREGROUND_GIT_MAINTENANCE: [(&str, &str); 3] = [
    ("GIT_CONFIG_COUNT", "1"),
    ("GIT_CONFIG_KEY_0", "maintenance.autoDetach"),
    ("GIT_CONFIG_VALUE_0", "false"),
];

pub fn is_commit_id(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Clone)]
pub struct Contained {
    launcher: String,
    mounts: Vec<String>,
}

impl Contained {
    pub fn new(launcher: &str, mounts: &[(&str, &str)]) -> Contained {
        Contained {
            launcher: launcher.to_string(),
            mounts: mounts
                .iter()
                .flat_map(|(access, dir)| [access.to_string(), dir.to_string()])
                .collect(),
        }
    }

    pub fn command(&self, program: &str) -> Command {
        let mut cmd = Command::new(&self.launcher);
        cmd.arg("--offline")
            .args(&self.mounts)
            .args(["--", program]);
        cmd
    }
}

pub struct Jj {
    dir: Option<String>,
    contained: Option<Contained>,
}

impl Jj {
    pub fn here() -> Jj {
        Jj {
            dir: None,
            contained: None,
        }
    }

    pub fn in_dir(dir: &str) -> Jj {
        Jj {
            dir: Some(dir.to_string()),
            contained: None,
        }
    }

    pub fn contained(dir: &str, contained: Contained) -> Jj {
        Jj {
            dir: Some(dir.to_string()),
            contained: Some(contained),
        }
    }

    fn command(&self) -> Command {
        match (&self.dir, &self.contained) {
            (Some(dir), Some(contained)) => {
                let mut cmd = contained.command("jj");
                cmd.args(["-R", dir]);
                cmd
            }
            (Some(dir), None) => {
                let mut cmd = Command::new("jj");
                cmd.current_dir(dir);
                cmd
            }
            (None, _) => Command::new("jj"),
        }
    }

    pub fn query(&self, args: &[&str]) -> Result<String, String> {
        self.query_stderr(args).map(|(stdout, _)| stdout)
    }

    pub fn query_stderr(&self, args: &[&str]) -> Result<(String, String), String> {
        let out = self
            .command()
            .args(["--no-pager", "--color=never"])
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("jj: {e}"))?;
        if !out.status.success() {
            let place = self.dir.as_deref().unwrap_or(".");
            return Err(format!(
                "`jj {}` in {place}: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok((
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        ))
    }

    fn run(&self, args: &[&str]) -> Result<String, String> {
        let out = self
            .command()
            .arg("--no-pager")
            .args(args)
            .stdin(Stdio::inherit())
            .stderr(Stdio::inherit())
            .output()
            .map_err(|e| format!("jj: {e}"))?;
        if !out.status.success() {
            return Err(String::new());
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    pub fn workspace_root(&self) -> Result<String, String> {
        let out = self
            .command()
            .args(["--ignore-working-copy", "workspace", "root"])
            .output()
            .map_err(|e| format!("jj: {e}"))?;
        if !out.status.success() {
            return Err("not in a jj repo".to_string());
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    pub fn fetch(&self) -> Result<(), String> {
        let mut cmd = self.command();
        cmd.args([
            "--no-pager",
            "--ignore-working-copy",
            "git",
            "fetch",
            "--all-remotes",
        ])
        .envs(FOREGROUND_GIT_MAINTENANCE);
        match output_timeout(&mut cmd, None, FETCH_TIMEOUT) {
            Ok(Some(out)) if out.status.success() => Ok(()),
            Ok(Some(_)) => Err(String::new()),
            Ok(None) => Err("timed out".to_string()),
            Err(e) => Err(format!("jj: {e}")),
        }
    }

    pub fn remotes(&self) -> Result<String, String> {
        self.query(&["--ignore-working-copy", "git", "remote", "list"])
    }

    pub fn has_remotes(&self) -> Result<bool, String> {
        Ok(!self.remotes()?.trim().is_empty())
    }

    pub fn git_init(&self) -> Result<(), String> {
        self.run(&["git", "init"]).map(|_| ())
    }

    pub fn ensure_main(&self) -> Result<(), String> {
        let existing = self.query(&["--ignore-working-copy", "bookmark", "list", "main"])?;
        if existing.trim().is_empty() {
            self.run(&["bookmark", "create", "main", "-r", "@"])?;
        }
        self.run(&[
            "config",
            "set",
            "--repo",
            r#"revset-aliases."trunk()""#,
            "main",
        ])
        .map(|_| ())
    }

    pub fn git_root(&self) -> Result<String, String> {
        let out = self.query(&["--ignore-working-copy", "git", "root"])?;
        Ok(out.trim().to_string())
    }

    pub fn trunk_alias(&self) -> Option<String> {
        self.query(&[
            "--ignore-working-copy",
            "config",
            "get",
            r#"revset-aliases."trunk()""#,
        ])
        .ok()
        .map(|alias| alias.trim().to_string())
        .filter(|alias| !alias.is_empty())
    }

    pub fn origin_url(&self) -> Option<String> {
        let remotes = self.remotes().ok()?;
        remotes
            .lines()
            .find_map(|l| l.strip_prefix("origin "))
            .map(|url| url.trim().to_string())
    }

    pub fn commits(&self, revision: &str, snapshot: bool) -> Result<Vec<String>, String> {
        let mut args = vec![];
        if !snapshot {
            args.push("--ignore-working-copy");
        }
        args.extend([
            "log",
            "--no-graph",
            "-r",
            revision,
            "-T",
            r#"if(root, "root", commit_id) ++ "\n""#,
        ]);
        let out = self.run(&args)?;
        Ok(out.split_whitespace().map(str::to_string).collect())
    }

    pub fn is_commit(&self, revision: &str) -> bool {
        self.query(&[
            "--ignore-working-copy",
            "log",
            "--no-graph",
            "-r",
            revision,
            "-T",
            r#"commit_id ++ "\n""#,
        ])
        .is_ok_and(|out| out.lines().count() == 1)
    }

    pub fn untouched(&self) -> Result<bool, String> {
        let out = self.query(&[
            "log",
            "--no-graph",
            "-r",
            r#"@ & empty() & description(exact:"") & ~merges()"#,
            "-T",
            "commit_id",
        ])?;
        Ok(!out.trim().is_empty())
    }

    pub fn status(&self) -> Result<(), String> {
        self.query(&["status"]).map(|_| ())
    }

    pub fn snapshot_refused(&self) -> Result<bool, String> {
        Ok(self
            .query_stderr(&["status"])?
            .1
            .contains("Refused to snapshot"))
    }

    pub fn file_list(&self) -> Result<Vec<String>, String> {
        let out = self.run(&["--ignore-working-copy", "file", "list"])?;
        Ok(out.lines().map(str::to_string).collect())
    }

    pub fn commit_id(&self) -> Result<String, String> {
        self.query(&[
            "--ignore-working-copy",
            "log",
            "--no-graph",
            "-r",
            "@",
            "-T",
            "commit_id",
        ])
    }

    pub fn unpushed(&self, outside_stack: bool) -> Result<Vec<String>, String> {
        let all = r#"(trunk()..visible_heads() ~ ::remote_bookmarks()) ~ (empty() & description(exact:""))"#;
        let revset = if outside_stack {
            format!("({all}) ~ (trunk()..@)")
        } else {
            all.to_string()
        };
        let out = self.query(&[
            "--ignore-working-copy",
            "log",
            "--no-graph",
            "-r",
            &revset,
            "-T",
            r#"change_id.shortest() ++ " " ++ description.first_line() ++ "\n""#,
        ])?;
        Ok(out.lines().map(str::to_string).collect())
    }

    pub fn loads(&self) -> bool {
        self.command()
            .args([
                "--no-pager",
                "--ignore-working-copy",
                "log",
                "--no-graph",
                "-T",
                "",
                "-r",
                "@",
            ])
            .output()
            .is_ok_and(|out| out.status.success())
    }

    pub fn stack_merged(&self) -> Option<bool> {
        let mut cmd = self.command();
        cmd.args(["stack", "status"]);
        let out = output_timeout(&mut cmd, None, Duration::from_secs(300)).ok()??;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let last = stdout.lines().map(str::trim).rfind(|l| !l.is_empty());
        match out.status.code() {
            Some(1) => Some(false),
            Some(0) if last == Some("merged") => Some(true),
            _ => None,
        }
    }

    pub fn stack_rows(&self) -> Option<String> {
        let out = self
            .command()
            .args([
                "--no-pager",
                "--ignore-working-copy",
                "--color=never",
                "log",
                "--no-graph",
                "-r",
                "(trunk()..(@::) ~ ((working_copies() ~ @) & empty())) | @",
                "-T",
                r#"if(current_working_copy, change_id.shortest(), "-") ++ if(self.contained_in("trunk()..@"), "\ty", "\tn") ++ "\n""#,
            ])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }
}
