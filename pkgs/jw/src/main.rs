mod agent;
mod beneath;
mod clone;
mod cmd;
mod forge;
mod jj;
mod kv;
#[cfg(test)]
#[path = "../tests/unit/kv.rs"]
mod kv_tests;
mod locks;
mod msg;
mod poll;
mod procs;
mod reap;
mod record;
mod report;
mod repos;
mod review;
mod session;
mod shpool;
mod stall;
mod systemd;
mod take;
mod worker;
mod workspace;

use std::process;

use clap::{Args, Parser, Subcommand};

#[derive(Parser)]
#[command(name = "jw")]
#[command(
    about = "jw: Claude sessions, each in its own jj clone under one sessions root (JW_SESSIONS_ROOT, set by the package), started from a registry of repo names.",
    long_about = "jw: Claude sessions, each in its own jj clone under one sessions root (JW_SESSIONS_ROOT, set by the package), started from a registry of repo names.

cd and review print the directory to go to on stdout; the `jw` fish function cds there.
Everything else goes to stderr.

agent always starts Claude in a new clone (s-*) in a shpool session of the same name.
resume continues an earlier Claude session in its clone (cloned again on trunk if it is gone); resume --session NAME
continues the last Claude session of the agent session NAME under that name."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "go to a session clone (default: pick one)")]
    #[command(visible_alias = "c")]
    Cd(CdArgs),
    #[command(
        about = "remove the clones whose work is safe (on trunk or a pushed bookmark, merged, or none; build output goes along) and broken ones, and the idle detached Claude shpool sessions in them (killing a session kills its background jobs); local-only commits and other untracked or ignored files are kept, and so is a live session's clone until its MR is merged"
    )]
    Prune(PruneArgs),
    #[command(
        about = "stop the finished sessions (jw done) once idle and detached, and remove their clones unless local-only work would be lost; remove the clones of stopped MR sessions not done once merged; remove the clones of released workers (taken or discarded, or whose supervisor is done) whole; remove the clones without a live session untouched for 7 days the same way (checked once a day); stop the detached Claude shpool sessions idle or stuck on a permission prompt for 4 hours (their clones stay; resume with jw resume --session NAME); delete the session records untouched for 7 days"
    )]
    Reap(ReapArgs),
    #[command(
        about = "publish failed pipelines, new comments and reviews and merges of agent sessions' MRs as forge.* events, and report died and stalled sessions"
    )]
    Poll,
    #[command(
        about = "turn a forge event on stdin into the JSON line `jw msg` delivers (used by the forge event handler)"
    )]
    #[command(hide = true)]
    ForgeNotice,
    #[command(
        about = "turn a claude turn-end, session result or session stalled event on stdin into the JSON line `jw msg` delivers to the session it reports to (used by the report event handler)"
    )]
    #[command(hide = true)]
    ReportNotice,
    #[command(about = "print the jj clone and stack of the current directory as JSON")]
    Info,
    #[command(
        about = "run Claude in a new clone of a repo (a registered name or a clone URL; default: this one; outside a repo the one the prompt starts with, else pick one): in a shpool session, or with --reports-to or --agent as a headless session that needs a prompt"
    )]
    #[command(visible_alias = "a")]
    Agent(AgentArgs),
    #[command(
        about = "resume a Claude session of a repo (default: this one, else any) in a shpool session, in its clone (cloned again on trunk() if it is gone)"
    )]
    #[command(visible_alias = "r")]
    Resume(ResumeArgs),
    #[command(
        about = "check out an MR/PR head in the clone r-<repo>-<number> (reused on a rerun) and print its directory"
    )]
    Review(ReviewArgs),
    #[command(
        about = "start a new first mate, a session that supervises the others; refuses while one exists (attach or resume it)"
    )]
    Mate,
    #[command(
        about = "attach to a Claude shpool session (default: pick one); a unique prefix of the name is enough"
    )]
    Attach(AttachArgs),
    #[command(
        about = "send a message to a Claude session: delivered right away, between the tool calls of a busy session or as a new turn of an idle one; fails if an interactive session is not running (a headless worker queues it for its next turn or starts one)"
    )]
    Msg(MsgArgs),
    #[command(
        about = "read, list or update the records of agent sessions (kind, title, description, url, workspace, mrs), an entry of the NATS KV bucket `sessions` ($NATS_URL) that the notifications show"
    )]
    Session {
        #[command(subcommand)]
        action: SessionAction,
    },
    #[command(
        about = "mark this agent session finished: it is stopped once it is idle and detached"
    )]
    Done,
    #[command(about = "the runner of headless sessions (the jw-worker-NAME unit runs it)")]
    #[command(hide = true)]
    Worker {
        #[command(subcommand)]
        action: WorkerAction,
    },
}

