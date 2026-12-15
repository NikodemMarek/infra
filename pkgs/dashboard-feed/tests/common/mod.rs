#![allow(dead_code)]

pub mod nats;

use serde_json::Value;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static COUNTER: AtomicU32 = AtomicU32::new(0);

pub const HOST_A: &str = "gitlab.example.com";
pub const HOST_B: &str = "github.example.com";

pub const URL_1: &str = "https://gitlab.example.com/g/p/-/merge_requests/1";
pub const URL_2: &str = "https://gitlab.example.com/g/p/-/merge_requests/2";
pub const URL_3: &str = "https://github.example.com/o/r/pull/3";
pub const URL_MERGED: &str = "https://gitlab.example.com/g/p/-/merge_requests/9";

pub fn mr(host: &str, number: u32, url: &str, title: &str) -> Value {
    serde_json::json!({
        "forge": if host == HOST_A { "gitlab" } else { "github" },
        "host": host,
        "project": "g/p",
        "number": number,
        "ref": format!("g/p!{number}"),
        "url": url,
        "title": title,
        "draft": false,
        "updated_at": 1797339000,
        "status": {
            "pipeline": "success",
            "approvals": {"approved": false, "given": 0, "left": 1},
            "unresolved_threads": 2,
            "mergeable": true
        }
    })
}

pub fn requested(host: &str, number: u32, url: &str, title: &str) -> Value {
    serde_json::json!({
        "forge": "gitlab", "host": host, "project": "g/p", "number": number,
        "ref": format!("g/p!{number}"), "url": url, "title": title,
        "author": "someone", "draft": false
    })
}

pub fn jw_lines(records: &[Value]) -> String {
    records
        .iter()
        .map(|r| r.to_string())
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

pub fn session(name: &str, status: &str, mrs: &[&str]) -> Value {
    serde_json::json!({
        "name": name, "kind": "task", "title": format!("title of {name}"),
        "status": status, "running": true, "reports_to": null, "mrs": mrs
    })
}

pub struct Http {
    pub port: u16,
    pub rx: Receiver<Value>,
}

fn serve(mut stream: TcpStream, tx: std::sync::mpsc::Sender<Value>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let len = head
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
        })
        .unwrap_or(0);
    while buf.len() < head_end + len {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let body = buf[head_end..head_end + len].to_vec();
    if head.starts_with("POST /api/dashboard") {
        if let Ok(v) = serde_json::from_slice::<Value>(&body) {
            let _ = tx.send(v);
        }
    }
    let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
}

pub fn http_server() -> Http {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let tx = tx.clone();
            std::thread::spawn(move || serve(stream, tx));
        }
    });
    Http { port, rx }
}

pub struct Feed {
    pub dir: PathBuf,
    pub http: Http,
    child: Option<Child>,
}

const JW: &str = r#"#!/bin/sh
D="$(dirname "$0")/.."
echo "$*" >> "$D/jw.calls"
if [ -f "$D/jw.fail" ]; then echo "jw broke" >&2; exit 1; fi
cat "$D/jw.out"
"#;

const TM: &str = r#"#!/bin/sh
D="$(dirname "$0")/.."
echo "$*" >> "$D/tm.calls"
if [ -f "$D/tm.fail" ]; then echo "tm broke" >&2; exit 1; fi
cat "$D/tm.out"
"#;

const FORGE: &str = r#"#!/bin/sh
D="$(dirname "$0")/.."
echo "$*" >> "$D/forge.calls"
host=""
prev=""
for a in "$@"; do
  case "$a" in --host=*) host="${a#--host=}";; esac
  if [ "$prev" = "--host" ]; then host="$a"; fi
  prev="$a"
done
if [ "$1 $2" = "pr list" ]; then kind=list; elif [ "$1 $2" = "pr requested" ]; then kind=requested; else echo "unexpected: $*" >&2; exit 2; fi
if [ -f "$D/forge-fail-$host" ]; then echo "forge $host broke" >&2; exit 1; fi
if [ -f "$D/forge-$kind-$host.out" ]; then cat "$D/forge-$kind-$host.out"; else echo '[]'; fi
"#;

