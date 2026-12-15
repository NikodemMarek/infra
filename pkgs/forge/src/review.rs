use serde::{Deserialize, Serialize};

use crate::api::Api;
use crate::cmd::Result;
use crate::target::{Kind, Target};

mod github;
mod gitlab;
mod owned;

use owned::Owned;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Review {
    summary: Option<String>,
    #[serde(default)]
    comments: Vec<Comment>,
    #[serde(default)]
    replies: Vec<Reply>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Comment {
    path: String,
    line: i64,
    #[serde(default)]
    side: Side,
    body: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    thread: String,
    body: String,
    #[serde(default)]
    resolve: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Side {
    #[default]
    New,
    Old,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Side::New => "new",
            Side::Old => "old",
        }
    }
}

impl Review {
    fn total(&self) -> usize {
        usize::from(self.summary.is_some()) + self.comments.len() + self.replies.len()
    }
}

#[derive(Default, Serialize)]
pub struct Draft {
    id: String,
    body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    side: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thread: Option<String>,
    #[serde(skip)]
    summary: bool,
}

struct Drafts {
    digest: String,
    drafts: Vec<Draft>,
}

impl Drafts {
    fn new(mut drafts: Vec<Draft>) -> Drafts {
        drafts.sort_by(|a, b| a.id.cmp(&b.id));
        let list = serde_json::to_string(&drafts).expect("drafts serialize to JSON");
        Drafts {
            digest: fnv1a(list.as_bytes()),
            drafts,
        }
    }

    fn check(&self, read: Option<&str>, on: &str) -> Result<()> {
        if self.drafts.is_empty() || read == Some(&self.digest) {
            return Ok(());
        }
        Err(format!(
            "you have {} drafts on {on} that you have not read or that changed since: read them with `forge pr drafts` and pass --drafts DIGEST",
            self.drafts.len()
        ))
    }
}

