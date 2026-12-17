use std::collections::{BTreeSet, HashMap, HashSet};
use std::process;

use clap::{Parser, Subcommand};

mod cmd;
mod forge;
mod jj;
mod record;
mod sync;

use cmd::{Output, Result};
use forge::{
    description_of, mr_text, stack_block, stack_section, strip_stack, upload_media, Forge, Mr,
};
use jj::{choose_bookmark, default_prefix, repr, Commit, Jj, DEFAULT_REVSET, REMOTE_TITLE};
use record::record_mr;
use sync::{reconcile_descriptions, stack_status, sync, Reconciled};

const CONFIG_HELP: &str = "\
Config (all optional, set with `jj config set --user <key> <value>`):
  upload.remote          git remote to push to             (default: origin)
  upload.bookmark-prefix prefix of managed bookmarks       (default: <email user>/)
  upload.target-branch   branch the bottom MR targets      (default: trunk() bookmark)
  upload.draft           open new MRs as drafts            (default: false)
  forge.host / forge.project / forge.kind  forge target overrides, read by forge";

const LONG_ABOUT: &str = "\
Push a stack of jj changes as stacked merge/pull requests.

Every change in the revset gets its own bookmark (= git branch) and its own MR. Each MR targets \
the branch of its parent change, or the trunk branch for the bottom of the stack. Running it \
again force-pushes rewritten changes and syncs the MR target branch. Once an MR exists, its \
text wins if it differs from every description the change has had locally (it was edited on the \
forge): it is pulled into the commit description. Otherwise a changed commit description is \
sent to the MR before the push. If both were edited, the MR wins. jj upload also maintains the \
stack list in the description, and jj sync only pulls. Changes you abandoned or squashed away \
get their MR closed and their branch deleted. Changes at the bottom of the stack whose MR was \
merged into trunk are abandoned by the sync.

Whenever jj upload sends a description, local files linked in it (`![alt](path)`, absolute or \
relative to the repo root) that are not in the repo (git-ignored) are uploaded to the GitLab \
project and the links rewritten to the uploaded URLs; GitHub has no API for that, so its links \
are left alone with a warning, as are files that are missing or fail to upload.

GitLab quick actions in the description are sent unchanged: a body line such as `/label \
~name` is applied by GitLab when the MR is created and on each send (GitHub has none). After \
creating or sending, the commit description is set to the text the forge kept (GitLab removes \
executed quick-action lines, image links become the uploaded URLs).

Before pushing, it syncs: fetch, rebase onto trunk, and pull commits that exist only on a \
change's remote branch into the change (or, if both sides changed, into a \"remote changes on \
<branch>\" change after it, and stop). `jj sync` alone also pulls MR titles and descriptions \
that were edited on the forge.

`jj stack status` fetches and prints one line per change of the stack, bottom first: <change8> \
TAB state TAB MR url (or -) TAB title, where state is no-mr, open, closed, changed, elsewhere \
or merged. The last line is `merged` (exit 0; every change is merged into trunk, or there are \
none), `not merged` (exit 1) or `unknown` (exit 2; the error goes to stderr). It must run from \
inside the workspace: jj's global flags such as `-R` don't reach it, because it goes through \
`util exec`.";

#[derive(Parser)]
#[command(
    about = "Push a stack of jj changes as stacked merge/pull requests",
    bin_name = "jj upload",
    long_about = LONG_ABOUT,
    after_help = CONFIG_HELP,
    args_conflicts_with_subcommands = true
)]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
    #[arg(
        help = "Changes to upload (default: trunk()..(@::) ~ (empty() & description(exact:\"\")))"
    )]
    #[arg(short, long = "revisions", value_name = "REVSET")]
    revisions: Vec<String>,
    #[arg(help = "Open new MRs as drafts")]
    #[arg(long)]
    draft: bool,
    #[arg(help = "Only print what would happen")]
    #[arg(short = 'n', long)]
    dry_run: bool,
}

