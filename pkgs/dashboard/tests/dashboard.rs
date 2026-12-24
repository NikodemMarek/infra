mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use common::Env;
use serde_json::{json, Value};

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; manifest-src 'self'; frame-ancestors 'none'";
const SECTIONS: [&str; 6] = ["waiting", "working", "backlog", "done", "usage", "status"];
const XSS: &str = "<script>alert(1)</script>";
const XSS_ESCAPED: &str = "&#60;script&#62;alert(1)&#60;/script&#62;";

struct Resp {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Resp {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

fn request(addr: &str, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Resp {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\n");
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        req += &format!("Host: {addr}\r\n");
    }
    for (k, v) in headers {
        req += &format!("{k}: {v}\r\n");
    }
    req += &format!("Content-Length: {}\r\n\r\n{body}", body.len());
    s.write_all(req.as_bytes()).unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).unwrap();
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let mut lines = head.lines();
    let status = lines
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    Resp {
        status,
        headers,
        body: body.to_string(),
    }
}

fn get(addr: &str, path: &str) -> Resp {
    request(addr, "GET", path, &[], "")
}

fn post_snapshot(addr: &str, snap: &Value) -> Resp {
    request(addr, "POST", "/api/dashboard", &[], &snap.to_string())
}

fn mr(title: &str, url: &str) -> Value {
    json!({
        "forge": "gitlab", "host": "gitlab.example.com", "project": "grp/proj", "number": 7,
        "ref": "grp/proj!7", "url": url, "title": title, "draft": false, "updated_at": 1797339000,
        "status": {"pipeline": "failed",
                   "approvals": {"approved": false, "given": 0, "left": 2},
                   "unresolved_threads": 3, "mergeable": false}
    })
}

fn snap() -> Value {
    let owned = mr(
        "Owned change title",
        "https://gitlab.example.com/grp/proj/-/merge_requests/7",
    );
    let mut approved = mr(
        "Approved owned change",
        "https://gitlab.example.com/grp/proj/-/merge_requests/8",
    );
    approved["draft"] = json!(true);
    approved["status"]["pipeline"] = json!("success");
    approved["status"]["approvals"] = json!({"approved": true, "given": 2, "left": 0});
    let unowned = mr(
        "Nobody owns this change",
        "https://gitlab.example.com/grp/proj/-/merge_requests/9",
    );
    json!({
        "generated_at": 1797339217,
        "usage": {"updated_at": 1797339217,
                  "five_hour": {"used_pct": 61, "resets_at": 4102444800u64},
                  "seven_day": {"used_pct": 37, "resets_at": 4102531200u64},
                  "limited": false, "limited_until": null},
        "sessions": [
            {"name": "s-1215-104657", "kind": "task", "title": "Dashboard work", "status": "busy",
             "running": true, "reports_to": "mate-main", "mrs": [owned, approved]},
            {"name": "s-1215-999999", "kind": "task", "title": null, "status": "idle",
             "running": false, "reports_to": null, "mrs": []}
        ],
        "unowned_mrs": [unowned],
        "review_requests": [{"forge": "gitlab", "host": "gitlab.example.com", "project": "grp/other",
                             "number": 4, "ref": "grp/other!4",
                             "url": "https://gitlab.example.com/grp/other/-/merge_requests/4",
                             "title": "Please review me", "author": "alice", "draft": false}],
        "todos": [
            {"line": 3, "status": "todo", "text": "plain todo item", "due": null},
            {"line": 15, "status": "doing", "text": "active todo item", "due": "2026-12-20"}
        ],
        "errors": [{"source": "forge gitlab.example.com", "message": "boom happened"}],
        "unknown_extra": {"ignored": true}
    })
}

fn publish_api(e: &Env, session: &str, path: &str, title: &str) -> (String, String) {
    let body = json!({"session": session, "path": path, "title": title, "html": "<html>x</html>"});
    let r = request(&e.addr, "POST", "/api/publish", &[], &body.to_string());
    assert_eq!(r.status, 200, "{}", r.body);
    let v: Value = serde_json::from_str(&r.body).unwrap();
    let id = v["review"].as_str().unwrap().to_string();
    let token = e.meta(&id)["token"].as_str().unwrap().to_string();
    (id, token)
}

struct Sse {
    stream: TcpStream,
    raw: String,
}

impl Sse {
    fn connect(addr: &str) -> Sse {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        write!(
            stream,
            "GET /events HTTP/1.1\r\nHost: {addr}\r\nAccept: text/event-stream\r\n\r\n"
        )
        .unwrap();
        Sse {
            stream,
            raw: String::new(),
        }
    }

    fn pump(&mut self, until: Instant, done: &dyn Fn(&Sse) -> bool) {
        let mut buf = [0u8; 8192];
        while Instant::now() < until {
            match self.stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => self.raw.push_str(&String::from_utf8_lossy(&buf[..n])),
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => break,
            }
            if done(self) {
                break;
            }
        }
    }

    fn head(&self) -> &str {
        self.raw.split_once("\r\n\r\n").map_or("", |(h, _)| h)
    }

    fn body(&self) -> &str {
        self.raw.split_once("\r\n\r\n").map_or("", |(_, b)| b)
    }

    fn events(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, Vec<String>)> = vec![];
        for line in self.body().split('\n') {
            let line = line.trim_end_matches('\r');
            if let Some(name) = line.strip_prefix("event:") {
                out.push((name.trim().to_string(), vec![]));
            } else if let Some(data) = line.strip_prefix("data:") {
                if let Some(last) = out.last_mut() {
                    last.1
                        .push(data.strip_prefix(' ').unwrap_or(data).to_string());
                }
            }
        }
        out.into_iter().map(|(n, d)| (n, d.join("\n"))).collect()
    }

    fn initial(&mut self) -> Vec<(String, String)> {
        self.pump(Instant::now() + Duration::from_secs(10), &|s| {
            let ev = s.events();
            SECTIONS.iter().all(|n| ev.iter().any(|(k, _)| k == n))
        });
        self.events()
    }

    fn wait_for(&mut self, name: &str, secs: u64) -> Option<String> {
        let before = self.events().len();
        self.pump(Instant::now() + Duration::from_secs(secs), &|s| {
            s.events()[before..].iter().any(|(n, _)| n == name)
        });
        self.events()[before..]
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, d)| d.clone())
    }

    fn quiet(&mut self, secs: u64) -> Vec<(String, String)> {
        let before = self.events().len();
        self.pump(Instant::now() + Duration::from_secs(secs), &|_| false);
        self.events()[before..].to_vec()
    }
}

fn section<'a>(ev: &'a [(String, String)], name: &str) -> &'a str {
    ev.iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("no {name} event in {ev:?}"))
        .1
        .as_str()
}

#[test]
fn get_dashboard_is_404_before_any_snapshot() {
    let e = Env::new();
    assert_eq!(get(&e.addr, "/api/dashboard").status, 404);
}

#[test]
fn post_dashboard_stores_and_get_returns_it() {
    let e = Env::new();
    let r = post_snapshot(&e.addr, &snap());
    assert_eq!(r.status, 204, "{}", r.body);
    let g = get(&e.addr, "/api/dashboard");
    assert_eq!(g.status, 200);
    let v: Value = serde_json::from_str(&g.body).unwrap();
    assert_eq!(v["generated_at"], 1797339217);
    assert_eq!(v["todos"][1]["text"], "active todo item");
    assert_eq!(v["sessions"][0]["name"], "s-1215-104657");
    assert_eq!(v["errors"][0]["message"], "boom happened");
}

#[test]
fn post_dashboard_replaces_the_previous_snapshot() {
    let e = Env::new();
    assert_eq!(post_snapshot(&e.addr, &snap()).status, 204);
    let mut s2 = snap();
    s2["generated_at"] = json!(1797339999u64);
    assert_eq!(post_snapshot(&e.addr, &s2).status, 204);
    let v: Value = serde_json::from_str(&get(&e.addr, "/api/dashboard").body).unwrap();
    assert_eq!(v["generated_at"], 1797339999u64);
}

#[test]
fn post_dashboard_invalid_json_is_400() {
    let e = Env::new();
    for body in ["not json", "{\"generated_at\":", ""] {
        let r = request(&e.addr, "POST", "/api/dashboard", &[], body);
        assert_eq!(r.status, 400, "body {body:?}");
    }
    assert_eq!(get(&e.addr, "/api/dashboard").status, 404);
}

