use std::fs;
use std::io;
use std::mem;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus};
use std::ptr;
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread;

use crate::serve::{accept, bind};

const FORWARDED_SIGNALS: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP];

static CHILD: AtomicI32 = AtomicI32::new(0);

extern "C" fn forward_signal(signal: libc::c_int) {
    let child = CHILD.load(Ordering::Relaxed);
    if child > 0 {
        unsafe { libc::kill(child, signal) };
    }
}

pub fn run(socket: &Path, session: &str, command: &[String]) -> Result<ExitStatus, String> {
    let (program, args) = command.split_first().ok_or("no command to run")?;
    let listener = bind(socket)?;
    let previous = block_forwarded();
    let session = session.to_string();
    thread::spawn(move || accept(&listener, &session));
    let status = spawn_unblocked(program, args, previous)
        .map_err(|e| format!("cannot run {program}: {e}"))
        .and_then(|mut child| {
            CHILD.store(child.id() as libc::pid_t, Ordering::Relaxed);
            forward_signals();
            set_mask(&previous).map_err(|e| format!("cannot unblock signals: {e}"))?;
            child
                .wait()
                .map_err(|e| format!("waiting for {program} failed: {e}"))
        });
    let _ = fs::remove_file(socket);
    status
}

fn block_forwarded() -> libc::sigset_t {
    let mut blocked: libc::sigset_t = unsafe { mem::zeroed() };
    let mut previous: libc::sigset_t = unsafe { mem::zeroed() };
    unsafe {
        libc::sigemptyset(&mut blocked);
        FORWARDED_SIGNALS.iter().for_each(|&signal| {
            libc::sigaddset(&mut blocked, signal);
        });
        libc::pthread_sigmask(libc::SIG_BLOCK, &blocked, &mut previous);
    }
    previous
}

fn set_mask(mask: &libc::sigset_t) -> io::Result<()> {
    match unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, mask, ptr::null_mut()) } {
        0 => Ok(()),
        code => Err(io::Error::from_raw_os_error(code)),
    }
}

fn forward_signals() {
    FORWARDED_SIGNALS.iter().for_each(|&signal| unsafe {
        libc::signal(signal, forward_signal as *const () as libc::sighandler_t);
    });
}

fn spawn_unblocked(program: &str, args: &[String], mask: libc::sigset_t) -> io::Result<Child> {
    let mut command = Command::new(program);
    command.args(args);
    unsafe { command.pre_exec(move || set_mask(&mask)) };
    command.spawn()
}
