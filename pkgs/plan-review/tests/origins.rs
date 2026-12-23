mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::Duration;

use common::{fake_bin, free_addr, Env, Server};

const FORM: &str = "application/x-www-form-urlencoded";
const FIRST: &str = "https://first.example.com";
const SECOND: &str = "http://second.example.com:8080";
const SECOND_CONFIGURED: &str = "http://Second.Example.com:8080";

struct Resp {
    status: u16,
    body: String,
}

fn request(addr: &str, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Resp {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let extra: String = headers
        .iter()
        .map(|(k, v)| format!("{k}: {v}\r\n"))
        .collect();
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nConnection: close\r\n{extra}Content-Type: {FORM}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).unwrap();
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    Resp {
        status: head
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap(),
        body: body.to_string(),
    }
}

fn get(server: &Server, host: &str, path: &str) -> Resp {
    request(&server.addr, "GET", path, &[("Host", host)], "")
}

fn authority(origin: &str) -> &str {
    origin.split_once("://").unwrap().1
}

fn two_origins(e: &Env) -> Server {
    e.start_server(
        &[],
        &[(
            "PLAN_REVIEW_ORIGINS",
            &format!("{FIRST}  {SECOND_CONFIGURED}"),
        )],
    )
}

fn publish_one(e: &Env) -> (String, String) {
    e.write_plan("plan.html", "<html>v1</html>");
    assert_eq!(e.publish("plan.html", "My plan").code, 0);
    let id = e.ids()[0].clone();
    let token = e.meta(&id)["token"].as_str().unwrap().to_string();
    (id, token)
}

#[test]
fn unset_origins_default_to_http_and_the_listen_address() {
    let e = Env::new();
    let (id, token) = publish_one(&e);
    let path = format!("/r/{id}/1?t={token}");
    let unset = e.start_server(&["PLAN_REVIEW_ORIGINS"], &[]);
    let empty = e.start_server(&[], &[("PLAN_REVIEW_ORIGINS", "")]);
    [unset, empty].iter().for_each(|server| {
        let page = get(server, &server.addr, &path);
        assert_eq!(page.status, 200, "{}", page.body);
        assert!(
            page.body.contains(&format!("http://{}", server.addr)),
            "{}",
            page.body
        );
        assert_eq!(get(server, "evil.example.com", &path).status, 403);
    });
}

#[test]
fn both_origins_are_accepted_by_host_case_insensitively() {
    let e = Env::new();
    let server = two_origins(&e);
    [
        authority(FIRST).to_string(),
        authority(FIRST).to_uppercase(),
        authority(SECOND).to_string(),
        authority(SECOND).to_lowercase(),
        authority(SECOND).to_uppercase(),
    ]
    .iter()
    .for_each(|host| {
        let r = get(&server, host, "/api/reviews");
        assert_eq!(r.status, 200, "host {host}: {}", r.body);
    });
}

#[test]
fn unknown_host_is_403() {
    let e = Env::new();
    let server = two_origins(&e);
    [
        "evil.example.com",
        "first.example.com:1",
        "second.example.com",
        &server.addr,
    ]
    .iter()
    .for_each(|host| {
        assert_eq!(
            get(&server, host, "/api/reviews").status,
            403,
            "host {host}"
        );
    });
}

#[test]
fn origin_mismatch_on_action_is_403_even_with_a_valid_host() {
    let e = Env::new();
    let server = two_origins(&e);
    let post = |host: &str, origin: &str| {
        request(
            &server.addr,
            "POST",
            "/action",
            &[("Host", host), ("Origin", origin)],
            "kind=tell&text=hello",
        )
    };
    [
        (authority(FIRST), SECOND),
        (authority(SECOND), FIRST),
        (authority(FIRST), "http://first.example.com"),
        (authority(FIRST), "http://evil.example.com"),
    ]
    .iter()
    .for_each(|(host, origin)| {
        assert_eq!(post(host, origin).status, 403, "{host} {origin}");
    });
    assert_eq!(post(authority(FIRST), FIRST).status, 200);
    assert_eq!(post(authority(SECOND), SECOND).status, 200);
}

#[test]
fn uppercase_configured_origin_matches_the_lowercase_origin_header() {
    let e = Env::new();
    let server = two_origins(&e);
    let r = request(
        &server.addr,
        "POST",
        "/action",
        &[("Host", authority(SECOND_CONFIGURED)), ("Origin", SECOND)],
        "kind=tell&text=hello",
    );
    assert_eq!(r.status, 200, "{}", r.body);
}

#[test]
fn submit_with_an_origin_of_the_other_host_is_403() {
    let e = Env::new();
    let (id, token) = publish_one(&e);
    let server = two_origins(&e);
    let submit = |origin: &str| {
        request(
            &server.addr,
            "POST",
            &format!("/r/{id}/1/submit?t={token}"),
            &[("Host", authority(FIRST)), ("Origin", origin)],
            "{}",
        )
    };
    let other = submit(SECOND);
    assert_eq!(other.status, 403, "{}", other.body);
    let own = submit(FIRST);
    assert_ne!(own.status, 403, "{}", own.body);
}

#[test]
fn overlay_points_at_the_origin_of_the_request() {
    let e = Env::new();
    let (id, token) = publish_one(&e);
    let server = two_origins(&e);
    let path = format!("/r/{id}/1?t={token}");
    let second = get(&server, authority(SECOND), &path);
    assert_eq!(second.status, 200, "{}", second.body);
    assert!(second.body.contains(SECOND), "{}", second.body);
    assert!(!second.body.contains(FIRST), "{}", second.body);
    let first = get(&server, authority(FIRST), &path);
    assert_eq!(first.status, 200, "{}", first.body);
    assert!(first.body.contains(FIRST), "{}", first.body);
    assert!(!first.body.contains(SECOND), "{}", first.body);
}

#[test]
fn api_reviews_uses_the_first_origin_whatever_the_host() {
    let e = Env::new();
    let (id, _) = publish_one(&e);
    let server = two_origins(&e);
    [authority(FIRST), authority(SECOND)]
        .iter()
        .for_each(|host| {
            let r = get(&server, host, "/api/reviews");
            assert_eq!(r.status, 200, "{}", r.body);
            assert!(r.body.contains(&format!("{FIRST}/r/{id}?t=")), "{}", r.body);
            assert!(!r.body.contains(SECOND), "{}", r.body);
        });
}

fn serve_with(e: &Env, origins: &str) -> (i32, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_plan-review"))
        .current_dir(&e.work)
        .env_clear()
        .env("PATH", fake_bin())
        .env("HOME", e.dir.join("home"))
        .env("XDG_STATE_HOME", &e.state)
        .env("FAKE_LOG_DIR", &e.logs)
        .env("PLAN_REVIEW_ADDR", free_addr())
        .env("PLAN_REVIEW_ORIGINS", origins)
        .arg("serve")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

#[test]
fn invalid_origin_entries_make_serve_fail_at_start() {
    let e = Env::new();
    [
        "http://example.com/path",
        "example.com",
        "http://",
        "ftp://example.com",
        "https://example.com:443",
        "http://example.com:80",
        "HTTPS://Example.com:443",
        "http://ok.example.com example.com",
        "http://ok.example.com http://bad.example.com/",
    ]
    .iter()
    .for_each(|origins| {
        let (code, stderr) = serve_with(&e, origins);
        assert_ne!(code, 0, "{origins}: {stderr}");
        assert!(
            stderr.contains("invalid origin in PLAN_REVIEW_ORIGINS: "),
            "{origins}: {stderr}"
        );
    });
}
