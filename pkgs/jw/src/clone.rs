use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::cmd::output_timeout;
use crate::jj::{is_commit_id, Contained, Jj};
use crate::repos;

const START_BOOKMARK: &str = "jw-start";
const CLONE_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const REMOTE_REFS: [&str; 2] = ["refs/remotes/origin/", "refs/jj/remote-bookmarks/origin/"];
pub const SOURCE_GIT_DIR: &str = "/.jj/repo/store/git";
const FETCH_UPLOAD_PACK: &str = "git -c uploadpack.allowAnySHA1InWant=true upload-pack";

type Config = std::collections::BTreeMap<String, String>;

pub fn create(dir: &Path, url: &str, from: Option<Source>) -> Result<(), String> {
    let (parent, name) = match (dir.parent(), dir.file_name().and_then(|n| n.to_str())) {
        (Some(parent), Some(name)) if dir.is_absolute() => (parent, name),
        _ => return Err(format!("{}: not an absolute UTF-8 path", dir.display())),
    };
    match fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() && is_empty_dir(dir) => {}
        Ok(_) => return Err(format!("{} already exists", dir.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    }
    let parent = parent
        .to_str()
        .ok_or_else(|| format!("{}: not a UTF-8 path", dir.display()))?;
    let made = repos::load_rules().and_then(|rules| {
        let config = repos::config_for(url, &rules);
        match from {
            None => clone(parent, name, url, &config),
            Some(source) => copy(parent, name, url, &config, source),
        }
    });
    if made.is_err() {
        let _ = fs::remove_dir_all(dir);
    }
    made
}

pub fn set_trunk(dir: &str, alias: &str) -> Result<(), String> {
    Jj::in_dir(dir)
        .query(&[
            "config",
            "set",
            "--repo",
            r#"revset-aliases."trunk()""#,
            alias,
        ])
        .map(|_| ())
}

fn is_empty_dir(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_none())
}

fn run(cmd: &mut Command, what: &str, input: Option<String>) -> Result<String, String> {
    cmd.stderr(Stdio::piped()).process_group(0);
    match output_timeout(cmd, input, CLONE_TIMEOUT) {
        Ok(Some(out)) if out.status.success() => Ok(String::from_utf8_lossy(&out.stdout).into()),
        Ok(Some(out)) => Err(format!(
            "`{what}`: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )),
        Ok(None) => Err(format!("`{what}` timed out")),
        Err(e) => Err(format!("`{what}`: {e}")),
    }
}

// Non-colocated: nix ignores untracked files in colocated repos, and a `.git` in the
// workspace is a git dir the sandbox would have to place.
fn clone(parent: &str, name: &str, url: &str, config: &Config) -> Result<(), String> {
    let mut cmd = Command::new("jj");
    cmd.current_dir(parent)
        .args(["--no-pager", "git", "clone", "--no-colocate", url, name]);
    run(&mut cmd, &format!("jj git clone {url}"), None)?;
    let jj = Jj::in_dir(&format!("{parent}/{name}"));
    apply_config(&jj, config)?;
    jj.query(&["new", "trunk()"]).map(|_| ())
}

fn apply_config(jj: &Jj, config: &Config) -> Result<(), String> {
    for (key, value) in config {
        let quoted = serde_json::to_string(value).map_err(|e| format!("{key}: {e}"))?;
        jj.query(&["config", "set", "--repo", key, &quoted])?;
    }
    Ok(())
}

// Pinned to the receiving git dir, so the repo config of jw's cwd (insteadOf,
// protocol.ext.allow) never applies.
fn git(git_dir: &str) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(git_dir).arg("--git-dir").arg(git_dir);
    cmd
}

pub struct Source<'a> {
    pub git_dir: &'a str,
    pub sha: &'a str,
    pub offline_launcher: Option<&'a str>,
}

pub struct Store {
    git_dir: String,
    contained: Option<Contained>,
}

impl Store {
    pub fn new(git_dir: &str, contained: Option<Contained>) -> Store {
        Store {
            git_dir: git_dir.to_string(),
            contained,
        }
    }

    fn command(&self) -> Command {
        match &self.contained {
            Some(contained) => {
                let mut cmd = contained.command("git");
                cmd.arg("--git-dir").arg(&self.git_dir);
                cmd
            }
            None => git(&self.git_dir),
        }
    }

    pub fn run(&self, args: &[&str]) -> Result<String, String> {
        run(
            self.command().args(args),
            &format!("git {}", args.join(" ")),
            None,
        )
    }

