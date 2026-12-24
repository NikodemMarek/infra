use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::ask::{self, AskRequest, Open, Question};
use crate::dashboard::{self, Event, Snapshot, Waiting};
use crate::render::render;
use crate::store::{
    addr, clean_title, now, origins, valid_id, valid_session, write_private, Meta, Requested,
    Store, MAX_HTML,
};

const PANEL: &str = include_str!("../assets/panel.html");
const OVERLAY: &str = include_str!("../assets/overlay.js");
const HTMX: &str = include_str!("../assets/htmx.min.js");
const HTMX_SSE: &str = include_str!("../assets/htmx-ext-sse.js");
const DASHBOARD_JS: &str = include_str!("../assets/dashboard.js");
const MANIFEST: &str = include_str!("../assets/manifest.webmanifest");
const ICON_192: &[u8] = include_bytes!("../assets/icon-192.png");
const ICON_512: &[u8] = include_bytes!("../assets/icon-512.png");

const JAVASCRIPT: &str = "application/javascript";

const MAX_BODY: usize = 1_048_576;
const MAX_PUBLISH_BODY: usize = 8_388_608;
const MAX_DASHBOARD_BODY: usize = 2_097_152;
const MAX_ACTION_BODY: usize = 65_536;
const MAX_TELL_CHARS: usize = 8000;
const MAX_STREAMS: usize = 32;
const PING_EVERY: Duration = Duration::from_secs(15);
const KEEP_ALIVE: Duration = Duration::from_secs(30);
const TICK: Duration = Duration::from_secs(30);
const EVENTS_HEAD: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\nReferrer-Policy: same-origin\r\nX-Content-Type-Options: nosniff\r\n\r\n";

const PANEL_CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; frame-src 'self'; img-src 'self'; manifest-src 'self'; frame-ancestors 'self'";
const ARTIFACT_CSP: &str = "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:";
const DASHBOARD_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; manifest-src 'self'; frame-ancestors 'none'";

