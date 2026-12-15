use std::collections::BTreeMap;
use std::fs;
use std::io;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::store::{oneline, valid_session, write_atomic, Requested, Store};

const TEMPLATE: &str = include_str!("../assets/ask.html");
const PATH: &str = "ask:questions.html";
const TITLE: &str = "Open questions";
const MAX_SESSION: usize = 64;
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Question {
    pub question: String,
    pub session: Option<String>,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub free_text: bool,
}

#[derive(Serialize, Deserialize)]
pub struct Open {
    pub id: String,
    pub question: String,
    pub options: Vec<String>,
    pub free_text: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    questions: Vec<Question>,
}

#[derive(Deserialize)]
pub struct AskRequest {
    pub session: String,
    #[serde(default)]
    pub questions: Vec<Question>,
    #[serde(default)]
    pub remove: Vec<String>,
}

pub fn is_ask(path: &str) -> bool {
    path.starts_with("ask:")
}

pub fn parse(input: &str) -> Result<Vec<Question>, String> {
    let asked: Asked =
        serde_json::from_str(input).map_err(|e| format!("the questions are invalid: {e}"))?;
    if asked.questions.is_empty() {
        return Err("the questions are empty".to_string());
    }
    validate(&asked.questions)?;
    Ok(asked.questions)
}

pub fn validate(questions: &[Question]) -> Result<(), String> {
    for (i, question) in questions.iter().enumerate() {
        let number = i + 1;
        if question.question.trim().is_empty() {
            return Err(format!("question {number} is empty"));
        }
        if question.options.iter().any(|o| o.trim().is_empty()) {
            return Err(format!("question {number} has an empty option"));
        }
        if question.options.is_empty() && !question.free_text {
            return Err(format!(
                "question {number} needs an option or free_text: true"
            ));
        }
        if let Some(session) = &question.session {
            if !valid_session(session) || session.len() > MAX_SESSION {
                return Err(format!(
                    "question {number} has an invalid session (1-{MAX_SESSION} characters of A-Z a-z 0-9 _ . -)"
                ));
            }
        }
    }
    Ok(())
}

impl Question {
    pub fn id(&self) -> String {
        let hash = self.question.trim().bytes().fold(FNV_OFFSET, |hash, b| {
            (hash ^ u64::from(b)).wrapping_mul(FNV_PRIME)
        });
        let hash = format!("{:08x}", hash >> 32);
        match &self.session {
            Some(session) => format!("{session}.{hash}"),
            None => hash,
        }
    }
}

fn answer_id(key: &str) -> &str {
    key.strip_suffix(".text").unwrap_or(key)
}

impl Open {
    pub fn line(&self) -> String {
        let entries: Vec<String> = self
            .options
            .iter()
            .map(|o| oneline(o))
            .chain(self.free_text.then(|| "free text".to_string()))
            .collect();
        format!(
            "{} {} [{}]",
            self.id,
            oneline(&self.question),
            entries.join(" / ")
        )
    }
}

impl From<&Question> for Open {
    fn from(question: &Question) -> Open {
        Open {
            id: question.id(),
            question: question.question.clone(),
            options: question.options.clone(),
            free_text: question.free_text,
        }
    }
}