fn fnv1a(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, b| {
        (hash ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}

#[derive(Serialize)]
pub struct Listed {
    #[serde(flatten)]
    draft: Draft,
    own: bool,
}

#[derive(Serialize)]
pub struct Listing {
    digest: String,
    drafts: Vec<Listed>,
}

impl Listing {
    fn new(drafts: Drafts, owned: &Owned) -> Listing {
        Listing {
            digest: drafts.digest,
            drafts: drafts
                .drafts
                .into_iter()
                .map(|draft| Listed {
                    own: owned.owns(&draft),
                    draft,
                })
                .collect(),
        }
    }
}

#[derive(Serialize)]
pub struct Deleted {
    deleted: String,
}

#[derive(Serialize)]
pub struct Submitted {
    url: String,
    drafts: usize,
}

fn fetch(api: &Api, target: &Target, number: u64) -> Result<Vec<Draft>> {
    match target.kind {
        Kind::GitLab => gitlab::drafts(api, target, number),
        Kind::GitHub => github::drafts(api, target, number),
    }
}

pub fn drafts(target: &Target, number: u64) -> Result<Listing> {
    let api = Api::connect(target)?;
    let drafts = Drafts::new(fetch(&api, target, number)?);
    let mut owned = Owned::load(target, number)?;
    owned.retain(&drafts.drafts);
    owned.save()?;
    Ok(Listing::new(drafts, &owned))
}

pub fn edit_draft(target: &Target, number: u64, id: &str, body: &str) -> Result<Listed> {
    if blank(body) {
        return Err("empty body".to_string());
    }
    let api = Api::connect(target)?;
    let mut owned = Owned::load(target, number)?;
    let mut draft = own_draft(&api, target, number, id, &owned)?;
    draft.body = match target.kind {
        Kind::GitLab => gitlab::edit(&api, target, number, id, body)?,
        Kind::GitHub => github::edit(&api, &draft, body)?,
    };
    owned.record(id, &draft.body);
    owned
        .save()
        .map_err(|e| format!("draft {id} edited but not recorded as forge's: {e}"))?;
    Ok(Listed { draft, own: true })
}

pub fn delete_draft(target: &Target, number: u64, id: &str) -> Result<Deleted> {
    let api = Api::connect(target)?;
    let mut owned = Owned::load(target, number)?;
    let draft = own_draft(&api, target, number, id, &owned)?;
    match target.kind {
        Kind::GitLab => gitlab::delete(&api, target, number, id)?,
        Kind::GitHub => github::delete(&api, &draft)?,
    }
    owned.forget(id);
    owned
        .save()
        .map_err(|e| format!("draft {id} deleted but the record was not removed: {e}"))?;
    Ok(Deleted {
        deleted: id.to_string(),
    })
}

fn own_draft(api: &Api, target: &Target, number: u64, id: &str, owned: &Owned) -> Result<Draft> {
    let draft = fetch(api, target, number)?
        .into_iter()
        .find(|d| d.id == id)
        .ok_or_else(|| format!("no draft {id} on {}", mr_label(target.kind, number)))?;
    if !owned.owns(&draft) {
        return Err(format!(
            "draft {id} was not created by forge or was edited since: only the user changes it"
        ));
    }
    Ok(draft)
}

fn mr_label(kind: Kind, number: u64) -> String {
    match kind {
        Kind::GitLab => format!("!{number}"),
        Kind::GitHub => format!("#{number}"),
    }
}

pub fn submit(
    target: &Target,
    number: u64,
    commit: Option<&str>,
    read: Option<&str>,
    input: &str,
) -> Result<Submitted> {
    let review = validate(input, target.kind)?;
    let api = Api::connect(target)?;
    let mut owned = Owned::load(target, number)?;
    let (host, project) = (&target.host, &target.project);
    let (written, url) = match target.kind {
        Kind::GitLab => (
            gitlab::submit(&api, target, number, commit, read, &review, &mut owned),
            format!("https://{host}/{project}/-/merge_requests/{number}"),
        ),
        Kind::GitHub => (
            github::submit(&api, target, number, commit, read, &review, &mut owned),
            format!("https://{host}/{project}/pull/{number}"),
        ),
    };
    let total = review.total();
    match (written, owned.save()) {
        (Ok(()), Ok(())) => Ok(Submitted { url, drafts: total }),
        (Err(e), Ok(())) => Err(e),
        (Ok(()), Err(e)) => Err(format!(
            "{total} drafts created but not recorded as forge's: {e}"
        )),
        (Err(written), Err(e)) => Err(format!(
            "{written}; the drafts created are not recorded as forge's either: {e}"
        )),
    }
}

fn validate(input: &str, kind: Kind) -> Result<Review> {
    let review: Review =
        serde_json::from_str(input).map_err(|e| format!("invalid review JSON: {e}"))?;
    let mut problems = Vec::new();
    if review.total() == 0 {
        problems.push("nothing to submit".to_string());
    }
    if review.summary.as_deref().is_some_and(blank) {
        problems.push("summary: empty".to_string());
    }
    for (i, c) in review.comments.iter().enumerate() {
        if blank(&c.body) {
            problems.push(format!("comments[{i}]: empty body"));
        }
        if blank(&c.path) {
            problems.push(format!("comments[{i}]: empty path"));
        }
        if c.line < 1 {
            problems.push(format!("comments[{i}]: line must be >= 1"));
        }
    }
    for (i, r) in review.replies.iter().enumerate() {
        if blank(&r.body) {
            problems.push(format!("replies[{i}]: empty body"));
        }
        if blank(&r.thread) {
            problems.push(format!("replies[{i}]: empty thread"));
        }
        if r.resolve && matches!(kind, Kind::GitHub) {
            problems.push(format!("replies[{i}]: resolve is not supported on GitHub"));
        }
    }
    if problems.is_empty() {
        Ok(review)
    } else {
        Err(problems.join("\n"))
    }
}

fn blank(s: &str) -> bool {
    s.trim().is_empty()
}

fn partial(error: String, created: usize, total: usize) -> String {
    format!("{error} ({created} of {total} drafts created; publish or delete them in the web UI)")
}
