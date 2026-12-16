use super::*;
use std::fs;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

fn fixture(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("jw-beneath-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("root/sub")).unwrap();
    fs::create_dir_all(root.join("outside")).unwrap();
    root
}

fn kind<T>(result: std::io::Result<T>) -> Option<ErrorKind> {
    result.err().map(|e| e.kind())
}

fn within_timeout<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(Duration::from_secs(5)).ok()
}

fn mkfifo(path: &Path) {
    let c = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
}

#[test]
fn reads_regular_file() {
    let root = fixture("read");
    fs::write(root.join("root/sub/f"), b"hello").unwrap();
    let data = read_beneath(&root.join("root"), Path::new("sub/f"), 100).unwrap();
    assert_eq!(data, b"hello");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn open_returns_readable_file() {
    let root = fixture("open");
    fs::write(root.join("root/f"), b"abc").unwrap();
    let mut text = String::new();
    open_beneath(&root.join("root"), Path::new("f"))
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "abc");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn final_symlink_is_error() {
    let root = fixture("finallink");
    fs::write(root.join("outside/secret"), b"s").unwrap();
    symlink(root.join("outside/secret"), root.join("root/link")).unwrap();
    assert!(read_beneath(&root.join("root"), Path::new("link"), 100).is_err());
    assert!(open_beneath(&root.join("root"), Path::new("link")).is_err());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn relative_final_symlink_inside_root_is_error() {
    let root = fixture("innerlink");
    fs::write(root.join("root/real"), b"s").unwrap();
    symlink("real", root.join("root/link")).unwrap();
    assert!(read_beneath(&root.join("root"), Path::new("link"), 100).is_err());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn symlink_directory_in_middle_is_error() {
    let root = fixture("midlink");
    fs::write(root.join("outside/f"), b"s").unwrap();
    symlink(root.join("outside"), root.join("root/dir")).unwrap();
    assert!(read_beneath(&root.join("root"), Path::new("dir/f"), 100).is_err());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn symlink_directory_inside_root_in_middle_is_error() {
    let root = fixture("midlinkin");
    fs::write(root.join("root/sub/f"), b"s").unwrap();
    symlink("sub", root.join("root/dir")).unwrap();
    assert!(read_beneath(&root.join("root"), Path::new("dir/f"), 100).is_err());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn parent_component_is_invalid_input() {
    let root = fixture("dotdot");
    fs::write(root.join("outside/f"), b"s").unwrap();
    let base = root.join("root");
    ["../outside/f", "sub/../../outside/f", "sub/.."]
        .iter()
        .for_each(|rel| {
            assert_eq!(
                kind(read_beneath(&base, Path::new(rel), 100)),
                Some(ErrorKind::InvalidInput),
                "{rel}"
            );
            assert_eq!(
                kind(open_beneath(&base, Path::new(rel))),
                Some(ErrorKind::InvalidInput),
                "{rel}"
            );
        });
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn absolute_rel_is_invalid_input() {
    let root = fixture("abs");
    fs::write(root.join("outside/f"), b"s").unwrap();
    let rel = root.join("outside/f");
    let base = root.join("root");
    assert_eq!(
        kind(read_beneath(&base, &rel, 100)),
        Some(ErrorKind::InvalidInput)
    );
    assert_eq!(
        kind(open_beneath(&base, &rel)),
        Some(ErrorKind::InvalidInput)
    );
    assert_eq!(
        kind(connect_beneath(&base, &rel)),
        Some(ErrorKind::InvalidInput)
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn fifo_is_error_without_blocking() {
    let root = fixture("fifo");
    let base = root.join("root");
    mkfifo(&base.join("pipe"));
    let results = within_timeout(move || {
        (
            read_beneath(&base, Path::new("pipe"), 100).is_err(),
            open_beneath(&base, Path::new("pipe")).is_err(),
        )
    });
    assert_eq!(results, Some((true, true)));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn directory_is_error() {
    let root = fixture("dir");
    assert!(read_beneath(&root.join("root"), Path::new("sub"), 100).is_err());
    assert!(open_beneath(&root.join("root"), Path::new("sub")).is_err());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn missing_file_is_not_found() {
    let root = fixture("missing");
    assert_eq!(
        kind(read_beneath(&root.join("root"), Path::new("nope"), 100)),
        Some(ErrorKind::NotFound)
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn file_over_cap_is_invalid_data() {
    let root = fixture("overcap");
    fs::write(root.join("root/f"), vec![b'x'; 11]).unwrap();
    assert_eq!(
        kind(read_beneath(&root.join("root"), Path::new("f"), 10)),
        Some(ErrorKind::InvalidData)
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn file_exactly_cap_is_ok() {
    let root = fixture("exactcap");
    fs::write(root.join("root/f"), vec![b'x'; 10]).unwrap();
    let data = read_beneath(&root.join("root"), Path::new("f"), 10).unwrap();
    assert_eq!(data, vec![b'x'; 10]);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn connects_to_socket_inside() {
    let root = fixture("sock");
    let listener = UnixListener::bind(root.join("root/sub/s")).unwrap();
    let stream = connect_beneath(&root.join("root"), Path::new("sub/s")).unwrap();
    let accepted = listener.accept().unwrap();
    drop((stream, accepted));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn connect_through_symlink_to_outside_socket_is_error() {
    let root = fixture("socklink");
    let _listener = UnixListener::bind(root.join("outside/s")).unwrap();
    symlink(root.join("outside/s"), root.join("root/link")).unwrap();
    assert!(connect_beneath(&root.join("root"), Path::new("link")).is_err());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn connect_through_symlink_directory_is_error() {
    let root = fixture("socklinkdir");
    let _listener = UnixListener::bind(root.join("outside/s")).unwrap();
    symlink(root.join("outside"), root.join("root/dir")).unwrap();
    assert!(connect_beneath(&root.join("root"), Path::new("dir/s")).is_err());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn connect_to_regular_file_is_invalid_input() {
    let root = fixture("sockfile");
    fs::write(root.join("root/f"), b"x").unwrap();
    assert_eq!(
        kind(connect_beneath(&root.join("root"), Path::new("f"))),
        Some(ErrorKind::InvalidInput)
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn connect_with_parent_component_is_invalid_input() {
    let root = fixture("sockdotdot");
    let _listener = UnixListener::bind(root.join("outside/s")).unwrap();
    assert_eq!(
        kind(connect_beneath(
            &root.join("root"),
            Path::new("../outside/s")
        )),
        Some(ErrorKind::InvalidInput)
    );
    fs::remove_dir_all(&root).unwrap();
}

fn symlinked_root(name: &str) -> (PathBuf, PathBuf, UnixListener) {
    let root = fixture(name);
    fs::write(root.join("root/sub/f"), b"x").unwrap();
    let listener = UnixListener::bind(root.join("root/sub/s")).unwrap();
    let link = root.join("link");
    symlink(root.join("root"), &link).unwrap();
    (root, link, listener)
}

#[test]
fn open_with_symlinked_root_is_refused() {
    let (root, link, _l) = symlinked_root("rootlink-open");
    assert!(open_beneath(&link, Path::new("sub/f")).is_err());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn read_with_symlinked_root_is_refused() {
    let (root, link, _l) = symlinked_root("rootlink-read");
    assert!(read_beneath(&link, Path::new("sub/f"), 100).is_err());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn connect_with_symlinked_root_is_refused() {
    let (root, link, _l) = symlinked_root("rootlink-connect");
    assert!(connect_beneath(&link, Path::new("sub/s")).is_err());
    fs::remove_dir_all(&root).unwrap();
}
