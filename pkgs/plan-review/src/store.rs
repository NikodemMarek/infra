use std::env;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::ask;
use crate::dashboard::{Dashboard, Snapshot};

pub const MAX_HTML: u64 = 2_097_152;
const MAX_TITLE_CHARS: usize = 200;
const KEEP_SECS: u64 = 604_800;
const DEFAULT_ADDR: &str = "127.0.0.1:4388";
const DASHBOARD_FILE: &str = "dashboard.json";
const OUTBOX_FILE: &str = "outbox.jsonl";
const OUTBOX_PAGE: usize = 100;

pub fn addr() -> String {
    env::var("PLAN_REVIEW_ADDR")
        .ok()
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| DEFAULT_ADDR.to_string())
}

pub fn origins() -> Result<Vec<String>, String> {
    let configured = env::var("PLAN_REVIEW_ORIGINS").unwrap_or_default();
    let entries: Vec<&str> = configured.split_whitespace().collect();
    if entries.is_empty() {
        return Ok(vec![format!("http://{}", addr())]);
    }
    entries
        .into_iter()
        .map(|entry| {
            let origin = entry.to_lowercase();
            if valid_origin(&origin) {
                Ok(origin)
            } else {
                Err(format!("invalid origin in PLAN_REVIEW_ORIGINS: {entry}"))
            }
        })
        .collect()
}

fn valid_origin(origin: &str) -> bool {
    [("https://", ":443"), ("http://", ":80")]
        .into_iter()
        .find_map(|(scheme, default_port)| {
            origin
                .strip_prefix(scheme)
                .map(|authority| (authority, default_port))
        })
        .is_some_and(|(authority, default_port)| {
            !authority.is_empty() && !authority.contains('/') && !authority.ends_with(default_port)
        })
}

pub struct Store {
    pub root: PathBuf,
    generation: Mutex<u64>,
    changed: Condvar,
    outbox_last: Mutex<u64>,
    pub dashboard: Dashboard,
}

#[derive(Serialize, Deserialize)]
pub struct OutboxEvent {
    pub seq: u64,
    #[serde(rename = "type")]
    pub kind: String,
    pub payload: Value,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    #[serde(flatten)]
    event: OutboxEvent,
    at: u64,
}

#[derive(Serialize, Deserialize)]
pub struct OutboxPage {
    pub events: Vec<OutboxEvent>,
    pub last: u64,
}

#[derive(Serialize, Deserialize)]
pub struct Meta {
    pub session: String,
    pub path: String,
    pub title: String,
    pub token: String,
    pub revision: u64,
    pub updated: u64,
}

impl Meta {
    fn is_for(&self, session: &str, path: &str) -> bool {
        self.session == session && self.path == path
    }
}

#[derive(Serialize, Deserialize)]
pub struct ReviewRef {
    pub review: String,
    pub revision: u64,
}

#[derive(Serialize, Deserialize)]
pub struct Requested {
    pub review: String,
    pub revision: u64,
    pub session: String,
    pub title: String,
    pub token: String,
}

impl Store {
    pub fn new(root: PathBuf) -> Result<Store, String> {
        let dashboard = Dashboard::load(&root.join(DASHBOARD_FILE));
        let outbox_last = read_outbox(&root)?
            .iter()
            .map(|e| e.event.seq)
            .max()
            .unwrap_or(0);
        Ok(Store {
            root,
            generation: Mutex::new(0),
            changed: Condvar::new(),
            outbox_last: Mutex::new(outbox_last),
            dashboard,
        })
    }

