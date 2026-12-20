use std::path::PathBuf;
use std::time::{Duration, Instant};

use clap::{ArgGroup, Args, Parser, Subcommand, ValueEnum};

#[derive(Clone, Copy, ValueEnum)]
pub enum WaitFor {
    Checks,
    Merge,
}

#[derive(Clone, Copy, Args)]
pub struct Timing {
    #[arg(help = "Give up after this long: 90s, 9m, 1h, or bare seconds")]
    #[arg(long, value_name = "DURATION", default_value = "9m", value_parser = parse_timeout)]
    pub timeout: Duration,
    #[arg(help = "Pause between polls, at least 1s: 90s, 2m, or bare seconds")]
    #[arg(long, value_name = "DURATION", default_value = "30s", value_parser = parse_interval)]
    pub interval: Duration,
}

fn parse_duration(text: &str) -> Result<Duration, String> {
    let bad = || format!("'{text}' is not a duration like 90s, 9m or 1h");
    let (digits, unit_seconds) = match text.chars().last() {
        Some('s') => (&text[..text.len() - 1], 1),
        Some('m') => (&text[..text.len() - 1], 60),
        Some('h') => (&text[..text.len() - 1], 3600),
        _ => (text, 1),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    digits
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(unit_seconds))
        .map(Duration::from_secs)
        .ok_or_else(bad)
}

fn parse_timeout(text: &str) -> Result<Duration, String> {
    let timeout = parse_duration(text)?;
    if timeout.is_zero() {
        return Err("must be positive".into());
    }
    Instant::now()
        .checked_add(timeout)
        .map(|_| timeout)
        .ok_or_else(|| format!("'{text}' is too long"))
}

fn parse_interval(text: &str) -> Result<Duration, String> {
    let interval = parse_duration(text)?;
    if interval < Duration::from_secs(1) {
        return Err("must be at least 1s".into());
    }
    Ok(interval)
}

#[derive(Parser)]
#[command(about = "Read and manage merge/pull requests on GitLab and GitHub through glab / gh")]
pub struct Cli {
    #[arg(help = "jj git remote used to find the forge project")]
    #[arg(long, value_name = "NAME")]
    pub remote: Option<String>,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    #[command(about = "Print the resolved forge, host and project as JSON")]
    Repo,
    #[command(about = "Merge/pull request commands")]
    Pr {
        #[command(subcommand)]
        command: PrCommand,
    },
    #[command(
        about = "Upload a file to the project and print its URL and Markdown link (GitLab only)"
    )]
    Upload { file: PathBuf },
    #[command(about = "GitHub Actions run / GitLab pipeline commands")]
    Run {
        #[command(subcommand)]
        command: RunCommand,
    },
}

#[derive(Subcommand)]
pub enum RunCommand {
    #[command(
        about = "Block until a run or pipeline (id or URL), or the latest checks of a commit, finish",
        long_about = "Block until a run or pipeline (id or URL), or the latest checks of a commit, finish

Prints {\"outcome\", \"sha\", \"url\", \"failed\"} of the last poll; with a failed outcome the
failed job names go to stderr as well. A GitLab pipeline blocked on a manual job stays
pending until the timeout. Exit codes: 0 passed, 3 failed, 4 cancelled, 5 timed out,
1 error.",
        group = ArgGroup::new("subject").required(true).multiple(false).args(["run", "commit"])
    )]
    Wait {
        #[arg(help = "GitHub Actions run id or GitLab pipeline id of this repo, or its URL")]
        run: Option<String>,
        #[arg(
            help = "Wait for the checks of this commit instead (GitLab: only pipelines on the default branch)"
        )]
        #[arg(long, value_name = "SHA")]
        commit: Option<String>,
        #[command(flatten)]
        timing: Timing,
    },
}

#[derive(Subcommand)]
pub enum PrCommand {
    #[command(about = "List merge/pull requests in all states, or yours that are open (--mine)")]
    List {
        #[arg(help = "Only requests from this source branch (newest created first)")]
        #[arg(long, value_name = "BRANCH")]
        head: Option<String>,
        #[arg(help = "List your open requests on the --host hosts with their status")]
        #[arg(long, requires = "host", conflicts_with = "head")]
        mine: bool,
        #[arg(help = "Host to list from with --mine (repeatable)")]
        #[arg(long, value_name = "HOST", requires = "mine")]
        host: Vec<String>,
        #[arg(
            long,
            default_value_t = 100,
            value_parser = clap::value_parser!(u8).range(1..=100)
        )]
        limit: u8,
    },
    #[command(about = "List open merge/pull requests on HOST waiting for your review")]
    Requested {
        #[arg(long, value_name = "HOST")]
        host: String,
    },
    #[command(about = "Show one merge/pull request (number or URL)")]
    View { pr: String },
    #[command(about = "Open a merge/pull request")]
    Create {
        #[arg(long, value_name = "BRANCH", allow_hyphen_values = true)]
        head: String,
        #[arg(long, value_name = "BRANCH", allow_hyphen_values = true)]
        base: String,
        #[arg(long, allow_hyphen_values = true)]
        title: String,
        #[arg(long, allow_hyphen_values = true)]
        body: Option<String>,
        #[arg(long)]
        draft: bool,
    },
    #[command(
        about = "Change the title, base branch or body of a merge/pull request (number or URL)"
    )]
    Edit {
        pr: String,
        #[arg(long, allow_hyphen_values = true)]
        title: Option<String>,
        #[arg(long, value_name = "BRANCH", allow_hyphen_values = true)]
        base: Option<String>,
        #[arg(long, allow_hyphen_values = true)]
        body: Option<String>,
        #[arg(help = "Read the body from this file instead of --body")]
        #[arg(long, value_name = "PATH", conflicts_with = "body")]
        body_file: Option<PathBuf>,
    },
    #[command(about = "Close a merge/pull request (number or URL)")]
    Close { pr: String },
    #[command(about = "Reopen a merge/pull request (number or URL)")]
    Reopen { pr: String },
    #[command(
        about = "Show the latest pipeline / check state of a merge/pull request (number or URL)"
    )]
    Checks { pr: String },
    #[command(
        about = "Block until the checks finish (--for checks) or the request is merged or closed (--for merge) (number or URL)",
        long_about = "Block until the checks finish (--for checks) or the request is merged or closed (--for merge) (number or URL)

