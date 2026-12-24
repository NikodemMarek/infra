#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use serde_json::Value;

#[allow(clippy::duplicate_mod)]
mod nats;
#[allow(unused_imports)]
pub use nats::{closed_url, NatsServer};
#[path = "../../src/kv.rs"]
pub mod kv;
use kv::{Bucket, Kv};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

pub fn fake_bin() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake")
}

pub struct Env {
    pub dir: PathBuf,
    pub home: PathBuf,
    pub root: PathBuf,
    pub sessions: PathBuf,
    pub state: PathBuf,
    pub runtime: PathBuf,
    pub logs: PathBuf,
    bin: PathBuf,
    jj_config: PathBuf,
    pub nats: NatsServer,
    kv: Kv,
}

pub struct Out {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Env {
    pub fn new() -> Env {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let base = fs::canonicalize(std::env::temp_dir()).unwrap();
        let dir = base.join(format!("jw-test-{}-{}", std::process::id(), n));
        let _ = fs::remove_dir_all(&dir);
        let nats = NatsServer::start();
        let kv = Kv::connect(&nats.url()).expect("connect to the test nats-server");
        let e = Env {
            nats,
            kv,
            home: dir.join("home"),
            root: dir.join("home/projects"),
            sessions: dir.join("sessions"),
            state: dir.join("state"),
            runtime: dir.join("runtime"),
            logs: dir.join("logs"),
            bin: fake_bin(),
            jj_config: dir.join("jj-config.toml"),
            dir,
        };
        for d in [&e.root, &e.sessions, &e.state, &e.runtime, &e.logs] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(
            e.home.join(".gitconfig"),
            "[maintenance]\n\tautoDetach = false\n",
        )
        .unwrap();
        fs::create_dir_all(e.dir.join("config")).unwrap();
        fs::create_dir_all(e.dir.join("claude")).unwrap();
        fs::write(
            &e.jj_config,
            format!(
                "[user]\nname = \"Test\"\nemail = \"test@example.com\"\n\n\
                 [revset-aliases]\n\"trunk()\" = \"coalesce(present(main@origin), present(main))\"\n\n\
                 [aliases]\nstack = [\"util\", \"exec\", \"--\", \"sh\", \"{}\"]\n",
                e.bin.join("jj-stack").display()
            ),
        )
        .unwrap();
        e
    }

