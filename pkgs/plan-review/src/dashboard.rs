use std::fs;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Mutex, MutexGuard, PoisonError};

use askama::Template;
use serde::{Deserialize, Deserializer};

use crate::store::Meta;

const STALE_SECS: u64 = 600;
const CLIENT_QUEUE: usize = 16;
const SHOWN_MRS: usize = 6;
const SHOWN_TODOS: usize = 10;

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
    pub base: String,
    pub default_branch: Option<String>,
    #[serde(deserialize_with = "null_default")]
    pub archived: bool,
    #[serde(deserialize_with = "null_default")]
    pub status: MrStatus,
}

impl Mr {
    fn is_stacked(&self) -> bool {
        !self.base.is_empty()
            && self
                .default_branch
                .as_deref()
                .is_some_and(|default| !default.is_empty() && default != self.base)
    }

    fn is_actionable(&self) -> bool {
        !self.draft && !self.archived && !self.is_stacked()
    }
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
    pub session: Option<Session>,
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
    owner: Option<&'a str>,
}

struct QuestionView<'a> {
    waiting: &'a Waiting,
    texts: &'a [String],
}

struct IdleView<'a> {
    name: &'a str,
    title: Option<&'a str>,
}

struct RequestView<'a> {
    href: Option<&'a str>,
    label: &'a str,
    title: &'a str,
    author: &'a str,
    session: Option<(&'a str, Pill)>,
}

struct SessionView<'a> {
    name: &'a str,
    kind: Option<&'a str>,
    title: Option<&'a str>,
    status: Pill,
    stopped: bool,
    reports_to: Option<&'a str>,
    mrs: Vec<MrView<'a>>,
}

struct TodoView<'a> {
    doing: bool,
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
    questions: Vec<QuestionView<'a>>,
    plans: Vec<&'a Waiting>,
    failing: Vec<MrView<'a>>,
    ready: Vec<MrView<'a>>,
    requests: Vec<RequestView<'a>>,
    draft_requests: Vec<RequestView<'a>>,
}

#[derive(Template)]
#[template(path = "sessions.html")]
struct SessionsTemplate<'a> {
    loaded: bool,
    summary: String,
    active: Vec<SessionView<'a>>,
    idle: Vec<IdleView<'a>>,
}

#[derive(Template)]
#[template(path = "others.html")]
struct OthersTemplate<'a> {
    loaded: bool,
    shown: Vec<MrView<'a>>,
    more: Vec<MrView<'a>>,
}

#[derive(Template)]
#[template(path = "todos.html")]
struct TodosTemplate<'a> {
    loaded: bool,
    summary: String,
    shown: Vec<TodoView<'a>>,
    more: Vec<TodoView<'a>>,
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
        waiting: waiting_section(snapshot, waiting),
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

fn waiting_section(snapshot: Option<&Snapshot>, waiting: &[Waiting]) -> String {
    let questions = waiting
        .iter()
        .filter_map(|w| {
            let texts = w.questions.as_deref()?;
            Some(QuestionView { waiting: w, texts })
        })
        .collect();
    let plans = waiting.iter().filter(|w| w.questions.is_none()).collect();
    let (failing, ready) = snapshot.map(act_mrs).unwrap_or_default();
    let (draft_requests, requests) = snapshot
        .map(|s| {
            let (drafts, requests): (Vec<_>, Vec<_>) =
                s.review_requests.iter().partition(|r| r.draft);
            (
                drafts.into_iter().map(request_view).collect(),
                requests.into_iter().map(request_view).collect(),
            )
        })
        .unwrap_or_default();
    html(WaitingTemplate {
        questions,
        plans,
        failing,
        ready,
        requests,
        draft_requests,
    })
}

fn link(url: &str) -> Option<&str> {
    (url.starts_with("https://") || url.starts_with("http://")).then_some(url)
}

fn split_rest<T>(mut items: Vec<T>, shown: usize) -> (Vec<T>, Vec<T>) {
    let rest = items.split_off(shown.min(items.len()));
    (items, rest)
}

fn plural(n: u64) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

fn problems(mr: &Mr) -> Vec<Pill> {
    let status = &mr.status;
    let mut pills = vec![];
    match status.pipeline.as_str() {
        "" | "none" | "success" => {}
        "failed" => pills.push(pill("bad", "pipeline failed")),
        p @ ("pending" | "running") => pills.push(pill("warn", format!("pipeline {p}"))),
        p => pills.push(pill("neutral", format!("pipeline {p}"))),
    }
    if !status.approvals.approved {
        pills.push(match status.approvals.left {
            Some(left) => pill("warn", format!("{left} approval{} left", plural(left))),
            None => pill("warn", "not approved"),
        });
    }
    let threads = status.unresolved_threads;
    if threads > 0 {
        pills.push(pill("warn", format!("{threads} thread{}", plural(threads))));
    }
    if mr.is_stacked() {
        pills.push(pill("neutral", "stacked"));
    }
    if mr.archived {
        pills.push(pill("neutral", "archived"));
    }
    if status.mergeable == Some(false) && pills.is_empty() && !mr.draft {
        pills.push(pill("neutral", "not mergeable"));
    }
    if mr.draft {
        pills.push(pill("neutral", "draft"));
    }
    pills
}

fn is_ready(mr: &Mr) -> bool {
    problems(mr).is_empty()
}

