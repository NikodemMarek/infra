use std::collections::BTreeMap;
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::{env, fs};

use super::Draft;
use crate::cmd::Result;
use crate::target::Target;

pub struct Owned {
    path: PathBuf,
    ids: BTreeMap<String, String>,
    dirty: bool,
}

impl Owned {
    pub fn load(target: &Target, number: u64) -> Result<Owned> {
        let path = state_path(target, number)?;
        let ids = match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| format!("invalid draft state {}: {e}", path.display()))?,
            Err(e) if e.kind() == ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        Ok(Owned {
            path,
            ids,
            dirty: false,
        })
    }

    pub fn owns(&self, draft: &Draft) -> bool {
        self.ids
            .get(&draft.id)
            .is_some_and(|body| *body == draft.body)
    }

    pub fn record(&mut self, id: &str, body: &str) {
        self.ids.insert(id.to_string(), body.to_string());
        self.dirty = true;
    }

    pub fn forget(&mut self, id: &str) {
        self.dirty |= self.ids.remove(id).is_some();
    }

    pub fn retain(&mut self, drafts: &[Draft]) {
        let before = self.ids.len();
        self.ids.retain(|id, _| drafts.iter().any(|d| d.id == *id));
        self.dirty |= self.ids.len() != before;
    }

    pub fn save(&mut self) -> Result<()> {
        if !self.dirty {
            return Ok(());
        }
        self.write()
            .map_err(|e| format!("cannot update {}: {e}", self.path.display()))?;
        self.dirty = false;
        Ok(())
    }

    fn write(&self) -> io::Result<()> {
        if self.ids.is_empty() {
            return match fs::remove_file(&self.path) {
                Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let tmp = self
            .path
            .with_extension(format!("json.{}.tmp", std::process::id()));
        let text = serde_json::to_string(&self.ids).expect("state serializes to JSON");
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(&tmp, text)?;
        fs::rename(&tmp, &self.path)
    }
}

fn state_path(target: &Target, number: u64) -> Result<PathBuf> {
    let var = |name: &str| env::var_os(name).filter(|v| !v.is_empty());
    let base = match var("XDG_STATE_HOME") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(var("HOME").ok_or("HOME is not set")?).join(".local/state"),
    };
    Ok(base
        .join("forge/drafts")
        .join(&target.host)
        .join(&target.project)
        .join(format!("{number}.json")))
}
