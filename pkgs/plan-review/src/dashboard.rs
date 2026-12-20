use std::fs;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Mutex, MutexGuard, PoisonError};

use askama::Template;
use serde::{Deserialize, Deserializer};

use crate::ask::Question;
use crate::board::{self, Card, Subject};
use crate::store::Meta;

const STALE_SECS: u64 = 600;
const CLIENT_QUEUE: usize = 16;
const SHOWN_BACKLOG: usize = 10;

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
    #[serde(deserialize_with = "null_default")]
    pub done_sessions: Vec<Session>,
    #[serde(deserialize_with = "null_default")]
    pub done_todos: Vec<Todo>,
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
    pub task: Option<String>,
    pub status_at: Option<f64>,
    #[serde(deserialize_with = "null_default")]
    pub mrs: Vec<Mr>,
    #[serde(deserialize_with = "null_default")]
    pub merged_mrs: Vec<String>,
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

    pub fn is_actionable(&self) -> bool {
        !self.draft && !self.archived && !self.is_stacked()
    }

    pub fn is_ready(&self) -> bool {
        self.is_actionable()
            && self.status.has_passing_pipeline()
            && self.status.approvals.approved
            && self.status.unresolved_threads == 0
            && self.status.mergeable != Some(false)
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

impl MrStatus {
    fn has_passing_pipeline(&self) -> bool {
        matches!(self.pipeline.as_str(), "" | "none" | "success")
    }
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
    #[serde(deserialize_with = "null_default")]
    pub tags: Vec<String>,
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
    pub revision: u64,
    pub questions: Option<Vec<Question>>,
}

impl Waiting {
    pub fn new(id: &str, meta: &Meta, questions: Option<Vec<Question>>) -> Waiting {
        Waiting {
            id: id.to_string(),
            token: meta.token.clone(),
            session: meta.session.clone(),
            title: meta.title.clone(),
            revision: meta.revision,
            questions,
        }
    }
}

pub struct Sections {
    pub waiting: String,
    pub working: String,
    pub backlog: String,
    pub done: String,
    pub usage: String,
    pub status: String,
}

impl Sections {
    pub fn events(&self) -> [(&'static str, &str); 6] {
        [
            ("waiting", &self.waiting),
            ("working", &self.working),
            ("backlog", &self.backlog),
            ("done", &self.done),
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
    pipeline: &'a str,
    dot: &'static str,
    pills: Vec<Pill>,
}

struct Head<'a> {
    href: Option<&'a str>,
    label: Option<&'a str>,
    title: &'a str,
    meta: Option<String>,
    pills: Vec<Pill>,
}

struct MemberView<'a> {
    anchor: Option<String>,
    name: &'a str,
    status: Pill,
    stopped: bool,
    worker: bool,
    since: Option<String>,
}

struct AskedView<'a> {
    waiting: &'a Waiting,
    question: &'a Question,
    id: String,
}

struct CardView<'a> {
    id: &'a str,
    dim: bool,
    whys: Vec<&'static str>,
    head: Head<'a>,
    members: Vec<MemberView<'a>>,
    mrs: Vec<MrView<'a>>,
    merged: Vec<&'a str>,
    plans: Vec<&'a Waiting>,
    asked: Vec<AskedView<'a>>,
}

struct Tile {
    label: &'static str,
    pct: String,
    width: String,
    class: &'static str,
    resets: String,
}

