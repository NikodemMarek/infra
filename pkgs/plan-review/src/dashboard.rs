use std::fs;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Mutex, MutexGuard, PoisonError};

use askama::Template;
use serde::{Deserialize, Deserializer};

use crate::store::Meta;

const STALE_SECS: u64 = 600;
const CLIENT_QUEUE: usize = 16;

fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Option::deserialize(deserializer).map(Option::unwrap_or_default)
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Snapshot {
    #[serde(deserialize_with = "null_default")]
    pub generated_at: u64,
    pub usage: Option<Usage>,
    pub sessions: Vec<Session>,
    pub unowned_mrs: Vec<Mr>,
    pub review_requests: Vec<ReviewRequest>,
    pub todos: Vec<Todo>,
    pub errors: Vec<FeedError>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Usage {
    pub five_hour: Option<Window>,
    pub seven_day: Option<Window>,
    #[serde(deserialize_with = "null_default")]
    pub limited: bool,
    pub limited_until: Option<u64>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Window {
    #[serde(deserialize_with = "null_default")]
    pub used_pct: f64,
    pub resets_at: Option<u64>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Session {
    pub name: String,
    #[serde(deserialize_with = "null_default")]
    pub kind: String,
    pub title: Option<String>,
    pub status: Option<String>,
    #[serde(deserialize_with = "null_default")]
    pub running: bool,
    pub reports_to: Option<String>,
    #[serde(deserialize_with = "null_default")]
    pub mrs: Vec<Mr>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Mr {
    #[serde(rename = "ref", deserialize_with = "null_default")]
    pub reference: String,
    pub url: String,
    #[serde(deserialize_with = "null_default")]
    pub title: String,
    #[serde(deserialize_with = "null_default")]
    pub draft: bool,
    #[serde(deserialize_with = "null_default")]
    pub status: MrStatus,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct MrStatus {
    #[serde(deserialize_with = "null_default")]
    pub pipeline: String,
    #[serde(deserialize_with = "null_default")]
    pub approvals: Approvals,
    #[serde(deserialize_with = "null_default")]
    pub unresolved_threads: u64,
    pub mergeable: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Approvals {
    #[serde(deserialize_with = "null_default")]
    pub approved: bool,
    pub left: Option<u64>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct ReviewRequest {
    #[serde(rename = "ref", deserialize_with = "null_default")]
    pub reference: String,
    pub url: String,
    #[serde(deserialize_with = "null_default")]
    pub title: String,
    #[serde(deserialize_with = "null_default")]
    pub author: String,
    #[serde(deserialize_with = "null_default")]
    pub draft: bool,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Todo {
    #[serde(deserialize_with = "null_default")]
    pub status: String,
    #[serde(deserialize_with = "null_default")]
    pub text: String,
    pub due: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct FeedError {
    pub source: String,
    pub message: String,
}

pub struct Waiting {
    pub id: String,
    pub token: String,
    pub session: String,
    pub title: String,
    pub questions: Option<Vec<String>>,
}

impl Waiting {
    pub fn new(id: &str, meta: &Meta, questions: Option<Vec<String>>) -> Waiting {
        Waiting {
            id: id.to_string(),
            token: meta.token.clone(),
            session: meta.session.clone(),
            title: meta.title.clone(),
            questions,
        }
    }
}

pub struct Sections {
    pub waiting: String,
    pub sessions: String,
    pub others: String,
    pub todos: String,
    pub usage: String,
    pub status: String,
}

impl Sections {
    pub fn events(&self) -> [(&'static str, &str); 6] {
        [
            ("waiting", &self.waiting),
            ("sessions", &self.sessions),
            ("others", &self.others),
            ("todos", &self.todos),
            ("usage", &self.usage),
            ("status", &self.status),
        ]
    }
}

struct Pill {
    class: &'static str,
    text: String,
}

fn pill(class: &'static str, text: impl Into<String>) -> Pill {
    Pill {
        class,
        text: text.into(),
    }
}

struct MrView<'a> {
    href: Option<&'a str>,
    label: &'a str,
    title: &'a str,
    pills: Vec<Pill>,
}

struct RequestView<'a> {
    href: Option<&'a str>,
    label: &'a str,
    title: &'a str,
    author: &'a str,
    draft: bool,
}

struct SessionView<'a> {
    name: &'a str,
    kind: &'a str,
    title: Option<&'a str>,
    status: Pill,
    running: Pill,
    reports_to: Option<&'a str>,
    mrs: Vec<MrView<'a>>,
}

struct TodoView<'a> {
    status: Pill,
    text: &'a str,
    due: Option<&'a str>,
}

struct Tile {
    label: &'static str,
    pct: String,
    width: String,
    class: &'static str,
    resets: String,
}

#[derive(Template)]
#[template(path = "waiting.html")]
struct WaitingTemplate<'a> {
    questions: Vec<&'a Waiting>,
    plans: Vec<&'a Waiting>,
}

#[derive(Template)]
#[template(path = "sessions.html")]
struct SessionsTemplate<'a> {
    loaded: bool,
    sessions: Vec<SessionView<'a>>,
}

#[derive(Template)]
#[template(path = "others.html")]
struct OthersTemplate<'a> {
    loaded: bool,
    requests: Vec<RequestView<'a>>,
    unowned: Vec<MrView<'a>>,
}

#[derive(Template)]
#[template(path = "todos.html")]
struct TodosTemplate<'a> {
    loaded: bool,
    todos: Vec<TodoView<'a>>,
}

#[derive(Template)]
#[template(path = "usage.html")]
struct UsageTemplate {
    empty: Option<&'static str>,
    tiles: Vec<Tile>,
    limited: Option<String>,
}

#[derive(Template)]
#[template(path = "status.html")]
struct StatusTemplate<'a> {
    state: String,
    stale: bool,
    errors: &'a [FeedError],
}

#[derive(Template)]
#[template(path = "tell.html")]
struct TellTemplate<'a> {
    text: &'a str,
    note: Option<Pill>,
}