#[derive(Subcommand)]
enum WorkerAction {
    #[command(about = "run the queued messages of the headless session NAME as claude turns")]
    Turn {
        name: String,
        #[arg(
            help = "first compact the session if it is still idle at result SEQ (what `worker compact` starts)"
        )]
        #[arg(long, value_name = "SEQ")]
        compact: Option<u64>,
    },
    #[command(
        about = "start a compaction turn for the headless session NAME if it has been idle since result SEQ"
    )]
    Compact { name: String, seq: u64 },
}

#[derive(Args)]
struct CdArgs {
    name: Option<String>,
}

#[derive(Args)]
struct PruneArgs {
    #[arg(help = "don't ask; answer yes to every question")]
    #[arg(long)]
    yes: bool,
}

#[derive(Args)]
struct ReapArgs {
    #[arg(
        help = "snapshot and fetch, print `would remove` for the clones that would go; stop, remove and write nothing"
    )]
    #[arg(long)]
    dry_run: bool,
}

#[derive(Args)]
#[command(trailing_var_arg = true)]
struct AgentArgs {
    #[arg(help = "start the session in the background")]
    #[arg(short, long)]
    detach: bool,
    #[arg(
        help = "revision, bookmark or bookmark@origin to start the new clone from (default: trunk()); when run in a clone of the same repo, it is resolved there and copied from it, else resolved in the new clone"
    )]
    #[arg(short, long)]
    revision: Option<String>,
    #[arg(
        help = "the session this one reports to: its turn ends reach NAME as messages (default: with --agent $AGENT_SESSION, else it reports to the user)"
    )]
    #[arg(long, value_name = "NAME")]
    reports_to: Option<String>,
    #[arg(
        help = "run the headless worker session as the Claude agent NAME (coder, tester, verifier) in a clone of the current repo made at -r; its work is integrated with `jw session take`"
    )]
    #[arg(long, value_name = "NAME")]
    agent: Option<String>,
    #[arg(
        help = "the tm task this session is for: `event-handler-tm` ticks it done when all the session's MRs are merged, only if the session is still running then (not if reap or shpool's 24 h limit stopped it)"
    )]
    #[arg(long, value_name = "TEXT")]
    task: Option<String>,
    #[arg(help = "run interactively in shpool even with --reports-to")]
    #[arg(long)]
    interactive: bool,
    #[arg(
        help = "run the --agent worker without bypass mode: it denies what needs a permission prompt and reports it"
    )]
    #[arg(long)]
    ask_permissions: bool,
    #[arg(help = "turn on Claude in Chrome (interactive sessions only)")]
    #[arg(long)]
    chrome: bool,
    #[arg(
        help = "run the coordinator inside the agent sandbox (needs a jw built with one); resuming it uses the sandbox again"
    )]
    #[arg(long, conflicts_with_all = ["agent", "chrome"])]
    sandbox: bool,
    #[arg(help = "Claude model for the session, e.g. sonnet")]
    #[arg(long, value_name = "MODEL")]
    model: Option<String>,
    #[arg(
        help = "[repo name or clone URL] [prompt...]; after a leading -- everything is the prompt"
    )]
    #[arg(allow_hyphen_values = true)]
    args: Vec<String>,
}

#[derive(Args)]
struct ResumeArgs {
    #[arg(help = "start the session in the background")]
    #[arg(short, long)]
    detach: bool,
    #[arg(
        help = "resume the last Claude session of the agent session NAME under its name (not with a repo; refused while it runs)"
    )]
    #[arg(long, value_name = "NAME")]
    session: Option<String>,
    #[arg(help = "repo name or clone URL (default: this one, else any)")]
    repo: Option<String>,
}

#[derive(Args)]
struct ReviewArgs {
    #[arg(help = "https url of the merge request or pull request")]
    url: String,
}

#[derive(Args)]
struct AttachArgs {
    name: Option<String>,
}

#[derive(Args)]
#[command(trailing_var_arg = true)]
struct MsgArgs {
    #[arg(help = "who the message is from (default: this session, else the user)")]
    #[arg(long = "from")]
    sender: Option<String>,
    #[arg(help = "the session's name, its workspace name or its shpool session name")]
    name: String,
    #[arg(help = "words of the message (default: read stdin); a leading -- is dropped")]
    #[arg(allow_hyphen_values = true)]
    text: Vec<String>,
}

