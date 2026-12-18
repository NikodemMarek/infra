use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_agent-relay");
const SESSION: &str = "s-a";
const FAKES: [&str; 4] = ["jw", "plan-review", "event-pub", "common.sh"];
static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct Env {
    root: PathBuf,
}

impl Env {
    fn new() -> Env {
        let root = std::env::temp_dir().join(format!(
            "agent-relay-test-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(root.join("log")).unwrap();
        fs::create_dir_all(root.join("xdg")).unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake");
        FAKES.iter().for_each(|name| {
            let target = bin.join(name);
            fs::copy(source.join(name), &target).unwrap();
            fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
        });
        Env { root }
    }

    fn socket(&self) -> PathBuf {
        self.root.join("relay.sock")
    }

    fn xdg(&self) -> PathBuf {
        self.root.join("xdg")
    }

    fn path(&self) -> OsString {
        let mut paths = vec![self.root.join("bin")];
        paths.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        std::env::join_paths(paths).unwrap()
    }

    fn command(&self) -> Command {
        let mut command = Command::new(BIN);
        command
            .current_dir(&self.root)
            .env("PATH", self.path())
            .env("XDG_RUNTIME_DIR", self.xdg())
            .env("FAKE_LOG_DIR", self.root.join("log"))
            .env("AGENT_SESSION", "evil")
            .env("AGENT_RELAY_SOCKET", self.socket());
        command
    }

    fn serve(&self) -> Server {
        let child = self
            .command()
            .args(["serve", "--session", SESSION, "--socket"])
            .arg(self.socket())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        wait_until("relay to accept connections", || {
            UnixStream::connect(self.socket()).is_ok()
        });
        Server { child }
    }

    fn send(&self, program: &str, args: &[&str], stdin: &[u8]) -> Reply {
        let mut child = self
            .command()
            .arg("send")
            .arg(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut pipe = child.stdin.take().unwrap();
        let input = stdin.to_vec();
        let writer = std::thread::spawn(move || {
            let _ = pipe.write_all(&input);
        });
        let output = child.wait_with_output().unwrap();
        writer.join().unwrap();
        Reply {
            code: output.status.code().unwrap(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    fn log(&self, program: &str) -> Vec<Value> {
        fs::read_to_string(self.root.join("log").join(format!("{program}.log")))
            .map(|text| {
                text.lines()
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn calls(&self, program: &str, head: &[&str]) -> Vec<Value> {
        self.log(program)
            .into_iter()
            .filter(|record| argv(record).iter().take(head.len()).eq(head.iter()))
            .collect()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct Server {
    child: Child,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Reply {
    code: i32,
    stdout: String,
    stderr: String,
}

fn argv(record: &Value) -> Vec<&str> {
    record["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item.as_str().unwrap())
        .collect()
}

fn wait_until(what: &str, condition: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let met = std::iter::repeat_with(|| {
        let done = condition();
        if !done {
            sleep(Duration::from_millis(20));
        }
        done
    })
    .take_while(|_| Instant::now() < deadline)
    .any(|done| done);
    assert!(met, "timed out waiting for {what}");
}

fn wait_for(path: &Path) {
    wait_until(&path.display().to_string(), || path.exists());
}

fn wait_timeout(child: &mut Child, limit: Duration) -> ExitStatus {
    let deadline = Instant::now() + limit;
    let status = std::iter::repeat_with(|| {
        let status = child.try_wait().unwrap();
        if status.is_none() {
            sleep(Duration::from_millis(20));
        }
        status
    })
    .take_while(|_| Instant::now() < deadline)
    .flatten()
    .next();
    status.unwrap_or_else(|| {
        let _ = child.kill();
        let _ = child.wait();
        panic!("child still running after {limit:?}")
    })
}

fn code(output: &Output) -> i32 {
    output.status.code().unwrap()
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn mentions_socket(stderr: &str, path: &Path) -> bool {
    stderr.to_lowercase().contains("socket") || stderr.contains(&path.display().to_string())
}

#[test]
fn identity_and_cwd_are_forced() {
    let env = Env::new();
    let _server = env.serve();
    let reply = env.send(
        "jw",
        &["session", "set", "-s", SESSION, "--title", "T"],
        b"",
    );
    assert_eq!(reply.code, 0, "{}", reply.stderr);
    let calls = env.calls("jw", &["session", "set"]);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["session"], SESSION);
    assert_eq!(calls[0]["cwd"], "/");
    assert_eq!(argv(&calls[0]), ["session", "set", "--title", "T"]);
}

#[test]
fn session_get_defaults_to_own_session() {
    let env = Env::new();
    let _server = env.serve();
    let reply = env.send("jw", &["session", "get"], b"");
    assert_eq!(reply.code, 0, "{}", reply.stderr);
    let calls = env.calls("jw", &["session", "get"]);
    assert!(calls
        .iter()
        .any(|call| argv(call) == ["session", "get", "-s", SESSION]));
}

#[test]
fn msg_argv_is_rewritten_with_from() {
    let env = Env::new();
    let _server = env.serve();
    let reply = env.send("jw", &["msg", "s-boss", "hello", "world"], b"");
    assert_eq!(reply.code, 0, "{}", reply.stderr);
    let calls = env.calls("jw", &["msg"]);
    assert_eq!(calls.len(), 1);
    assert_eq!(
        argv(&calls[0]),
        ["msg", "--from", SESSION, "s-boss", "--", "hello", "world"]
    );
    assert_eq!(calls[0]["session"], SESSION);
}

#[test]
fn msg_to_unrelated_session_is_denied_and_not_run() {
    let env = Env::new();
    let _server = env.serve();
    let reply = env.send("jw", &["msg", "s-x", "hi"], b"");
    assert_ne!(reply.code, 0);
    assert!(
        reply.stderr.contains("agent-relay: denied:"),
        "{}",
        reply.stderr
    );
    assert!(env.calls("jw", &["msg"]).is_empty());
}

#[test]
fn event_pub_session_is_overwritten() {
    let env = Env::new();
    let _server = env.serve();
    let reply = env.send(
        "event-pub",
        &["claude.waiting"],
        br#"{"session":"s-x","detail":"d"}"#,
    );
    assert_eq!(reply.code, 0, "{}", reply.stderr);
    let calls = env.log("event-pub");
    assert_eq!(calls.len(), 1);
    assert_eq!(argv(&calls[0]), ["claude.waiting"]);
    assert_eq!(calls[0]["session"], SESSION);
    assert_eq!(calls[0]["cwd"], "/");
    let body: Value = serde_json::from_str(calls[0]["stdin"].as_str().unwrap()).unwrap();
    assert_eq!(body, json!({"session": SESSION, "detail": "d"}));
}

#[test]
fn event_pub_non_object_or_other_type_is_denied_and_not_run() {
    let env = Env::new();
    let _server = env.serve();
    let replies = [
        env.send("event-pub", &["claude.waiting"], b"[1]"),
        env.send("event-pub", &["claude.waiting"], b"nope"),
        env.send("event-pub", &["claude.done"], b"{}"),
    ];
    assert!(replies.iter().all(|reply| reply.code != 0));
    assert!(replies
        .iter()
        .all(|reply| reply.stderr.contains("agent-relay: denied:")));
    assert!(env.log("event-pub").is_empty());
}

#[test]
fn publish_stages_a_stable_file_per_title_and_keeps_it() {
    let env = Env::new();
    let _server = env.serve();
    let title = "My-Title.v2";
    let replies = [
        env.send("plan-review", &["publish", "-", title], b"<h1>first</h1>"),
        env.send("plan-review", &["publish", "-", title], b"<h1>second</h1>"),
    ];
    assert!(replies.iter().all(|reply| reply.code == 0));
    let calls = env.log("plan-review");
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().all(|call| {
        let words = argv(call);
        words[0] == "publish" && words[2] == title && call["session"] == SESSION
    }));
    let paths: Vec<PathBuf> = calls
        .iter()
        .map(|call| PathBuf::from(call["file"]["path"].as_str().unwrap()))
        .collect();
    assert_eq!(paths[0], paths[1]);
    assert_eq!(
        paths[0],
        env.xdg()
            .join("agent-relay")
            .join(SESSION)
            .join(format!("{title}.html"))
    );
    assert_eq!(calls[0]["file"]["exists"], true);
    assert_eq!(calls[0]["file"]["content"], "<h1>first</h1>");
    assert_eq!(calls[1]["file"]["exists"], true);
    assert_eq!(calls[1]["file"]["content"], "<h1>second</h1>");
    assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "<h1>second</h1>");
    assert_eq!(mode(paths[0].parent().unwrap()), 0o700);
    assert_eq!(mode(paths[0].parent().unwrap().parent().unwrap()), 0o700);
}

#[test]
fn publish_with_different_titles_stages_different_files() {
    let env = Env::new();
    let _server = env.serve();
    let replies = [
        env.send("plan-review", &["publish", "-", "one"], b"a"),
        env.send("plan-review", &["publish", "-", "two"], b"b"),
    ];
    assert!(replies.iter().all(|reply| reply.code == 0));
    let calls = env.log("plan-review");
    assert_eq!(calls.len(), 2);
    assert_ne!(calls[0]["file"]["path"], calls[1]["file"]["path"]);
}

#[test]
fn publish_with_explicit_path_is_denied_and_not_run() {
    let env = Env::new();
    let _server = env.serve();
    let reply = env.send("plan-review", &["publish", "/etc/passwd", "T"], b"");
    assert_ne!(reply.code, 0);
    assert!(
        reply.stderr.contains("agent-relay: denied:"),
        "{}",
        reply.stderr
    );
    assert!(env.log("plan-review").is_empty());
}

#[test]
fn plan_review_ask_is_forwarded_unchanged() {
    let env = Env::new();
    let _server = env.serve();
    let reply = env.send("plan-review", &["ask"], br#"{"question":"q"}"#);
    assert_eq!(reply.code, 0, "{}", reply.stderr);
    let calls = env.log("plan-review");
    assert_eq!(calls.len(), 1);
    assert_eq!(argv(&calls[0]), ["ask"]);
    assert_eq!(calls[0]["stdin"], r#"{"question":"q"}"#);
    assert_eq!(calls[0]["session"], SESSION);
}

#[test]
fn session_list_keeps_only_self_and_reports() {
    let env = Env::new();
    let _server = env.serve();
    let reply = env.send("jw", &["session", "list", "--all"], b"");
    assert_eq!(reply.code, 0, "{}", reply.stderr);
    let names: BTreeSet<String> = reply
        .stdout
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .map(|record| record["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        names,
        BTreeSet::from([SESSION.to_string(), "s-kid".to_string()])
    );
    let calls = env.calls("jw", &["session", "list"]);
    assert_eq!(calls.len(), 1);
    assert_eq!(argv(&calls[0]), ["session", "list"]);
}

#[test]
fn denied_requests_spawn_nothing() {
    let env = Env::new();
    let _server = env.serve();
    let marker = env.root.join("denied-marker");
    let touch = format!("touch {}", marker.display());
    let replies = [
        env.send("jw", &["agent", "do", "it"], b""),
        env.send("jw", &["session", "status", "done"], b""),
        env.send("jw", &["session", "get", "-s", "s-x"], b""),
        env.send("jw", &["hook"], b""),
        env.send("sh", &["-c", &touch], b""),
    ];
    assert!(replies.iter().all(|reply| reply.code != 0));
    assert!(replies
        .iter()
        .all(|reply| reply.stderr.contains("agent-relay: denied:")));
    assert!(replies.iter().all(|reply| reply.stdout.is_empty()));
    assert!(env.calls("jw", &["agent"]).is_empty());
    assert!(env.calls("jw", &["session", "status"]).is_empty());
    assert!(env.calls("jw", &["hook"]).is_empty());
    assert!(!marker.exists());
}

const GENERIC_FAILURE: i32 = 1;

impl Env {
    fn send_to(&self, socket: Option<&Path>) -> Output {
        let mut command = self.command();
        command.args(["send", "jw", "done"]);
        match socket {
            Some(path) => command.env("AGENT_RELAY_SOCKET", path),
            None => command.env_remove("AGENT_RELAY_SOCKET"),
        };
        command.stdin(Stdio::null()).output().unwrap()
    }
}

#[test]
fn send_unreachable_cases_share_one_code_distinct_from_denied() {
    let env = Env::new();
    let _server = env.serve();
    let denied = env.send("jw", &["agent"], b"");
    let missing_path = env.root.join("missing.sock");
    let stale_path = env.root.join("stale.sock");
    drop(UnixListener::bind(&stale_path).unwrap());
    let unset = env.send_to(None);
    let missing = env.send_to(Some(&missing_path));
    let stale = env.send_to(Some(&stale_path));
    let unreachable = code(&unset);
    assert_eq!(code(&missing), unreachable);
    assert_eq!(code(&stale), unreachable);
    assert!([0, GENERIC_FAILURE, denied.code]
        .iter()
        .all(|other| *other != unreachable));
    assert!([&unset, &missing, &stale]
        .iter()
        .all(|output| output.stdout.is_empty()));
    assert!(mentions_socket(
        &String::from_utf8_lossy(&unset.stderr),
        Path::new("AGENT_RELAY_SOCKET")
    ));
    assert!(mentions_socket(
        &String::from_utf8_lossy(&missing.stderr),
        &missing_path
    ));
    assert!(mentions_socket(
        &String::from_utf8_lossy(&stale.stderr),
        &stale_path
    ));
}

#[test]
fn send_non_utf8_stdin_is_invalid_with_its_own_exit_code() {
    let env = Env::new();
    let _server = env.serve();
    let denied = env.send("jw", &["agent"], b"");
    let unreachable = code(&env.send_to(Some(&env.root.join("missing.sock"))));
    let invalid = env.send("event-pub", &["claude.waiting"], &[0xff, 0xfe, 0xfd]);
    assert!([0, GENERIC_FAILURE, denied.code, unreachable]
        .iter()
        .all(|other| *other != invalid.code));
    assert!(!invalid.stderr.is_empty());
    assert!(invalid.stdout.is_empty());
    assert!(env.log("event-pub").is_empty());
}

#[test]
fn send_non_utf8_stdin_is_invalid_even_without_a_server() {
    let env = Env::new();
    let invalid = env.send("event-pub", &["claude.waiting"], &[0xff, 0xfe]);
    let unreachable = code(&env.send_to(None));
    assert_ne!(invalid.code, unreachable);
    assert_ne!(invalid.code, 0);
}

#[test]
fn program_exit_code_and_stderr_are_returned() {
    let env = Env::new();
    let _server = env.serve();
    let reply = env.send("jw", &["done"], b"");
    assert_eq!(reply.code, 3);
    assert!(reply.stderr.contains("boom"), "{}", reply.stderr);
}

#[test]
fn idle_client_does_not_block_a_following_request() {
    let env = Env::new();
    let _server = env.serve();
    let _idle = UnixStream::connect(env.socket()).unwrap();
    let mut follower = env
        .command()
        .args(["send", "jw", "session", "get"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let status = wait_timeout(&mut follower, Duration::from_secs(15));
    assert!(status.success());
    assert!(env
        .calls("jw", &["session", "get"])
        .iter()
        .any(|call| argv(call) == ["session", "get", "-s", SESSION]));
}

#[test]
fn oversized_request_is_rejected_and_server_keeps_serving() {
    let env = Env::new();
    let _server = env.serve();
    let mut stream = UnixStream::connect(env.socket()).unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    let mut payload = br#"{"program":"jw","argv":["done"],"stdin":""#.to_vec();
    payload.extend(std::iter::repeat_n(b'a', 9 * 1024 * 1024));
    payload.extend_from_slice(b"\"}\n");
    let _ = stream.write_all(&payload);
    let _ = stream.read_to_end(&mut Vec::new());
    drop(stream);
    assert!(env.calls("jw", &["done"]).is_empty());
    let reply = env.send("jw", &["session", "get"], b"");
    assert_eq!(reply.code, 0, "{}", reply.stderr);
}

#[test]
fn serve_replaces_a_symlink_at_the_socket_path() {
    let env = Env::new();
    let victim = env.root.join("victim");
    fs::write(&victim, "keep").unwrap();
    symlink(&victim, env.socket()).unwrap();
    let _server = env.serve();
    wait_until("socket", || {
        !fs::symlink_metadata(env.socket())
            .unwrap()
            .file_type()
            .is_symlink()
    });
    assert_eq!(fs::read_to_string(&victim).unwrap(), "keep");
    let reply = env.send("jw", &["session", "get"], b"");
    assert_eq!(reply.code, 0, "{}", reply.stderr);
}

#[test]
fn run_returns_child_status_and_removes_socket() {
    let env = Env::new();
    let mut run = env
        .command()
        .args(["run", "--session", SESSION, "--socket"])
        .arg(env.socket())
        .args(["--", "sh", "-c", "exit 7"])
        .spawn()
        .unwrap();
    let status = wait_timeout(&mut run, Duration::from_secs(10));
    assert_eq!(status.code(), Some(7));
    assert!(!env.socket().exists());
}

#[test]
fn run_serves_while_the_command_runs() {
    let env = Env::new();
    let mut run = env
        .command()
        .args(["run", "--session", SESSION, "--socket"])
        .arg(env.socket())
        .args(["--", BIN, "send", "jw", "done"])
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let status = wait_timeout(&mut run, Duration::from_secs(10));
    assert_eq!(status.code(), Some(3));
    let calls = env.calls("jw", &["done"]);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["session"], SESSION);
    assert!(!env.socket().exists());
}

#[test]
fn run_forwards_sigterm_and_returns_child_status() {
    let env = Env::new();
    let ready = env.root.join("ready");
    let script = format!(
        "trap 'exit 42' TERM; touch {}; while :; do sleep 0.05; done",
        ready.display()
    );
    let mut run = env
        .command()
        .args(["run", "--session", SESSION, "--socket"])
        .arg(env.socket())
        .args(["--", "sh", "-c", &script])
        .spawn()
        .unwrap();
    wait_for(&ready);
    let pid = run.id() as libc::pid_t;
    assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
    let status = wait_timeout(&mut run, Duration::from_secs(10));
    assert_eq!(status.code(), Some(42));
    assert!(!env.socket().exists());
}

#[test]
fn run_exits_143_when_child_is_killed_by_sigterm_without_a_trap() {
    let env = Env::new();
    let ready = env.root.join("ready");
    let script = format!("touch {}; while :; do sleep 0.05; done", ready.display());
    let mut run = env
        .command()
        .args(["run", "--session", SESSION, "--socket"])
        .arg(env.socket())
        .args(["--", "sh", "-c", &script])
        .spawn()
        .unwrap();
    wait_for(&ready);
    let pid = run.id() as libc::pid_t;
    assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
    let status = wait_timeout(&mut run, Duration::from_secs(10));
    assert_eq!(status.code(), Some(128 + libc::SIGTERM));
    assert!(!env.socket().exists());
}