#[test]
fn post_dashboard_with_origin_header_is_refused() {
    let e = Env::new();
    let o = e.origin();
    let r = request(
        &e.addr,
        "POST",
        "/api/dashboard",
        &[("Origin", &o)],
        &snap().to_string(),
    );
    assert_eq!(r.status, 403);
    assert_eq!(get(&e.addr, "/api/dashboard").status, 404);
}

#[test]
fn post_dashboard_with_wrong_host_is_refused() {
    let e = Env::new();
    let r = request(
        &e.addr,
        "POST",
        "/api/dashboard",
        &[("Host", "evil.example.com")],
        &snap().to_string(),
    );
    assert_eq!(r.status, 403);
    assert_eq!(get(&e.addr, "/api/dashboard").status, 404);
}

#[test]
fn snapshot_survives_a_server_restart() {
    let e = Env::new();
    assert_eq!(post_snapshot(&e.addr, &snap()).status, 204);
    let second = e.start_server(&[], &[]);
    let g = get(&second.addr, "/api/dashboard");
    assert_eq!(g.status, 200, "{}", g.body);
    let v: Value = serde_json::from_str(&g.body).unwrap();
    assert_eq!(v["generated_at"], 1797339217);
    assert_eq!(v["todos"][0]["text"], "plain todo item");
    let page = get(&second.addr, "/");

    assert!(page.body.contains("session-s-1215-104657"), "{}", page.body);
}

#[test]
fn assets_are_served_as_javascript() {
    let e = Env::new();
    for p in [
        "/assets/htmx.min.js",
        "/assets/htmx-ext-sse.js",
        "/assets/dashboard.js",
    ] {
        let r = get(&e.addr, p);
        assert_eq!(r.status, 200, "{p}");
        assert!(
            r.header("content-type")
                .unwrap()
                .starts_with("application/javascript"),
            "{p}: {:?}",
            r.header("content-type")
        );
        assert!(!r.body.is_empty(), "{p}");
    }
}

#[test]
fn manifest_describes_a_standalone_app_with_both_icons() {
    let e = Env::new();
    let r = get(&e.addr, "/manifest.webmanifest");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("content-type"), Some("application/manifest+json"));
    let v: Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(v["start_url"], "/");
    assert_eq!(v["scope"], "/");
    assert_eq!(v["display"], "standalone");
    let icons = v["icons"].as_array().unwrap();
    [
        ("192x192", "/assets/icon-192.png"),
        ("512x512", "/assets/icon-512.png"),
    ]
    .iter()
    .for_each(|(sizes, src)| {
        assert!(
            icons
                .iter()
                .any(|i| i["sizes"] == *sizes && i["src"] == *src && i["type"] == "image/png"),
            "no {sizes} icon in {v}"
        );
    });
}

#[test]
fn icons_are_served_as_png() {
    let e = Env::new();
    for p in ["/assets/icon-192.png", "/assets/icon-512.png"] {
        let r = get(&e.addr, p);
        assert_eq!(r.status, 200, "{p}");
        assert_eq!(r.header("content-type"), Some("image/png"), "{p}");
        assert!(r.body.contains("PNG\r\n"), "{p}");
    }
}

fn assert_installable(html: &str) {
    let tags: Vec<&str> = html
        .split('<')
        .filter_map(|t| t.split_once('>').map(|(tag, _)| tag))
        .collect();
    let has = |parts: &[&str]| {
        tags.iter()
            .any(|tag| parts.iter().all(|part| tag.contains(part)))
    };
    assert!(
        has(&[
            "link ",
            "rel=\"manifest\"",
            "href=\"/manifest.webmanifest\"",
            "crossorigin=\"use-credentials\"",
        ]),
        "no manifest link in {html}"
    );
    assert!(
        has(&["meta ", "name=\"theme-color\""]),
        "no theme-color in {html}"
    );
    assert!(
        has(&["link ", "rel=\"icon\"", "href=\"/assets/icon-192.png\""]),
        "no icon link in {html}"
    );
}

#[test]
fn page_links_the_manifest_with_credentials() {
    let e = Env::new();
    let r = get(&e.addr, "/");
    assert_eq!(r.status, 200);
    assert_installable(&r.body);
}

#[test]
fn review_panel_links_the_manifest_and_back_to_the_dashboard() {
    let e = Env::new();
    let (id, token) = publish_api(&e, "s-1", "/work/plan.html", "My plan");
    let r = get(&e.addr, &format!("/r/{id}?t={token}"));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_installable(&r.body);
    assert!(links_home(&r.body), "no Dashboard link in {}", r.body);
}

fn links_home(html: &str) -> bool {
    html.split("<a ")
        .skip(1)
        .filter_map(|a| a.split_once("</a>"))
        .filter_map(|(a, _)| a.split_once('>'))
        .any(|(attrs, label)| attrs.contains("href=\"/\"") && label.contains("Dashboard"))
}

#[test]
fn events_stream_frames_multiline_data_with_data_prefix() {
    let e = Env::new();
    assert_eq!(post_snapshot(&e.addr, &snap()).status, 204);
    let mut sse = Sse::connect(&e.addr);
    sse.initial();
    for line in sse.body().split('\n') {
        let line = line.trim_end_matches('\r');
        let chunk_size = !line.is_empty() && line.chars().all(|c| c.is_ascii_hexdigit());
        assert!(
            line.is_empty()
                || chunk_size
                || line.starts_with("event:")
                || line.starts_with("data:")
                || line.starts_with(':')
                || line.starts_with("id:")
                || line.starts_with("retry:"),
            "unframed line {line:?}"
        );
    }
}

fn usage_section(e: &Env, usage: Value) -> String {
    let mut s = snap();
    s["usage"] = usage;
    assert_eq!(post_snapshot(&e.addr, &s).status, 204);
    let mut sse = Sse::connect(&e.addr);
    let ev = sse.initial();
    section(&ev, "usage").to_string()
}

#[test]
fn usage_window_past_resets_at_shows_as_reset() {
    let e = Env::new();
    let past = json!({"updated_at": 1797339217u64,
        "five_hour": {"used_pct": 73, "resets_at": 1000},
        "seven_day": {"used_pct": 37, "resets_at": 4102444800u64},
        "limited": false, "limited_until": null});
    let d = usage_section(&e, past);
    assert!(!d.contains("73%"), "{d}");
    assert!(d.contains("reset"), "{d}");
    assert!(d.contains("37%"), "{d}");
}

#[test]
fn usage_window_before_resets_at_keeps_its_percentage() {
    let e = Env::new();
    let future = json!({"updated_at": 1797339217u64,
        "five_hour": {"used_pct": 73, "resets_at": 4102444800u64},
        "seven_day": null, "limited": false, "limited_until": null});
    let d = usage_section(&e, future);
    assert!(d.contains("73%"), "{d}");
}

#[test]
fn usage_limited_is_shown_only_until_limited_until() {
    let mk = |until: Value| {
        json!({"updated_at": 1797339217u64,
        "five_hour": {"used_pct": 100, "resets_at": 4102444800u64},
        "seven_day": null, "limited": true, "limited_until": until})
    };
    let e = Env::new();
    let d = usage_section(&e, mk(json!(4102444800u64)));
    assert!(d.to_ascii_lowercase().contains("limited"), "{d}");
    let e2 = Env::new();
    let d = usage_section(&e2, mk(json!(1000)));
    assert!(!d.to_ascii_lowercase().contains("limited"), "{d}");
    let e3 = Env::new();
    let d = usage_section(&e3, mk(Value::Null));
    assert!(d.to_ascii_lowercase().contains("limited"), "{d}");
}

#[test]
fn post_dashboard_over_2_mib_is_413() {
    let e = Env::new();
    let mut s = snap();
    s["pad"] = json!("x".repeat(2 * 1024 * 1024 + 1024));
    let body = s.to_string();
    let mut stream = TcpStream::connect(&e.addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let head = format!(
        "POST /api/dashboard HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        e.addr,
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let mut buf = Vec::new();
    let _ = stream.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf);
    assert!(text.starts_with("HTTP/1.1 413"), "{text:.100}");
    assert_eq!(get(&e.addr, "/api/dashboard").status, 404);
}

const FORM: (&str, &str) = ("Content-Type", "application/x-www-form-urlencoded");

fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out += &format!("%{b:02X}"),
        }
    }
    out
}

fn form(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn action(e: &Env, fields: &[(&str, &str)]) -> Resp {
    let o = e.origin();
    request(
        &e.addr,
        "POST",
        "/action",
        &[FORM, ("Origin", &o)],
        &form(fields),
    )
}

fn published(e: &Env) -> Vec<(String, Value)> {
    common::outbox(e, "?after=0")["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| {
            (
                event["type"].as_str().unwrap().to_string(),
                event["payload"].clone(),
            )
        })
        .collect()
}

