use std::iter::successors;

use crate::ask::Question;
use crate::dashboard::{Mr, ReviewRequest, Session, Snapshot, Todo, Waiting};
use crate::ids::short_hash;

static EMPTY: Snapshot = Snapshot {
    generated_at: 0,
    usage: None,
    sessions: Vec::new(),
    unowned_mrs: Vec::new(),
    review_requests: Vec::new(),
    todos: Vec::new(),
    done_sessions: Vec::new(),
    done_todos: Vec::new(),
    errors: Vec::new(),
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Column {
    Waiting,
    Working,
    Done,
    Backlog,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Why {
    Question,
    PlanReview,
    CiFailing,
    ReadyToMerge,
    ReviewRequested,
    ManualStep,
}

impl Why {
    pub fn label(self) -> &'static str {
        match self {
            Why::Question => "question",
            Why::PlanReview => "plan review",
            Why::CiFailing => "CI failing",
            Why::ReadyToMerge => "ready to merge",
            Why::ReviewRequested => "review requested",
            Why::ManualStep => "manual step",
        }
    }
}

#[derive(Clone, Copy)]
pub enum Subject<'a> {
    Todo(&'a Todo),
    Session(&'a Session),
    Mr(&'a Mr),
    Request(&'a ReviewRequest),
    Orphan(&'a str),
}

impl Subject<'_> {
    fn id(&self) -> String {
        match self {
            Subject::Todo(todo) => format!("todo-{}", short_hash(&todo.text)),
            Subject::Session(session) => format!("session-{}", session.name),
            Subject::Request(request) => format!("request-{}", short_hash(&request.url)),
            Subject::Mr(mr) => format!("mr-{}", short_hash(&mr.url)),
            Subject::Orphan(owner) => format!("orphan-{owner}"),
        }
    }
}

pub struct Member<'a> {
    pub session: &'a Session,
    pub done: bool,
    pub worker: bool,
}

impl Member<'_> {
    fn is_live(&self) -> bool {
        !self.done && (self.session.running || self.session.status.as_deref() == Some("busy"))
    }
}

pub struct Asked<'a> {
    pub waiting: &'a Waiting,
    pub question: &'a Question,
}

pub struct Card<'a> {
    pub id: String,
    pub subject: Subject<'a>,
    pub column: Column,
    pub why: Vec<Why>,
    pub members: Vec<Member<'a>>,
    pub asked: Vec<Asked<'a>>,
    pub plans: Vec<&'a Waiting>,
    pub idle: bool,
}

impl<'a> Card<'a> {
    fn new(subject: Subject<'a>) -> Card<'a> {
        Card {
            id: subject.id(),
            subject,
            column: Column::Backlog,
            why: vec![],
            members: vec![],
            asked: vec![],
            plans: vec![],
            idle: false,
        }
    }

    pub fn mrs(&self) -> Vec<&'a Mr> {
        let own = match self.subject {
            Subject::Mr(mr) => Some(mr),
            _ => None,
        };
        own.into_iter()
            .chain(self.members.iter().flat_map(|m| m.session.mrs.iter()))
            .collect()
    }

    fn owned_by(&self, owner: &str) -> bool {
        matches!(self.subject, Subject::Orphan(name) if name == owner)
            || self.members.iter().any(|m| m.session.name == owner)
    }

    fn is_doing(&self) -> bool {
        matches!(self.subject, Subject::Todo(todo) if todo.status == "doing")
    }

    fn reasons(&self) -> Vec<Why> {
        let mrs = self.mrs();
        let live = self.members.iter().any(Member::is_live);
        [
            (!self.asked.is_empty(), Why::Question),
            (!self.plans.is_empty(), Why::PlanReview),
            (
                !live
                    && mrs
                        .iter()
                        .any(|mr| mr.status.pipeline == "failed" && mr.is_actionable()),
                Why::CiFailing,
            ),
            (mrs.iter().any(|mr| mr.is_ready()), Why::ReadyToMerge),
            (
                matches!(self.subject, Subject::Request(request) if !request.draft),
                Why::ReviewRequested,
            ),
            (
                matches!(self.subject, Subject::Todo(todo)
                    if todo.status != "done" && todo.tags.iter().any(|tag| tag == "manual")),
                Why::ManualStep,
            ),
        ]
        .into_iter()
        .filter_map(|(applies, why)| applies.then_some(why))
        .collect()
    }

