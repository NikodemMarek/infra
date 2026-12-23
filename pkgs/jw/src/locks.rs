use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use crate::repos::state_dir;

pub(crate) const TAKE_LOCKS: &str = "jw/take-locks";
pub(crate) const TURN_LOCKS: &str = "jw/turn-locks";

fn lock_path(locks: &str, name: &str) -> PathBuf {
    state_dir().join(locks).join(name)
}

pub(crate) fn lock_file(path: &Path) -> Result<File, String> {
    let fail = |e: io::Error| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(fail)?;
    }
    let file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .map_err(fail)?;
    file.lock().map_err(fail)?;
    Ok(file)
}

pub(crate) fn acquire(locks: &str, name: &str) -> Result<File, String> {
    lock_file(&lock_path(locks, name))
}

pub(crate) fn remove(locks: &str, name: &str) -> Result<(), String> {
    let path = lock_path(locks, name);
    match fs::remove_file(&path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(format!("{}: {e}", path.display())),
        _ => Ok(()),
    }
}

pub(crate) fn left_behind(locks: &str, name: &str) -> Result<bool, String> {
    let path = lock_path(locks, name);
    let fail = |e: io::Error| format!("{}: {e}", path.display());
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(fail(e)),
    };
    match file.try_lock_shared() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(e)) => Err(fail(e)),
    }
}