pub fn open_questions(store: &Store, review: &str) -> Result<Vec<Question>, String> {
    let path = store.questions_path(review);
    match fs::read(&path) {
        Ok(data) => serde_json::from_slice(&data)
            .map_err(|e| format!("cannot parse {}: {e}", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

fn commit(store: &Store, session: &str, questions: &[Question]) -> Result<Requested, String> {
    let json = serde_json::to_vec(questions).map_err(|e| e.to_string())?;
    let requested = store.snapshot_locked(session, PATH, TITLE, page(questions).as_bytes())?;
    write_atomic(&store.questions_path(&requested.review), &json)?;
    Ok(requested)
}

pub fn update(
    store: &Store,
    session: &str,
    asked: Vec<Question>,
    remove: &[String],
) -> Result<(Requested, Vec<Question>, bool), String> {
    let _lock = store.lock()?;
    let existing = store.find(session, PATH)?;
    let before = match &existing {
        Some((review, _)) => open_questions(store, review)?,
        None => vec![],
    };
    let mut after = before.clone();
    for question in asked {
        let id = question.id();
        match after.iter_mut().find(|q| q.id() == id) {
            Some(slot) => *slot = question,
            None => after.push(question),
        }
    }
    after.retain(|q| !remove.contains(&q.id()));
    let added = after
        .iter()
        .any(|q| before.iter().all(|b| b.id() != q.id()));
    match existing {
        Some((review, meta)) if after == before => Ok((
            Requested {
                review,
                revision: meta.revision,
                session: meta.session,
                title: meta.title,
                token: meta.token,
            },
            after,
            false,
        )),
        _ => Ok((commit(store, session, &after)?, after, added)),
    }
}

pub fn keep_open(
    store: &Store,
    review: &str,
    answers: &mut BTreeMap<String, String>,
) -> Result<Vec<String>, String> {
    let open = open_questions(store, review)?;
    answers.retain(|key, value| {
        let Some(question) = open.iter().find(|q| q.id() == answer_id(key)) else {
            return false;
        };
        if key.ends_with(".text") {
            question.free_text
        } else {
            question.options.contains(value)
        }
    });
    let mut answered: Vec<String> = answers
        .keys()
        .map(|key| answer_id(key).to_string())
        .collect();
    answered.sort();
    answered.dedup();
    Ok(answered)
}

/// The caller holds the store lock.
pub fn close(store: &Store, review: &str, answered: &[String]) -> Result<(), String> {
    let meta = store.read_meta(review).ok_or("the review is gone")?;
    let mut questions = open_questions(store, review)?;
    questions.retain(|q| !answered.contains(&q.id()));
    commit(store, &meta.session, &questions).map(|_| ())
}

pub fn events_payload(store: &Store, review: &str) -> Option<(u64, String)> {
    let _lock = store.lock().ok()?;
    let meta = store.read_meta(review)?;
    let questions = open_questions(store, review)
        .map_err(|e| eprintln!("plan-review: warning: {e}"))
        .ok()?;
    let payload = json!({"revision": meta.revision, "cards": cards(&questions)});
    Some((meta.revision, payload.to_string()))
}

fn page(questions: &[Question]) -> String {
    let body: String = if questions.is_empty() {
        "<p class=\"mut\">No open questions.</p>\n".to_string()
    } else {
        cards(questions).into_iter().map(|c| c.html).collect()
    };
    TEMPLATE.replace("{{cards}}", &body)
}

#[derive(Serialize)]
pub struct Card {
    pub id: String,
    pub html: String,
}

pub fn cards(questions: &[Question]) -> Vec<Card> {
    questions
        .iter()
        .map(|question| Card {
            id: question.id(),
            html: card(question),
        })
        .collect()
}

fn card(question: &Question) -> String {
    let id = question.id();
    let mut html = format!(
        "<section class=\"card\" id=\"{id}\" data-label=\"{}\">\n",
        escape(&question.question)
    );
    if let Some(session) = &question.session {
        html.push_str(&format!(
            "<span class=\"pill\">{}</span>\n",
            escape(session)
        ));
    }
    html.push_str(&format!(
        "<p class=\"question\">{}</p>\n",
        escape(&question.question)
    ));
    if !question.options.is_empty() {
        html.push_str("<div class=\"options\">\n");
        for (i, option) in question.options.iter().enumerate() {
            let rec = if i == 0 {
                "<em class=\"rec\">recommended</em>"
            } else {
                ""
            };
            html.push_str(&format!(
                "<label><input type=\"radio\" name=\"{id}\" value=\"{value}\" data-question=\"{id}\"> <span>{value}</span>{rec}</label>\n",
                value = escape(option),
            ));
        }
        html.push_str("</div>\n");
    }
    if question.free_text {
        html.push_str(&format!(
            "<label class=\"free\">Or type your answer<textarea data-question=\"{id}.text\" rows=\"3\"></textarea></label>\n"
        ));
    }
    html.push_str("</section>\n");
    html
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