#[derive(Template)]
#[template(path = "pill.html")]
struct PillTemplate {
    pill: Pill,
}

#[derive(Template)]
#[template(path = "page.html")]
struct PageTemplate<'a> {
    sections: &'a Sections,
    tell: String,
}

fn html(template: impl Template) -> String {
    template.render().unwrap_or_else(|e| {
        eprintln!("plan-review: warning: cannot render the dashboard: {e}");
        String::new()
    })
}

pub fn render(snapshot: Option<&Snapshot>, waiting: &[Waiting], now: u64) -> Sections {
    Sections {
        waiting: waiting_section(waiting),
        sessions: sessions_section(snapshot),
        others: others_section(snapshot),
        todos: todos_section(snapshot),
        usage: usage_section(snapshot, now),
        status: status_section(snapshot, now),
    }
}

pub fn page(sections: &Sections) -> String {
    html(PageTemplate {
        sections,
        tell: tell_form("", None),
    })
}

pub fn tell_form(text: &str, note: Option<(&'static str, &str)>) -> String {
    html(TellTemplate {
        text,
        note: note.map(|(class, message)| pill(class, message)),
    })
}

pub fn status_pill(class: &'static str, text: &str) -> String {
    html(PillTemplate {
        pill: pill(class, text),
    })
}

pub fn frame(name: &str, html: &str) -> String {
    let mut frame = format!("event: {name}\n");
    for line in html.lines().flat_map(|line| line.split('\r')) {
        frame.push_str("data: ");
        frame.push_str(line);
        frame.push('\n');
    }
    if html.is_empty() {
        frame.push_str("data: \n");
    }
    frame.push('\n');
    frame
}

fn waiting_section(waiting: &[Waiting]) -> String {
    let (questions, plans) = waiting.iter().partition(|w| w.questions.is_some());
    html(WaitingTemplate { questions, plans })
}

fn link(url: &str) -> Option<&str> {
    (url.starts_with("https://") || url.starts_with("http://")).then_some(url)
}

fn pipeline_pill(pipeline: &str) -> Pill {
    let class = match pipeline {
        "success" => "ok",
        "failed" => "bad",
        "pending" => "warn",
        _ => "neutral",
    };
    pill(
        class,
        format!(
            "pipeline {}",
            if pipeline.is_empty() {
                "none"
            } else {
                pipeline
            }
        ),
    )
}

fn mr_view(mr: &Mr) -> MrView<'_> {
    let status = &mr.status;
    let approvals = match (status.approvals.approved, status.approvals.left) {
        (true, _) => pill("ok", "approved"),
        (false, Some(left)) => pill("warn", format!("{left} left")),
        (false, None) => pill("warn", "not approved"),
    };
    let threads = match status.unresolved_threads {
        0 => pill("ok", "no unresolved threads"),
        n => pill("warn", format!("{n} unresolved")),
    };
    let mut pills = vec![pipeline_pill(&status.pipeline), approvals, threads];
    match status.mergeable {
        Some(true) => pills.push(pill("ok", "mergeable")),
        Some(false) => pills.push(pill("neutral", "not mergeable")),
        None => {}
    }
    if mr.draft {
        pills.push(pill("neutral", "draft"));
    }
    MrView {
        href: link(&mr.url),
        label: &mr.reference,
        title: &mr.title,
        pills,
    }
}

