use std::fs::{self, OpenOptions};

use crate::clone;
use crate::jj::{is_commit_id, Jj};
use crate::record::{now, Record, Records};
use crate::session::agent_session_name;
use crate::worker::sandbox_launcher;
use crate::workspace::session_dir;
use crate::SessionTakeArgs;

const NOTHING_TO_TAKE: &str = "nothing to take";

fn visible(jj: &Jj, change: &str) -> Result<Vec<String>, String> {
    let out = jj.query(&[
        "log",
        "--no-graph",
        "-r",
        &format!("change_id({change}) & all()"),
        "-T",
        r#"commit_id ++ "\n""#,
    ])?;
    Ok(out.split_whitespace().map(str::to_string).collect())
}

fn hidden_ancestors(jj: &Jj, start: &str) -> Result<Vec<String>, String> {
    let out = jj.query(&[
        "log",
        "--no-graph",
        "-r",
        &format!("::{start} ~ ::visible_heads()"),
        "-T",
        r#"commit_id ++ "\n""#,
    ])?;
    Ok(out.split_whitespace().map(str::to_string).collect())
}

fn commit_count(git_dir: &str, args: &[&str]) -> Result<u64, String> {
    let out = clone::git_run(git_dir, args)?;
    out.trim()
        .parse()
        .map_err(|_| format!("unexpected output of git {}: {out}", args.join(" ")))
}

fn on_top_of(git_dir: &str, name: &str, start: &str, head: &str) -> Result<(), String> {
    let range = format!("{start}..{head}");
    let all = commit_count(git_dir, &["rev-list", "--count", &range])?;
    let below = commit_count(git_dir, &["rev-list", "--count", "--ancestry-path", &range])?;
    if below == 0 || below != all {
        return Err(format!("{name}'s work is not on top of its start"));
    }
    Ok(())
}

fn same_tree(git_dir: &str, a: &str, b: &str) -> Result<bool, String> {
    let tree = |rev: &str| clone::git_run(git_dir, &["rev-parse", &format!("{rev}^{{tree}}")]);
    Ok(tree(a)?.trim() == tree(b)?.trim())
}

// Leaves the temp ref in place only when there is something to take.
fn fetch_head(
    git_dir: &str,
    source: &str,
    temp: &str,
    name: &str,
    start: &str,
    head: &str,
    launcher: Option<&str>,
) -> Result<bool, String> {
    let staged = clone::fetch_refs(git_dir, source, format!("+{head}:{temp}\n"), launcher)
        .and_then(|()| on_top_of(git_dir, name, start, head))
        .and_then(|()| same_tree(git_dir, head, start).map(|same| !same));
    if staged == Ok(true) {
        return staged;
    }
    let dropped = clone::git_run(git_dir, &["update-ref", "-d", temp]);
    staged.and_then(|changed| dropped.map(|_| changed))
}

fn squash_head(
    jj: &Jj,
    git_dir: &str,
    temp: &str,
    start: &str,
    head: &str,
    target: &str,
) -> Result<(), String> {
    jj.query(&["git", "import"])?;
    clone::git_run(git_dir, &["update-ref", "-d", temp])?;
    jj.query(&[
        "--config",
        "git.abandon-unreachable-commits=false",
        "git",
        "import",
    ])?;
    jj.query(&[
        "squash",
        "--from",
        &format!("{start}..{head}"),
        "--into",
        target,
        "--use-destination-message",
    ])
    .map(|_| ())
}

fn settle(jj: &Jj, name: &str, change: &str) -> Result<String, String> {
    let conflicted = jj.query(&[
        "log",
        "--no-graph",
        "-r",
        &format!("(change_id({change})::) & conflicts()"),
        "-T",
        r#"change_id ++ "\n""#,
    ])?;
    if !conflicted.trim().is_empty() {
        eprintln!("jw: taken {name}, with conflicts in:");
        return Ok(conflicted.trim().to_string());
    }
    let commits = visible(jj, change)?;
    let [commit] = commits.as_slice() else {
        return Err(format!("change {change} is divergent after taking {name}"));
    };
    Ok(commit.clone())
}

