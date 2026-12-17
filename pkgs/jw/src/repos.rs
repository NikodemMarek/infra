use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::process;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::procs::home;
use crate::record::valid_name;

pub struct Repo {
    pub name: String,
    pub url: String,
}

pub(crate) fn state_dir() -> PathBuf {
    let state = env::var("XDG_STATE_HOME")
        .ok()
        .filter(|dir| !dir.is_empty())
        .unwrap_or_else(|| format!("{}/.local/state", home()));
    PathBuf::from(state)
}

fn registry_path() -> PathBuf {
    state_dir().join("jw/repos.json")
}

fn load(registry: &Path) -> Result<BTreeMap<String, String>, String> {
    match fs::read(registry) {
        Ok(data) => {
            serde_json::from_slice(&data).map_err(|e| format!("{}: {e}", registry.display()))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(format!("{}: {e}", registry.display())),
    }
}

fn store(registry: &Path, repos: &BTreeMap<String, String>) -> Result<(), String> {
    let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", registry.display());
    if let Some(dir) = registry.parent() {
        fs::create_dir_all(dir).map_err(|e| fail(&e))?;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let tmp = registry.with_extension(format!("json.{}-{nanos}.tmp", process::id()));
    let json = serde_json::to_string_pretty(repos).map_err(|e| fail(&e))?;
    fs::write(&tmp, json).map_err(|e| fail(&e))?;
    fs::rename(&tmp, registry).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        fail(&e)
    })
}

fn lock(registry: &Path) -> Result<File, String> {
    let path = registry.with_extension("json.lock");
    let fail = |e: io::Error| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(fail)?;
    }
    let file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(&path)
        .map_err(fail)?;
    file.lock().map_err(fail)?;
    Ok(file)
}

// A sandboxed session must not claim a name the user will type later.
pub fn registers() -> bool {
    !env::var("AGENT_SANDBOX").is_ok_and(|v| v == "1")
}

pub fn names() -> Result<Vec<String>, String> {
    Ok(load(&registry_path())?.into_keys().collect())
}

pub fn resolve(arg: &str, register: bool) -> Result<Repo, String> {
    resolve_in(&registry_path(), arg, register)
}

pub fn resolve_in(registry: &Path, arg: &str, register: bool) -> Result<Repo, String> {
    let repos = load(registry)?;
    if let Some(url) = repos.get(arg) {
        return Ok(Repo {
            name: arg.to_string(),
            url: url.clone(),
        });
    }
    if let Some(repo) = registered(&repos, arg) {
        return Ok(repo);
    }
    let Some(target) = parse(arg) else {
        let known: Vec<&str> = repos.keys().map(String::as_str).collect();
        return Err(format!(
            "unknown repo {arg}; pass its clone URL (known: {})",
            if known.is_empty() {
                "none".to_string()
            } else {
                known.join(", ")
            }
        ));
    };
    let name = target.1.rsplit('/').next().unwrap_or_default().to_string();
    if !valid_name(&name) || name == "mate" {
        return Err(format!("invalid repo name '{name}' derived from {arg}"));
    }
    if register && !repos.contains_key(&name) {
        let _lock = lock(registry)?;
        let mut repos = load(registry)?;
        if let Some(repo) = registered(&repos, arg) {
            return Ok(repo);
        }
        if !repos.contains_key(&name) {
            repos.insert(name.clone(), arg.to_string());
            store(registry, &repos)?;
        }
    }
    Ok(Repo {
        name,
        url: arg.to_string(),
    })
}

fn registered(repos: &BTreeMap<String, String>, url: &str) -> Option<Repo> {
    repos
        .iter()
        .find(|(_, known)| same(known, url))
        .map(|(name, known)| Repo {
            name: name.clone(),
            url: known.clone(),
        })
}

fn key(url: &str) -> Option<(String, String)> {
    parse(url).map(|(host, path)| (host, path.to_ascii_lowercase()))
}

pub fn same(a: &str, b: &str) -> bool {
    a == b || key(a).is_some_and(|a| key(b) == Some(a))
}

pub type Rules = BTreeMap<String, BTreeMap<String, String>>;

pub fn load_rules() -> Result<Rules, String> {
    let Some(path) = env::var("JW_REPO_CONFIG").ok().filter(|p| !p.is_empty()) else {
        return Ok(Rules::new());
    };
    let fail = |e: &dyn std::fmt::Display| format!("JW_REPO_CONFIG {path}: {e}");
    let data = fs::read(&path).map_err(|e| fail(&e))?;
    serde_json::from_slice(&data).map_err(|e| fail(&e))
}

pub fn config_for(url: &str, rules: &Rules) -> BTreeMap<String, String> {
    let Some((host, path)) = parse(url) else {
        return BTreeMap::new();
    };
    let segments: Vec<String> = path.split('/').map(str::to_ascii_lowercase).collect();
    let mut matching: Vec<(usize, &BTreeMap<String, String>)> = rules
        .iter()
        .filter_map(|(prefix, settings)| {
            let prefix = prefix.trim_matches('/');
            let (rule_host, rule_path) = prefix.split_once('/').unwrap_or((prefix, ""));
            let prefix_segments: Vec<String> = rule_path
                .split('/')
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase)
                .collect();
            (rule_host.eq_ignore_ascii_case(&host) && segments.starts_with(&prefix_segments))
                .then_some((prefix_segments.len(), settings))
        })
        .collect();
    matching.sort_by_key(|(depth, _)| *depth);
    let mut config = BTreeMap::new();
    for (_, settings) in matching {
        config.extend(settings.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    config
}

pub fn parse(url: &str) -> Option<(String, String)> {
    if url.chars().any(char::is_whitespace) {
        return None;
    }
    let (host, path) = match url.split_once("://") {
        Some((_, rest)) => {
            let (authority, path) = rest.split_once('/')?;
            let host = authority.rsplit('@').next()?;
            (host.split(':').next()?, path)
        }
        None => {
            let (login, path) = url.split_once(':')?;
            (login.split_once('@')?.1, path)
        }
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    (!host.is_empty() && !path.is_empty()).then(|| (host.to_ascii_lowercase(), path.to_string()))
}

#[cfg(test)]
#[path = "../tests/unit/repos.rs"]
mod unit_tests;
