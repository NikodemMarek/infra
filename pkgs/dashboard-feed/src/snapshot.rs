use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};

pub type Requested = Map<String, Value>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mr {
    pub url: String,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub used_pct: Number,
    pub resets_at: Number,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    pub updated_at: Number,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub five_hour: Option<Window>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seven_day: Option<Window>,
    #[serde(default)]
    pub limited: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limited_until: Option<Number>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ListedSession {
    pub name: String,
    #[serde(default)]
    pub running: bool,
    pub kind: Option<String>,
    pub title: Option<String>,
    pub status: Option<String>,
    pub reports_to: Option<String>,
    #[serde(default)]
    pub mrs: Vec<String>,
    pub reaped: Option<f64>,
    pub url: Option<String>,
    pub status_at: Option<f64>,
    pub task: Option<String>,
    #[serde(default)]
    pub merged_mrs: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct TmItem {
    pub line: u64,
    pub status: String,
    pub description: String,
    pub due: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub done_on: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Todo {
    pub line: u64,
    pub status: String,
    pub text: String,
    pub due: Option<String>,
    pub tags: Vec<String>,
}

impl From<TmItem> for Todo {
    fn from(item: TmItem) -> Todo {
        Todo {
            line: item.line,
            status: item.status,
            text: item.description,
            due: item.due,
            tags: item.tags,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    pub date: String,
    pub start: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SourceError {
    pub source: String,
    pub message: String,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct SessionView {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    pub running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reports_to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_at: Option<f64>,
    pub mrs: Vec<Mr>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub merged_mrs: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ReviewSession {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    pub running: bool,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct ReviewRequest {
    #[serde(flatten)]
    pub request: Requested,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<ReviewSession>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Snapshot {
    pub generated_at: u64,
    pub usage: Option<Usage>,
    pub sessions: Vec<SessionView>,
    pub done_sessions: Vec<SessionView>,
    pub unowned_mrs: Vec<Mr>,
    pub review_requests: Vec<ReviewRequest>,
    pub todos: Vec<Todo>,
    pub done_todos: Vec<Todo>,
    pub errors: Vec<SourceError>,
}

#[derive(Clone, Debug, Default)]
pub struct Input {
    pub sessions: Vec<ListedSession>,
    pub mrs: Vec<Mr>,
    pub requested: Vec<Requested>,
    pub todos: Vec<TmItem>,
    pub usage: Option<Usage>,
    pub errors: Vec<SourceError>,
}

const DONE: &str = "done";

impl Day {
    pub fn local(now: u64) -> Day {
        let time = now as libc::time_t;
        let mut local: libc::tm = unsafe { std::mem::zeroed() };
        unsafe {
            if libc::localtime_r(&time, &mut local).is_null() {
                libc::gmtime_r(&time, &mut local);
            }
        }
        let date = format!(
            "{:04}-{:02}-{:02}",
            local.tm_year + 1900,
            local.tm_mon + 1,
            local.tm_mday
        );
        local.tm_hour = 0;
        local.tm_min = 0;
        local.tm_sec = 0;
        local.tm_isdst = -1;
        let start = u64::try_from(unsafe { libc::mktime(&mut local) }).unwrap_or(now);
        Day { date, start }
    }
}

fn is_running(session: &ListedSession) -> bool {
    session.running && session.reaped.is_none()
}

fn is_listed(session: &ListedSession) -> bool {
    session.status.as_deref() != Some(DONE) && session.reaped.is_none()
}

fn is_done_on(session: &ListedSession, today: &Day) -> bool {
    session.status.as_deref() == Some(DONE)
        && session.status_at.is_some_and(|at| at >= today.start as f64)
}

fn view(session: &ListedSession, mrs: &[Mr]) -> SessionView {
    SessionView {
        name: session.name.clone(),
        kind: session.kind.clone(),
        title: session.title.clone(),
        status: session.status.clone(),
        running: is_running(session),
        reports_to: session.reports_to.clone(),
        task: session.task.clone(),
        status_at: session.status_at,
        mrs: mrs
            .iter()
            .filter(|mr| session.mrs.contains(&mr.url))
            .cloned()
            .collect(),
        merged_mrs: session.merged_mrs.clone(),
    }
}

fn sorted_by_name<'a>(sessions: impl Iterator<Item = &'a ListedSession>) -> Vec<&'a ListedSession> {
    let mut sorted: Vec<&ListedSession> = sessions.collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    sorted
}

fn split_todos(items: Vec<TmItem>, today: &Day) -> (Vec<Todo>, Vec<Todo>) {
    let (finished, open): (Vec<TmItem>, Vec<TmItem>) =
        items.into_iter().partition(|item| item.status == DONE);
    (
        open.into_iter().map(Todo::from).collect(),
        finished
            .into_iter()
            .filter(|item| item.done_on.as_deref() == Some(today.date.as_str()))
            .map(Todo::from)
            .collect(),
    )
}

fn review_session(sessions: &[ListedSession], request: &Requested) -> Option<ReviewSession> {
    let url = request.get("url")?.as_str()?;
    let session = sessions
        .iter()
        .filter(|session| session.url.as_deref() == Some(url))
        .max_by(|a, b| {
            let a_at = a.status_at.unwrap_or(f64::INFINITY);
            let b_at = b.status_at.unwrap_or(f64::INFINITY);
            a_at.total_cmp(&b_at).then_with(|| a.name.cmp(&b.name))
        })?;
    Some(ReviewSession {
        name: session.name.clone(),
        status: session.status.clone(),
        running: is_running(session),
    })
}

pub fn join(generated_at: u64, today: &Day, input: Input) -> Snapshot {
    let review_requests = input
        .requested
        .into_iter()
        .map(|request| ReviewRequest {
            session: review_session(&input.sessions, &request),
            request,
        })
        .collect();
    let listed = sorted_by_name(input.sessions.iter().filter(|s| is_listed(s)));
    let done = sorted_by_name(input.sessions.iter().filter(|s| is_done_on(s, today)));
    let owned: HashSet<&str> = listed
        .iter()
        .chain(done.iter())
        .flat_map(|session| session.mrs.iter().map(String::as_str))
        .collect();
    let unowned_mrs = input
        .mrs
        .iter()
        .filter(|mr| !owned.contains(mr.url.as_str()))
        .cloned()
        .collect();
    let sessions = listed.iter().map(|s| view(s, &input.mrs)).collect();
    let done_sessions = done.iter().map(|s| view(s, &input.mrs)).collect();
    let (todos, done_todos) = split_todos(input.todos, today);
    Snapshot {
        generated_at,
        usage: input.usage,
        sessions,
        done_sessions,
        unowned_mrs,
        review_requests,
        todos,
        done_todos,
        errors: input.errors,
    }
}
