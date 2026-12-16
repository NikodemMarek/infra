use std::env;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const ROOT_NAME: &str = "agent-relay";
const DEFAULT_TITLE: &str = "plan";
const MAX_TITLE_CHARS: usize = 100;
const DIR_MODE: u32 = 0o700;
const FILE_MODE: u32 = 0o600;

pub fn stage(session: &str, title: &str, content: &str) -> io::Result<PathBuf> {
    let root = root();
    let dir = root.join(session);
    private_dir(&root)?;
    private_dir(&dir)?;
    let name = file_name(title);
    let path = dir.join(&name);
    let temp = dir.join(format!(".{name}.tmp"));
    write_private(&temp, content)
        .and_then(|()| fs::rename(&temp, &path))
        .inspect_err(|_| {
            let _ = fs::remove_file(&temp);
        })?;
    Ok(path)
}

fn root() -> PathBuf {
    match env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()) {
        Some(runtime) => PathBuf::from(runtime).join(ROOT_NAME),
        None => env::temp_dir().join(format!("{ROOT_NAME}-{}", current_uid())),
    }
}

fn current_uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn file_name(title: &str) -> String {
    let stem: String = title
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(MAX_TITLE_CHARS)
        .collect();
    let stem = if stem.is_empty() {
        DEFAULT_TITLE.to_string()
    } else {
        stem
    };
    format!("{stem}.html")
}

fn private_dir(path: &Path) -> io::Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(DIR_MODE)
        .create(path)?;
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_dir() && metadata.uid() == current_uid() {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} is not a directory owned by this user", path.display()),
        ))
    }
}

fn write_private(path: &Path, content: &str) -> io::Result<()> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(FILE_MODE)
        .open(path)?
        .write_all(content.as_bytes())
}