    pub fn append_outbox(&self, kind: &str, payload: &Value) -> Result<(), String> {
        let fail = |e: String| format!("cannot write the outbox: {e}");
        let mut last = self
            .outbox_last
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let at = now();
        let seq = *last + 1;
        let added = Stored {
            event: OutboxEvent {
                seq,
                kind: kind.to_string(),
                payload: payload.clone(),
            },
            at,
        };
        let data = read_outbox(&self.root)
            .map_err(fail)?
            .iter()
            .filter(|e| e.at >= at.saturating_sub(KEEP_SECS))
            .chain([&added])
            .map(|e| serde_json::to_string(e).map(|line| line + "\n"))
            .collect::<Result<String, _>>()
            .map_err(|e| fail(e.to_string()))?;
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.root)
            .map_err(|e| fail(format!("cannot create {}: {e}", self.root.display())))?;
        write_atomic(&self.root.join(OUTBOX_FILE), data.as_bytes()).map_err(fail)?;
        *last = seq;
        Ok(())
    }

    pub fn outbox_page(&self, after: Option<u64>) -> Result<OutboxPage, String> {
        let last = *self
            .outbox_last
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let events = match after {
            Some(after) => read_outbox(&self.root)?
                .into_iter()
                .map(|e| e.event)
                .filter(|e| e.seq > after)
                .take(OUTBOX_PAGE)
                .collect(),
            None => vec![],
        };
        Ok(OutboxPage { events, last })
    }

    pub fn generation(&self) -> u64 {
        *self
            .generation
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub fn wait_change(&self, seen: u64, timeout: Duration) -> (u64, bool) {
        let guard = self
            .generation
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (guard, result) = self
            .changed
            .wait_timeout_while(guard, timeout, |generation| *generation == seen)
            .unwrap_or_else(PoisonError::into_inner);
        (*guard, result.timed_out())
    }

    fn notify_change(&self) {
        *self
            .generation
            .lock()
            .unwrap_or_else(PoisonError::into_inner) += 1;
        self.changed.notify_all();
    }

    pub fn from_env() -> Result<Store, String> {
        Store::new(state_dir()?.join("plan-review"))
    }

    pub fn snapshot(
        &self,
        session: &str,
        path: &str,
        title: &str,
        html: &[u8],
    ) -> Result<Requested, String> {
        let _lock = self.lock()?;
        self.snapshot_locked(session, path, title, html)
    }

    pub fn snapshot_locked(
        &self,
        session: &str,
        path: &str,
        title: &str,
        html: &[u8],
    ) -> Result<Requested, String> {
        let reviews = self.reviews()?;
        let (id, token, revision) = match reviews.iter().find(|(_, m)| m.is_for(session, path)) {
            Some((id, m)) => (id.clone(), m.token.clone(), m.revision + 1),
            None => (random_hex(8)?, random_hex(16)?, 1),
        };
        let dir = self.root.join(&id);
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        write_private(&dir.join(format!("r{revision}.html")), html)?;
        let updated = now();
        let meta = Meta {
            session: session.to_string(),
            path: path.to_string(),
            title: title.to_string(),
            token: token.clone(),
            revision,
            updated,
        };
        let json = serde_json::to_vec(&meta).map_err(|e| e.to_string())?;
        write_atomic(&dir.join("meta.json"), &json)?;
        self.notify_change();
        for (other, m) in &reviews {
            if *other != id
                && !ask::is_ask(&m.path)
                && m.updated < updated.saturating_sub(KEEP_SECS)
            {
                let _ = fs::remove_dir_all(self.root.join(other));
            }
        }
        Ok(Requested {
            review: id,
            revision,
            session: session.to_string(),
            title: title.to_string(),
            token,
        })
    }

    pub fn store_dashboard(&self, snapshot: Snapshot, raw: &[u8]) -> Result<(), String> {
        let _lock = self.lock()?;
        let tmp = self.root.join(format!("{DASHBOARD_FILE}.tmp"));
        write_private(&tmp, raw)?;
        let target = self.root.join(DASHBOARD_FILE);
        fs::rename(&tmp, &target).map_err(|e| format!("cannot write {}: {e}", target.display()))?;
        self.dashboard.set(snapshot, raw.to_vec());
        Ok(())
    }

    pub fn open(&self) -> Result<Vec<(String, Meta)>, String> {
        Ok(self
            .newest_first()?
            .into_iter()
            .filter(|(id, m)| ask::is_ask(&m.path) || !self.feedback_path(id, m.revision).exists())
            .collect())
    }

    pub fn list(&self, origin: &str) -> Result<String, String> {
        Ok(self
            .newest_first()?
            .into_iter()
            .map(|(id, m)| {
                let sent = self.feedback_path(&id, m.revision).exists();
                format!(
                    "{origin}/r/{id}?t={}\t{}\t{}\tr{}\t{}\n",
                    m.token,
                    if sent { "sent" } else { "open" },
                    m.session,
                    m.revision,
                    m.title
                )
            })
            .collect())
    }

    pub fn lock(&self) -> Result<File, String> {
        let fail = |e: io::Error| format!("cannot lock {}: {e}", self.root.display());
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.root)
            .map_err(fail)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(self.root.join(".lock"))
            .map_err(fail)?;
        lock.lock().map_err(fail)?;
        Ok(lock)
    }

    pub fn read_meta(&self, id: &str) -> Option<Meta> {
        let data = fs::read(self.root.join(id).join("meta.json")).ok()?;
        serde_json::from_slice(&data).ok()
    }

    pub fn find(&self, session: &str, path: &str) -> Result<Option<(String, Meta)>, String> {
        Ok(self
            .reviews()?
            .into_iter()
            .find(|(_, m)| m.is_for(session, path)))
    }

    pub fn feedback_path(&self, id: &str, n: u64) -> PathBuf {
        self.root.join(id).join(format!("feedback-r{n}.json"))
    }

    pub fn questions_path(&self, id: &str) -> PathBuf {
        self.root.join(id).join("questions.json")
    }

    fn newest_first(&self) -> Result<Vec<(String, Meta)>, String> {
        let mut reviews = self.reviews()?;
        reviews.sort_by(|a, b| b.1.updated.cmp(&a.1.updated).then_with(|| a.0.cmp(&b.0)));
        Ok(reviews)
    }

    fn reviews(&self) -> Result<Vec<(String, Meta)>, String> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(format!("cannot read {}: {e}", self.root.display())),
        };
        Ok(entries
            .flatten()
            .filter_map(|e| {
                let id = e.file_name().into_string().ok().filter(|n| valid_id(n))?;
                let meta = self.read_meta(&id)?;
                Some((id, meta))
            })
            .collect())
    }
}

