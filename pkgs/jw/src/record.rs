use std::collections::BTreeMap;
use std::process;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::kv::{nats_url, Bucket, Kv, KvError};

const RECORD_MAX: usize = 65536;
const QUEUE_MESSAGE_MAX: usize = 786432;
const RESULT_MAX: usize = 786432;
const RECORD_DAYS: u64 = 7;
const BUSY_WAIT: Duration = Duration::from_secs(5);
const BUSY: &str = "session records are busy";
const RESULT_TEXT_MAX: usize = 262144;
const TRUNCATED: &str = "\n[truncated]";
const TRUNCATED_JSON_LEN: usize = TRUNCATED.len() + 1;
pub const MATE_KIND: &str = "mate";
pub const LIMITED: &str = "limited";

#[derive(Default, Serialize, Clone, Debug, PartialEq)]
pub struct MrMark {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_sha: Option<String>,
    pub seen: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ResultKind {
    Result,
    Died,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TurnResult {
    pub seq: u64,
    pub kind: ResultKind,
    pub text: String,
    pub at: f64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

#[derive(Default, Serialize, Clone)]
pub struct Record {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reports_to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mrs: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub merged_mrs: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub mr_marks: BTreeMap<String, MrMark>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_at: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_expires_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notified: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reaped: Option<f64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub headless: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ask_permissions: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub sandboxed: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub chrome: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_base: Option<u64>,
    #[serde(skip_serializing_if = "is_zero")]
    pub result_seq: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taken: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stall_reported: Option<f64>,
}

impl Record {
    fn from_value(value: Value) -> Option<Record> {
        let Value::Object(map) = value else {
            return None;
        };
        let text = |key: &str| map.get(key).and_then(Value::as_str).map(str::to_string);
        let number = |key: &str| map.get(key).and_then(Value::as_f64);
        let texts = |key: &str| -> Vec<String> {
            map.get(key)
                .and_then(Value::as_array)
                .map(|v| {
                    v.iter()
                        .filter_map(|u| u.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        let integer = |key: &str| {
            let value = map.get(key)?;
            value.as_i64().or_else(|| value.as_f64().map(|f| f as i64))
        };
        let mr_marks: BTreeMap<String, MrMark> = map
            .get("mr_marks")
            .and_then(Value::as_object)
            .map(|marks| {
                marks
                    .iter()
                    .filter_map(|(url, mark)| {
                        let mark = mark.as_object()?;
                        let seen: Vec<String> = mark
                            .get("seen")
                            .and_then(Value::as_array)
                            .map(|v| {
                                v.iter()
                                    .filter_map(|k| k.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let failed_sha = mark
                            .get("failed_sha")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        Some((url.clone(), MrMark { failed_sha, seen }))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Record {
            kind: text("kind"),
            workspace: text("workspace"),
            repo: text("repo"),
            start: text("start"),
            title: text("title"),
            description: text("description"),
            task: text("task"),
            reports_to: text("reports_to"),
            url: text("url"),
            mrs: texts("mrs"),
            merged_mrs: texts("merged_mrs"),
            mr_marks,
            status: text("status"),
            status_at: number("status_at"),
            waiting_for: text("waiting_for"),
            cache_expires_at: integer("cache_expires_at"),
            notified: number("notified"),
            reaped: number("reaped"),
            headless: map
                .get("headless")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            ask_permissions: map
                .get("ask_permissions")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            sandboxed: map
                .get("sandboxed")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            chrome: map.get("chrome").and_then(Value::as_bool).unwrap_or(false),
            model: text("model"),
            turn_base: map.get("turn_base").and_then(Value::as_u64),
            result_seq: map
                .get("result_seq")
                .and_then(Value::as_u64)
                .unwrap_or_default(),
            claude_session: text("claude_session"),
            agent: text("agent"),
            head: text("head"),
            taken: number("taken"),
            stall_reported: number("stall_reported"),
        })
    }

    pub fn long_lived(&self) -> bool {
        self.kind.as_deref() == Some(MATE_KIND) || self.headless
    }

    pub fn untrusted_clone(&self) -> bool {
        self.agent.is_some() || self.sandboxed
    }

    pub fn finished(&self) -> bool {
        self.status.as_deref() == Some("done") || self.reaped.is_some()
    }

    pub fn supervisor(&self, name: &str) -> Option<&str> {
        self.reports_to
            .as_deref()
            .filter(|to| valid_name(to) && *to != name)
    }

    pub fn awaits_merge(&self) -> bool {
        self.status.as_deref() != Some("done")
            && self.mrs.iter().any(|mr| !self.merged_mrs.contains(mr))
    }

    pub fn merge(&mut self, other: Record) {
        self.kind = other.kind.or(self.kind.take());
        self.workspace = other.workspace.or(self.workspace.take());
        self.repo = other.repo.or(self.repo.take());
        self.start = other.start.or(self.start.take());
        self.title = other.title.or(self.title.take());
        self.description = other.description.or(self.description.take());
        self.task = other.task.or(self.task.take());
        self.reports_to = other.reports_to.or(self.reports_to.take());
        self.url = other.url.or(self.url.take());
        self.agent = other.agent.or(self.agent.take());
    }

    pub fn clear_marks(&mut self) {
        self.status = None;
        self.status_at = None;
        self.waiting_for = None;
        self.cache_expires_at = None;
        self.notified = None;
        self.reaped = None;
        self.turn_base = None;
        self.claude_session = None;
        self.stall_reported = None;
    }
}

const WRITE_FAILED: &str = "cannot write the session record: ";

pub fn write_error(e: &str) -> String {
    if e.starts_with(WRITE_FAILED) {
        e.to_string()
    } else {
        format!("{WRITE_FAILED}{e}")
    }
}

pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        && !name.contains("..")
        && !name.ends_with('.')
}

fn check_name(name: &str) -> Result<(), String> {
    if valid_name(name) {
        Ok(())
    } else {
        Err(format!("invalid session name: '{name}'"))
    }
}

pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn parse_record(data: &[u8]) -> Option<Record> {
    if data.len() > RECORD_MAX {
        return None;
    }
    serde_json::from_slice(data)
        .ok()
        .and_then(Record::from_value)
}

fn result_key(name: &str, seq: u64) -> String {
    format!("{name}.{seq}")
}

fn turn_result(seq: u64, kind: ResultKind, text: &str) -> Result<TurnResult, serde_json::Error> {
    let mut result = TurnResult {
        seq,
        kind,
        text: String::new(),
        at: now(),
    };
    let room = RESULT_MAX - serde_json::to_vec(&result)?.len();
    result.text = clip_result_text(text, room);
    Ok(result)
}

fn json_len(c: char) -> usize {
    match c {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        c if c < ' ' => 6,
        c => c.len_utf8(),
    }
}

fn clip_result_text(text: &str, room: usize) -> String {
    let fits = text.chars().count() <= RESULT_TEXT_MAX
        && text.chars().map(json_len).sum::<usize>() <= room;
    if fits {
        return text.to_string();
    }
    let room = room - TRUNCATED_JSON_LEN;
    let limit = text
        .char_indices()
        .nth(RESULT_TEXT_MAX)
        .map_or(text.len(), |(i, _)| i);
    let mut used = 0;
    let end = text[..limit]
        .char_indices()
        .find_map(|(i, c)| {
            used += json_len(c);
            (used > room).then_some(i)
        })
        .unwrap_or(limit);
    format!("{}{TRUNCATED}", &text[..end])
}

enum Attempt {
    Done(Option<u64>),
    Retry,
}

static SHARED_KV: Mutex<Option<Arc<Kv>>> = Mutex::new(None);

pub struct Records {
    kv: Arc<Kv>,
}

impl Records {
    pub fn open() -> Result<Records, String> {
        let mut shared = SHARED_KV.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(kv) = shared.as_ref() {
            return Ok(Records { kv: Arc::clone(kv) });
        }
        let records = Records::connect(&nats_url())?;
        *shared = Some(Arc::clone(&records.kv));
        Ok(records)
    }

    pub fn connect(url: &str) -> Result<Records, String> {
        Ok(Records {
            kv: Arc::new(Kv::connect(url)?),
        })
    }

    pub fn read(&self, name: &str) -> Result<Option<Record>, String> {
        if !valid_name(name) {
            return Ok(None);
        }
        Ok(self
            .kv
            .get(Bucket::Sessions, name)?
            .and_then(|e| parse_record(&e.value)))
    }

    pub fn load_all(&self) -> Result<Vec<(String, Record)>, String> {
        let mut records = vec![];
        for key in self.kv.keys(Bucket::Sessions)? {
            if !valid_name(&key) {
                continue;
            }
            if let Some(record) = self.read(&key)? {
                records.push((key, record));
            }
        }
        Ok(records)
    }

    fn save(&self, name: &str, record: &Record, revision: Option<u64>) -> Result<u64, KvError> {
        let json = serde_json::to_vec(record).map_err(|e| KvError::Other(e.to_string()))?;
        if json.len() > RECORD_MAX {
            return Err(KvError::Other(format!(
                "{WRITE_FAILED}it is larger than {RECORD_MAX} bytes"
            )));
        }
        match revision {
            Some(revision) => self.kv.update(Bucket::Sessions, name, &json, revision),
            None => self.kv.create(Bucket::Sessions, name, &json),
        }
    }

    pub fn update(
        &self,
        name: &str,
        mut change: impl FnMut(&mut Record) -> bool,
    ) -> Result<Record, String> {
        check_name(name)?;
        let deadline = Instant::now() + BUSY_WAIT;
        loop {
            let entry = self.kv.get(Bucket::Sessions, name)?;
            let mut record = entry
                .as_ref()
                .and_then(|e| parse_record(&e.value))
                .unwrap_or_default();
            if !change(&mut record) {
                return Ok(record);
            }
            match self.save(name, &record, entry.map(|e| e.revision)) {
                Ok(_) => return Ok(record),
                Err(KvError::Conflict) if Instant::now() >= deadline => {
                    return Err(BUSY.to_string())
                }
                Err(KvError::Conflict) => {}
                Err(KvError::Other(e)) => return Err(write_error(&e)),
            }
        }
    }

    pub fn prune(&self, now: f64, mut on_pruned: impl FnMut(&str)) -> Result<(), String> {
        let cutoff = now - (RECORD_DAYS * 86400) as f64;
        for key in self.kv.keys(Bucket::Sessions)? {
            if !valid_name(&key) {
                continue;
            }
            let Some(entry) = self.kv.get(Bucket::Sessions, &key)? else {
                continue;
            };
            let kept = parse_record(&entry.value).is_some_and(|r| {
                (r.long_lived() || r.awaits_merge() || r.untrusted_clone()) && r.reaped.is_none()
            });
            if entry.at >= cutoff || kept {
                continue;
            }
            match self.kv.delete(Bucket::Sessions, &key, entry.revision) {
                Ok(()) => {
                    self.purge_entries(&key);
                    on_pruned(&key);
                }
                Err(KvError::Conflict) => {}
                Err(KvError::Other(e)) => return Err(e),
            }
        }
        Ok(())
    }

    fn purge_entries(&self, name: &str) {
        for bucket in [Bucket::Results, Bucket::Queue] {
            if let Err(e) = self.kv.purge(bucket, &format!("{name}.*")) {
                eprintln!("jw: {name}: {e}");
            }
        }
    }

    pub fn set_status(
        &self,
        name: &str,
        state: &str,
        waiting_for: Option<String>,
        cache_expires_at: Option<i64>,
    ) -> Result<(), String> {
        self.update(name, |r| {
            let mut changed = false;
            let current = r.status.as_deref();
            let unchanged = current == Some(state) && r.waiting_for == waiting_for;
            let keeps_limit = current == Some(LIMITED) && state == "idle";
            if current != Some("done") && !unchanged && !keeps_limit {
                r.status = Some(state.to_string());
                r.status_at = Some(now());
                r.waiting_for = waiting_for.clone();
                changed = true;
            }
            if r.cache_expires_at != cache_expires_at {
                r.cache_expires_at = cache_expires_at;
                changed = true;
            }
            changed
        })
        .map(|_| ())
    }

    pub fn write_result(
        &self,
        name: &str,
        kind: ResultKind,
        text: &str,
        mut guard: impl FnMut(&mut Record) -> bool,
    ) -> Result<Option<u64>, String> {
        check_name(name)?;
        let deadline = Instant::now() + BUSY_WAIT;
        loop {
            if let Attempt::Done(seq) = self.attempt_result(name, kind, text, &mut guard)? {
                return Ok(seq);
            }
            if Instant::now() >= deadline {
                return Err(BUSY.to_string());
            }
        }
    }

    fn attempt_result(
        &self,
        name: &str,
        kind: ResultKind,
        text: &str,
        guard: &mut impl FnMut(&mut Record) -> bool,
    ) -> Result<Attempt, String> {
        let cannot = |e: &dyn std::fmt::Display| format!("cannot write the result of {name}: {e}");
        let entry = self.kv.get(Bucket::Sessions, name)?;
        let mut record = entry
            .as_ref()
            .and_then(|e| parse_record(&e.value))
            .unwrap_or_default();
        let reused = self.written_result(name, &record, kind, text)?;
        if !guard(&mut record) {
            if let Some(seq) = reused {
                let _ = self.kv.purge(Bucket::Results, &result_key(name, seq));
            }
            return Ok(Attempt::Done(None));
        }
        let seq = match reused {
            Some(seq) => seq,
            None => self.last_seq(name, &record)? + 1,
        };
        let key = result_key(name, seq);
        if reused.is_none() {
            let json = serde_json::to_vec(&turn_result(seq, kind, text).map_err(|e| cannot(&e))?)
                .map_err(|e| cannot(&e))?;
            match self.kv.create(Bucket::Results, &key, &json) {
                Ok(_) => {}
                Err(KvError::Conflict) => return Ok(Attempt::Retry),
                Err(e) => return Err(cannot(&e)),
            }
        }
        record.result_seq = seq;
        record.turn_base = None;
        let drop_created = || {
            if reused.is_none() {
                let _ = self.kv.purge(Bucket::Results, &key);
            }
        };
        match self.save(name, &record, entry.map(|e| e.revision)) {
            Ok(_) => Ok(Attempt::Done(Some(seq))),
            Err(KvError::Conflict) => {
                drop_created();
                Ok(Attempt::Retry)
            }
            Err(KvError::Other(e)) => match self.read(name) {
                Ok(Some(saved)) if saved.result_seq == seq => Ok(Attempt::Done(Some(seq))),
                Ok(_) => {
                    drop_created();
                    Err(write_error(&e))
                }
                Err(_) => Err(write_error(&e)),
            },
        }
    }

    fn written_result(
        &self,
        name: &str,
        record: &Record,
        kind: ResultKind,
        text: &str,
    ) -> Result<Option<u64>, String> {
        let Some(seq) = self
            .result_seqs(name)?
            .last()
            .copied()
            .filter(|&seq| seq > record.result_seq)
        else {
            return Ok(None);
        };
        let Some(entry) = self.kv.get(Bucket::Results, &result_key(name, seq))? else {
            return Ok(None);
        };
        let wanted = turn_result(seq, kind, text).map_err(|e| e.to_string())?;
        Ok(serde_json::from_slice::<TurnResult>(&entry.value)
            .ok()
            .filter(|old| old.kind == wanted.kind && old.text == wanted.text)
            .map(|_| seq))
    }

    pub fn unacked(&self) -> Result<BTreeMap<String, Vec<u64>>, String> {
        let mut unacked: BTreeMap<String, Vec<u64>> = BTreeMap::new();
        for key in self.kv.keys(Bucket::Results)? {
            let Some((name, seq)) = key.rsplit_once('.') else {
                continue;
            };
            let Some(seq) = seq.parse().ok().filter(|&seq| key == result_key(name, seq)) else {
                continue;
            };
            unacked.entry(name.to_string()).or_default().push(seq);
        }
        unacked.values_mut().for_each(|seqs| seqs.sort_unstable());
        Ok(unacked)
    }

    pub fn result_seqs(&self, name: &str) -> Result<Vec<u64>, String> {
        Ok(self.unacked()?.remove(name).unwrap_or_default())
    }

    fn last_seq(&self, name: &str, record: &Record) -> Result<u64, String> {
        let stored = self.result_seqs(name)?.last().copied().unwrap_or_default();
        Ok(record.result_seq.max(stored))
    }

    pub fn result(&self, name: &str, seq: u64) -> Result<Option<TurnResult>, String> {
        let Some(entry) = self.kv.get(Bucket::Results, &result_key(name, seq))? else {
            return Ok(None);
        };
        Ok(serde_json::from_slice(&entry.value)
            .map_err(|_| eprintln!("jw: {name}: unreadable result {seq}"))
            .ok())
    }

    pub fn results(&self, name: &str) -> Result<Vec<TurnResult>, String> {
        let mut results = vec![];
        for seq in self.result_seqs(name)? {
            results.extend(self.result(name, seq)?);
        }
        Ok(results)
    }

    pub fn ack(&self, name: &str, seq: u64) -> Result<(), String> {
        let record = self
            .read(name)?
            .ok_or_else(|| format!("no session record {name}"))?;
        if seq > self.last_seq(name, &record)? {
            return Err(format!("no result {seq} of {name}"));
        }
        for n in self.result_seqs(name)?.into_iter().filter(|&n| n <= seq) {
            self.kv
                .purge(Bucket::Results, &result_key(name, n))
                .map_err(|e| format!("cannot delete the result of {name}: {e}"))?;
        }
        Ok(())
    }
}

pub struct Queued {
    pub id: String,
    pub text: String,
    pub revision: u64,
}

impl Queued {
    pub fn queued_at(&self) -> Option<f64> {
        let (nanos, _) = self.id.split_once('-')?;
        nanos.parse::<u64>().ok().map(|n| n as f64 / 1e9)
    }
}

fn queue_key(name: &str, id: &str) -> String {
    format!("{name}.{id}")
}

fn queue_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("{nanos:020}-{}", process::id())
}

impl Records {
    pub fn enqueue(&self, name: &str, text: &str) -> Result<(String, u64), String> {
        let fail = |e: &str| format!("cannot queue the message for {name}: {e}");
        if text.is_empty() {
            return Err(fail("empty message"));
        }
        if text.len() > QUEUE_MESSAGE_MAX {
            return Err(fail(&format!(
                "it is larger than {QUEUE_MESSAGE_MAX} bytes"
            )));
        }
        loop {
            let id = queue_id();
            match self
                .kv
                .create(Bucket::Queue, &queue_key(name, &id), text.as_bytes())
            {
                Ok(revision) => return Ok((id, revision)),
                Err(KvError::Conflict) => {}
                Err(e) => return Err(fail(&e.to_string())),
            }
        }
    }

    pub fn queued(&self, name: &str) -> Result<Vec<Queued>, String> {
        let prefix = format!("{name}.");
        let mut queued = vec![];
        for key in self.kv.keys(Bucket::Queue)? {
            let Some(id) = key.strip_prefix(&prefix).filter(|id| !id.contains('.')) else {
                continue;
            };
            let Some(entry) = self.kv.get(Bucket::Queue, &key)? else {
                continue;
            };
            if !entry.value.is_empty() {
                queued.push(Queued {
                    id: id.to_string(),
                    text: String::from_utf8_lossy(&entry.value).into_owned(),
                    revision: entry.revision,
                });
            }
        }
        Ok(queued)
    }

    pub fn claim(&self, name: &str, q: &Queued) -> Result<bool, String> {
        let key = queue_key(name, &q.id);
        match self
            .kv
            .update(Bucket::Queue, &key, q.text.as_bytes(), q.revision)
        {
            Ok(_) => Ok(true),
            Err(KvError::Conflict) => Ok(false),
            Err(KvError::Other(e)) => Err(e),
        }
    }

    pub fn cancel(&self, name: &str, id: &str, revision: u64) -> Result<bool, String> {
        let key = queue_key(name, id);
        match self.kv.update(Bucket::Queue, &key, b"", revision) {
            Ok(_) => {
                let _ = self.kv.purge(Bucket::Queue, &key);
                Ok(true)
            }
            Err(KvError::Conflict) => Ok(false),
            Err(KvError::Other(e)) => Err(e),
        }
    }

    pub fn dequeue(&self, name: &str, id: &str) -> Result<(), String> {
        self.kv.purge(Bucket::Queue, &queue_key(name, id))
    }
}

#[cfg(test)]
#[path = "../tests/unit/record.rs"]
mod unit_tests;