Prints {\"outcome\", \"sha\", \"url\", \"failed\"} of the last poll; with a failed outcome the
failed job names go to stderr as well. With --for merge and outcome merged, sha is the
merge commit that landed (usable with `run wait --commit`). A GitLab pipeline blocked
on a manual job stays pending until the timeout. Exit codes: 0 passed or merged,
3 failed, 4 cancelled, 5 timed out, 6 closed, 1 error."
    )]
    Wait {
        pr: String,
        #[arg(help = "What to wait for: the checks, or the merge of the request")]
        #[arg(long = "for", value_enum, default_value_t = WaitFor::Checks)]
        wait_for: WaitFor,
        #[command(flatten)]
        timing: Timing,
    },
    #[command(about = "List the comments and reviews of a merge/pull request (number or URL)")]
    Comments { pr: String },
    #[command(
        about = "Print the last lines of a failed job's log as plain text (number or URL; job id from `checks`)"
    )]
    JobLog {
        pr: String,
        job_id: u64,
        #[arg(long, default_value_t = 40, value_parser = clap::value_parser!(u32).range(1..))]
        tail: u32,
    },
    #[command(
        about = "List your unpublished drafts and their digest (number or URL)",
        long_about = "List your unpublished drafts and their digest (number or URL)

Prints {\"digest\": ..., \"drafts\": [...]}; pass the digest to `review --drafts`. A draft
with \"own\": true was created by forge and not edited since: only those can be changed
with `forge pr draft edit|delete`."
    )]
    Drafts { pr: String },
    #[command(about = "Edit or delete a draft that forge created")]
    Draft {
        #[command(subcommand)]
        command: DraftCommand,
    },
    #[command(
        about = "Create draft review comments from JSON on stdin (number or URL); the user publishes them",
        long_about = "Create draft review comments from JSON on stdin (number or URL); the user publishes them

Creates drafts only (GitLab draft notes, a GitHub pending review) and never publishes:
the user publishes or deletes them in the web UI. When you already have drafts, read
them first with `forge pr drafts` and pass its digest as --drafts (refused if they
changed since); new drafts are added next to them. Drafts forge created can be changed
with `forge pr draft edit|delete`; the user's own drafts and ones the user edited since
are never touched. On GitHub they go into your pending review, which must be on the
reviewed commit (--commit, else the head), and a summary only if it has none yet.
Deleting the summary there clears the review body; the pending review itself (possibly
empty) stays until the user deletes or publishes it in the web UI.

Input on stdin (unknown fields are rejected; at least one of summary, comments, replies):
  {
    \"summary\": \"overall remark\",
    \"comments\": [{\"path\": \"src/a.rs\", \"line\": 12, \"side\": \"new\", \"body\": \"text\"}],
    \"replies\": [{\"thread\": \"ID\", \"body\": \"text\", \"resolve\": false}]
  }

comments: inline comments on a line of the diff. `line` (>= 1) is the file line number on
`side` (\"new\", the default, or \"old\" for a removed or unchanged line); the line must be
shown in the diff. A ```suggestion block belongs only in inline comments on the new side.

replies: `thread` is the `thread` value of `forge pr comments`. `resolve` resolves the
thread (GitLab only; rejected on GitHub).

--commit SHA reviews that version of the request (GitLab: the version whose head commit
is SHA; GitHub: the commit the comments are placed on) instead of the latest.

Prints {\"url\": ..., \"drafts\": N}. When a write fails, the error says how many drafts were
already created."
    )]
    Review {
        pr: String,
        #[arg(long, value_name = "SHA")]
        commit: Option<String>,
        #[arg(long, value_name = "DIGEST")]
        drafts: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum DraftCommand {
    #[command(
        about = "Replace the body of a draft forge created with the text on stdin (number or URL; id from `drafts`)"
    )]
    Edit { pr: String, id: String },
    #[command(
        about = "Delete a draft forge created (number or URL; id from `drafts`)",
        long_about = "Delete a draft forge created (number or URL; id from `drafts`)

On GitHub, deleting the summary clears the review body; the pending review itself
(possibly empty) stays until you delete or publish it in the web UI."
    )]
    Delete { pr: String, id: String },
}