pub fn state_dir() -> Result<PathBuf, String> {
    match env::var("XDG_STATE_HOME") {
        Ok(dir) if Path::new(&dir).is_absolute() => Ok(PathBuf::from(dir)),
        _ => {
            let home = env::var("HOME").map_err(|_| "HOME is not set".to_string())?;
            Ok(PathBuf::from(home).join(".local/state"))
        }
    }
}

fn read_outbox(root: &Path) -> Result<Vec<Stored>, String> {
    let path = root.join(OUTBOX_FILE);
    match fs::read_to_string(&path) {
        Ok(text) => Ok(text
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

pub fn review_ref(event: &str) -> Result<Option<ReviewRef>, String> {
    let event: Map<String, Value> =
        serde_json::from_str(event).map_err(|_| "the event is not a JSON object")?;
    Ok(serde_json::from_value::<ReviewRef>(Value::Object(event))
        .ok()
        .filter(|r| valid_id(&r.review) && r.revision >= 1))
}

pub fn oneline(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_whitespace() || !c.is_control())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn clean_title(title: &str) -> String {
    let title: String = oneline(title).chars().take(MAX_TITLE_CHARS).collect();
    title.trim_end().to_string()
}

pub fn valid_session(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

pub fn valid_id(id: &str) -> bool {
    lower_hex(id, 16)
}

pub fn valid_token(token: &str) -> bool {
    lower_hex(token, 32)
}

fn lower_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn random_hex(bytes: usize) -> Result<String, String> {
    let mut buf = vec![0u8; bytes];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut buf))
        .map_err(|e| format!("cannot read /dev/urandom: {e}"))?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn write_private(path: &Path, data: &[u8]) -> Result<(), String> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut f| f.write_all(data))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

pub fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    write_private(&tmp, data)?;
    fs::rename(&tmp, path).map_err(|e| format!("cannot write {}: {e}", path.display()))
}