    // A fetch, not `git clone <path>`: that hardlinks the objects, and a sandbox running as the
    // same uid could rewrite a shared inode in place. Only upload-pack runs in the source, so
    // none of the source's git config (fsmonitor, hooks) runs here.
    pub fn fetch(
        &self,
        source: &str,
        refspecs: String,
        offline_launcher: Option<&str>,
    ) -> Result<(), String> {
        let serve = serve_command(offline_launcher, source)?;
        run(
            self.command().args([
                "fetch",
                "--no-tags",
                "--no-write-fetch-head",
                "--stdin",
                &format!("--upload-pack={serve}"),
                source,
            ]),
            &format!("git fetch from {source}"),
            Some(refspecs),
        )
        .map(|_| ())
    }

    // jj keeps remote bookmarks under refs/jj/remote-bookmarks; older versions, and exports,
    // leave them under refs/remotes.
    fn remote_bookmarks(
        &self,
        source: &str,
        offline_launcher: Option<&str>,
    ) -> Result<BTreeMap<String, String>, String> {
        let serve = serve_command(offline_launcher, source)?;
        let listed = run(
            self.command()
                .args(["ls-remote", &format!("--upload-pack={serve}"), source]),
            &format!("git ls-remote {source}"),
            None,
        )?;
        let mut found = BTreeMap::new();
        for prefix in REMOTE_REFS {
            for (sha, name) in listed.lines().filter_map(|l| {
                let (sha, reference) = l.split_once('\t')?;
                Some((sha, reference.strip_prefix(prefix)?))
            }) {
                if name != "HEAD" && is_commit_id(sha) {
                    found.insert(name.to_string(), sha.to_string());
                }
            }
        }
        Ok(found)
    }
}

fn serve_command(offline_launcher: Option<&str>, source: &str) -> Result<String, String> {
    offline_launcher
        .map(|launcher| upload_pack_in(launcher, source, FETCH_UPLOAD_PACK))
        .transpose()
        .map(|serve| serve.unwrap_or_else(|| FETCH_UPLOAD_PACK.to_string()))
}

pub fn source_root(source: &str) -> Result<String, String> {
    let root = source
        .strip_suffix(SOURCE_GIT_DIR)
        .filter(|root| root.starts_with('/'))
        .ok_or_else(|| format!("{source} is not a clone's git dir"))?;
    Path::new(SOURCE_GIT_DIR.trim_start_matches('/'))
        .components()
        .scan(PathBuf::from(root), |path, part| {
            path.push(part);
            Some(path.clone())
        })
        .try_for_each(|path| match fs::symlink_metadata(&path) {
            Ok(m) if m.file_type().is_symlink() => Err(format!("{} is a symlink", path.display())),
            Ok(m) if m.is_dir() => Ok(()),
            Ok(_) => Err(format!("{} is not a directory", path.display())),
            Err(e) => Err(format!("{}: {e}", path.display())),
        })?;
    Ok(root.to_string())
}

fn shell_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

fn upload_pack_in(launcher: &str, source: &str, command: &str) -> Result<String, String> {
    source_root(source).map(|root| {
        format!(
            "{} --offline --read {} -- {command}",
            shell_quote(launcher),
            shell_quote(&root)
        )
    })
}

fn copy(
    parent: &str,
    name: &str,
    url: &str,
    config: &Config,
    Source {
        git_dir: source,
        sha,
        offline_launcher,
    }: Source,
) -> Result<(), String> {
    if !is_commit_id(sha) {
        return Err(format!("not a commit id: {sha}"));
    }
    if !source.starts_with('/') {
        return Err(format!("not an absolute git dir: {source}"));
    }
    Jj::in_dir(parent).query(&["git", "init", "--no-colocate", name])?;
    let dir = format!("{parent}/{name}");
    let store = Store::new(&format!("{dir}/.jj/repo/store/git"), None);
    let bookmarks = store.remote_bookmarks(source, offline_launcher)?;
    let jj = Jj::in_dir(&dir);
    apply_config(&jj, config)?;
    jj.query(&["git", "remote", "add", "origin", url])?;
    let start_ref = format!("refs/heads/{START_BOOKMARK}");
    let mut refspecs = format!("+{sha}:{start_ref}\n");
    for (bookmark, target) in &bookmarks {
        refspecs.push_str(&format!("+{target}:refs/remotes/origin/{bookmark}\n"));
    }
    store.fetch(source, refspecs, offline_launcher)?;
    jj.query(&["git", "import"])?;
    jj.query(&["new", sha])?;
    store.run(&["update-ref", "-d", &start_ref])?;
    jj.query(&[
        "--config",
        "git.abandon-unreachable-commits=false",
        "git",
        "import",
    ])
    .map(|_| ())
}

#[cfg(test)]
#[path = "../tests/unit/clone.rs"]
mod unit_tests;
