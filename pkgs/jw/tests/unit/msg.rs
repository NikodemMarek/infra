use super::*;

fn claude(
    pid: u32,
    cwd: &str,
    agent: Option<&str>,
    name: Option<&str>,
    socket: Option<&str>,
) -> Claude {
    Claude {
        pid,
        cwd: cwd.to_string(),
        agent: agent.map(str::to_string),
        status: None,
        waiting_for: None,
        status_updated_at: None,
        session_id: None,
        name: name.map(str::to_string),
        messaging_socket: socket.map(str::to_string),
        socket_root: None,
    }
}

#[test]
fn matches_registry_name() {
    let c = vec![claude(1, "/w/x", None, Some("fix"), Some("/s/1"))];
    assert_eq!(
        message_sessions(c, "fix"),
        vec![(1, "fix".to_string(), "/s/1".to_string(), None)]
    );
}

#[test]
fn matches_agent_and_labels_with_agent_when_name_empty_or_absent() {
    let c = vec![
        claude(1, "/w/a", Some("jw-1"), Some(""), Some("/s/1")),
        claude(2, "/w/b", Some("jw-1"), None, Some("/s/2")),
    ];
    assert_eq!(
        message_sessions(c, "jw-1"),
        vec![
            (1, "jw-1".to_string(), "/s/1".to_string(), None),
            (2, "jw-1".to_string(), "/s/2".to_string(), None),
        ]
    );
}

#[test]
fn label_is_question_mark_without_name_or_agent() {
    let c = vec![claude(1, "/w/w1", None, None, Some("/s/1"))];
    assert_eq!(
        message_sessions(c, "w1"),
        vec![(1, "?".to_string(), "/s/1".to_string(), None)]
    );
}

#[test]
fn registry_name_wins_over_agent_in_label() {
    let c = vec![claude(1, "/w/a", Some("jw-1"), Some("nm"), Some("/s/1"))];
    assert_eq!(
        message_sessions(c, "jw-1"),
        vec![(1, "nm".to_string(), "/s/1".to_string(), None)]
    );
}

#[test]
fn skips_sessions_without_socket() {
    let c = vec![
        claude(1, "/w/w1", Some("w1"), Some("w1"), None),
        claude(2, "/w/w1", Some("w1"), Some("w1"), Some("/s/2")),
    ];
    let found = message_sessions(c, "w1");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, 2);
}

#[test]
fn no_match_is_empty() {
    let c = vec![claude(1, "/w/a", Some("x"), Some("y"), Some("/s/1"))];
    assert!(message_sessions(c, "z").is_empty());
    assert!(message_sessions(vec![], "z").is_empty());
}

#[test]
fn name_must_match_whole_value() {
    let c = vec![claude(1, "/w/abc", Some("abc"), Some("abc"), Some("/s/1"))];
    assert!(message_sessions(c, "ab").is_empty());
}

fn matched(claudes: Vec<Claude>, name: &str) -> Vec<u32> {
    message_sessions(claudes, name)
        .iter()
        .map(|m| m.0)
        .collect()
}

#[test]
fn several_matches_all_returned() {
    let c = vec![
        claude(1, "/w/t", None, Some("n1"), Some("/s/1")),
        claude(2, "/w/c", None, Some("t"), Some("/s/2")),
    ];
    assert_eq!(matched(c, "t"), vec![1, 2]);
}

#[test]
fn exact_agent_wins_over_the_same_directory_basename() {
    let c = vec![
        claude(1, "/w/mate", None, None, Some("/s/1")),
        claude(2, "/w/a", Some("mate"), None, Some("/s/2")),
    ];
    assert_eq!(matched(c, "mate"), vec![2]);
}

#[test]
fn exact_agent_wins_over_the_same_registry_name() {
    let c = vec![
        claude(1, "/w/a", Some("mate"), None, Some("/s/1")),
        claude(2, "/w/b", None, Some("mate"), Some("/s/2")),
    ];
    assert_eq!(matched(c, "mate"), vec![1]);
}

#[test]
fn exact_agent_without_a_socket_leaves_the_loose_matching() {
    let c = vec![
        claude(1, "/w/a", Some("mate"), None, None),
        claude(2, "/w/mate", None, None, Some("/s/2")),
        claude(3, "/w/b", Some("x"), Some("mate"), Some("/s/3")),
    ];
    assert_eq!(matched(c, "mate"), vec![2, 3]);
}

#[test]
fn message_sessions_passes_socket_root_through() {
    let mut c = claude(1, "/w/a", Some("t"), Some("n"), Some("/r/run/s"));
    c.socket_root = Some(PathBuf::from("/r"));
    assert_eq!(
        message_sessions(vec![c], "t"),
        vec![(
            1,
            "n".to_string(),
            "/r/run/s".to_string(),
            Some(PathBuf::from("/r"))
        )]
    );
}

fn msg_fixture(name: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("jw-msg-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("root/run")).unwrap();
    std::fs::create_dir_all(dir.join("outside")).unwrap();
    dir
}

#[test]
fn connect_with_root_reaches_socket_inside_run() {
    let dir = msg_fixture("inside");
    let socket = dir.join("root/run/s");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let root = dir.join("root");
    assert!(connect(socket.to_str().unwrap(), Some(&root)).is_ok());
    assert!(listener.accept().is_ok());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn connect_with_root_refuses_socket_outside_root() {
    let dir = msg_fixture("notunder");
    let socket = dir.join("outside/s");
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let root = dir.join("root");
    assert!(connect(socket.to_str().unwrap(), Some(&root)).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn connect_with_root_refuses_run_symlinked_outside() {
    let dir = msg_fixture("runlink");
    std::fs::remove_dir(dir.join("root/run")).unwrap();
    std::os::unix::fs::symlink(dir.join("outside"), dir.join("root/run")).unwrap();
    let _listener = std::os::unix::net::UnixListener::bind(dir.join("outside/s")).unwrap();
    let socket = dir.join("root/run/s");
    let root = dir.join("root");
    assert!(connect(socket.to_str().unwrap(), Some(&root)).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}