    fn finish(self) -> Card<'a> {
        let why = self.reasons();
        let column = if !why.is_empty() {
            Column::Waiting
        } else if self.members.iter().any(|m| !m.done) {
            Column::Working
        } else if self.members.iter().any(|m| m.done)
            || matches!(self.subject, Subject::Todo(todo) if todo.status == "done")
        {
            Column::Done
        } else {
            Column::Backlog
        };
        let idle = column == Column::Working && !self.members.iter().any(Member::is_live);
        Card {
            why,
            column,
            idle,
            ..self
        }
    }
}

#[derive(Default)]
pub struct Board<'a> {
    pub waiting: Vec<Card<'a>>,
    pub working: Vec<Card<'a>>,
    pub done: Vec<Card<'a>>,
    pub backlog: Vec<Card<'a>>,
}

impl<'a> Board<'a> {
    fn place(mut self, card: Card<'a>) -> Board<'a> {
        match card.column {
            Column::Waiting => self.waiting.push(card),
            Column::Working => self.working.push(card),
            Column::Done => self.done.push(card),
            Column::Backlog => self.backlog.push(card),
        }
        self
    }
}

type Listed<'a> = (&'a Session, bool);

fn parent<'a>(sessions: &[Listed<'a>], session: &Session) -> Option<&'a Session> {
    let name = session.reports_to.as_deref()?;
    sessions
        .iter()
        .map(|&(s, _)| s)
        .find(|s| s.name == name && s.kind != "mate")
}

fn root<'a>(sessions: &[Listed<'a>], session: &'a Session) -> &'a Session {
    let walk: Vec<&Session> = successors(Some(session), |s| parent(sessions, s))
        .take(sessions.len() + 1)
        .collect();
    match walk.last() {
        Some(top) if walk.len() <= sessions.len() => top,
        _ => session,
    }
}

fn subject_of<'a>(
    root: &'a Session,
    requests: &'a [ReviewRequest],
    todos: &[&'a Todo],
) -> Subject<'a> {
    requests
        .iter()
        .find(|r| r.session.as_ref().is_some_and(|s| s.name == root.name))
        .map(Subject::Request)
        .or_else(|| {
            let task = root.task.as_deref()?;
            todos
                .iter()
                .find(|todo| todo.text == task)
                .map(|todo| Subject::Todo(todo))
        })
        .unwrap_or(Subject::Session(root))
}

fn unique<'a, T>(items: impl Iterator<Item = &'a T>, same: impl Fn(&T, &T) -> bool) -> Vec<&'a T> {
    items.fold(vec![], |mut seen, item| {
        if seen.iter().all(|kept| !same(kept, item)) {
            seen.push(item);
        }
        seen
    })
}

fn with_owner<'a>(
    mut cards: Vec<Card<'a>>,
    owner: &'a str,
    place: impl FnOnce(&mut Card<'a>),
) -> Vec<Card<'a>> {
    let at = cards
        .iter()
        .position(|card| card.owned_by(owner))
        .unwrap_or_else(|| {
            cards.push(Card::new(Subject::Orphan(owner)));
            cards.len() - 1
        });
    place(&mut cards[at]);
    cards
}

fn sorted<'a, K: Ord>(mut cards: Vec<Card<'a>>, key: impl FnMut(&Card<'a>) -> K) -> Vec<Card<'a>> {
    cards.sort_by_key(key);
    cards
}

fn merge_sessions(snapshot: &Snapshot) -> Vec<Listed<'_>> {
    snapshot
        .sessions
        .iter()
        .map(|s| (s, false))
        .chain(
            snapshot
                .done_sessions
                .iter()
                .filter(|done| snapshot.sessions.iter().all(|s| s.name != done.name))
                .map(|s| (s, true)),
        )
        .collect()
}