fn write_exec(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

impl Feed {
    pub fn new() -> Feed {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "dashboard-feed-test-{}-{}-{nanos}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::create_dir_all(dir.join("state")).unwrap();
        write_exec(&dir.join("bin/jw"), JW);
        write_exec(&dir.join("bin/tm"), TM);
        write_exec(&dir.join("bin/forge"), FORGE);
        let feed = Feed {
            dir,
            http: http_server(),
            child: None,
        };
        feed.set_jw("");
        feed.set_tm(&[]);
        std::fs::write(feed.tm_file(), "").unwrap();
        feed
    }

    pub fn tm_file(&self) -> PathBuf {
        self.dir.join("tasks.md")
    }

    pub fn usage_file(&self) -> PathBuf {
        self.dir.join("state/claude-usage.json")
    }

    pub fn set_jw(&self, text: &str) {
        std::fs::write(self.dir.join("jw.out"), text).unwrap();
    }

    pub fn set_tm(&self, items: &[Value]) {
        std::fs::write(
            self.dir.join("tm.out"),
            Value::from(items.to_vec()).to_string(),
        )
        .unwrap();
    }

    pub fn set_forge(&self, kind: &str, host: &str, items: &[Value]) {
        std::fs::write(
            self.dir.join(format!("forge-{kind}-{host}.out")),
            Value::from(items.to_vec()).to_string(),
        )
        .unwrap();
    }

    pub fn fail(&self, what: &str) {
        std::fs::write(self.dir.join(what), "").unwrap();
    }

    pub fn calls(&self, tool: &str) -> usize {
        std::fs::read_to_string(self.dir.join(format!("{tool}.calls")))
            .map(|t| t.lines().count())
            .unwrap_or(0)
    }

    pub fn touch_tm_file(&self) {
        let f = std::fs::OpenOptions::new()
            .write(true)
            .open(self.tm_file())
            .unwrap();
        let bump = 30 + u64::from(COUNTER.fetch_add(1, Ordering::SeqCst));
        f.set_modified(SystemTime::now() + Duration::from_secs(bump))
            .unwrap();
    }

    pub fn touch_usage_file(&self) {
        let f = std::fs::OpenOptions::new()
            .write(true)
            .open(self.usage_file())
            .unwrap();
        let bump = 30 + u64::from(COUNTER.fetch_add(1, Ordering::SeqCst));
        f.set_modified(SystemTime::now() + Duration::from_secs(bump))
            .unwrap();
    }

    pub fn start(&mut self, nats_url: &str) {
        let path = format!(
            "{}:{}",
            self.dir.join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let child = Command::new(env!("CARGO_BIN_EXE_dashboard-feed"))
            .args(["--host", HOST_A, "--host", HOST_B])
            .args(["--server", &format!("http://127.0.0.1:{}", self.http.port)])
            .env("PATH", path)
            .env("HOME", &self.dir)
            .env("XDG_STATE_HOME", self.dir.join("state"))
            .env("TM_FILE", self.tm_file())
            .env("NATS_URL", nats_url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("run dashboard-feed");
        self.child = Some(child);
    }

    pub fn next(&self, timeout: Duration) -> Option<Value> {
        self.http.rx.recv_timeout(timeout).ok()
    }

    pub fn first(&self) -> Value {
        self.next(Duration::from_secs(15))
            .expect("no snapshot within 15 s of start")
    }

    pub fn wait_for(&self, timeout: Duration, pred: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + timeout;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            match self.http.rx.recv_timeout(left) {
                Ok(v) if pred(&v) => return v,
                Ok(_) => {}
                Err(_) => panic!("no matching snapshot within {timeout:?}"),
            }
        }
    }

    pub fn drain(&self) -> Vec<Value> {
        self.http.rx.try_iter().collect()
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn publish(nats_url: &str, subject: &str) {
    let addr = nats_url.trim_start_matches("nats://");
    let mut s = TcpStream::connect(addr).expect("connect to nats");
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let mut info = [0u8; 1024];
    let _ = s.read(&mut info);
    write!(
        s,
        "CONNECT {{\"verbose\":false}}\r\nPUB {subject} 0\r\n\r\nPING\r\n"
    )
    .unwrap();
    let mut buf = [0u8; 256];
    let _ = s.read(&mut buf);
}

pub fn sessions_of(v: &Value) -> Vec<String> {
    v["sessions"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|s| s["name"].as_str().unwrap_or("").to_string())
                .collect()
        })
        .unwrap_or_default()
}