#[test]
fn action_tell_with_origin_publishes_mate_task() {
    let e = Env::new();
    let r = action(&e, &[("kind", "tell"), ("text", "please do the thing")]);
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.header("content-type").unwrap().starts_with("text/html"));
    assert!(r.body.contains("Sent to the mate."), "{}", r.body);
    assert!(r.body.contains("<textarea"), "{}", r.body);
    assert_eq!(
        published(&e),
        vec![(
            "mate.task".to_string(),
            json!({"prompt": "please do the thing", "images": []})
        )]
    );
}

#[test]
fn action_tell_trims_text_and_keeps_special_characters() {
    let e = Env::new();
    let text = "a & b <c> \"d\" ünï 100%";
    let r = action(&e, &[("kind", "tell"), ("text", &format!("  \t{text}  "))]);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        published(&e),
        vec![(
            "mate.task".to_string(),
            json!({"prompt": text, "images": []})
        )]
    );
}

#[test]
fn action_tell_accepts_8000_chars_and_refuses_8001() {
    let e = Env::new();
    let ok = "x".repeat(8000);
    assert_eq!(action(&e, &[("kind", "tell"), ("text", &ok)]).status, 200);
    assert_eq!(published(&e).len(), 1);
    let long = "x".repeat(8001);
    assert_eq!(action(&e, &[("kind", "tell"), ("text", &long)]).status, 400);
    assert_eq!(published(&e).len(), 1);
}

#[test]
fn action_tell_empty_or_blank_or_missing_text_is_400() {
    let e = Env::new();
    for fields in [
        vec![("kind", "tell"), ("text", "")],
        vec![("kind", "tell"), ("text", "  \t ")],
        vec![("kind", "tell")],
    ] {
        let r = action(&e, &fields);
        assert_eq!(r.status, 400, "{fields:?}: {}", r.body);
        assert!(r.header("content-type").unwrap().starts_with("text/html"));
        assert!(!r.body.is_empty());
    }
    assert!(published(&e).is_empty());
}

#[test]
fn action_bad_or_missing_kind_is_400() {
    let e = Env::new();
    for fields in [
        vec![("kind", "delete"), ("text", "x")],
        vec![("kind", "continue"), ("session", "s-1")],
        vec![("kind", ""), ("text", "x")],
        vec![("kind", "TELL"), ("text", "x")],
        vec![("text", "x")],
        vec![],
    ] {
        let r = action(&e, &fields);
        assert_eq!(r.status, 400, "{fields:?}: {}", r.body);
    }
    assert!(published(&e).is_empty());
}

#[test]
fn action_without_origin_is_403() {
    let e = Env::new();
    let body = form(&[("kind", "tell"), ("text", "hi")]);
    let r = request(&e.addr, "POST", "/action", &[FORM], &body);
    assert_eq!(r.status, 403, "{}", r.body);
    assert!(published(&e).is_empty());
}

#[test]
fn action_with_foreign_origin_is_403() {
    let e = Env::new();
    let port = e.addr.rsplit(':').next().unwrap();
    for origin in [
        "http://evil.example.com".to_string(),
        format!("http://evil.example.com:{port}"),
        "null".to_string(),
        format!("https://{}", e.addr),
        format!("http://localhost:{port}"),
    ] {
        let r = request(
            &e.addr,
            "POST",
            "/action",
            &[FORM, ("Origin", &origin)],
            &form(&[("kind", "tell"), ("text", "hi")]),
        );
        assert_eq!(r.status, 403, "origin {origin}: {}", r.body);
    }
    assert!(published(&e).is_empty());
}

#[test]
fn action_with_wrong_host_is_403_even_with_matching_origin() {
    let e = Env::new();
    let r = request(
        &e.addr,
        "POST",
        "/action",
        &[
            FORM,
            ("Host", "evil.example.com"),
            ("Origin", "http://evil.example.com"),
        ],
        &form(&[("kind", "tell"), ("text", "hi")]),
    );
    assert_eq!(r.status, 403, "{}", r.body);
    assert!(published(&e).is_empty());
}

#[test]
fn action_outbox_failure_is_502_with_error_fragment() {
    let e = Env::new();
    std::fs::create_dir_all(e.root().join("outbox.jsonl")).unwrap();
    let r = action(&e, &[("kind", "tell"), ("text", "hi")]);
    assert_eq!(r.status, 502, "{}", r.body);
    assert!(r.header("content-type").unwrap().starts_with("text/html"));
    assert!(
        r.body.contains("could not send: cannot write the outbox: "),
        "{}",
        r.body
    );
}

#[test]
fn page_has_tell_form_above_the_sse_sections() {
    let e = Env::new();
    for with_snapshot in [false, true] {
        if with_snapshot {
            assert_eq!(post_snapshot(&e.addr, &snap()).status, 204);
        }
        let b = get(&e.addr, "/").body;
        assert!(b.contains("hx-post=\"/action\""), "{b}");
        assert!(b.contains("hx-swap=\"outerHTML\""), "{b}");
        assert!(b.contains("<textarea"), "{b}");
        assert!(b.contains("name=\"text\""), "{b}");
        assert!(b.contains("Tell the mate"), "{b}");
        assert!(b.contains("value=\"tell\""), "{b}");
        assert!(
            b.find("<textarea").unwrap() < b.find("sse-swap=\"waiting\"").unwrap(),
            "{b}"
        );
    }
}

#[test]
fn page_configures_htmx_to_swap_error_responses() {
    let e = Env::new();
    let b = get(&e.addr, "/").body;
    assert!(b.contains("responseHandling"), "{b}");
}

#[test]
fn sse_sections_do_not_contain_the_tell_form() {
    let e = Env::new();
    assert_eq!(post_snapshot(&e.addr, &snap()).status, 204);
    let mut sse = Sse::connect(&e.addr);
    for (name, d) in sse.initial() {
        assert!(!d.contains("<textarea"), "{name}: {d}");
        assert!(!d.contains("Tell the mate"), "{name}: {d}");
    }
}

fn sse_sections(e: &Env, s: &Value) -> Vec<(String, String)> {
    assert_eq!(post_snapshot(&e.addr, s).status, 204);
    Sse::connect(&e.addr).initial()
}

fn base(sessions: Value, unowned: Value) -> Value {
    json!({"generated_at": 1797339217, "usage": null, "sessions": sessions,
           "unowned_mrs": unowned, "review_requests": [], "todos": [], "errors": []})
}

fn mr_with(
    title: &str,
    pipeline: Value,
    approvals: Value,
    threads: u32,
    mergeable: Value,
    draft: bool,
) -> Value {
    json!({"forge": "gitlab", "host": "gitlab.example.com", "project": "grp/proj", "number": 1,
           "ref": "grp/proj!1", "url": "https://gitlab.example.com/grp/proj/-/merge_requests/1",
           "title": title, "draft": draft, "updated_at": 1797339000,
           "status": {"pipeline": pipeline, "approvals": approvals,
                      "unresolved_threads": threads, "mergeable": mergeable}})
}

fn approved() -> Value {
    json!({"approved": true, "given": 2, "left": 0})
}

fn left(n: u32) -> Value {
    json!({"approved": false, "given": 0, "left": n})
}

fn session_with(name: &str, status: &str, running: bool, mrs: Vec<Value>) -> Value {
    json!({"name": name, "kind": "task", "title": null, "status": status,
           "running": running, "reports_to": null, "mrs": mrs})
}

fn short_hash(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |hash, b| {
        (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{:08x}", hash >> 32)
}

fn columns(ev: &[(String, String)]) -> String {
    ["waiting", "working", "backlog", "done"]
        .iter()
        .map(|name| section(ev, name))
        .collect::<Vec<_>>()
        .join("\n")
}

fn card_html<'a>(html: &'a str, id: &str) -> &'a str {
    let start = html
        .find(&format!("id=\"{id}\""))
        .unwrap_or_else(|| panic!("no card {id} in {html}"));
    let rest = &html[start..];
    let end = rest[1..].find("<article").map_or(rest.len(), |at| at + 1);
    &rest[..end]
}

fn row_pills(m: Value) -> String {
    let e = Env::new();
    let s = base(
        json!([session_with("s-row", "busy", true, vec![m])]),
        json!([]),
    );
    columns(&sse_sections(&e, &s))
}

fn waiting_of(s: &Value) -> String {
    let e = Env::new();
    section(&sse_sections(&e, s), "waiting").to_string()
}