#[derive(Template)]
#[template(path = "column.html")]
struct ColumnTemplate<'a> {
    id: &'static str,
    title: &'static str,
    empty: &'static str,
    count: usize,
    shown: Vec<CardView<'a>>,
    more: Vec<CardView<'a>>,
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
    let board = board::board(snapshot, waiting);
    let loaded = |text: &'static str| {
        if snapshot.is_some() {
            text
        } else {
            "no data yet"
        }
    };
    let column = |id, title, empty, cards: &[Card], limit| {
        column_section(id, title, empty, cards, limit, now)
    };
    Sections {
        waiting: column(
            "waiting",
            "Waiting on you",
            "nothing needs you",
            &board.waiting,
            usize::MAX,
        ),
        working: column(
            "working",
            "Working",
            loaded("nothing running"),
            &board.working,
            usize::MAX,
        ),
        backlog: column(
            "backlog",
            "Backlog",
            loaded("backlog is empty"),
            &board.backlog,
            SHOWN_BACKLOG,
        ),
        done: column(
            "done",
            "Done today",
            loaded("nothing done yet"),
            &board.done,
            usize::MAX,
        ),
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

fn column_section(
    id: &'static str,
    title: &'static str,
    empty: &'static str,
    cards: &[Card],
    limit: usize,
    now: u64,
) -> String {
    let views = cards.iter().map(|card| card_view(card, now)).collect();
    let (shown, more) = split_rest(views, limit);
    html(ColumnTemplate {
        id,
        title,
        empty,
        count: cards.len(),
        shown,
        more,
    })
}

fn card_view<'a>(card: &'a Card, now: u64) -> CardView<'a> {
    CardView {
        id: &card.id,
        dim: card.idle,
        whys: card.why.iter().map(|why| why.label()).collect(),
        head: head(card),
        members: card
            .members
            .iter()
            .map(|member| member_view(member, &card.id, now))
            .collect(),
        mrs: card.mrs().into_iter().map(mr_view).collect(),
        merged: card
            .members
            .iter()
            .flat_map(|member| member.session.merged_mrs.iter())
            .filter_map(|url| link(url))
            .collect(),
        plans: card.plans.clone(),
        asked: card
            .asked
            .iter()
            .map(|asked| AskedView {
                waiting: asked.waiting,
                question: asked.question,
                id: asked.question.id(),
            })
            .collect(),
    }
}

fn plain_head(title: &str) -> Head<'_> {
    Head {
        href: None,
        label: None,
        title,
        meta: None,
        pills: vec![],
    }
}

fn review_session_pill(session: &Session) -> Pill {
    match (session.status.as_deref(), session.running) {
        (Some("done"), _) => pill("ok", "drafts ready"),
        (Some("died"), _) => pill("bad", "died"),
        (_, false) => pill("neutral", "not running"),
        (status, true) => session_status(status),
    }
}

fn head<'a>(card: &Card<'a>) -> Head<'a> {
    match card.subject {
        Subject::Todo(todo) => Head {
            meta: todo.due.as_deref().map(|due| format!("due {due}")),
            pills: (todo.status == "doing")
                .then(|| pill("info", "doing"))
                .into_iter()
                .collect(),
            ..plain_head(&todo.text)
        },
        Subject::Session(session) => plain_head(
            session
                .title
                .as_deref()
                .filter(|title| !title.is_empty())
                .unwrap_or(&session.name),
        ),
        Subject::Mr(mr) => Head {
            href: link(&mr.url),
            label: Some(&mr.reference),
            ..plain_head(&mr.title)
        },
        Subject::Request(request) => Head {
            href: link(&request.url),
            label: Some(&request.reference),
            meta: Some(format!("by {}", request.author)),
            pills: request
                .draft
                .then(|| pill("neutral", "draft"))
                .into_iter()
                .chain(
                    request
                        .session
                        .as_ref()
                        .filter(|_| card.members.is_empty())
                        .map(review_session_pill),
                )
                .collect(),
            ..plain_head(&request.title)
        },
        Subject::Orphan(owner) => plain_head(owner),
    }
}

fn member_view<'a>(member: &board::Member<'a>, card_id: &str, now: u64) -> MemberView<'a> {
    let session = member.session;
    let status = session.status.as_deref();
    MemberView {
        anchor: Some(format!("session-{}", session.name)).filter(|anchor| anchor != card_id),
        name: &session.name,
        status: if member.done {
            pill("ok", "done")
        } else {
            session_status(status)
        },
        stopped: !member.done && !session.running && status == Some("busy"),
        worker: member.worker,
        since: session
            .status_at
            .filter(|_| !member.done)
            .map(|at| format!("for {}", span((now as f64 - at).max(0.0) as u64))),
    }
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
        _ if status.has_passing_pipeline() => {}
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

fn pipeline_dot(pipeline: &str) -> &'static str {
    match pipeline {
        "success" => "ok",
        "failed" => "bad",
        "pending" | "running" => "warn",
        _ => "neutral",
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
        pipeline: &mr.status.pipeline,
        dot: pipeline_dot(&mr.status.pipeline),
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