fn mr_rank(mr: &Mr) -> u8 {
    match (mr.status.pipeline == "failed", is_ready(mr)) {
        (true, _) => 0,
        (false, false) => 1,
        (false, true) => 2,
    }
}

fn act_mrs(snapshot: &Snapshot) -> (Vec<MrView<'_>>, Vec<MrView<'_>>) {
    let owned = snapshot
        .sessions
        .iter()
        .flat_map(|s| s.mrs.iter().map(move |mr| (mr, Some(s.name.as_str()))));
    let unowned = snapshot.unowned_mrs.iter().map(|mr| (mr, None));
    let (mut failing, mut ready) = (vec![], vec![]);
    for (mr, owner) in owned.chain(unowned) {
        if mr.status.pipeline == "failed" && mr.is_actionable() {
            failing.push(MrView {
                owner,
                ..mr_view(mr)
            });
        } else if is_ready(mr) {
            ready.push(MrView {
                owner,
                ..mr_view(mr)
            });
        }
    }
    (failing, ready)
}

fn request_view(request: &ReviewRequest) -> RequestView<'_> {
    RequestView {
        href: link(&request.url),
        label: &request.reference,
        title: &request.title,
        author: &request.author,
        session: request
            .session
            .as_ref()
            .filter(|s| !s.name.is_empty())
            .map(|s| (s.name.as_str(), review_session_pill(s))),
    }
}

fn review_session_pill(session: &Session) -> Pill {
    match session.status.as_deref() {
        Some("done") => pill("ok", "drafts ready"),
        Some("died") => pill("bad", "died"),
        _ if !session.running => pill("neutral", "not running"),
        status => session_status(status),
    }
}

fn mr_view(mr: &Mr) -> MrView<'_> {
    let mut pills = problems(mr);
    if pills.is_empty() {
        pills.push(pill("ok", "ready"));
    }
    MrView {
        href: link(&mr.url),
        label: &mr.reference,
        title: &mr.title,
        pills,
        owner: None,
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

fn session_view<'a>(session: &'a Session, mate: Option<&str>) -> SessionView<'a> {
    let status = session.status.as_deref();
    SessionView {
        name: &session.name,
        kind: Some(session.kind.as_str()).filter(|k| !k.is_empty() && *k != "task"),
        title: session.title.as_deref().filter(|t| !t.is_empty()),
        status: session_status(status),
        stopped: !session.running && status == Some("busy"),
        reports_to: session.reports_to.as_deref().filter(|p| Some(*p) != mate),
        mrs: session.mrs.iter().map(mr_view).collect(),
    }
}

fn is_active(session: &Session) -> bool {
    session.running
        || !session.mrs.is_empty()
        || matches!(session.status.as_deref(), Some("busy" | "waiting" | "died"))
}

fn session_rank(session: &Session) -> u8 {
    match session.status.as_deref() {
        Some("died") => 0,
        Some("waiting") => 1,
        Some("busy") => 2,
        _ => 3,
    }
}

fn session_summary(sessions: &[Session]) -> String {
    let mut parts = vec![sessions.len().to_string()];
    for status in ["busy", "waiting", "died"] {
        let n = sessions
            .iter()
            .filter(|s| s.status.as_deref() == Some(status))
            .count();
        if n > 0 {
            parts.push(format!("{n} {status}"));
        }
    }
    parts.join(" · ")
}

fn sessions_section(snapshot: Option<&Snapshot>) -> String {
    let sessions = snapshot.map(|s| s.sessions.as_slice()).unwrap_or_default();
    let mate = sessions
        .iter()
        .find(|s| s.kind == "mate")
        .map(|s| s.name.as_str());
    let (mut active, idle): (Vec<&Session>, Vec<&Session>) =
        sessions.iter().partition(|s| is_active(s));
    active.sort_by_key(|s| session_rank(s));
    html(SessionsTemplate {
        loaded: snapshot.is_some(),
        summary: session_summary(sessions),
        active: active.into_iter().map(|s| session_view(s, mate)).collect(),
        idle: idle
            .into_iter()
            .map(|s| IdleView {
                name: &s.name,
                title: s.title.as_deref().filter(|t| !t.is_empty()),
            })
            .collect(),
    })
}

fn others_section(snapshot: Option<&Snapshot>) -> String {
    let mut unowned: Vec<&Mr> = snapshot
        .map(|s| s.unowned_mrs.iter().collect())
        .unwrap_or_default();
    unowned.sort_by_key(|mr| mr_rank(mr));
    let views = unowned.into_iter().map(mr_view).collect();
    let (shown, more) = split_rest(views, SHOWN_MRS);
    html(OthersTemplate {
        loaded: snapshot.is_some(),
        shown,
        more,
    })
}

fn todos_section(snapshot: Option<&Snapshot>) -> String {
    let mut todos: Vec<&Todo> = snapshot
        .map(|s| s.todos.iter().collect())
        .unwrap_or_default();
    todos.sort_by_key(|t| t.status != "doing");
    let doing = todos.iter().filter(|t| t.status == "doing").count();
    let summary = match doing {
        0 => todos.len().to_string(),
        n => format!("{} · {n} doing", todos.len()),
    };
    let views = todos
        .into_iter()
        .map(|t| TodoView {
            doing: t.status == "doing",
            text: &t.text,
            due: t.due.as_deref(),
        })
        .collect();
    let (shown, more) = split_rest(views, SHOWN_TODOS);
    html(TodosTemplate {
        loaded: snapshot.is_some(),
        summary,
        shown,
        more,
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