fn url_of(n: u32) -> String {
    format!("https://gitlab.example.com/grp/proj/-/merge_requests/{n}")
}

fn mr_at(n: u32, mut m: Value) -> Value {
    m["url"] = json!(url_of(n));
    m
}

fn status_of(ev: &[(String, String)]) -> String {
    section(ev, "status").to_string()
}

#[test]
fn page_has_the_four_column_titles_and_every_section() {
    let e = Env::new();
    for with_snapshot in [false, true] {
        if with_snapshot {
            assert_eq!(post_snapshot(&e.addr, &snap()).status, 204);
        }
        let r = get(&e.addr, "/");
        assert_eq!(r.status, 200);
        assert_eq!(r.header("content-security-policy"), Some(CSP));
        let b = &r.body;
        assert!(b.contains("<h2"), "{b}");
        for title in ["Waiting on you", "Working", "Backlog", "Done today"] {
            assert!(b.contains(title), "missing {title}: {b}");
        }
        for s in SECTIONS {
            assert!(b.contains(&format!("sse-swap=\"{s}\"")), "missing {s}");
        }
        assert!(!b.contains("sse-swap=\"sessions\""), "{b}");
        assert!(!b.contains("sse-swap=\"others\""), "{b}");
        assert!(!b.contains("sse-swap=\"todos\""), "{b}");
        assert!(b.contains("sse-connect=\"/events\""));
        assert!(b.contains("hx-ext=\"sse\""));
        assert!(b.contains("/assets/htmx.min.js"));
        assert!(b.contains("/assets/htmx-ext-sse.js"));
        assert!(b.contains("htmx-config"));
        assert!(b.contains("allowEval"));
    }
}

#[test]
fn without_a_snapshot_waiting_is_empty_and_the_others_have_no_data() {
    let e = Env::new();
    let mut sse = Sse::connect(&e.addr);
    let ev = sse.initial();
    assert!(section(&ev, "waiting").contains("nothing needs you"));
    assert!(!section(&ev, "waiting").contains("no data yet"));
    for name in ["working", "backlog", "done"] {
        assert!(section(&ev, name).contains("no data yet"), "{name}");
    }
    let page = get(&e.addr, "/").body;
    assert!(page.contains("no data yet"), "{page}");
    assert!(page.contains("nothing needs you"), "{page}");
}

#[test]
fn with_a_snapshot_nothing_is_no_data_yet() {
    let e = Env::new();
    let ev = sse_sections(&e, &base(json!([]), json!([])));
    assert!(section(&ev, "waiting").contains("nothing needs you"));
    assert!(!columns(&ev).contains("no data yet"), "{}", columns(&ev));
}

#[test]
fn events_stream_sends_every_section_once_in_order_on_connect() {
    let e = Env::new();
    assert_eq!(post_snapshot(&e.addr, &snap()).status, 204);
    let mut sse = Sse::connect(&e.addr);
    let ev = sse.initial();
    assert!(sse.head().starts_with("HTTP/1.1 200"), "{}", sse.head());
    assert!(
        sse.head()
            .to_ascii_lowercase()
            .contains("content-type: text/event-stream"),
        "{}",
        sse.head()
    );
    for s in SECTIONS {
        assert_eq!(ev.iter().filter(|(n, _)| n == s).count(), 1, "{s}: {ev:?}");
    }
    let names: Vec<&str> = ev.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names[..SECTIONS.len()], SECTIONS, "{names:?}");
}

#[test]
fn events_stream_fills_the_columns_from_the_snapshot() {
    let e = Env::new();
    assert_eq!(post_snapshot(&e.addr, &snap()).status, 204);
    let mut sse = Sse::connect(&e.addr);
    let ev = sse.initial();
    let waiting = section(&ev, "waiting");
    assert!(waiting.contains("merge_requests/4"), "{waiting}");
    assert!(waiting.contains(&url_of(9)), "{waiting}");
    assert!(!waiting.contains("s-1215-104657"), "{waiting}");
    let working = section(&ev, "working");
    assert!(
        working.contains("id=\"session-s-1215-104657\""),
        "{working}"
    );
    assert!(
        working.contains("id=\"session-s-1215-999999\""),
        "{working}"
    );
    let backlog = section(&ev, "backlog");
    assert!(backlog.contains("plain todo item"), "{backlog}");
    assert!(backlog.find("active todo item").unwrap() < backlog.find("plain todo item").unwrap());
    assert!(section(&ev, "usage").contains("61%"));
    assert!(section(&ev, "usage").contains("37%"));
    assert!(status_of(&ev).contains("boom happened"));
}

#[test]
fn working_lists_live_sessions_before_idle_ones() {
    let e = Env::new();
    assert_eq!(post_snapshot(&e.addr, &snap()).status, 204);
    let ev = Sse::connect(&e.addr).initial();
    let working = section(&ev, "working");
    assert!(
        working.find("session-s-1215-104657").unwrap()
            < working.find("session-s-1215-999999").unwrap(),
        "{working}"
    );
}

#[test]
fn events_changed_snapshot_sends_only_changed_sections() {
    let e = Env::new();
    assert_eq!(post_snapshot(&e.addr, &snap()).status, 204);
    let mut sse = Sse::connect(&e.addr);
    sse.initial();
    let mut s2 = snap();
    s2["todos"][0]["text"] = json!("renamed todo item");
    assert_eq!(post_snapshot(&e.addr, &s2).status, 204);
    let new = sse.quiet(2);
    let backlog = new
        .iter()
        .find(|(n, _)| n == "backlog")
        .unwrap_or_else(|| panic!("no backlog event: {new:?}"));
    assert!(backlog.1.contains("renamed todo item"));
    for (n, _) in &new {
        assert!(
            n == "backlog" || n == "status",
            "unchanged section {n} was resent: {new:?}"
        );
    }
}

#[test]
fn events_identical_snapshot_sends_nothing_new() {
    let e = Env::new();
    assert_eq!(post_snapshot(&e.addr, &snap()).status, 204);
    let mut sse = Sse::connect(&e.addr);
    sse.initial();
    assert_eq!(post_snapshot(&e.addr, &snap()).status, 204);
    let new = sse.quiet(2);
    let non_status: Vec<_> = new.iter().filter(|(n, _)| n != "status").collect();
    assert!(non_status.is_empty(), "{new:?}");
}

#[test]
fn events_publish_sends_waiting_with_the_dashboard_link() {
    let e = Env::new();
    assert_eq!(post_snapshot(&e.addr, &snap()).status, 204);
    let mut sse = Sse::connect(&e.addr);
    let ev = sse.initial();
    assert!(!section(&ev, "waiting").contains("orphan-sess-pub"));
    let (id, token) = publish_api(&e, "sess-pub", "/work/plan.html", "Fresh plan title");
    let waiting = wait_waiting(&mut sse, |w| w.contains("orphan-sess-pub"));
    assert!(waiting.contains("id=\"orphan-sess-pub\""), "{waiting}");
    assert!(waiting.contains(&format!("/r/{id}?t={token}")), "{waiting}");
    assert!(
        waiting.contains("<span class=\"pill why\">plan review</span>"),
        "{waiting}"
    );
}

#[test]
fn page_shows_open_reviews_of_the_store() {
    let e = Env::new();
    e.write_plan("plan.html", "<html>v1</html>");
    assert_eq!(e.publish("plan.html", "Store review title").code, 0);
    let id = e.ids().remove(0);
    let token = e.meta(&id)["token"].as_str().unwrap().to_string();
    let b = get(&e.addr, "/").body;
    assert!(b.contains(&format!("/r/{id}?t={token}")), "{b}");
}

#[test]
fn page_with_snapshot_keeps_the_card_ids_of_a_restart() {
    let e = Env::new();
    assert_eq!(post_snapshot(&e.addr, &snap()).status, 204);
    let second = e.start_server(&[], &[]);
    let page = get(&second.addr, "/");
    assert!(
        page.body.contains("id=\"session-s-1215-104657\""),
        "{}",
        page.body
    );
}

fn ask_api(e: &Env, body: &Value) -> Value {
    let r = request(&e.addr, "POST", "/api/ask", &[], &body.to_string());
    assert_eq!(r.status, 200, "{}", r.body);
    serde_json::from_str(&r.body).unwrap()
}

fn wait_waiting(sse: &mut Sse, done: impl Fn(&str) -> bool) -> String {
    let mut waiting = String::new();
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end && !done(&waiting) {
        if let Some(w) = sse.wait_for("waiting", 1) {
            waiting = w;
        }
    }
    waiting
}