fn dedupe_todos(snapshot: &Snapshot) -> Vec<&Todo> {
    unique(snapshot.todos.iter().chain(&snapshot.done_todos), |a, b| {
        a.text == b.text
    })
}

fn roots<'a>(
    sessions: &[Listed<'a>],
    requests: &'a [ReviewRequest],
    todos: &[&'a Todo],
) -> Vec<(&'a Session, Subject<'a>)> {
    sessions
        .iter()
        .filter(|&&(s, _)| root(sessions, s).name == s.name)
        .map(|&(s, _)| (s, subject_of(s, requests, todos)))
        .collect()
}

fn base_cards<'a>(
    snapshot: &'a Snapshot,
    todos: &[&'a Todo],
    roots: &[(&'a Session, Subject<'a>)],
) -> Vec<Card<'a>> {
    todos
        .iter()
        .copied()
        .map(Subject::Todo)
        .chain(roots.iter().filter_map(|(_, subject)| match subject {
            Subject::Session(session) => Some(Subject::Session(session)),
            _ => None,
        }))
        .chain(snapshot.review_requests.iter().map(Subject::Request))
        .chain(snapshot.unowned_mrs.iter().map(Subject::Mr))
        .map(Card::new)
        .collect()
}

fn attach_members<'a>(
    cards: Vec<Card<'a>>,
    sessions: &[Listed<'a>],
    roots: &[(&'a Session, Subject<'a>)],
) -> Vec<Card<'a>> {
    roots
        .iter()
        .fold(cards, |mut cards, (root_session, subject)| {
            let id = subject.id();
            let members = sessions
                .iter()
                .filter(|(s, _)| s.name == root_session.name)
                .chain(sessions.iter().filter(|(s, _)| {
                    s.name != root_session.name && root(sessions, s).name == root_session.name
                }))
                .map(|&(session, done)| Member {
                    session,
                    done,
                    worker: session.name != root_session.name,
                });
            if let Some(card) = cards.iter_mut().find(|card| card.id == id) {
                card.members.extend(members);
            }
            cards
        })
}

fn attach_waiting<'a>(cards: Vec<Card<'a>>, waiting: &'a [Waiting]) -> Vec<Card<'a>> {
    waiting.iter().fold(cards, |cards, w| match &w.questions {
        Some(questions) => questions.iter().fold(cards, |cards, question| {
            let owner = question.session.as_deref().unwrap_or(&w.session);
            with_owner(cards, owner, |card| {
                card.asked.push(Asked {
                    waiting: w,
                    question,
                })
            })
        }),
        None => with_owner(cards, &w.session, |card| card.plans.push(w)),
    })
}

fn into_board(cards: Vec<Card<'_>>) -> Board<'_> {
    let board = cards
        .into_iter()
        .map(Card::finish)
        .fold(Board::default(), Board::place);
    Board {
        waiting: sorted(board.waiting, |card| card.why.first().copied()),
        working: sorted(board.working, |card| card.idle),
        done: board.done,
        backlog: sorted(board.backlog, |card| !card.is_doing()),
    }
}

pub fn board<'a>(snapshot: Option<&'a Snapshot>, waiting: &'a [Waiting]) -> Board<'a> {
    let snapshot = snapshot.unwrap_or(&EMPTY);
    let sessions = merge_sessions(snapshot);
    let todos = dedupe_todos(snapshot);
    let roots = roots(&sessions, &snapshot.review_requests, &todos);
    let cards = base_cards(snapshot, &todos, &roots);
    let cards = attach_members(cards, &sessions, &roots);
    into_board(attach_waiting(cards, waiting))
}

#[cfg(test)]
#[path = "../tests/unit/board.rs"]
mod tests;
