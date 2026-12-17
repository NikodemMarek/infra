use super::*;
use std::fs;
use std::path::PathBuf;

const SSH: &str = "git@github.com:N/home-infra.git";

fn registry(name: &str) -> PathBuf {
    let dir = fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("jw-test-{}-repos-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("repos.json");
    fs::write(&file, format!(r#"{{"home-infra": "{SSH}"}}"#)).unwrap();
    file
}

fn cleanup(file: &Path) {
    fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

#[test]
fn resolve_registered_name() {
    let f = registry("name");
    let r = resolve_in(&f, "home-infra", false).unwrap();
    assert_eq!((r.name.as_str(), r.url.as_str()), ("home-infra", SSH));
    cleanup(&f);
}

#[test]
fn resolve_https_url_of_registered_repo_gives_registered_url() {
    let f = registry("https");
    for arg in [
        "https://github.com/N/home-infra",
        "https://github.com/N/home-infra.git",
    ] {
        let r = resolve_in(&f, arg, false).unwrap();
        assert_eq!((r.name.as_str(), r.url.as_str()), ("home-infra", SSH));
    }
    cleanup(&f);
}

#[test]
fn resolve_new_url_registers_only_when_asked() {
    let f = registry("new");
    let url = "https://gl.x/g/sub/p.git";
    let before = fs::read_to_string(&f).unwrap();

    let r = resolve_in(&f, url, false).unwrap();
    assert_eq!((r.name.as_str(), r.url.as_str()), ("p", url));
    assert_eq!(fs::read_to_string(&f).unwrap(), before);

    let r = resolve_in(&f, url, true).unwrap();
    assert_eq!((r.name.as_str(), r.url.as_str()), ("p", url));
    let saved: serde_json::Value = serde_json::from_str(&fs::read_to_string(&f).unwrap()).unwrap();
    assert_eq!(saved["p"], url);
    assert_eq!(saved["home-infra"], SSH);
    cleanup(&f);
}

#[test]
fn resolve_unknown_name_is_an_error() {
    let f = registry("unknown");
    assert_eq!(
        resolve_in(&f, "nope", false).err().unwrap(),
        "unknown repo nope; pass its clone URL (known: home-infra)"
    );
    cleanup(&f);
}

#[test]
fn resolve_other_repo_with_a_registered_name_is_not_registered() {
    let f = registry("other");
    let before = fs::read_to_string(&f).unwrap();
    let url = "https://other/x/home-infra.git";
    let r = resolve_in(&f, url, true).unwrap();
    assert_eq!((r.name.as_str(), r.url.as_str()), ("home-infra", url));
    assert_eq!(fs::read_to_string(&f).unwrap(), before);
    cleanup(&f);
}

#[test]
fn resolve_compares_urls_case_insensitively() {
    let f = registry("case");
    let r = resolve_in(&f, "https://GitHub.com/n/Home-Infra.git", true).unwrap();
    assert_eq!((r.name.as_str(), r.url.as_str()), ("home-infra", SSH));
    cleanup(&f);
}

#[test]
fn resolve_refuses_reserved_and_invalid_names() {
    let f = registry("invalid");
    for url in [
        "https://h/g/mate.git",
        "https://h/g/.x.git",
        "https://h/g/a b.git",
    ] {
        assert!(resolve_in(&f, url, true).is_err(), "{url}");
    }
    cleanup(&f);
}

#[test]
fn parse_url_forms() {
    for url in ["git@h:g/p.git", "ssh://git@h:22/g/p", "https://h/g/p/"] {
        assert_eq!(
            parse(url),
            Some(("h".to_string(), "g/p".to_string())),
            "{url}"
        );
    }
}

fn rules(json: &str) -> Rules {
    serde_json::from_str(json).unwrap()
}

fn email(v: &str) -> BTreeMap<String, String> {
    BTreeMap::from([("user.email".to_string(), v.to_string())])
}

const OWNER_RULE: &str = r#"{"github.com/NikodemMarek": {"user.email": "a@example.com"}}"#;

#[test]
fn config_for_matches_ssh_and_https_case_insensitively() {
    let r = rules(OWNER_RULE);
    for url in [
        "git@github.com:NikodemMarek/home-infra.git",
        "https://github.com/nikodemmarek/ai",
        "https://GitHub.com/NIKODEMMAREK/ai.git",
    ] {
        assert_eq!(config_for(url, &r), email("a@example.com"), "{url}");
    }
}

#[test]
fn config_for_matches_whole_segments_only() {
    let r = rules(OWNER_RULE);
    assert!(config_for("https://github.com/NikodemMarekX/foo", &r).is_empty());
}

#[test]
fn config_for_other_host_or_unparseable_url_is_empty() {
    let r = rules(OWNER_RULE);
    for url in ["https://gitlab.example.com/NikodemMarek/x", "/tmp/remote"] {
        assert!(config_for(url, &r).is_empty(), "{url}");
    }
}

#[test]
fn config_for_longest_prefix_wins() {
    let r = rules(
        r#"{"github.com": {"user.email": "a"}, "github.com/NikodemMarek": {"user.email": "b"}}"#,
    );
    assert_eq!(
        config_for("https://github.com/NikodemMarek/x", &r),
        email("b")
    );
    assert_eq!(config_for("https://github.com/other/x", &r), email("a"));
}

#[test]
fn config_for_merges_keys_of_all_matching_rules() {
    let r = rules(
        r#"{"github.com": {"user.email": "a", "user.name": "n"}, "github.com/NikodemMarek": {"user.email": "b"}}"#,
    );
    let got = config_for("https://github.com/NikodemMarek/x", &r);
    assert_eq!(got.get("user.email").map(String::as_str), Some("b"));
    assert_eq!(got.get("user.name").map(String::as_str), Some("n"));
}

#[test]
fn config_for_key_is_normalised_like_parse() {
    let r = rules(r#"{"GitHub.com/NikodemMarek/": {"user.email": "a"}}"#);
    assert_eq!(
        config_for("https://github.com/NikodemMarek/x", &r),
        email("a")
    );
}

#[test]
fn config_for_full_path_prefix_matches_dot_git_url() {
    let r = rules(r#"{"github.com/NikodemMarek/ai": {"user.email": "a"}}"#);
    assert_eq!(
        config_for("https://github.com/NikodemMarek/ai.git", &r),
        email("a")
    );
    assert!(config_for("https://github.com/NikodemMarek/aix", &r).is_empty());
}

#[test]
fn config_for_example_com_hosts() {
    let r = rules(r#"{"git.example.com/team": {"user.email": "t@example.com"}}"#);
    assert_eq!(
        config_for("git@git.example.com:team/p.git", &r),
        email("t@example.com")
    );
    assert!(config_for("git@git.example.com:teams/p.git", &r).is_empty());
}