#[test]
fn events_waiting_puts_question_cards_before_plan_cards() {
    let e = Env::new();
    let mut sse = Sse::connect(&e.addr);
    sse.initial();
    let (old_id, old_token) = publish_api(&e, "sess-1", "/work/old-plan.html", "Older plan");
    let (new_id, new_token) = publish_api(&e, "sess-1", "/work/new-plan.html", "Newer plan");
    ask_api(
        &e,
        &json!({"session": "sess-2", "questions": [
            {"question": "Which database", "session": "s-child", "options": ["pg", "sqlite"]},
            {"question": "Ship today", "options": ["yes", "no"]}
        ]}),
    );
    let waiting = wait_waiting(&mut sse, |w| w.contains("Which database"));
    assert!(waiting.contains("Which database"), "{waiting}");
    assert!(waiting.contains("Ship today"), "{waiting}");
    assert!(waiting.contains("sqlite"), "{waiting}");
    let at = |id: &str| {
        waiting
            .find(&format!("id=\"{id}\""))
            .unwrap_or_else(|| panic!("no {id}: {waiting}"))
    };
    assert!(at("orphan-s-child") < at("orphan-sess-1"), "{waiting}");
    assert!(at("orphan-sess-2") < at("orphan-sess-1"), "{waiting}");
    assert_eq!(
        waiting.matches("id=\"orphan-sess-1\"").count(),
        1,
        "{waiting}"
    );
    assert!(
        waiting.contains(&format!("/r/{old_id}?t={old_token}")),
        "{waiting}"
    );
    assert!(
        waiting.contains(&format!("/r/{new_id}?t={new_token}")),
        "{waiting}"
    );
}

#[test]
fn events_waiting_drops_a_question_once_it_is_removed() {
    let e = Env::new();
    let mut sse = Sse::connect(&e.addr);
    sse.initial();
    let asked = ask_api(
        &e,
        &json!({"session": "sess-3", "questions": [{"question": "Rename it", "options": ["yes", "no"]}]}),
    );
    let waiting = wait_waiting(&mut sse, |w| w.contains("Rename it"));
    assert!(waiting.contains("Rename it"), "{waiting}");
    ask_api(
        &e,
        &json!({"session": "sess-3", "remove": [asked["ids"][0]]}),
    );
    let waiting = wait_waiting(&mut sse, |w| !w.is_empty() && !w.contains("Rename it"));
    assert!(!waiting.contains("Rename it"), "{waiting}");
    assert!(waiting.contains("nothing needs you"), "{waiting}");
    let page = get(&e.addr, "/").body;
    assert!(!page.contains("Rename it"), "{page}");
}

#[test]
fn a_question_renders_an_answer_form_with_options_and_free_text() {
    let e = Env::new();
    let mut sse = Sse::connect(&e.addr);
    sse.initial();
    let asked = ask_api(
        &e,
        &json!({"session": "sess-4", "questions": [
            {"question": "Pick one", "options": ["alpha", "beta"]},
            {"question": "Explain", "free_text": true}
        ]}),
    );
    let review = asked["review"].as_str().unwrap();
    let revision = asked["revision"].as_u64().unwrap();
    let token = asked["token"].as_str().unwrap();
    let pick = asked["ids"][0].as_str().unwrap();
    let explain = asked["ids"][1].as_str().unwrap();
    let waiting = wait_waiting(&mut sse, |w| w.contains("Pick one"));
    for label in ["Pick one", "Explain"] {
        let form = format!(
            "<form class=\"answer\" data-submit=\"/r/{review}/{revision}/submit?t={token}\" data-label=\"{label}\">"
        );
        assert!(waiting.contains(&form), "{form}: {waiting}");
    }
    assert!(waiting.contains(&format!("name=\"{pick}\"")), "{waiting}");
    assert!(waiting.contains("value=\"alpha\""), "{waiting}");
    assert!(waiting.contains("value=\"beta\""), "{waiting}");
    assert_eq!(waiting.matches("type=\"radio\"").count(), 2, "{waiting}");
    assert!(
        !waiting.contains(&format!("name=\"{pick}.text\"")),
        "{waiting}"
    );
    assert!(
        waiting.contains(&format!("name=\"{explain}.text\"")),
        "{waiting}"
    );
    assert!(
        !waiting.contains(&format!("name=\"{explain}\"")),
        "{waiting}"
    );
    assert_eq!(waiting.matches("<textarea").count(), 1, "{waiting}");
    assert_eq!(waiting.matches(">Send<").count(), 2, "{waiting}");
}