fn session_status(status: Option<&str>) -> Pill {
    match status {
        Some("busy") => pill("info", "busy"),
        Some("idle") => pill("ok", "idle"),
        Some("waiting") => pill("warn", "waiting"),
        Some("died") => pill("bad", "died"),
        Some(other) => pill("neutral", other),
        None => pill("neutral", "no status"),
    }
}

fn session_view(session: &Session) -> SessionView<'_> {
    SessionView {
        name: &session.name,
        kind: &session.kind,
        title: session.title.as_deref().filter(|t| !t.is_empty()),
        status: session_status(session.status.as_deref()),
        running: if session.running {
            pill("ok", "running")
        } else {
            pill("warn", "stopped")
        },
        reports_to: session.reports_to.as_deref(),
        mrs: session.mrs.iter().map(mr_view).collect(),
    }
}

fn sessions_section(snapshot: Option<&Snapshot>) -> String {
    html(SessionsTemplate {
        loaded: snapshot.is_some(),
        sessions: snapshot
            .map(|s| s.sessions.iter().map(session_view).collect())
            .unwrap_or_default(),
    })
}

fn others_section(snapshot: Option<&Snapshot>) -> String {
    let requests = snapshot
        .map(|s| {
            s.review_requests
                .iter()
                .map(|r| RequestView {
                    href: link(&r.url),
                    label: &r.reference,
                    title: &r.title,
                    author: &r.author,
                    draft: r.draft,
                })
                .collect()
        })
        .unwrap_or_default();
    html(OthersTemplate {
        loaded: snapshot.is_some(),
        requests,
        unowned: snapshot
            .map(|s| s.unowned_mrs.iter().map(mr_view).collect())
            .unwrap_or_default(),
    })
}

fn todos_section(snapshot: Option<&Snapshot>) -> String {
    let mut todos: Vec<&Todo> = snapshot
        .map(|s| s.todos.iter().collect())
        .unwrap_or_default();
    todos.sort_by_key(|t| t.status != "doing");
    html(TodosTemplate {
        loaded: snapshot.is_some(),
        todos: todos
            .into_iter()
            .map(|t| TodoView {
                status: if t.status == "doing" {
                    pill("info", "doing")
                } else {
                    pill("neutral", "todo")
                },
                text: &t.text,
                due: t.due.as_deref(),
            })
            .collect(),
    })
}

fn span(secs: u64) -> String {
    let mins = secs / 60;
    match mins {
        0 => "under 1 min".to_string(),
        1..=59 => format!("{mins} min"),
        60..=2879 => format!("{} h {} min", mins / 60, mins % 60),
        _ => format!("{} d {} h", mins / 1440, mins % 1440 / 60),
    }
}

fn until(at: u64, now: u64) -> String {
    format!("in {}", span(at.saturating_sub(now)))
}

fn tile(label: &'static str, window: &Window, now: u64) -> Tile {
    let reset = window.resets_at.is_some_and(|at| at <= now);
    let used = if reset { 0.0 } else { window.used_pct };
    let class = match used {
        p if p >= 90.0 => "bad",
        p if p >= 70.0 => "warn",
        _ => "ok",
    };
    let resets = match window.resets_at {
        Some(_) if reset => "reset".to_string(),
        Some(at) => format!("resets {}", until(at, now)),
        None => String::new(),
    };
    Tile {
        label,
        pct: format!("{used:.0}%"),
        width: format!("{:.0}%", used.clamp(0.0, 100.0)),
        class,
        resets,
    }
}

