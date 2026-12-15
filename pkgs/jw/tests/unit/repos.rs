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