    pub fn command(&self, program: impl AsRef<std::ffi::OsStr>, cwd: &Path) -> Command {
        let path = format!(
            "{}:{}",
            self.bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let mut c = Command::new(program);
        c.current_dir(cwd)
            .env_clear()
            .env("PATH", path)
            .env("HOME", &self.home)
            .env("JW_SESSIONS_ROOT", &self.sessions)
            .env_remove("JW_STATE_DIR")
            .env("XDG_STATE_HOME", &self.state)
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .env("XDG_CONFIG_HOME", self.dir.join("config"))
            .env("CLAUDE_CONFIG_DIR", self.dir.join("claude"))
            .env("JJ_CONFIG", &self.jj_config)
            .env("FAKE_LOG_DIR", &self.logs)
            .env("NATS_URL", self.nats.url())
            .env("SHPOOL_STATE", self.dir.join("shpool-state"));
        c
    }

    pub fn jw(&self, cwd: &Path, args: &[&str]) -> Out {
        self.jw_env(cwd, &[], args)
    }

    pub fn jw_env(&self, cwd: &Path, envs: &[(&str, &str)], args: &[&str]) -> Out {
        let mut c = self.command(env!("CARGO_BIN_EXE_jw"), cwd);
        c.args(args).envs(envs.iter().copied());
        let o = c.output().unwrap();
        Out {
            code: o.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        }
    }

    pub fn jw_stdin(&self, cwd: &Path, stdin: &str, args: &[&str]) -> Out {
        self.jw_stdin_env(cwd, &[], stdin, args)
    }

    pub fn jw_stdin_env(
        &self,
        cwd: &Path,
        envs: &[(&str, &str)],
        stdin: &str,
        args: &[&str],
    ) -> Out {
        use std::io::Write;
        use std::process::Stdio;
        let mut c = self.command(env!("CARGO_BIN_EXE_jw"), cwd);
        let mut child = c
            .args(args)
            .envs(envs.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
        let o = child.wait_with_output().unwrap();
        Out {
            code: o.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        }
    }

    pub fn jj(&self, cwd: &Path, args: &[&str]) -> String {
        let o = self
            .command("jj", cwd)
            .arg("--no-pager")
            .args(args)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "jj {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    pub fn forge_url(&self) -> String {
        self.root.join("repo/.git").to_str().unwrap().to_string()
    }

    pub fn repo(&self) -> PathBuf {
        let home = self.root.join("repo");
        self.jj(&self.root, &["git", "init", "--colocate", "repo"]);
        let registry = self.state.join("jw");
        fs::create_dir_all(&registry).unwrap();
        fs::write(
            registry.join("repos.json"),
            serde_json::json!({ "repo": self.forge_url() }).to_string(),
        )
        .unwrap();
        fs::write(home.join("file"), "content\n").unwrap();
        self.jj(&home, &["commit", "-m", "init"]);
        self.jj(&home, &["bookmark", "create", "main", "-r", "@-"]);
        self.jj(
            &home,
            &[
                "config",
                "set",
                "--repo",
                "revset-aliases.\"trunk()\"",
                "main",
            ],
        );
        home
    }

    pub fn workspace(&self, name: &str) -> PathBuf {
        let d = self.root.join("repo.agents").join(name);
        fs::create_dir_all(d.parent().unwrap()).unwrap();
        self.jj(
            &self.root.join("repo"),
            &[
                "workspace",
                "add",
                "--name",
                name,
                "-r",
                "main",
                d.to_str().unwrap(),
            ],
        );
        d
    }

    pub fn session(&self, name: &str) -> PathBuf {
        let d = self.sessions.join(name);
        self.jj(
            &self.dir,
            &[
                "git",
                "clone",
                "--no-colocate",
                &self.forge_url(),
                d.to_str().unwrap(),
            ],
        );
        d
    }

    pub fn record(&self, name: &str) -> Value {
        let entry = self
            .kv
            .get(Bucket::Sessions, name)
            .unwrap()
            .unwrap_or_else(|| panic!("no session record {name}"));
        let text = String::from_utf8_lossy(&entry.value).into_owned();
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("bad record json ({e}): {text}"))
    }

    pub fn has_record(&self, name: &str) -> bool {
        self.kv.get(Bucket::Sessions, name).unwrap().is_some()
    }

    pub fn write_record(&self, name: &str, json: &str) {
        self.kv
            .put(Bucket::Sessions, name, json.as_bytes())
            .unwrap();
    }

    pub fn remove_record(&self, name: &str) {
        self.kv.purge(Bucket::Sessions, name).unwrap();
    }

    pub fn record_names(&self) -> Vec<String> {
        self.kv.keys(Bucket::Sessions).unwrap()
    }

    pub fn results(&self, name: &str) -> Vec<Value> {
        let prefix = format!("{name}.");
        let mut found: Vec<(u64, Value)> = self
            .kv
            .keys(Bucket::Results)
            .unwrap()
            .into_iter()
            .filter_map(|k| {
                let seq: u64 = k.strip_prefix(&prefix)?.parse().ok()?;
                let e = self.kv.get(Bucket::Results, &k).unwrap()?;
                Some((seq, serde_json::from_slice(&e.value).unwrap()))
            })
            .collect();
        found.sort_by_key(|f| f.0);
        found.into_iter().map(|f| f.1).collect()
    }

    pub fn put_result(&self, name: &str, seq: u64, json: &str) {
        self.kv
            .put(Bucket::Results, &format!("{name}.{seq}"), json.as_bytes())
            .unwrap();
    }

    pub fn has_result(&self, name: &str, seq: u64) -> bool {
        self.kv
            .get(Bucket::Results, &format!("{name}.{seq}"))
            .unwrap()
            .is_some()
    }

    pub fn result(&self, name: &str, seq: u64) -> Value {
        let entry = self
            .kv
            .get(Bucket::Results, &format!("{name}.{seq}"))
            .unwrap()
            .unwrap_or_else(|| panic!("no result {name}.{seq}"));
        serde_json::from_slice(&entry.value).unwrap()
    }

    pub fn nats_url(&self) -> String {
        self.nats.url()
    }

    pub fn queue(&self, name: &str) -> Vec<String> {
        let prefix = format!("{name}.");
        let mut keys: Vec<String> = self
            .kv
            .keys(Bucket::Queue)
            .unwrap()
            .into_iter()
            .filter(|k| k.strip_prefix(&prefix).is_some_and(|id| !id.contains('.')))
            .collect();
        keys.sort();
        keys.iter()
            .filter_map(|k| self.kv.get(Bucket::Queue, k).unwrap())
            .map(|e| String::from_utf8_lossy(&e.value).into_owned())
            .filter(|t| !t.is_empty())
            .collect()
    }

    pub fn put_queue(&self, name: &str, id: &str, text: &str) {
        self.kv
            .put(Bucket::Queue, &format!("{name}.{id}"), text.as_bytes())
            .unwrap();
    }

    pub fn log(&self, name: &str) -> String {
        let p = self.logs.join(name);
        fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
    }
}

pub fn age(d: &Path, hours: u64) {
    let old = SystemTime::now() - Duration::from_secs(hours * 3600);
    for p in [d.to_path_buf(), d.join(".jj/working_copy/tree_state")] {
        fs::File::open(&p).unwrap().set_modified(old).unwrap();
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Out {
    pub fn ok(&self) -> &Out {
        assert_eq!(
            self.code, 0,
            "expected exit 0\nstdout: {}\nstderr: {}",
            self.stdout, self.stderr
        );
        self
    }

    pub fn fail(&self, stderr_has: &str) -> &Out {
        assert_eq!(
            self.code, 1,
            "expected exit 1\nstdout: {}\nstderr: {}",
            self.stdout, self.stderr
        );
        assert!(
            self.stderr.contains(stderr_has),
            "stderr should contain {stderr_has:?}, got: {}",
            self.stderr
        );
        self
    }

    pub fn json(&self) -> Value {
        serde_json::from_str(&self.stdout)
            .unwrap_or_else(|e| panic!("bad json ({e}): {}\nstderr: {}", self.stdout, self.stderr))
    }

    pub fn stderr_lines(&self) -> Vec<&str> {
        self.stderr.lines().collect()
    }
}
