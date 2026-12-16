use std::ffi::{CString, OsString};
use std::fs::{self, File};
use std::io::{self, Read};
use std::mem;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixStream;
use std::path::{Component, Path};

const RESOLVE: u64 =
    libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_MAGICLINKS;

fn c_string(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains NUL"))
}

fn relative(rel: &Path) -> io::Result<CString> {
    let confined = rel
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if confined {
        c_string(rel)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path must be relative without '..'",
        ))
    }
}

fn owned(fd: libc::c_long) -> io::Result<OwnedFd> {
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedFd::from_raw_fd(fd as RawFd) })
    }
}

fn open_dir(root: &Path) -> io::Result<OwnedFd> {
    let root = c_string(root)?;
    let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    owned(libc::c_long::from(unsafe {
        libc::open(root.as_ptr(), flags)
    }))
}

fn openat2(root: &Path, rel: &Path, flags: libc::c_int) -> io::Result<OwnedFd> {
    let rel = relative(rel)?;
    let dir = open_dir(root)?;
    let mut how: libc::open_how = unsafe { mem::zeroed() };
    how.flags = flags as u64;
    how.resolve = RESOLVE;
    owned(unsafe {
        libc::syscall(
            libc::SYS_openat2,
            dir.as_raw_fd(),
            rel.as_ptr(),
            &how as *const libc::open_how,
            mem::size_of::<libc::open_how>(),
        )
    })
}

pub fn open_beneath(root: &Path, rel: &Path) -> io::Result<File> {
    let flags = libc::O_RDONLY | libc::O_NONBLOCK | libc::O_CLOEXEC | libc::O_NOCTTY;
    let file = File::from(openat2(root, rel, flags)?);
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ))
    }
}

pub fn read_dir_beneath(root: &Path, rel: &Path) -> io::Result<Vec<OsString>> {
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;
    let dir = File::from(openat2(root, rel, flags)?);
    fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect()
}

pub fn read_beneath(root: &Path, rel: &Path, cap: u64) -> io::Result<Vec<u8>> {
    let too_large = || io::Error::new(io::ErrorKind::InvalidData, "file exceeds the size cap");
    let file = open_beneath(root, rel)?;
    if file.metadata()?.len() > cap {
        return Err(too_large());
    }
    let mut data = Vec::new();
    file.take(cap.saturating_add(1)).read_to_end(&mut data)?;
    if data.len() as u64 > cap {
        Err(too_large())
    } else {
        Ok(data)
    }
}

pub fn connect_beneath(root: &Path, rel: &Path) -> io::Result<UnixStream> {
    let file = File::from(openat2(root, rel, libc::O_PATH | libc::O_CLOEXEC)?);
    if !file.metadata()?.file_type().is_socket() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a socket"));
    }
    UnixStream::connect(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

#[cfg(test)]
#[path = "../tests/unit/beneath.rs"]
mod tests;
