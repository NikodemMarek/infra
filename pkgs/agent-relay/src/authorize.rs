use std::iter;

use serde_json::Value;

pub const STDIN_MARKER: &str = "-";

const REPORTABLE_STATES: [&str; 4] = ["busy", "idle", "waiting", "limited"];
const STATUS_FLAGS: [&str; 2] = ["--waiting-for", "--cache-expires-at"];
const SET_FLAGS: [&str; 2] = ["--title", "--mr"];
const WAITING_EVENT: &str = "claude.waiting";

type Lookup<'a> = &'a dyn Fn(&str) -> Option<Peer>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Program {
    Jw,
    PlanReview,
    EventPub,
}

impl Program {
    const ALL: [Program; 3] = [Program::Jw, Program::PlanReview, Program::EventPub];

    fn parse(name: &str) -> Option<Program> {
        Program::ALL
            .into_iter()
            .find(|program| program.name() == name)
    }

    pub fn name(self) -> &'static str {
        match self {
            Program::Jw => "jw",
            Program::PlanReview => "plan-review",
            Program::EventPub => "event-pub",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub reports_to: Option<String>,
    pub mate: bool,
    pub agent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListFilter {
    SelfOrReportsTo(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forward {
    pub program: Program,
    pub argv: Vec<String>,
    pub stdin: String,
    pub stdin_file: bool,
    pub keep_line: Option<ListFilter>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Denied {
    Command(String),
    Session(String),
    Path(String),
    Body(String),
}

impl Denied {
    pub fn reason(&self) -> &str {
        match self {
            Denied::Command(reason)
            | Denied::Session(reason)
            | Denied::Path(reason)
            | Denied::Body(reason) => reason,
        }
    }
}

pub fn authorize(
    session: &str,
    program: &str,
    argv: &[String],
    stdin: &str,
    lookup: &dyn Fn(&str) -> Option<Peer>,
) -> Result<Forward, Denied> {
    let words: Vec<&str> = argv.iter().map(String::as_str).collect();
    match Program::parse(program) {
        Some(Program::Jw) => jw(session, &words, stdin, lookup),
        Some(Program::PlanReview) => plan_review(&words, stdin),
        Some(Program::EventPub) => event_pub(session, &words, stdin),
        None => Err(not_allowed(program, &[])),
    }
}

pub fn is_value(word: &str) -> bool {
    !word.starts_with('-')
}

fn forward(program: Program, argv: Vec<String>, stdin: &str) -> Forward {
    Forward {
        program,
        argv,
        stdin: stdin.to_string(),
        stdin_file: false,
        keep_line: None,
    }
}

fn owned(words: &[&str]) -> Vec<String> {
    words.iter().copied().map(str::to_string).collect()
}

fn not_allowed(program: &str, words: &[&str]) -> Denied {
    let head: Vec<&str> = iter::once(program)
        .chain(words.iter().copied().take(2))
        .collect();
    Denied::Command(format!("{} is not allowed", head.join(" ")))
}

fn not_yours(target: &str) -> Denied {
    Denied::Session(format!(
        "{target} is not this session or one that reports to it"
    ))
}

fn reports_to(child: &str, parent: &str, lookup: Lookup) -> bool {
    lookup(child).is_some_and(|peer| peer.reports_to.as_deref() == Some(parent))
}

fn reachable(session: &str, target: &str, lookup: Lookup) -> Result<(), Denied> {
    if target == session || reports_to(target, session, lookup) {
        Ok(())
    } else {
        Err(not_yours(target))
    }
}

fn is_mate(name: &str, lookup: Lookup) -> bool {
    lookup(name).is_some_and(|peer| peer.mate)
}

fn may_message(session: &str, target: &str, lookup: Lookup) -> bool {
    is_value(target)
        && (reports_to(session, target, lookup)
            || reports_to(target, session, lookup)
            || is_mate(target, lookup))
}

fn flag_pairs(flags: &[&str], allowed: &[&str]) -> bool {
    flags
        .chunks(2)
        .all(|pair| matches!(pair, [flag, value] if allowed.contains(flag) && is_value(value)))
}

fn jw(session: &str, words: &[&str], stdin: &str, lookup: Lookup) -> Result<Forward, Denied> {
    let pass = |argv: Vec<String>| forward(Program::Jw, argv, stdin);
    match words {
        ["session", "status", state, flags @ ..]
            if REPORTABLE_STATES.contains(state) && flag_pairs(flags, &STATUS_FLAGS) =>
        {
            Ok(pass(owned(words)))
        }
        ["session", "status", ..] => Err(Denied::Command(
            "jw session status takes busy, idle, waiting or limited with --waiting-for and --cache-expires-at"
                .to_string(),
        )),
        ["session", "get"] => Ok(pass(owned(&["session", "get", "-s", session]))),
        ["session", "get", "-s", target] => {
            reachable(session, target, lookup).map(|()| pass(owned(words)))
        }
        ["session", "set", flags @ ..] => set_args(session, flags)
            .map(|kept| pass([owned(&["session", "set"]), kept].concat())),
        ["session", "list", ..] => Ok(Forward {
            keep_line: Some(ListFilter::SelfOrReportsTo(session.to_string())),
            ..pass(owned(&["session", "list"]))
        }),
        ["session", "results"] => Ok(pass(owned(&["session", "results", "-s", session]))),
        ["session", "results", "-s", target] => {
            reachable(session, target, lookup).map(|()| pass(owned(words)))
        }
        ["session", "ack", child, _] if reports_to(child, session, lookup) => {
            Ok(pass(owned(words)))
        }
        ["session", "ack", child, _] => Err(not_yours(child)),
        ["session", "take", rest @ ..] => take_args(session, rest, lookup).map(pass),
        ["agent", rest @ ..] => agent_args(session, rest, lookup).map(pass),
        ["done"] => Ok(pass(owned(words))),
        ["msg", rest @ ..] => msg(session, rest, lookup).map(pass),
        _ => Err(not_allowed(Program::Jw.name(), words)),
    }
}

fn coordinator(session: &str, lookup: Lookup) -> Result<(), Denied> {
    match lookup(session) {
        Some(Peer { agent: None, .. }) => Ok(()),
        _ => Err(Denied::Session(format!(
            "{session} is not a coordinator: only coordinators start and take workers"
        ))),
    }
}

fn start_args(session: &str, agent: &str, revision: &[&str], brief: &[&str]) -> Vec<String> {
    [
        owned(&["agent", "--agent", agent, "--reports-to", session]),
        owned(revision),
        owned(&["--"]),
        owned(brief),
    ]
    .concat()
}

fn agent_args(session: &str, words: &[&str], lookup: Lookup) -> Result<Vec<String>, Denied> {
    coordinator(session, lookup)?;
    match words {
        ["--agent", agent, "-r", revision, "--", brief @ ..]
            if is_value(agent) && is_value(revision) && !brief.is_empty() =>
        {
            Ok(start_args(session, agent, &["-r", *revision], brief))
        }
        ["--agent", agent, "--", brief @ ..] if is_value(agent) && !brief.is_empty() => {
            Ok(start_args(session, agent, &[], brief))
        }
        _ => Err(Denied::Command(
            "jw agent takes --agent NAME, optionally -r REV, then -- and the brief".to_string(),
        )),
    }
}

fn take_args(session: &str, words: &[&str], lookup: Lookup) -> Result<Vec<String>, Denied> {
    coordinator(session, lookup)?;
    let (flags, child) = match words {
        ["--discard", child] => (vec!["--discard"], *child),
        [child] => (vec![], *child),
        _ => {
            return Err(Denied::Command(
                "jw session take takes [--discard] and a session name".to_string(),
            ))
        }
    };
    if is_value(child) && reports_to(child, session, lookup) {
        Ok([owned(&["session", "take"]), owned(&flags), owned(&[child])].concat())
    } else {
        Err(not_yours(child))
    }
}

fn set_args(session: &str, flags: &[&str]) -> Result<Vec<String>, Denied> {
    flags
        .chunks(2)
        .map(|pair| match pair {
            ["-s", target] if *target == session => Ok(vec![]),
            ["-s", target] => Err(Denied::Session(format!(
                "jw session set -s {target}: only the record of {session} can be set"
            ))),
            [flag, value] if SET_FLAGS.contains(flag) && is_value(value) => Ok(owned(pair)),
            _ => Err(Denied::Command(
                "jw session set takes only -s, --title and --mr, each with a value not starting with -"
                    .to_string(),
            )),
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|kept| kept.concat())
}

fn msg(session: &str, words: &[&str], lookup: Lookup) -> Result<Vec<String>, Denied> {
    let (sender, rest) = match words {
        ["--from", sender, rest @ ..] => (*sender, rest),
        _ => (session, words),
    };
    match rest {
        _ if sender != session => Err(Denied::Session(format!(
            "jw msg --from {sender}: messages are sent as {session}"
        ))),
        [target, text @ ..] if may_message(session, target, lookup) => {
            let text = match text {
                ["--", text @ ..] => text,
                _ => text,
            };
            let head = owned(&["msg", "--from", session, *target, "--"]);
            Ok([head, owned(text)].concat())
        }
        [target, ..] => Err(Denied::Session(format!(
            "jw msg {target}: only a mate, the supervisor and sessions that report to {session} can be messaged"
        ))),
        [] => Err(Denied::Command("jw msg needs a session name".to_string())),
    }
}

fn plan_review(words: &[&str], stdin: &str) -> Result<Forward, Denied> {
    match words {
        ["publish", STDIN_MARKER, _] => Ok(Forward {
            stdin_file: true,
            ..forward(Program::PlanReview, owned(words), stdin)
        }),
        ["publish", STDIN_MARKER, ..] => Err(Denied::Command(
            "plan-review publish - takes exactly a title".to_string(),
        )),
        ["publish", path, ..] => Err(Denied::Path(format!(
            "plan-review publish {path}: only {STDIN_MARKER} (the plan on stdin) is allowed"
        ))),
        ["ask"] | ["ask", "--list"] => Ok(forward(Program::PlanReview, owned(words), stdin)),
        ["ask", "--remove", ids @ ..] if !ids.is_empty() && ids.iter().copied().all(is_value) => {
            Ok(forward(Program::PlanReview, owned(words), stdin))
        }
        _ => Err(not_allowed(Program::PlanReview.name(), words)),
    }
}

fn event_pub(session: &str, words: &[&str], stdin: &str) -> Result<Forward, Denied> {
    match words {
        [WAITING_EVENT] => stamp_session(session, stdin)
            .map(|body| forward(Program::EventPub, owned(words), &body)),
        _ => Err(not_allowed(Program::EventPub.name(), words)),
    }
}

fn stamp_session(session: &str, stdin: &str) -> Result<String, Denied> {
    match serde_json::from_str::<Value>(stdin) {
        Ok(Value::Object(mut body)) => {
            body.insert("session".to_string(), Value::String(session.to_string()));
            Ok(Value::Object(body).to_string())
        }
        _ => Err(Denied::Body(format!(
            "{WAITING_EVENT} needs a JSON object on stdin"
        ))),
    }
}

#[cfg(test)]
#[path = "../tests/unit/authorize.rs"]
mod tests;