pub struct Request {
    pub method: String,
    pub url: String,
    pub host: Option<String>,
    pub origin: Option<String>,
    pub body: Vec<u8>,
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    fn new(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Response {
        let header = |name: &str, value: &str| (name.to_string(), value.to_string());
        Response {
            status,
            headers: vec![
                header("Content-Type", content_type),
                header("Cache-Control", "no-store"),
                header("Referrer-Policy", "same-origin"),
                header("X-Content-Type-Options", "nosniff"),
            ],
            body: body.into(),
        }
    }

    fn csp(mut self, policy: &str) -> Response {
        self.headers
            .push(("Content-Security-Policy".to_string(), policy.to_string()));
        self
    }
}

fn error(status: u16, message: &str) -> Response {
    Response::new(
        status,
        "application/json",
        json!({"error": message}).to_string(),
    )
}

fn not_found() -> Response {
    error(404, "not found")
}

pub enum Outcome {
    Response(Response),
    Events(String),
}

impl From<Response> for Outcome {
    fn from(response: Response) -> Outcome {
        Outcome::Response(response)
    }
}

enum Route<'a> {
    Panel(&'a str),
    Events(&'a str),
    Artifact(&'a str, u64),
    Submit(&'a str, &'a str),
}

impl<'a> Route<'a> {
    fn parse(method: &str, path: &'a str) -> Option<Route<'a>> {
        let parts: Vec<&str> = path.strip_prefix("/r/")?.split('/').collect();
        match (method, parts.as_slice()) {
            ("GET", &[id]) => Some(Route::Panel(id)),
            ("GET", &[id, "events"]) => Some(Route::Events(id)),
            ("GET", &[id, n]) => Some(Route::Artifact(id, revision(n)?)),
            ("POST", &[id, n, "submit"]) => Some(Route::Submit(id, n)),
            _ => None,
        }
    }
}

fn revision(s: &str) -> Option<u64> {
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok().filter(|&n| n >= 1)
}

fn query_token(query: &str) -> Option<&str> {
    query.split('&').find_map(|pair| pair.strip_prefix("t="))
}

fn same_token(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0, |acc, (x, y)| acc | (x ^ y))
            == 0
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Cell {
    pub(crate) table: String,
    pub(crate) row: String,
    pub(crate) col: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Note {
    pub(crate) selector: String,
    pub(crate) excerpt: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub(crate) cell: Option<Cell>,
    pub(crate) text: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Submission {
    pub(crate) notes: Vec<Note>,
    pub(crate) answers: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) labels: BTreeMap<String, String>,
    pub(crate) message: String,
}

impl Submission {
    fn valid(&self) -> bool {
        self.notes.iter().all(|n| !n.text.trim().is_empty())
            && self.answers.keys().all(|k| valid_answer_key(k))
            && self.labels.keys().all(|k| valid_answer_key(k))
    }

    fn is_empty(&self) -> bool {
        self.notes.is_empty() && self.answers.is_empty() && self.message.trim().is_empty()
    }
}

fn valid_answer_key(key: &str) -> bool {
    (1..=100).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

#[derive(Serialize)]
struct Feedback<'a> {
    review: &'a str,
    revision: u64,
    session: &'a str,
    title: &'a str,
    path: &'a str,
    submitted: u64,
    #[serde(flatten)]
    submission: &'a Submission,
}

pub fn handle(
    store: &Store,
    origins: &[String],
    req: &Request,
    publish: &mut dyn FnMut(&str, &Value) -> Result<(), String>,
) -> Outcome {
    let Some(origin) = request_origin(origins, req.host.as_deref()) else {
        return error(403, "forbidden").into();
    };
    let (path, query) = req.url.split_once('?').unwrap_or((&req.url, ""));
    if let Some(api) = path.strip_prefix("/api/") {
        return handle_api(store, &origins[0], req, api, query, publish).into();
    }
    if req.method == "POST" && path == "/action" {
        return action(req, origin, publish).into();
    }
    if req.method == "GET" {
        match path {
            "/" => return dashboard_page(store).into(),
            "/assets/htmx.min.js" => return asset(JAVASCRIPT, HTMX).into(),
            "/assets/htmx-ext-sse.js" => return asset(JAVASCRIPT, HTMX_SSE).into(),
            "/assets/dashboard.js" => return asset(JAVASCRIPT, DASHBOARD_JS).into(),
            "/manifest.webmanifest" => return asset("application/manifest+json", MANIFEST).into(),
            "/assets/icon-192.png" => return asset("image/png", ICON_192).into(),
            "/assets/icon-512.png" => return asset("image/png", ICON_512).into(),
            _ => {}
        }
    }
    let Some(route) = Route::parse(&req.method, path) else {
        return not_found().into();
    };
    if matches!(route, Route::Submit(..)) && req.origin.as_deref() != Some(origin) {
        return error(403, "forbidden").into();
    }
    let (Route::Panel(id) | Route::Events(id) | Route::Artifact(id, _) | Route::Submit(id, _)) =
        route;
    let Some(meta) = valid_id(id)
        .then(|| store.read_meta(id))
        .flatten()
        .filter(|m| query_token(query).is_some_and(|t| same_token(t, &m.token)))
    else {
        return not_found().into();
    };
    let dir = store.root.join(id);
    let response = match route {
        Route::Panel(_) => panel(store, id, &meta),
        Route::Events(_) if ask::is_ask(&meta.path) => return Outcome::Events(id.to_string()),
        Route::Events(_) => not_found(),
        Route::Artifact(_, n) => match fs::read(dir.join(format!("r{n}.html"))) {
            Ok(html) => Response::new(200, "text/html; charset=utf-8", inject(&html, origin))
                .csp(ARTIFACT_CSP),
            Err(_) => not_found(),
        },
        Route::Submit(_, n) => {
            match revision(n).filter(|n| dir.join(format!("r{n}.html")).exists()) {
                Some(n) => submit(store, id, n, &req.body, publish),
                None => not_found(),
            }
        }
    };
    response.into()
}

fn handle_api(
    store: &Store,
    link_origin: &str,
    req: &Request,
    api: &str,
    query: &str,
    publish: &mut dyn FnMut(&str, &Value) -> Result<(), String>,
) -> Response {
    if req.origin.is_some() {
        return error(403, "forbidden");
    }
    let parts: Vec<&str> = api.split('/').collect();
    match (req.method.as_str(), parts.as_slice()) {
        ("POST", &["publish"]) => publish_review(store, link_origin, &req.body, publish),
        ("POST", &["ask"]) => ask_questions(store, link_origin, &req.body, publish),
        ("POST", &["dashboard"]) => post_dashboard(store, &req.body),
        ("GET", &["dashboard"]) => get_dashboard(store),
        ("GET", &["reviews"]) => reviews(store, link_origin),
        ("GET", &["outbox"]) => outbox(store, query),
        ("GET", &["feedback", id, n]) => feedback(store, id, n),
        _ => not_found(),
    }
}

#[derive(Deserialize)]
struct PublishRequest {
    session: String,
    path: String,
    title: String,
    html: String,
}

fn publish_review(
    store: &Store,
    link_origin: &str,
    body: &[u8],
    publish: &mut dyn FnMut(&str, &Value) -> Result<(), String>,
) -> Response {
    if body.len() > MAX_PUBLISH_BODY {
        return error(413, &format!("the plan is larger than {MAX_HTML} bytes"));
    }
    let Ok(plan) = serde_json::from_slice::<PublishRequest>(body) else {
        return error(400, "the request is malformed");
    };
    if !valid_session(&plan.session) {
        return error(400, "$AGENT_SESSION is unset or not a valid session name");
    }
    if !plan.path.ends_with(".html") {
        return error(400, "the file must end in .html");
    }
    let title = clean_title(&plan.title);
    if title.is_empty() {
        return error(400, "the title is empty");
    }
    if plan.html.len() as u64 > MAX_HTML {
        return error(413, &format!("the plan is larger than {MAX_HTML} bytes"));
    }
    let requested = match store.snapshot(&plan.session, &plan.path, &title, plan.html.as_bytes()) {
        Ok(requested) => requested,
        Err(e) => return error(500, &e),
    };
    refresh(store);
    let url = review_url(link_origin, &requested);
    if let Err(e) = request_review(&requested, &url, publish) {
        return error(
            502,
            &format!(
                "{e} (the snapshot r{} is kept, publish again for the next revision)",
                requested.revision
            ),
        );
    }
    let answer = json!({
        "review": requested.review,
        "revision": requested.revision,
        "token": requested.token,
        "url": url,
    });
    Response::new(200, "application/json", answer.to_string())
}

fn review_url(origin: &str, requested: &Requested) -> String {
    format!("{origin}/r/{}?t={}", requested.review, requested.token)
}

fn request_review(
    requested: &Requested,
    url: &str,
    publish: &mut dyn FnMut(&str, &Value) -> Result<(), String>,
) -> Result<(), String> {
    let mut payload = serde_json::to_value(requested).map_err(|e| e.to_string())?;
    payload["url"] = json!(url);
    publish("review.requested", &payload)
}

fn ask_questions(
    store: &Store,
    link_origin: &str,
    body: &[u8],
    publish: &mut dyn FnMut(&str, &Value) -> Result<(), String>,
) -> Response {
    if body.len() > MAX_BODY {
        return error(413, "the questions are too large");
    }
    let Ok(request) = serde_json::from_slice::<AskRequest>(body) else {
        return error(400, "the request is malformed");
    };
    if !valid_session(&request.session) {
        return error(400, "$AGENT_SESSION is unset or not a valid session name");
    }
    if let Err(e) = ask::validate(&request.questions) {
        return error(400, &e);
    }
    let ids: Vec<String> = request.questions.iter().map(Question::id).collect();
    let updated = ask::update(store, &request.session, request.questions, &request.remove);
    let (requested, open, added) = match updated {
        Ok(updated) => updated,
        Err(e) => return error(500, &e),
    };
    refresh(store);
    let url = review_url(link_origin, &requested);
    if added {
        if let Err(e) = request_review(&requested, &url, publish) {
            return error(
                502,
                &format!(
                    "{e} (the questions are on the page but the user was not notified; asking again will not notify them)"
                ),
            );
        }
    }
    let answer = json!({
        "review": requested.review,
        "revision": requested.revision,
        "token": requested.token,
        "url": url,
        "ids": ids,
        "questions": open.iter().map(Open::from).collect::<Vec<_>>(),
    });
    Response::new(200, "application/json", answer.to_string())
}

fn post_dashboard(store: &Store, body: &[u8]) -> Response {
    if body.len() > MAX_DASHBOARD_BODY {
        return error(413, "the snapshot is too large");
    }
    let Ok(snapshot) = serde_json::from_slice::<Snapshot>(body) else {
        return error(400, "the snapshot is malformed");
    };
    if let Err(e) = store.store_dashboard(snapshot, body) {
        return error(500, &e);
    }
    refresh(store);
    Response::new(204, "application/json", "")
}

fn get_dashboard(store: &Store) -> Response {
    match store.dashboard.raw() {
        Some(raw) => Response::new(200, "application/json", raw),
        None => not_found(),
    }
}

fn waiting(store: &Store) -> Vec<Waiting> {
    store
        .open()
        .unwrap_or_else(|e| {
            eprintln!("dashboard: warning: {e}");
            vec![]
        })
        .iter()
        .filter_map(|(id, meta)| {
            if !ask::is_ask(&meta.path) {
                return Some(Waiting::new(id, meta, None));
            }
            let questions = ask::open_questions(store, id)
                .map_err(|e| eprintln!("dashboard: warning: {e}"))
                .ok()
                .filter(|questions| !questions.is_empty())?;
            Some(Waiting::new(id, meta, Some(questions)))
        })
        .collect()
}

fn refresh(store: &Store) {
    store.dashboard.refresh(&waiting(store), now());
}

fn dashboard_page(store: &Store) -> Response {
    let sections = store.dashboard.sections(&waiting(store), now());
    Response::new(200, "text/html; charset=utf-8", dashboard::page(&sections)).csp(DASHBOARD_CSP)
}

fn fragment(status: u16, html: String) -> Response {
    Response::new(status, "text/html; charset=utf-8", html)
}

fn form_fields(body: &[u8]) -> Option<BTreeMap<String, String>> {
    let decode = |s: &str| {
        percent_decode_str(&s.replace('+', " "))
            .decode_utf8()
            .ok()
            .map(Cow::into_owned)
    };
    std::str::from_utf8(body)
        .ok()?
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            Some((decode(name)?, decode(value)?))
        })
        .collect()
}

fn action(
    req: &Request,
    origin: &str,
    publish: &mut dyn FnMut(&str, &Value) -> Result<(), String>,
) -> Response {
    if req.origin.as_deref() != Some(origin) {
        return error(403, "forbidden");
    }
    if req.body.len() > MAX_ACTION_BODY {
        return fragment(
            413,
            dashboard::status_pill("bad", "the request is too large"),
        );
    }
    let fields = form_fields(&req.body).unwrap_or_default();
    let field = |name: &str| fields.get(name).map_or("", String::as_str);
    match field("kind") {
        "tell" => tell(field("text"), publish),
        _ => fragment(400, dashboard::status_pill("bad", "unknown action")),
    }
}

fn tell(text: &str, publish: &mut dyn FnMut(&str, &Value) -> Result<(), String>) -> Response {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > MAX_TELL_CHARS {
        let note = format!("the message needs 1 to {MAX_TELL_CHARS} characters");
        return fragment(400, dashboard::tell_form(text, Some(("bad", &note))));
    }
    match publish("mate.task", &json!({"prompt": text, "images": []})) {
        Ok(()) => fragment(
            200,
            dashboard::tell_form("", Some(("ok", "Sent to the mate."))),
        ),
        Err(e) => {
            let note = format!("could not send: {e}");
            fragment(502, dashboard::tell_form(text, Some(("bad", &note))))
        }
    }
}

fn asset(content_type: &str, body: impl Into<Vec<u8>>) -> Response {
    Response::new(200, content_type, body)
}

fn reviews(store: &Store, link_origin: &str) -> Response {
    match store.list(link_origin) {
        Ok(lines) => Response::new(200, "text/plain; charset=utf-8", lines),
        Err(e) => error(500, &e),
    }
}

fn outbox(store: &Store, query: &str) -> Response {
    let after = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("after="))
        .map(|after| after.parse::<u64>());
    let Ok(after) = after.transpose() else {
        return error(400, "after must be a number");
    };
    match store
        .outbox_page(after)
        .and_then(|page| serde_json::to_string(&page).map_err(|e| e.to_string()))
    {
        Ok(body) => Response::new(200, "application/json", body),
        Err(e) => error(500, &e),
    }
}

fn feedback(store: &Store, id: &str, n: &str) -> Response {
    let Some(n) = revision(n).filter(|_| valid_id(id)) else {
        return not_found();
    };
    let Some(meta) = store.read_meta(id) else {
        return not_found();
    };
    let Some(submission) = fs::read(store.feedback_path(id, n))
        .ok()
        .and_then(|data| serde_json::from_slice::<Submission>(&data).ok())
    else {
        return not_found();
    };
    let text = render(n, &meta, &submission);
    Response::new(
        200,
        "application/json",
        json!({"to": meta.session, "text": text}).to_string(),
    )
}

fn panel(store: &Store, id: &str, meta: &Meta) -> Response {
    let sent = !ask::is_ask(&meta.path) && store.feedback_path(id, meta.revision).exists();
    let previous = (meta.revision > 1)
        .then(|| fs::read(store.feedback_path(id, meta.revision - 1)).ok())
        .flatten()
        .and_then(|data| serde_json::from_slice::<Submission>(&data).ok());
    let data = json!({
        "id": id,
        "token": meta.token,
        "revision": meta.revision,
        "title": meta.title,
        "session": meta.session,
        "path": meta.path,
        "sent": sent,
        "previous": previous,
    });
    let iframe = format!(
        r#"<iframe sandbox="allow-scripts" src="/r/{id}/{}?t={}"></iframe>"#,
        meta.revision, meta.token
    );
    let page = PANEL
        .replace("{{iframe}}", &iframe)
        .replace("{{review}}", &data.to_string().replace('<', "\\u003c"));
    Response::new(200, "text/html; charset=utf-8", page).csp(PANEL_CSP)
}

fn inject(html: &[u8], origin: &str) -> Vec<u8> {
    let at = html
        .windows(7)
        .rposition(|w| w.eq_ignore_ascii_case(b"</body>"))
        .unwrap_or(html.len());
    let mut out = html[..at].to_vec();
    let overlay = OVERLAY.replace("{{origin}}", origin);
    out.extend_from_slice(format!("<script data-dashboard>{overlay}</script>").as_bytes());
    out.extend_from_slice(&html[at..]);
    out
}

fn submit(
    store: &Store,
    id: &str,
    n: u64,
    body: &[u8],
    publish: &mut dyn FnMut(&str, &Value) -> Result<(), String>,
) -> Response {
    if body.len() > MAX_BODY {
        return error(413, "the feedback is too large");
    }
    let _lock = match store.lock() {
        Ok(lock) => lock,
        Err(e) => return error(500, &e),
    };
    let saved = match save(store, id, n, body) {
        Ok(saved) => saved,
        Err(response) => return response,
    };
    let event = json!({"review": id, "revision": saved.revision});
    if let Err(e) = publish("review.submitted", &event) {
        let _ = fs::remove_file(&saved.file);
        return error(502, &format!("the session could not be notified: {e}"));
    }
    if let Some(answered) = &saved.answered {
        if let Err(e) = ask::close(store, id, answered) {
            eprintln!("dashboard: warning: cannot close the answered questions of {id}: {e}");
        }
    }
    refresh(store);
    Response::new(200, "application/json", json!({"ok": true}).to_string())
}

struct Saved {
    file: PathBuf,
    revision: u64,
    answered: Option<Vec<String>>,
}

fn save(store: &Store, id: &str, n: u64, body: &[u8]) -> Result<Saved, Response> {
    let meta = store.read_meta(id).ok_or_else(not_found)?;
    let asked = ask::is_ask(&meta.path);
    let file = store.feedback_path(id, meta.revision);
    if !asked {
        if n != meta.revision {
            return Err(error(409, "a newer revision exists"));
        }
        if file.exists() {
            return Err(error(409, "already sent"));
        }
    }
    let mut submission: Submission = serde_json::from_slice(body)
        .ok()
        .filter(Submission::valid)
        .ok_or_else(|| error(400, "the feedback is malformed"))?;
    let answered = if asked {
        submission
            .answers
            .retain(|_, value| !value.trim().is_empty());
        if submission.is_empty() {
            return Err(error(400, "nothing to send"));
        }
        Some(ask::keep_open(store, id, &mut submission.answers).map_err(|e| error(500, &e))?)
    } else {
        None
    };
    submission
        .labels
        .retain(|key, _| submission.answers.contains_key(key));
    if submission.is_empty() {
        return Err(if asked {
            error(409, "these questions are already answered")
        } else {
            error(400, "nothing to send")
        });
    }
    let feedback = Feedback {
        review: id,
        revision: meta.revision,
        session: &meta.session,
        title: &meta.title,
        path: &meta.path,
        submitted: now(),
        submission: &submission,
    };
    let json = serde_json::to_vec(&feedback).map_err(|e| error(500, &e.to_string()))?;
    write_private(&file, &json).map_err(|e| error(500, &e))?;
    Ok(Saved {
        file,
        revision: meta.revision,
        answered,
    })
}

fn stream(store: &Store, review: &str, mut out: impl Write) -> io::Result<()> {
    out.write_all(EVENTS_HEAD.as_bytes())?;
    let mut sent = None;
    let mut failing = false;
    let mut generation = store.generation();
    loop {
        match ask::events_payload(store, review) {
            Some((revision, data)) => {
                failing = false;
                if sent != Some(revision) {
                    write!(out, "event: questions\ndata: {data}\n\n")?;
                    sent = Some(revision);
                }
            }
            None if !failing => {
                failing = true;
                eprintln!("dashboard: warning: no questions state for {review}, retrying");
            }
            None => {}
        }
        out.flush()?;
        let (next, timed_out) = store.wait_change(generation, PING_EVERY);
        generation = next;
        if timed_out {
            out.write_all(b": ping\n\n")?;
        }
    }
}

struct StreamSlot<'a>(&'a AtomicUsize);

impl<'a> StreamSlot<'a> {
    fn take(streams: &'a AtomicUsize) -> StreamSlot<'a> {
        streams.fetch_add(1, Ordering::SeqCst);
        StreamSlot(streams)
    }
}

impl Drop for StreamSlot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn request_origin<'a>(origins: &'a [String], host: Option<&str>) -> Option<&'a str> {
    let host = host?;
    origins.iter().map(String::as_str).find(|origin| {
        origin
            .split_once("://")
            .is_some_and(|(_, authority)| authority.eq_ignore_ascii_case(host))
    })
}

