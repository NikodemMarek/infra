use super::*;
use std::os::unix::fs::symlink;

fn fixture(name: &str) -> PathBuf {
    let root = fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("jw-test-{}-realpath-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

#[test]
fn realpath_existing_dir_through_symlinked_parent() {
    let root = fixture("existing");
    fs::create_dir_all(root.join("real/child")).unwrap();
    symlink(root.join("real"), root.join("link")).unwrap();
    assert_eq!(realpath(root.join("link/child")), root.join("real/child"));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn realpath_existing_symlink_resolves_to_target() {
    let root = fixture("symlink");
    fs::create_dir_all(root.join("target")).unwrap();
    symlink(root.join("target"), root.join("link")).unwrap();
    assert_eq!(realpath(root.join("link")), root.join("target"));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn realpath_missing_leaf_keeps_canonical_parent() {
    let root = fixture("missing");
    fs::create_dir_all(root.join("real")).unwrap();
    symlink(root.join("real"), root.join("link")).unwrap();
    assert_eq!(realpath(root.join("link/gone")), root.join("real/gone"));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn realpath_dangling_symlink_keeps_link_own_path() {
    let root = fixture("dangling");
    fs::create_dir_all(root.join("real")).unwrap();
    symlink(root.join("real"), root.join("plink")).unwrap();
    symlink(root.join("nowhere"), root.join("real/dead")).unwrap();
    assert_eq!(realpath(root.join("plink/dead")), root.join("real/dead"));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn realpath_nothing_resolvable_is_unchanged() {
    let p = PathBuf::from("/nonexistent-jw-test/a/b");
    assert_eq!(realpath(&p), p);
}

#[test]
fn session_dir_accepts_only_real_clones_in_the_sessions_root() {
    let root = fixture("session-dir");
    let sessions = root.join("sessions");
    fs::create_dir_all(sessions.join("a/.jj")).unwrap();
    fs::create_dir_all(sessions.join("b/.jj")).unwrap();
    fs::create_dir_all(sessions.join("nojj")).unwrap();
    fs::create_dir_all(root.join("elsewhere/c/.jj")).unwrap();
    fs::create_dir_all(root.join("repo.agents/d/.jj")).unwrap();
    symlink(root.join("elsewhere/c"), sessions.join("link")).unwrap();

    let rec = |ws: &Path| Record {
        workspace: Some(ws.to_str().unwrap().to_string()),
        ..Record::default()
    };
    assert!(session_dir_in(&sessions, "a", &rec(&sessions.join("a"))).is_some());
    assert!(session_dir_in(&sessions, "a", &rec(&sessions.join("b"))).is_none());
    assert!(session_dir_in(&sessions, "nojj", &rec(&sessions.join("nojj"))).is_none());
    assert!(session_dir_in(&sessions, "gone", &rec(&sessions.join("gone"))).is_none());
    assert!(session_dir_in(&sessions, "link", &rec(&sessions.join("link"))).is_none());
    assert!(session_dir_in(&sessions, "d", &rec(&root.join("repo.agents/d"))).is_none());
    assert!(session_dir_in(&sessions, "a", &rec(Path::new("sessions/a"))).is_none());
    assert!(session_dir_in(&sessions, "a", &Record::default()).is_none());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn legacy_workdir_accepts_the_old_repo_agents_layout_only_when_exact() {
    let root = fixture("session-workdir");
    let sessions = root.join("sessions");
    fs::create_dir_all(sessions.join("a/.jj")).unwrap();
    fs::create_dir_all(root.join("repo/.jj")).unwrap();
    fs::create_dir_all(root.join("repo.agents/d/.jj")).unwrap();
    fs::create_dir_all(root.join("repo.agents/other/.jj")).unwrap();
    fs::create_dir_all(root.join("norepo.agents/d/.jj")).unwrap();
    fs::create_dir_all(root.join("repo2/.jj")).unwrap();
    fs::create_dir_all(root.join("repo2/d/.jj")).unwrap();
    fs::create_dir_all(root.join("repo.agents/nojj")).unwrap();
    symlink(root.join("repo.agents/d"), root.join("repo.agents/link")).unwrap();

    let rec = |ws: &Path| Record {
        workspace: Some(ws.to_str().unwrap().to_string()),
        ..Record::default()
    };
    let old = root.join("repo.agents/d");
    assert_eq!(
        legacy_workdir("d", &rec(&old)),
        Some(old.to_str().unwrap().to_string())
    );
    assert!(legacy_workdir("a", &rec(&sessions.join("a"))).is_none());
    assert!(legacy_workdir("x", &rec(&old)).is_none());
    assert!(legacy_workdir("d", &rec(&root.join("norepo.agents/d"))).is_none());
    assert!(legacy_workdir("d", &rec(&root.join("repo2/d"))).is_none());
    assert!(legacy_workdir("nojj", &rec(&root.join("repo.agents/nojj"))).is_none());
    assert!(legacy_workdir("link", &rec(&root.join("repo.agents/link"))).is_none());
    assert!(legacy_workdir("d", &rec(Path::new("repo.agents/d"))).is_none());
    assert!(legacy_workdir("d", &Record::default()).is_none());
    let worker = Record {
        agent: Some("coder".to_string()),
        ..rec(&old)
    };
    assert!(legacy_workdir("d", &worker).is_none());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn owned_names_are_only_the_ones_jw_makes() {
    for name in [
        "s-1215-172648",
        "s-1215-172648-2",
        "s-0101-000000-31337",
        "r-home-infra-12",
        "r-a.b-1",
    ] {
        assert!(owned_name(name), "{name}");
    }
    for name in [
        "mate",
        "dotfiles",
        "home-infra",
        "repo.agents",
        "s-1215",
        "s-1215-17264",
        "s-1215-172648-",
        "s-1215-172648-x",
        "s-1215-172648-2-3",
        "r-home-infra",
        "r--1",
        "r-x-1a",
    ] {
        assert!(!owned_name(name), "{name}");
    }
}