#[test]
fn submitting_an_inline_answer_closes_the_question() {
    let e = Env::new();
    let mut sse = Sse::connect(&e.addr);
    sse.initial();
    let asked = ask_api(
        &e,
        &json!({"session": "sess-5", "questions": [
            {"question": "Which database", "options": ["pg", "sqlite"]},
            {"question": "Ship today", "options": ["yes", "no"]}
        ]}),
    );
    let qid = asked["ids"][0].as_str().unwrap();
    let waiting = wait_waiting(&mut sse, |w| w.contains("Which database"));
    let from = waiting.find("data-submit=\"").expect("data-submit") + "data-submit=\"".len();
    let target = &waiting[from..][..waiting[from..].find('"').unwrap()];
    let body = json!({"notes": [], "answers": {qid: "pg"}, "labels": {qid: "Which database"}, "message": ""});
    let o = e.origin();
    let r = request(
        &e.addr,
        "POST",
        target,
        &[("Origin", &o), ("Content-Type", "application/json")],
        &body.to_string(),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    let waiting = wait_waiting(&mut sse, |w| !w.is_empty() && !w.contains("Which database"));
    assert!(!waiting.contains("Which database"), "{waiting}");
    assert!(waiting.contains("Ship today"), "{waiting}");
}

#[test]
fn cards_have_an_article_with_the_card_id_and_a_why_badge() {
    let url = url_of(9);
    let e = Env::new();
    let s = base(json!([]), json!([mr_at(9, failed_mr("Broken"))]));
    let ev = sse_sections(&e, &s);
    let id = format!("mr-{}", short_hash(&url));
    let waiting = section(&ev, "waiting");
    assert!(
        waiting.contains(&format!("<article class=\"card\" id=\"{id}\""))
            || waiting.contains(&format!("<article class=\"card dim\" id=\"{id}\"")),
        "{waiting}"
    );
    assert!(
        card_html(waiting, &id).contains("<span class=\"pill why\">CI failing</span>"),
        "{waiting}"
    );
}

#[test]
fn a_failing_mr_with_a_busy_member_is_working_without_a_badge() {
    let e = Env::new();
    let s = base(
        json!([session_with("s-1", "busy", true, vec![failed_mr("Broken")])]),
        json!([]),
    );
    let ev = sse_sections(&e, &s);
    assert!(!columns(&ev).contains("CI failing"), "{}", columns(&ev));
    assert!(section(&ev, "working").contains("id=\"session-s-1\""));
    assert!(!section(&ev, "waiting").contains("session-s-1"));
}

#[test]
fn a_failing_mr_with_an_idle_member_is_waiting_with_a_badge() {
    let s = base(
        json!([session_with(
            "s-1",
            "idle",
            false,
            vec![failed_mr("Broken")]
        )]),
        json!([]),
    );
    let w = waiting_of(&s);
    assert!(
        card_html(&w, "session-s-1").contains("<span class=\"pill why\">CI failing</span>"),
        "{w}"
    );
}

#[test]
fn an_unowned_ready_mr_is_waiting_with_ready_to_merge_and_a_ready_chip() {
    let s = base(json!([]), json!([mr_at(5, ready_mr("Shippable"))]));
    let w = waiting_of(&s);
    let id = format!("mr-{}", short_hash(&url_of(5)));
    let card = card_html(&w, &id);
    assert!(
        card.contains("<span class=\"pill why\">ready to merge</span>"),
        "{w}"
    );
    assert!(card.contains(&url_of(5)), "{w}");
    assert_eq!(card.matches(">ready<").count(), 1, "{w}");
}

#[test]
fn failing_and_ready_exclude_stacked_archived_and_draft() {
    let mut draft = failed_mr("Failing draft");
    draft["draft"] = json!(true);
    let s = base(
        json!([]),
        json!([
            mr_at(1, stacked(failed_mr("Failing stacked"))),
            mr_at(2, archived(failed_mr("Failing archived"))),
            mr_at(3, draft),
            mr_at(4, stacked(ready_mr("Ready stacked"))),
            mr_at(5, archived(ready_mr("Ready archived")))
        ]),
    );
    let w = waiting_of(&s);
    assert!(w.contains("nothing needs you"), "{w}");
    assert!(
        !w.contains("CI failing") && !w.contains("ready to merge"),
        "{w}"
    );
}

#[test]
fn an_mr_chip_links_the_mr_and_shows_the_problem_pills() {
    let ev = row_pills(mr_at(
        7,
        mr_with("T", json!("failed"), left(2), 3, json!(false), false),
    ));
    for needle in [
        url_of(7).as_str(),
        "pipeline failed",
        "2 approvals left",
        "3 threads",
    ] {
        assert!(ev.contains(needle), "{needle}: {ev}");
    }
    assert!(!ev.contains(">ready<"), "{ev}");
}

#[test]
fn a_review_request_with_its_session_is_one_waiting_card() {
    let url = url_of(4);
    let mut s = base(
        json!([session_with("s-rev", "busy", true, vec![])]),
        json!([]),
    );
    s["review_requests"] = json!([{"forge": "gitlab", "host": "gitlab.example.com",
        "project": "grp/proj", "number": 4, "ref": "grp/proj!4", "url": url,
        "title": "Please review me", "author": "alice", "draft": false,
        "session": session_with("s-rev", "busy", true, vec![])}]);
    let e = Env::new();
    let ev = sse_sections(&e, &s);
    let waiting = section(&ev, "waiting");
    let id = format!("request-{}", short_hash(&url));
    assert!(waiting.contains(&format!("id=\"{id}\"")), "{waiting}");
    assert!(card_html(waiting, &id).contains("<span class=\"pill why\">review requested</span>"));
    assert_eq!(
        card_html(waiting, &id)
            .matches("id=\"session-s-rev\"")
            .count(),
        1,
        "{waiting}"
    );
    assert_eq!(
        columns(&ev).matches("id=\"session-s-rev\"").count(),
        1,
        "{}",
        columns(&ev)
    );
}

#[test]
fn a_draft_review_request_is_in_the_backlog_without_a_badge() {
    let url = url_of(4);
    let mut s = base(json!([]), json!([]));
    s["review_requests"] = json!([{"forge": "gitlab", "ref": "grp/proj!4", "url": url,
        "title": "Draft one", "author": "alice", "draft": true}]);
    let e = Env::new();
    let ev = sse_sections(&e, &s);
    let id = format!("request-{}", short_hash(&url));
    assert!(section(&ev, "backlog").contains(&format!("id=\"{id}\"")));
    assert!(!section(&ev, "waiting").contains(&id));
    assert!(!columns(&ev).contains("review requested"));
}

#[test]
fn a_manual_todo_with_a_busy_session_is_waiting_with_a_manual_step_badge() {
    let mut s = base(
        json!([with_task(
            session_with("s-1", "busy", true, vec![]),
            "Pay the bill"
        )]),
        json!([]),
    );
    s["todos"] =
        json!([{"status": "doing", "text": "Pay the bill", "due": null, "tags": ["manual"]}]);
    let e = Env::new();
    let ev = sse_sections(&e, &s);
    let id = format!("todo-{}", short_hash("Pay the bill"));
    let waiting = section(&ev, "waiting");
    assert!(
        card_html(waiting, &id).contains("<span class=\"pill why\">manual step</span>"),
        "{waiting}"
    );
    assert!(!section(&ev, "working").contains(&id));
}

fn with_task(mut session: Value, task: &str) -> Value {
    session["task"] = json!(task);
    session
}

#[test]
fn a_done_today_session_is_in_done_with_a_done_pill() {
    let mut s = base(json!([]), json!([]));
    s["done_sessions"] = json!([session_with("s-fin", "done", false, vec![])]);
    let e = Env::new();
    let ev = sse_sections(&e, &s);
    let done = section(&ev, "done");
    assert!(
        card_html(done, "session-s-fin").contains("<span class=\"pill"),
        "{done}"
    );
    assert!(
        card_html(done, "session-s-fin").contains(">done<"),
        "{done}"
    );
    assert!(!section(&ev, "working").contains("session-s-fin"));
}

#[test]
fn done_todos_are_in_the_done_column() {
    let mut s = base(json!([]), json!([]));
    s["done_todos"] = json!([{"status": "done", "text": "Finished job", "due": null, "tags": []}]);
    let e = Env::new();
    let done = section(&sse_sections(&e, &s), "done").to_string();
    assert!(
        done.contains(&format!("id=\"todo-{}\"", short_hash("Finished job"))),
        "{done}"
    );
    assert!(done.contains("Finished job"), "{done}");
}

#[test]
fn merged_mrs_are_links_with_the_text_merged() {
    let url = url_of(2);
    let mut session = session_with("s-fin", "done", false, vec![]);
    session["merged_mrs"] = json!([url]);
    let mut s = base(json!([]), json!([]));
    s["done_sessions"] = json!([session]);
    let e = Env::new();
    let done = section(&sse_sections(&e, &s), "done").to_string();
    let card = card_html(&done, "session-s-fin");
    assert!(card.contains(&format!("href=\"{url}\"")), "{done}");
    assert!(card.contains(">merged</a>"), "{done}");
}

#[test]
fn merged_mrs_with_a_non_http_url_are_not_links() {
    let good = url_of(2);
    let mut session = session_with("s-fin", "done", false, vec![]);
    session["merged_mrs"] = json!([good, "javascript:alert(1)", "ftp://x.example.com/1"]);
    let mut s = base(json!([]), json!([]));
    s["done_sessions"] = json!([session]);
    let e = Env::new();
    let done = section(&sse_sections(&e, &s), "done").to_string();
    let card = card_html(&done, "session-s-fin");
    assert!(card.contains(&format!("href=\"{good}\"")), "{done}");
    assert!(!card.contains("href=\"javascript:"), "{done}");
    assert!(!card.contains("href=\"ftp:"), "{done}");
    assert_eq!(card.matches(">merged</a>").count(), 1, "{done}");
}

#[test]
fn only_idle_working_cards_are_dimmed() {
    let failing = || vec![failed_mr("Broken")];
    let mut s = base(
        json!([
            session_with("s-live", "busy", true, vec![]),
            session_with("s-idle", "idle", false, vec![]),
            session_with("s-stuck", "idle", false, failing())
        ]),
        json!([mr_at(9, failed_mr("Unowned"))]),
    );
    s["done_sessions"] = json!([session_with("s-fin", "done", false, vec![])]);
    let e = Env::new();
    let ev = sse_sections(&e, &s);
    let dim = |html: &str, id: &str| {
        let at = html.find(&format!("id=\"{id}\"")).expect(id);
        html[..at]
            .rsplit("<article")
            .next()
            .unwrap()
            .contains("card dim")
    };
    let working = section(&ev, "working");
    assert!(dim(working, "session-s-idle"), "{working}");
    assert!(!dim(working, "session-s-live"), "{working}");
    let waiting = section(&ev, "waiting");
    assert!(!dim(waiting, "session-s-stuck"), "{waiting}");
    assert!(
        !dim(waiting, &format!("mr-{}", short_hash(&url_of(9)))),
        "{waiting}"
    );
    assert!(!dim(section(&ev, "done"), "session-s-fin"));
}

#[test]
fn a_loaded_board_with_nothing_waiting_says_so_and_never_says_no_data_yet() {
    let e = Env::new();
    let s = base(
        json!([session_with("s-live", "busy", true, vec![])]),
        json!([]),
    );
    let ev = sse_sections(&e, &s);
    assert!(section(&ev, "waiting").contains("nothing needs you"));
    assert!(!section(&ev, "working").contains("nothing needs you"));
    assert!(!columns(&ev).contains("no data yet"), "{}", columns(&ev));
}

fn request_of_session(url: &str, session: Value) -> Value {
    json!({"forge": "gitlab", "host": "gitlab.example.com", "project": "grp/proj",
           "number": 4, "ref": "grp/proj!4", "url": url, "title": "Please review me",
           "author": "alice", "draft": false, "session": session})
}

fn request_waiting(session: Value) -> String {
    let url = url_of(4);
    let mut s = base(json!([]), json!([]));
    s["review_requests"] = json!([request_of_session(&url, session)]);
    let w = waiting_of(&s);
    card_html(&w, &format!("request-{}", short_hash(&url))).to_string()
}

#[test]
fn a_review_request_whose_session_is_on_no_card_shows_its_state_pill() {
    let done = request_waiting(session_with("s-rev", "done", false, vec![]));
    assert!(done.contains("drafts ready"), "{done}");
    let stopped = request_waiting(session_with("s-rev", "idle", false, vec![]));
    assert!(stopped.contains("not running"), "{stopped}");
    let died = request_waiting(session_with("s-rev", "died", false, vec![]));
    assert!(died.contains("died"), "{died}");
}

#[test]
fn answer_forms_escape_the_question_options_and_label() {
    let e = Env::new();
    let mut sse = Sse::connect(&e.addr);
    sse.initial();
    ask_api(
        &e,
        &json!({"session": "sess-x", "questions": [
            {"question": XSS, "options": [XSS, "ok"]},
            {"question": "Free", "free_text": true}
        ]}),
    );
    let waiting = wait_waiting(&mut sse, |w| w.contains("Free"));
    assert!(!waiting.contains("<script"), "{waiting}");
    assert!(!waiting.contains(XSS), "{waiting}");
    assert!(
        waiting.contains(&format!("data-label=\"{XSS_ESCAPED}\"")),
        "{waiting}"
    );
    assert!(
        waiting.contains(&format!("value=\"{XSS_ESCAPED}\"")),
        "{waiting}"
    );
    assert!(waiting.matches(XSS_ESCAPED).count() >= 3, "{waiting}");
}

fn todos_json(n: usize) -> Value {
    Value::Array(
        (0..n)
            .map(|i| json!({"status": "todo", "text": format!("backlog item {i:02}"), "due": null, "tags": []}))
            .collect(),
    )
}

#[test]
fn backlog_shows_ten_cards_and_folds_the_rest() {
    let mut s = base(json!([]), json!([]));
    s["todos"] = todos_json(13);
    let e = Env::new();
    let backlog = section(&sse_sections(&e, &s), "backlog").to_string();
    let at = backlog
        .find("<details id=\"backlog-more\"")
        .expect("backlog-more");
    assert_eq!(
        backlog[..at].matches("<article class=\"card").count(),
        10,
        "{backlog}"
    );
    assert_eq!(
        backlog[at..].matches("<article class=\"card").count(),
        3,
        "{backlog}"
    );
    assert!(backlog[at..].contains("3 more"), "{backlog}");
}

#[test]
fn backlog_of_ten_has_no_fold() {
    let mut s = base(json!([]), json!([]));
    s["todos"] = todos_json(10);
    let e = Env::new();
    let backlog = section(&sse_sections(&e, &s), "backlog").to_string();
    assert_eq!(
        backlog.matches("<article class=\"card").count(),
        10,
        "{backlog}"
    );
    assert!(!backlog.contains("backlog-more"), "{backlog}");
}

#[test]
fn page_escapes_user_strings() {
    let e = Env::new();
    let mut s = snap();
    s["sessions"][0]["mrs"][0]["title"] = json!(XSS);
    s["unowned_mrs"][0]["title"] = json!(XSS);
    s["review_requests"][0]["title"] = json!(XSS);
    s["todos"][0]["text"] = json!(XSS);
    s["errors"][0]["message"] = json!(XSS);
    assert_eq!(post_snapshot(&e.addr, &s).status, 204);
    let b = get(&e.addr, "/").body;
    assert!(!b.contains(XSS), "unescaped script in {b}");
    assert!(b.contains(XSS_ESCAPED), "{b}");
    let ev = Sse::connect(&e.addr).initial();
    let all = format!("{}\n{}", columns(&ev), status_of(&ev));
    assert!(!all.contains(XSS), "{all}");
    assert!(all.contains(XSS_ESCAPED), "{all}");
}

#[test]
fn lone_carriage_return_in_a_fragment_does_not_forge_an_sse_field() {
    let e = Env::new();
    let mut s = snap();
    s["todos"][0]["text"] = json!("before\revent: forged\rdata: forged");
    s["sessions"][0]["task"] = json!("before\revent: forged\rdata: forged");
    assert_eq!(post_snapshot(&e.addr, &s).status, 204);
    let mut sse = Sse::connect(&e.addr);
    sse.initial();
    let names: Vec<&str> = sse
        .body()
        .split(['\r', '\n'])
        .filter_map(|l| l.strip_prefix("event:"))
        .map(str::trim)
        .collect();
    assert!(!names.contains(&"forged"), "{names:?}");
    assert_eq!(names.len(), SECTIONS.len(), "{names:?}");
    for line in sse.body().split(['\r', '\n']) {
        let chunk_size = !line.is_empty() && line.chars().all(|c| c.is_ascii_hexdigit());
        assert!(
            line.is_empty()
                || chunk_size
                || line.starts_with("event:")
                || line.starts_with("data:")
                || line.starts_with(':'),
            "unframed line {line:?}"
        );
    }
}

const FEED_OUTPUT_NO_KIND: &str = r#"{"generated_at":1797339217,"usage":null,"sessions":[{"name":"s-nokind","title":null,"status":"busy","running":true,"reports_to":null,"mrs":[{"forge":"github","host":"github.com","project":"o/r","number":3,"ref":"o/r#3","url":"https://github.com/o/r/pull/3","title":"Github change","draft":false,"updated_at":1797339000,"status":{"pipeline":null,"approvals":{"approved":false,"given":0,"left":null},"unresolved_threads":0,"mergeable":null}}]}],"unowned_mrs":[],"review_requests":[],"todos":[],"errors":[]}"#;

const FEED_OUTPUT_NULL_KIND: &str = r#"{"generated_at":1797339217,"usage":null,"sessions":[{"name":"s-nullkind","kind":null,"title":null,"status":"idle","running":false,"reports_to":null,"mrs":[]}],"unowned_mrs":[],"review_requests":[],"todos":[],"errors":[]}"#;

#[test]
fn snapshot_with_explicit_nulls_is_accepted_and_renders() {
    let e = Env::new();
    let mut s = snap();
    s["sessions"][0]["kind"] = Value::Null;
    s["sessions"][0]["task"] = Value::Null;
    s["sessions"][0]["status_at"] = Value::Null;
    s["sessions"][0]["mrs"][0]["title"] = Value::Null;
    s["sessions"][0]["mrs"][0]["status"]["pipeline"] = Value::Null;
    s["sessions"][0]["mrs"][0]["status"]["mergeable"] = Value::Null;
    s["sessions"][0]["mrs"][0]["status"]["unresolved_threads"] = Value::Null;
    s["sessions"][0]["mrs"][0]["draft"] = Value::Null;
    s["sessions"][0]["mrs"][1]["status"]["approvals"]["left"] = Value::Null;
    let r = post_snapshot(&e.addr, &s);
    assert_eq!(r.status, 204, "{}", r.body);
    let b = get(&e.addr, "/").body;
    assert!(b.contains("session-s-1215-104657"), "{b}");
    assert!(b.contains(&url_of(8)), "{b}");
    assert!(b.contains("merge_requests/4"), "{b}");
}

#[test]
fn snapshot_without_the_new_fields_is_accepted_and_renders() {
    let e = Env::new();
    let r = request(&e.addr, "POST", "/api/dashboard", &[], FEED_OUTPUT_NO_KIND);
    assert_eq!(r.status, 204, "{}", r.body);
    let b = get(&e.addr, "/").body;
    assert!(b.contains("session-s-nokind"), "{b}");
    assert!(b.contains("github.com/o/r/pull/3"), "{b}");
}

#[test]
fn snapshot_with_null_kind_is_accepted_and_renders() {
    let e = Env::new();
    let r = request(
        &e.addr,
        "POST",
        "/api/dashboard",
        &[],
        FEED_OUTPUT_NULL_KIND,
    );
    assert_eq!(r.status, 204, "{}", r.body);
    assert!(get(&e.addr, "/").body.contains("session-s-nullkind"));
}

#[test]
fn snapshot_with_every_optional_scalar_null_is_accepted() {
    let e = Env::new();
    let s = json!({
        "generated_at": 1797339217,
        "usage": {"updated_at": null, "five_hour": {"used_pct": null, "resets_at": null},
                  "seven_day": null, "limited": null, "limited_until": null},
        "sessions": [{"name": "s-n", "kind": null, "title": null, "status": null,
                      "running": null, "reports_to": null, "mrs": [],
                      "task": null, "status_at": null}],
        "unowned_mrs": [],
        "review_requests": [
            {"forge": null, "host": null, "project": null, "number": null, "ref": null,
             "url": "https://gitlab.example.com/g/p/-/merge_requests/5", "title": null,
             "author": null, "draft": null}],
        "todos": [{"line": null, "status": null, "text": null, "due": null}],
        "errors": []
    });
    let r = post_snapshot(&e.addr, &s);
    assert_eq!(r.status, 204, "{}", r.body);
    assert!(get(&e.addr, "/").body.contains("session-s-n"));
}

#[test]
fn mr_row_shows_problem_pills_with_singular_forms() {
    let d = row_pills(mr_with(
        "T",
        json!("failed"),
        left(1),
        1,
        json!(false),
        true,
    ));
    for p in ["pipeline failed", "1 approval left", "1 thread", "draft"] {
        assert!(d.contains(p), "{p}: {d}");
    }
    assert!(
        !d.contains("1 approvals left") && !d.contains("1 threads"),
        "{d}"
    );
    assert!(!d.contains("not mergeable"), "{d}");
    let d = row_pills(mr_with(
        "T",
        json!("pending"),
        left(2),
        4,
        json!(true),
        false,
    ));
    for p in ["pipeline pending", "2 approvals left", "4 threads"] {
        assert!(d.contains(p), "{p}: {d}");
    }
    assert!(!d.contains(">ready<"), "{d}");
}

#[test]
fn mr_row_other_pipeline_state_is_a_pill_and_empty_pipeline_is_not() {
    let d = row_pills(mr_with(
        "T",
        json!("canceled"),
        approved(),
        0,
        json!(true),
        false,
    ));
    assert!(d.contains("pipeline canceled"), "{d}");
    let d = row_pills(mr_with("T", Value::Null, approved(), 0, json!(true), false));
    assert!(!d.contains("pipeline canceled"), "{d}");
    assert!(
        !d.contains("pipeline failed") && !d.contains("pipeline pending"),
        "{d}"
    );
}

#[test]
fn mr_row_is_ready_for_none_or_empty_pipeline_and_unknown_mergeable() {
    for pipeline in [json!(""), json!("none"), Value::Null] {
        let d = row_pills(mr_with(
            "T",
            pipeline.clone(),
            approved(),
            0,
            json!(true),
            false,
        ));
        assert_eq!(d.matches(">ready<").count(), 1, "{pipeline}: {d}");
        assert!(
            !d.contains("pipeline failed") && !d.contains("pipeline pending"),
            "{pipeline}: {d}"
        );
    }
    let d = row_pills(mr_with(
        "T",
        json!("success"),
        approved(),
        0,
        Value::Null,
        false,
    ));
    assert_eq!(d.matches(">ready<").count(), 1, "{d}");
    assert!(!d.contains("not mergeable"), "{d}");
}

#[test]
fn mr_row_not_approved_when_approvals_left_unknown() {
    let d = row_pills(mr_with(
        "T",
        json!("success"),
        json!({"approved": false, "given": 0, "left": null}),
        0,
        json!(true),
        false,
    ));
    assert!(d.contains("not approved"), "{d}");
    assert!(!d.contains(">ready<"), "{d}");
}

#[test]
fn mr_row_not_mergeable_only_when_nothing_else_explains_it() {
    let d = row_pills(mr_with(
        "T",
        json!("success"),
        approved(),
        0,
        json!(false),
        false,
    ));
    assert!(d.contains("not mergeable"), "{d}");
    assert!(!d.contains(">ready<"), "{d}");
    let d = row_pills(mr_with(
        "T",
        json!("success"),
        approved(),
        0,
        json!(false),
        true,
    ));
    assert!(d.contains("draft") && !d.contains("not mergeable"), "{d}");
    assert!(!d.contains(">ready<"), "{d}");
    for (pipeline, appr, threads) in [
        ("failed", approved(), 0),
        ("success", left(1), 0),
        ("success", approved(), 2),
    ] {
        let d = row_pills(mr_with(
            "T",
            json!(pipeline),
            appr,
            threads,
            json!(false),
            false,
        ));
        assert!(!d.contains("not mergeable"), "{d}");
    }
}

fn with_branches(mut m: Value, base: Value, default_branch: Value, archived: Value) -> Value {
    m["base"] = base;
    m["default_branch"] = default_branch;
    m["archived"] = archived;
    m
}

fn ready_mr(title: &str) -> Value {
    mr_with(title, json!("success"), approved(), 0, json!(true), false)
}

fn failed_mr(title: &str) -> Value {
    mr_with(title, json!("failed"), left(1), 0, json!(false), false)
}

fn stacked(m: Value) -> Value {
    with_branches(m, json!("feature"), json!("main"), json!(false))
}

fn archived(m: Value) -> Value {
    with_branches(m, json!("main"), json!("main"), json!(true))
}

const NEUTRAL_STACKED: &str = "<span class=\"pill neutral\">stacked</span>";
const NEUTRAL_ARCHIVED: &str = "<span class=\"pill neutral\">archived</span>";

#[test]
fn mr_row_stacked_gets_neutral_pill_and_is_not_ready() {
    let d = row_pills(stacked(ready_mr("T")));
    assert!(d.contains(NEUTRAL_STACKED), "{d}");
    assert!(!d.contains(">ready<"), "{d}");
    assert!(!d.contains("not mergeable"), "{d}");
}

#[test]
fn mr_row_archived_gets_neutral_pill_and_is_not_ready() {
    let d = row_pills(archived(ready_mr("T")));
    assert!(d.contains(NEUTRAL_ARCHIVED), "{d}");
    assert!(!d.contains(">ready<"), "{d}");
    assert!(!d.contains("stacked"), "{d}");
}

#[test]
fn mr_row_stacked_and_archived_shows_both_pills() {
    let d = row_pills(with_branches(
        ready_mr("T"),
        json!("feature"),
        json!("main"),
        json!(true),
    ));
    assert!(
        d.contains(NEUTRAL_STACKED) && d.contains(NEUTRAL_ARCHIVED),
        "{d}"
    );
    assert!(!d.contains(">ready<"), "{d}");
}

#[test]
fn mr_row_base_equal_to_default_branch_is_not_stacked() {
    let d = row_pills(with_branches(
        ready_mr("T"),
        json!("main"),
        json!("main"),
        json!(false),
    ));
    assert!(!d.contains("stacked") && !d.contains("archived"), "{d}");
    assert_eq!(d.matches(">ready<").count(), 1, "{d}");
}

#[test]
fn mr_row_missing_or_empty_branch_fields_are_not_stacked() {
    for (b, db) in [
        (Value::Null, json!("main")),
        (json!("feature"), Value::Null),
        (json!(""), json!("main")),
        (json!("feature"), json!("")),
        (Value::Null, Value::Null),
    ] {
        let d = row_pills(with_branches(ready_mr("T"), b, db, Value::Null));
        assert!(!d.contains("stacked") && !d.contains("archived"), "{d}");
        assert_eq!(d.matches(">ready<").count(), 1, "{d}");
    }
    let d = row_pills(ready_mr("T"));
    assert!(!d.contains("stacked") && !d.contains("archived"), "{d}");
    assert_eq!(d.matches(">ready<").count(), 1, "{d}");
}

#[test]
fn mr_row_stacked_with_a_problem_keeps_the_problem_pill() {
    let d = row_pills(stacked(failed_mr("T")));
    assert!(d.contains(NEUTRAL_STACKED), "{d}");
    assert!(d.contains("pipeline failed"), "{d}");
    assert!(!d.contains("not mergeable"), "{d}");
}

#[test]
fn mr_row_draft_stacked_is_not_not_mergeable() {
    let d = row_pills(stacked(mr_with(
        "T",
        json!("success"),
        approved(),
        0,
        json!(false),
        true,
    )));
    assert!(d.contains("draft") && d.contains(NEUTRAL_STACKED), "{d}");
    assert!(!d.contains("not mergeable"), "{d}");
}

#[test]
fn feed_errors_are_folded_in_status_with_a_count_pill() {
    let e = Env::new();
    let mut s = base(json!([]), json!([]));
    s["errors"] = json!([{"source": "forge a", "message": "first-problem"}]);
    let ev = sse_sections(&e, &s);
    let d = section(&ev, "status");
    let at = d.find("<details id=\"feed-errors\"").expect("feed-errors");
    assert!(
        d.contains("1 feed error") && !d.contains("1 feed errors"),
        "{d}"
    );
    assert!(d.find("first-problem").unwrap() > at, "{d}");

    let e2 = Env::new();
    s["errors"] = json!([{"source": "a", "message": "m1"}, {"source": "b", "message": "m2"}]);
    let ev = sse_sections(&e2, &s);
    assert!(section(&ev, "status").contains("2 feed errors"));

    let e3 = Env::new();
    s["errors"] = json!([]);
    let ev = sse_sections(&e3, &s);
    assert!(!section(&ev, "status").contains("feed-errors"));
}