#[derive(Subcommand)]
enum SessionAction {
    #[command(about = "print the record as JSON; fails if there is none")]
    Get(SessionGetArgs),
    #[command(about = "set the given fields of the record, creating it; --mr adds to the list")]
    Set(SessionSetArgs),
    #[command(
        about = "set the status of this session's record (hooks run this); not for done, see jw done"
    )]
    Status(SessionStatusArgs),
    #[command(
        about = "print the records as JSON lines sorted by name, each with its name, whether it is running (its shpool session; a headless worker's unit) and the numbers of its unacked results"
    )]
    List(SessionListArgs),
    #[command(
        about = "print the results of a headless worker's finished turns that are not acked, as JSON lines by number"
    )]
    Results(SessionResultsArgs),
    #[command(about = "delete the results of session NAME up to SEQ")]
    Ack(SessionAckArgs),
    #[command(
        about = "integrate the work of the finished worker NAME (that reports to this session) into its start change and release the worker; --discard drops the work instead"
    )]
    Take(SessionTakeArgs),
}

#[derive(Args)]
struct SessionTakeArgs {
    #[arg(help = "drop the worker's work instead of integrating it")]
    #[arg(long)]
    discard: bool,
    name: String,
}

#[derive(Args)]
struct SessionResultsArgs {
    #[arg(help = "session name (default: $AGENT_SESSION)")]
    #[arg(short, long)]
    session: Option<String>,
}

#[derive(Args)]
struct SessionAckArgs {
    name: String,
    seq: u64,
}

#[derive(Args)]
struct SessionListArgs {
    #[arg(help = "only the sessions that report to the session NAME")]
    #[arg(long, value_name = "NAME")]
    reports_to: Option<String>,
}

#[derive(Args)]
struct SessionGetArgs {
    #[arg(help = "session name (default: $AGENT_SESSION)")]
    #[arg(short, long)]
    session: Option<String>,
}

#[derive(Args)]
struct SessionSetArgs {
    #[arg(help = "session name (default: $AGENT_SESSION)")]
    #[arg(short, long)]
    session: Option<String>,
    #[arg(help = "what started the session, e.g. task, review, MergeRequest")]
    #[arg(long)]
    kind: Option<String>,
    #[arg(long)]
    title: Option<String>,
    #[arg(long)]
    description: Option<String>,
    #[arg(help = "the session's workspace directory")]
    #[arg(long)]
    workspace: Option<String>,
    #[arg(help = "https link to the work item")]
    #[arg(long)]
    url: Option<String>,
    #[arg(help = "https url of a merge request to add (repeatable)")]
    #[arg(long)]
    mr: Vec<String>,
}

#[derive(Args)]
struct SessionStatusArgs {
    #[arg(value_parser = ["busy", "idle", "waiting", "limited"])]
    state: String,
    #[arg(help = "what the session waits for (with waiting)")]
    #[arg(long)]
    waiting_for: Option<String>,
    #[arg(help = "when the prompt cache goes cold, epoch seconds; omitted: removed")]
    #[arg(long)]
    cache_expires_at: Option<i64>,
}

fn main() {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Cd(a) => workspace::cmd_cd(a),
        Command::Prune(a) => reap::cmd_prune(a),
        Command::Reap(a) => reap::cmd_reap(a),
        Command::Poll => poll::cmd_poll(),
        Command::ForgeNotice => poll::cmd_forge_notice(),
        Command::ReportNotice => report::cmd_report_notice(),
        Command::Info => workspace::cmd_info(),
        Command::Agent(a) => agent::cmd_agent(a),
        Command::Resume(a) => agent::cmd_resume(a),
        Command::Review(a) => review::cmd_review(a),
        Command::Mate => agent::cmd_mate(),
        Command::Attach(a) => agent::cmd_attach(a),
        Command::Msg(a) => msg::cmd_msg(a),
        Command::Session { action } => match action {
            SessionAction::Get(a) => session::cmd_session_get(a),
            SessionAction::Set(a) => session::cmd_session_set(a),
            SessionAction::Status(a) => session::cmd_session_status(a),
            SessionAction::List(a) => session::cmd_session_list(a),
            SessionAction::Results(a) => session::cmd_session_results(a),
            SessionAction::Ack(a) => session::cmd_session_ack(a),
            SessionAction::Take(a) => take::cmd_session_take(a),
        },
        Command::Done => session::cmd_done(),
        Command::Worker { action } => match action {
            WorkerAction::Turn { name, compact } => worker::cmd_worker_turn(&name, compact),
            WorkerAction::Compact { name, seq } => worker::cmd_worker_compact(&name, seq),
        },
    };
    if let Err(e) = result {
        if !e.is_empty() {
            eprintln!("jw: {e}");
        }
        process::exit(1);
    }
}