fn integrate(dir: &str, name: &str, worker: &Record) -> Result<String, String> {
    let head = worker
        .head
        .as_deref()
        .filter(|h| is_commit_id(h))
        .ok_or_else(|| format!("{name} has no head yet"))?;
    let start = worker
        .start
        .as_deref()
        .filter(|s| is_commit_id(s))
        .ok_or_else(|| format!("{name} has no start commit"))?;
    let source = format!(
        "{}/.jj/repo/store/git",
        session_dir(name, worker).ok_or_else(|| format!("the clone of {name} is gone"))?
    );
    if head == start {
        return Ok(NOTHING_TO_TAKE.to_string());
    }
    let launcher = match (worker.sandboxed, sandbox_launcher()) {
        (true, None) => return Err("worker started sandboxed, this jw has no sandbox".into()),
        (sandboxed, launcher) => launcher.filter(|_| sandboxed),
    };
    let jj = Jj::in_dir(dir);
    jj.status()?;
    let change = jj
        .query(&["log", "--no-graph", "-r", start, "-T", "change_id"])?
        .trim()
        .to_string();
    let current = visible(&jj, &change)?;
    let [target] = current.as_slice() else {
        return Err(if current.is_empty() {
            format!("change {change} was abandoned")
        } else {
            format!("change {change} is divergent")
        });
    };
    let revived = hidden_ancestors(&jj, start)?;
    let git_dir = jj.git_root()?;
    let temp = format!("refs/heads/jw-take-{name}");
    if !fetch_head(
        &git_dir,
        &source,
        &temp,
        name,
        start,
        head,
        launcher.as_deref(),
    )? {
        return Ok(NOTHING_TO_TAKE.to_string());
    }
    let op = jj
        .query(&[
            "--ignore-working-copy",
            "op",
            "log",
            "-n1",
            "--no-graph",
            "-T",
            "id",
        ])?
        .trim()
        .to_string();
    if let Err(e) = squash_head(&jj, &git_dir, &temp, start, head, target) {
        let _ = clone::git_run(&git_dir, &["update-ref", "-d", &temp]);
        return Err(match jj.query(&["op", "restore", &op]) {
            Ok(_) => e,
            Err(restore) => format!("{e}; restoring operation {op} failed: {restore}"),
        });
    }
    let abandoned = if revived.is_empty() {
        Ok(())
    } else {
        let args = ["abandon"]
            .into_iter()
            .chain(revived.iter().map(String::as_str));
        jj.query(&args.collect::<Vec<_>>()).map(|_| ())
    };
    if let Err(e) = abandoned {
        eprintln!("jw: taken {name}, but couldn't abandon the commits it revived: {e}");
    }
    Ok(settle(&jj, name, &change).unwrap_or_else(|e| {
        eprintln!("jw: taken {name}, but {e}");
        change
    }))
}

fn lock(dir: &str) -> Result<fs::File, String> {
    let path = format!("{dir}/.jj/jw-take.lock");
    let file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(&path)
        .map_err(|e| format!("{path}: {e}"))?;
    file.lock().map_err(|e| format!("{path}: {e}"))?;
    Ok(file)
}

pub(crate) fn take(caller: &str, name: &str, discard: bool) -> Result<String, String> {
    let records = Records::open()?;
    let supervisor = records
        .read(caller)?
        .ok_or_else(|| format!("no session record {caller}"))?;
    if supervisor.sandboxed {
        return Err(format!(
            "{caller} is sandboxed: its clone is not trusted, so take runs nothing in it"
        ));
    }
    let dir =
        session_dir(caller, &supervisor).ok_or_else(|| format!("no clone for session {caller}"))?;
    let _lock = lock(&dir)?;
    let worker = records
        .read(name)?
        .ok_or_else(|| format!("no session record {name}"))?;
    if worker.agent.is_none() {
        return Err(format!("{name} is not a worker"));
    }
    if worker.reports_to.as_deref() != Some(caller) {
        return Err(format!("{name} does not report to {caller}"));
    }
    if worker.taken.is_some() {
        return Err(format!("{name} is already taken"));
    }
    let outcome = if discard {
        "discarded".to_string()
    } else {
        integrate(&dir, name, &worker)?
    };
    records.update(name, |r| {
        r.status = Some("done".to_string());
        r.status_at = Some(now());
        r.waiting_for = None;
        r.taken = Some(now());
        true
    })?;
    Ok(outcome)
}

pub fn cmd_session_take(a: SessionTakeArgs) -> Result<(), String> {
    let caller = agent_session_name()?;
    println!("{}", take(&caller, &a.name, a.discard)?);
    Ok(())
}