fn usage_section(snapshot: Option<&Snapshot>, now: u64) -> String {
    let Some(snapshot) = snapshot else {
        return html(UsageTemplate {
            empty: Some("no data yet"),
            tiles: vec![],
            limited: None,
        });
    };
    let Some(usage) = &snapshot.usage else {
        return html(UsageTemplate {
            empty: Some("no usage data"),
            tiles: vec![],
            limited: None,
        });
    };
    let tiles = [("5 hour", &usage.five_hour), ("7 day", &usage.seven_day)]
        .into_iter()
        .filter_map(|(label, window)| Some(tile(label, window.as_ref()?, now)))
        .collect();
    let limited = (usage.limited && usage.limited_until.is_none_or(|at| at > now)).then(|| {
        match usage.limited_until {
            Some(at) => format!("limited, resumes {}", until(at, now)),
            None => "limited".to_string(),
        }
    });
    html(UsageTemplate {
        empty: None,
        tiles,
        limited,
    })
}

fn status_section(snapshot: Option<&Snapshot>, now: u64) -> String {
    let (state, stale, errors) = match snapshot {
        None => ("no data yet".to_string(), false, &[][..]),
        Some(s) => {
            let age = now.saturating_sub(s.generated_at);
            let state = if age < 60 {
                "updated just now".to_string()
            } else {
                format!("updated {} ago", span(age))
            };
            (state, age > STALE_SECS, s.errors.as_slice())
        }
    };
    html(StatusTemplate {
        state,
        stale,
        errors,
    })
}

struct Stored {
    snapshot: Snapshot,
    raw: Vec<u8>,
}

pub type Event = (&'static str, String);

#[derive(Default)]
struct HubState {
    current: Vec<Event>,
    clients: Vec<SyncSender<Event>>,
}

#[derive(Default)]
pub struct Hub {
    state: Mutex<HubState>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Hub {
    pub fn subscribe(&self) -> Receiver<Event> {
        let (tx, rx) = mpsc::sync_channel(CLIENT_QUEUE);
        let mut guard = locked(&self.state);
        let state = &mut *guard;
        for event in &state.current {
            let _ = tx.try_send(event.clone());
        }
        state.clients.push(tx);
        rx
    }

    pub fn update(&self, sections: &Sections) {
        let mut guard = locked(&self.state);
        let state = &mut *guard;
        for (name, html) in sections.events() {
            match state.current.iter_mut().find(|(n, _)| *n == name) {
                Some((_, old)) if old.as_str() == html => continue,
                Some((_, old)) => *old = html.to_string(),
                None => state.current.push((name, html.to_string())),
            }
            state
                .clients
                .retain(|client| client.try_send((name, html.to_string())).is_ok());
        }
    }
}

pub struct Dashboard {
    stored: Mutex<Option<Stored>>,
    pub hub: Hub,
}

impl Dashboard {
    pub fn load(file: &Path) -> Dashboard {
        let stored =
            fs::read(file)
                .ok()
                .and_then(|raw| match serde_json::from_slice::<Snapshot>(&raw) {
                    Ok(snapshot) => Some(Stored { snapshot, raw }),
                    Err(e) => {
                        eprintln!("plan-review: warning: ignoring {}: {e}", file.display());
                        None
                    }
                });
        Dashboard {
            stored: Mutex::new(stored),
            hub: Hub::default(),
        }
    }

    pub fn set(&self, snapshot: Snapshot, raw: Vec<u8>) {
        *locked(&self.stored) = Some(Stored { snapshot, raw });
    }

    pub fn raw(&self) -> Option<Vec<u8>> {
        locked(&self.stored).as_ref().map(|s| s.raw.clone())
    }

    pub fn sections(&self, waiting: &[Waiting], now: u64) -> Sections {
        let stored = locked(&self.stored);
        render(stored.as_ref().map(|s| &s.snapshot), waiting, now)
    }

    pub fn refresh(&self, waiting: &[Waiting], now: u64) {
        self.hub.update(&self.sections(waiting, now));
    }
}