#[derive(Subcommand)]
enum Cmd {
    #[command(
        about = "Fetch, rebase onto trunk and pull MR titles and descriptions edited on the forge into the changes"
    )]
    Sync,
    #[command(
        about = "`status` prints the state of each change; anything else is passed to `jj log -r stack()`"
    )]
    #[command(disable_help_flag = true)]
    Stack {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

struct Entry {
    commit: Commit,
    branch: String,
    target: String,
    title: String,
    body: String,
}

fn main() {
    match run_cli(Cli::parse()) {
        Ok(code) => process::exit(code),
        Err(e) => {
            eprintln!("error: {e}");
            process::exit(1);
        }
    }
}

fn run_cli(cli: Cli) -> Result<i32> {
    if let Some(Cmd::Stack { args }) = &cli.cmd {
        if args.first().map(String::as_str) != Some("status") {
            return Err(Jj::exec_log_stack(args));
        }
    }
    let remote = Jj::config("upload.remote")?.unwrap_or_else(|| "origin".to_string());
    let prefix = match Jj::config("upload.bookmark-prefix")? {
        Some(prefix) => prefix,
        None => default_prefix()?,
    };
    match cli.cmd {
        Some(Cmd::Stack { .. }) => Ok(stack_status(&remote, &prefix)),
        Some(Cmd::Sync) => {
            let failures = sync(&remote, &prefix, DEFAULT_REVSET)?;
            for f in &failures {
                eprintln!("{f}");
            }
            if !failures.is_empty() {
                return Ok(1);
            }
            reconcile_descriptions(
                &Jj::commits(DEFAULT_REVSET)?,
                &Forge::new(&remote),
                &prefix,
                &Jj::remote_branches(&remote)?,
                false,
            )?;
            Ok(0)
        }
        None => {
            let draft = cli.draft || Jj::config("upload.draft")?.as_deref() == Some("true");
            let revset = if cli.revisions.is_empty() {
                DEFAULT_REVSET.to_string()
            } else {
                cli.revisions
                    .iter()
                    .map(|r| format!("({r})"))
                    .collect::<Vec<_>>()
                    .join(" | ")
            };
            upload(&remote, &prefix, &revset, draft, cli.dry_run)?;
            Ok(0)
        }
    }
}

fn push(remote: &str, branches: &[&str]) -> Result<Output> {
    let p = Jj::push(remote, branches)?;
    eprint!("{}", p.stderr);
    Ok(p)
}

fn take_back_text(e: &Entry, mr: &Mr) -> Result<bool> {
    let title = mr.title.trim();
    let body = strip_stack(&mr.body);
    if title == e.title && body == e.body {
        return Ok(false);
    }
    Jj::describe(&e.commit.change, &description_of(title, &body))?;
    eprintln!("  took the text the forge kept into {}", e.commit.short());
    Ok(true)
}

fn upload(remote: &str, prefix: &str, revset: &str, draft: bool, dry_run: bool) -> Result<()> {
    if dry_run {
        eprintln!("dry run: not syncing (run `jj sync` first)");
    } else {
        let failures = sync(remote, prefix, revset)?;
        if !failures.is_empty() {
            for f in &failures {
                eprintln!("{f}");
            }
            return Err("sync could not reconcile remote changes; nothing pushed".to_string());
        }
    }

    let mut commits = Jj::commits(revset)?;
    if commits.is_empty() {
        return Err(format!("revset {} is empty", repr(revset)));
    }
    for c in &commits {
        let short = c.short();
        if c.immutable {
            return Err(format!("{short} is immutable (already in trunk?)"));
        }
        if c.description.starts_with(REMOTE_TITLE) {
            return Err(format!(
                "{short} holds remote changes; squash or abandon it first"
            ));
        }
        if c.conflict {
            return Err(format!("{short} has conflicts; resolve them first"));
        }
        if c.description.is_empty() {
            return Err(format!(
                "{short} has no description; `jj describe {short}` first"
            ));
        }
        if c.parents.len() != 1 {
            return Err(format!(
                "{short} is a merge commit; stacked MRs need a linear history"
            ));
        }
    }

    let fg = Forge::new(remote);
    let term = fg.term()?;
    let pushed = Jj::remote_branches(remote)?;
    let Reconciled { pulled, outgoing } =
        reconcile_descriptions(&commits, &fg, prefix, &pushed, dry_run)?;
    if pulled {
        commits = Jj::commits(revset)?;
    }

    let trunk = Jj::trunk_branch(remote)?;
    let selected: HashSet<&str> = commits.iter().map(|c| c.commit.as_str()).collect();
    let outside: Vec<&str> = commits
        .iter()
        .flat_map(|c| &c.parents)
        .map(String::as_str)
        .filter(|p| !selected.contains(p))
        .collect();
    let mut in_trunk: HashSet<String> = HashSet::new();
    let mut outside_bookmarks: HashMap<String, Vec<String>> = HashMap::new();
    if !outside.is_empty() {
        let ids = outside.join(" | ");
        in_trunk = Jj::commit_ids(&format!("({ids}) & ::trunk()"))?
            .into_iter()
            .collect();
        for c in Jj::commits(&format!("({ids}) ~ ::trunk()"))? {
            outside_bookmarks.insert(c.commit, c.bookmarks);
        }
    }

    let mut plan: Vec<Entry> = Vec::new();
    let mut branches: HashMap<String, String> = HashMap::new();
    let mut to_delete: Vec<String> = Vec::new();
    for c in &commits {
        let (branch, extra) = choose_bookmark(c, prefix);
        to_delete.extend(extra);
        let parent = c.parents[0].as_str();
        let target = if selected.contains(parent) {
            branches
                .get(parent)
                .cloned()
                .ok_or_else(|| format!("{} comes before its parent in the revset", c.short()))?
        } else if in_trunk.contains(parent) {
            trunk.clone()
        } else {
            let candidate = outside_bookmarks
                .get(parent)
                .and_then(|bs| bs.iter().find(|b| pushed.contains_key(*b)));
            match candidate {
                Some(b) => b.clone(),
                None => {
                    return Err(format!(
                        "parent of {0} is neither uploaded nor in trunk; include it, e.g. -r 'trunk()..{0}'",
                        c.short()
                    ))
                }
            }
        };
        branches.insert(c.commit.clone(), branch.clone());
        let (title, body) = mr_text(&c.description);
        plan.push(Entry {
            commit: c.clone(),
            branch,
            target,
            title,
            body,
        });
    }

    eprintln!(
        "Uploading {} change(s) to {remote}, bottom MR targets {trunk}:",
        plan.len()
    );
    for e in &plan {
        eprintln!(
            "  {}  {}  ->  {}   {}",
            e.commit.short(),
            e.branch,
            e.target,
            e.title
        );
    }

    let mut stale: BTreeSet<String> = to_delete.iter().cloned().collect();
    stale.extend(Jj::deleted_managed_bookmarks(prefix, remote)?);
    if !stale.is_empty() {
        let names: Vec<&str> = stale.iter().map(String::as_str).collect();
        eprintln!(
            "Closing {term}s / deleting branches of dropped changes: {}",
            names.join(", ")
        );
    }
    if dry_run {
        return Ok(());
    }

    for e in &plan {
        if !e.commit.bookmarks.contains(&e.branch) {
            Jj::bookmark_set(&e.branch, &e.commit.commit)?;
        }
    }
    if !to_delete.is_empty() {
        Jj::bookmark_delete(&to_delete)?;
    }
    for e in &plan {
        let Some(m) = outgoing.get(&e.commit.change) else {
            continue;
        };
        let mut body = upload_media(&e.body, &fg)?;
        if let Some(block) = stack_block(&m.body) {
            body = format!("{body}\n\n{block}");
        }
        let mr = fg.update(m, Some(&e.title), None, Some(body.trim()))?;
        eprintln!(
            "  sent title/description of {} to {}",
            e.commit.short(),
            mr.reference
        );
        take_back_text(e, &mr)?;
    }
    let branch_names: Vec<&str> = plan.iter().map(|e| e.branch.as_str()).collect();
    if !push(remote, &branch_names)?.ok {
        return Err("push failed".to_string());
    }

    let mut mrs: Vec<Mr> = Vec::new();
    let mut lowest_rewritten: Option<usize> = None;
    for (index, e) in plan.iter().enumerate() {
        let mut found = fg.find(&e.branch)?;
        if let Some(m) = &found {
            if m.state == "merged" {
                eprintln!(
                    "  {} {} is already merged; abandon the change if trunk has it",
                    m.reference, e.branch
                );
                mrs.push(m.clone());
                continue;
            }
            if m.state == "closed" {
                found = fg.reopen(m)?;
            }
        }
        let mr = match found {
            None => {
                let body = upload_media(&e.body, &fg)?;
                let mr = fg.create(&e.branch, &e.target, &e.title, &body, draft)?;
                eprintln!("  created {}  {}", mr.reference, mr.url);
                if take_back_text(e, &mr)? {
                    lowest_rewritten.get_or_insert(index);
                }
                mr
            }
            Some(m) => {
                let base = (m.base != e.target).then_some(e.target.as_str());
                let mr = fg.update(&m, None, base, None)?;
                eprintln!("  updated {}  {}", mr.reference, mr.url);
                mr
            }
        };
        record_mr(&mr.url);
        mrs.push(mr);
    }
    if let Some(index) = lowest_rewritten {
        if !push(remote, &branch_names[index..])?.ok {
            return Err("push of rewritten descriptions failed".to_string());
        }
    }

    let entries: Vec<(&str, &str)> = plan
        .iter()
        .zip(&mrs)
        .map(|(e, m)| (e.branch.as_str(), m.reference.as_str()))
        .collect();
    for (e, mr) in plan.iter().zip(&mrs) {
        if mr.state == "merged" {
            continue;
        }
        let section = if plan.len() > 1 {
            stack_section(&entries, &e.branch, term)
        } else {
            String::new()
        };
        let desc = format!("{}\n\n{section}", strip_stack(&mr.body));
        let desc = desc.trim();
        if mr.body.trim() != desc {
            fg.update(mr, None, None, Some(desc))?;
        }
    }

    if !stale.is_empty() {
        for b in &stale {
            if let Some(mr) = fg.find(b)? {
                if mr.state == "open" {
                    fg.close(&mr)?;
                    eprintln!("  closed {} ({b})", mr.reference);
                }
            }
        }
        let names: Vec<&str> = stale
            .iter()
            .map(String::as_str)
            .filter(|b| pushed.contains_key(*b))
            .collect();
        if !names.is_empty() && !push(remote, &names)?.ok {
            return Err("deleting stale branches failed".to_string());
        }
    }
    Ok(())
}