fn is_events(req: &Request) -> bool {
    req.method == "GET" && req.url.split('?').next() == Some("/events")
}

fn dashboard_stream(request: tiny_http::Request, events: Receiver<Event>) {
    let mut writer = request.into_writer();
    let mut send = |chunk: &str| {
        writer
            .write_all(chunk.as_bytes())
            .and_then(|()| writer.flush())
    };
    if send(EVENTS_HEAD).is_err() {
        return;
    }
    loop {
        let chunk = match events.recv_timeout(KEEP_ALIVE) {
            Ok((name, html)) => dashboard::frame(name, &html),
            Err(RecvTimeoutError::Timeout) => ": keep-alive\n\n".to_string(),
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if send(&chunk).is_err() {
            return;
        }
    }
}

fn answer<'scope, 'env>(
    store: &'env Store,
    origins: &'env [String],
    mut request: tiny_http::Request,
    scope: &'scope thread::Scope<'scope, 'env>,
    streams: &'env AtomicUsize,
) {
    let header = |name: &'static str| {
        request
            .headers()
            .iter()
            .find(|h| h.field.equiv(name))
            .map(|h| h.value.as_str().to_string())
    };
    let mut req = Request {
        method: request.method().as_str().to_string(),
        url: request.url().to_string(),
        host: header("Host"),
        origin: header("Origin"),
        body: Vec::new(),
    };
    if is_events(&req) && request_origin(origins, req.host.as_deref()).is_some() {
        let events = store.dashboard.hub.subscribe();
        thread::spawn(move || dashboard_stream(request, events));
        return;
    }
    let read = request
        .as_reader()
        .take(MAX_PUBLISH_BODY as u64 + 1)
        .read_to_end(&mut req.body);
    let outcome = match read {
        Ok(_) => handle(store, origins, &req, &mut |kind, payload| {
            store.append_outbox(kind, payload)
        }),
        Err(_) => error(400, "the request body could not be read").into(),
    };
    let response = match outcome {
        Outcome::Response(response) => response,
        Outcome::Events(_) if streams.load(Ordering::SeqCst) >= MAX_STREAMS => {
            error(503, "too many open event streams")
        }
        Outcome::Events(review) => {
            let slot = StreamSlot::take(streams);
            scope.spawn(move || {
                let _slot = slot;
                let _ = stream(store, &review, request.into_writer());
            });
            return;
        }
    };
    let mut reply = tiny_http::Response::from_data(response.body).with_status_code(response.status);
    for (name, value) in response.headers {
        if let Ok(header) = tiny_http::Header::from_bytes(name, value) {
            reply.add_header(header);
        }
    }
    if let Err(e) = request.respond(reply) {
        eprintln!("dashboard: warning: cannot respond: {e}");
    }
}

pub fn serve(store: &Store) -> Result<(), String> {
    let origins = origins()?;
    let addr = addr();
    let server = tiny_http::Server::http(&addr).map_err(|e| format!("cannot bind {addr}: {e}"))?;
    eprintln!("dashboard: listening on {addr}");
    let streams = &AtomicUsize::new(0);
    refresh(store);
    let mut refreshed = Instant::now();
    thread::scope(|scope| loop {
        if refreshed.elapsed() >= TICK {
            refresh(store);
            refreshed = Instant::now();
        }
        match server.recv_timeout(TICK) {
            Ok(Some(request)) => answer(store, &origins, request, scope, streams),
            Ok(None) => {}
            Err(e) => return Err(format!("cannot accept requests: {e}")),
        }
    })
}

#[cfg(test)]
#[path = "../tests/unit/server.rs"]
mod tests;
