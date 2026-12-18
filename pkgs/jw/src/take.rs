use std::fs::{self, OpenOptions};

use crate::clone::{self, Store, SOURCE_GIT_DIR};
use crate::jj::{is_commit_id, Contained, Jj};
use crate::record::{now, Record, Records};
use crate::repos::state_dir;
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

fn commit_count(store: &Store, args: &[&str]) -> Result<u64, String> {
    let out = store.run(args)?;
    out.trim()
        .parse()
        .map_err(|_| format!("unexpected output of git {}: {out}", args.join(" ")))
}

fn on_top_of(store: &Store, name: &str, start: &str, head: &str) -> Result<(), String> {
    let range = format!("{start}..{head}");
    let all = commit_count(store, &["rev-list", "--count", &range])?;
    let below = commit_count(store, &["rev-list", "--count", "--ancestry-path", &range])?;
    if below == 0 || below != all {
        return Err(format!("{name}'s work is not on top of its start"));
    }
    Ok(())
}

fn same_tree(store: &Store, a: &str, b: &str) -> Result<bool, String> {
    let tree = |rev: &str| store.run(&["rev-parse", &format!("{rev}^{{tree}}")]);
    Ok(tree(a)?.trim() == tree(b)?.trim())
}

// Leaves the temp ref in place only when there is something to take.
fn fetch_head(
    store: &Store,
    source: &str,
    temp: &str,
    name: &str,
    start: &str,
    head: &str,
    launcher: Option<&str>,
) -> Result<bool, String> {
    let staged = store
        .fetch(source, format!("+{head}:{temp}\n"), launcher)
        .and_then(|()| on_top_of(store, name, start, head))
        .and_then(|()| same_tree(store, head, start).map(|same| !same));
    if staged == Ok(true) {
        return staged;
    }
    let dropped = store.run(&["update-ref", "-d", temp]);
    staged.and_then(|changed| dropped.map(|_| changed))
}

fn is_immutable(jj: &Jj, start: &str) -> Result<bool, String> {
    let out = jj.query(&[
        "log",
        "--no-graph",
        "-r",
        &format!("{start} & immutable()"),
        "-T",
        r#"commit_id ++ "\n""#,
    ])?;
    Ok(!out.trim().is_empty())
}

fn change_of(jj: &Jj, revision: &str) -> Result<String, String> {
    let out = jj.query(&["log", "--no-graph", "-r", revision, "-T", "change_id"])?;
    Ok(out.trim().to_string())
}

fn start_target(jj: &Jj, start: &str) -> Result<(String, String), String> {
    let change = change_of(jj, start)?;
    let current = visible(jj, &change)?;
    match current.as_slice() {
        [commit] => Ok((change, commit.clone())),
        [] => Err(format!("change {change} was abandoned")),
        _ => Err(format!("change {change} is divergent")),
    }
}

fn fold_into_head(jj: &Jj, start: &str, head: &str) -> Result<(), String> {
    let below = format!("({start}..{head}) ~ {head}");
    let found = jj.query(&["log", "--no-graph", "-r", &below, "-T", "commit_id"])?;
    if found.trim().is_empty() {
        return Ok(());
    }
    jj.query(&[
        "squash",
        "--from",
        &below,
        "--into",
        head,
        "--use-destination-message",
    ])
    .map(|_| ())
}

fn squash_head(
    jj: &Jj,
    store: &Store,
    temp: &str,
    start: &str,
    head: &str,
    target: Option<&str>,
) -> Result<(), String> {
    jj.query(&["git", "import"])?;
    store.run(&["update-ref", "-d", temp])?;
    jj.query(&[
        "--config",
        "git.abandon-unreachable-commits=false",
        "git",
        "import",
    ])?;
    match target {
        Some(target) => jj
            .query(&[
                "squash",
                "--from",
                &format!("{start}..{head}"),
                "--into",
                target,
                "--use-destination-message",
            ])
            .map(|_| ()),
        None => fold_into_head(jj, start, head),
    }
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

fn contained_in(
    caller: &str,
    dir: &str,
    source: &str,
    supervisor: &Record,
) -> Result<Option<Contained>, String> {
    supervisor
        .sandboxed
        .then(|| {
            let launcher = sandbox_launcher()
                .ok_or_else(|| format!("{caller} is sandboxed, this jw has no sandbox"))?;
            let root = clone::source_root(source)?;
            Ok::<_, String>(Contained::new(
                &launcher,
                &[("--write", dir), ("--read", &root)],
            ))
        })
        .transpose()
}

fn integrate(
    caller: &str,
    dir: &str,
    name: &str,
    worker: &Record,
    supervisor: &Record,
) -> Result<String, String> {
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
        "{}{SOURCE_GIT_DIR}",
        session_dir(name, worker).ok_or_else(|| format!("the clone of {name} is gone"))?
    );
    if head == start {
        return Ok(NOTHING_TO_TAKE.to_string());
    }
    let contained = contained_in(caller, dir, &source, supervisor)?;
    let launcher = match (worker.sandboxed, sandbox_launcher()) {
        (true, None) => return Err("worker started sandboxed, this jw has no sandbox".into()),
        (sandboxed, launcher) => launcher.filter(|_| sandboxed && contained.is_none()),
    };
    let jj = match &contained {
        Some(contained) => Jj::contained(dir, contained.clone()),
        None => Jj::in_dir(dir),
    };
    jj.status()?;
    let target = if is_immutable(&jj, start)? {
        None
    } else {
        Some(start_target(&jj, start)?)
    };
    let revived = hidden_ancestors(&jj, start)?;
    let store = Store::new(&jj.git_root()?, contained);
    let temp = format!("refs/heads/jw-take-{name}");
    if !fetch_head(
        &store,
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
    let target_commit = target.as_ref().map(|(_, commit)| commit.as_str());
    if let Err(e) = squash_head(&jj, &store, &temp, start, head, target_commit) {
        let _ = store.run(&["update-ref", "-d", &temp]);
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
    let change = match target {
        Some((change, _)) => change,
        None => change_of(&jj, head)?,
    };
    Ok(settle(&jj, name, &change).unwrap_or_else(|e| {
        eprintln!("jw: taken {name}, but {e}");
        change
    }))
}

fn lock(caller: &str) -> Result<fs::File, String> {
    let dir = state_dir().join("jw/take-locks");
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(caller);
    let file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    file.lock()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(file)
}

pub(crate) fn take(caller: &str, name: &str, discard: bool) -> Result<String, String> {
    let records = Records::open()?;
    let supervisor = records
        .read(caller)?
        .ok_or_else(|| format!("no session record {caller}"))?;
    let dir =
        session_dir(caller, &supervisor).ok_or_else(|| format!("no clone for session {caller}"))?;
    let _lock = lock(caller)?;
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
        integrate(caller, &dir, name, &worker, &supervisor)?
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
