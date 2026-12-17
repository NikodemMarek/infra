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
}

#[derive(Clone, Debug, Deserialize)]
pub struct TmItem {
    pub line: u64,
    pub status: String,
    pub description: String,
    pub due: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Todo {
    pub line: u64,
    pub status: String,
    pub text: String,
    pub due: Option<String>,
}

impl From<TmItem> for Todo {
    fn from(item: TmItem) -> Todo {
        Todo {
            line: item.line,
            status: item.status,
            text: item.description,
            due: item.due,
        }
    }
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
    pub mrs: Vec<Mr>,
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
    pub unowned_mrs: Vec<Mr>,
    pub review_requests: Vec<ReviewRequest>,
    pub todos: Vec<Todo>,
    pub errors: Vec<SourceError>,
}

#[derive(Clone, Debug, Default)]
pub struct Input {
    pub sessions: Vec<ListedSession>,
    pub mrs: Vec<Mr>,
    pub requested: Vec<Requested>,
    pub todos: Vec<Todo>,
    pub usage: Option<Usage>,
    pub errors: Vec<SourceError>,
}

fn is_listed(session: &ListedSession) -> bool {
    session.status.as_deref() != Some("done") && session.reaped.is_none()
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
        running: session.running && session.reaped.is_none(),
    })
}

pub fn join(generated_at: u64, input: Input) -> Snapshot {
    let review_requests = input
        .requested
        .into_iter()
        .map(|request| ReviewRequest {
            session: review_session(&input.sessions, &request),
            request,
        })
        .collect();
    let mut listed: Vec<ListedSession> = input.sessions.into_iter().filter(is_listed).collect();
    listed.sort_by(|a, b| a.name.cmp(&b.name));
    let owned: HashSet<&str> = listed
        .iter()
        .flat_map(|session| session.mrs.iter().map(String::as_str))
        .collect();
    let unowned_mrs = input
        .mrs
        .iter()
        .filter(|mr| !owned.contains(mr.url.as_str()))
        .cloned()
        .collect();
    let sessions = listed
        .iter()
        .map(|session| SessionView {
            name: session.name.clone(),
            kind: session.kind.clone(),
            title: session.title.clone(),
            status: session.status.clone(),
            running: session.running,
            reports_to: session.reports_to.clone(),
            mrs: input
                .mrs
                .iter()
                .filter(|mr| session.mrs.contains(&mr.url))
                .cloned()
                .collect(),
        })
        .collect();
    Snapshot {
        generated_at,
        usage: input.usage,
        sessions,
        unowned_mrs,
        review_requests,
        todos: input.todos,
        errors: input.errors,
    }
}
