mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use common::Env;
use serde_json::{json, Value};

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; frame-ancestors 'none'";
const SECTIONS: [&str; 6] = ["waiting", "sessions", "others", "todos", "usage", "status"];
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
    assert!(page.body.contains("Dashboard work"), "{}", page.body);
}

#[test]
fn page_without_snapshot_has_empty_sections_and_headers() {
    let e = Env::new();
    let r = get(&e.addr, "/");
    assert_eq!(r.status, 200);
    assert!(r.header("content-type").unwrap().starts_with("text/html"));
    assert_eq!(r.header("content-security-policy"), Some(CSP));
    assert!(r.body.contains("no data yet"), "{}", r.body);
    assert!(r.body.contains("sse-connect=\"/events\""));
    assert!(r.body.contains("hx-ext=\"sse\""));
    for s in SECTIONS {
        assert!(
            r.body.contains(&format!("sse-swap=\"{s}\"")),
            "missing section {s}"
        );
    }
    assert!(r.body.contains("/assets/htmx.min.js"));
    assert!(r.body.contains("/assets/htmx-ext-sse.js"));
    assert!(r.body.contains("htmx-config"));
    assert!(r.body.contains("allowEval"));
}

#[test]
fn page_with_snapshot_shows_every_section() {
    let e = Env::new();
    assert_eq!(post_snapshot(&e.addr, &snap()).status, 204);
    let r = get(&e.addr, "/");
    assert_eq!(r.status, 200);
    assert_eq!(r.header("content-security-policy"), Some(CSP));
    let b = &r.body;
    for s in SECTIONS {
        assert!(
            b.contains(&format!("sse-swap=\"{s}\"")),
            "missing section {s}"
        );
    }
    assert!(b.contains("sse-connect=\"/events\""));
    assert!(!b.contains("no data yet"), "{b}");
    for needle in [
        "s-1215-104657",
        "Dashboard work",
        "busy",
        "idle",
        "mate-main",
        "s-1215-999999",
        "Owned change title",
        "Approved owned change",
        "pipeline failed",
        "2 approvals left",
        "3 threads",
        "draft",
        "Please review me",
        "alice",
        "Nobody owns this change",
        "plain todo item",
        "active todo item",
        "61",
        "37",
        "boom happened",
    ] {
        assert!(b.contains(needle), "missing {needle:?} in {b}");
    }
}

#[test]
fn page_lists_requests_in_act_now_and_doing_todos_first() {
    let e = Env::new();
    assert_eq!(post_snapshot(&e.addr, &snap()).status, 204);
    let b = get(&e.addr, "/").body;
    assert!(b.find("Review requests").unwrap() < b.find("Please review me").unwrap());
    assert!(b.find("Please review me").unwrap() < b.find("sse-swap=\"sessions\"").unwrap());
    assert!(b.find("active todo item").unwrap() < b.find("plain todo item").unwrap());
}

#[test]
fn page_escapes_user_strings() {
    let e = Env::new();
    let mut s = snap();
    s["sessions"][0]["title"] = json!(XSS);
    s["sessions"][0]["name"] = json!("<b>name</b>");
    s["sessions"][0]["mrs"][0]["title"] = json!(XSS);
    s["unowned_mrs"][0]["title"] = json!(XSS);
    s["review_requests"][0]["title"] = json!(XSS);
    s["todos"][0]["text"] = json!(XSS);
    s["errors"][0]["message"] = json!(XSS);
    assert_eq!(post_snapshot(&e.addr, &s).status, 204);
    let b = get(&e.addr, "/").body;
    assert!(!b.contains(XSS), "unescaped script in {b}");
    assert!(!b.contains("<b>name</b>"), "unescaped name in {b}");
    assert!(b.contains(XSS_ESCAPED), "{b}");
    assert!(b.contains("&#60;b&#62;name&#60;/b&#62;"), "{b}");

    let mut sse = Sse::connect(&e.addr);
    let ev = sse.initial();
    for name in ["sessions", "others", "todos", "status"] {
        let d = section(&ev, name);
        assert!(!d.contains(XSS), "{name}: {d}");
        assert!(d.contains(XSS_ESCAPED), "{name}: {d}");
    }
}

#[test]
fn page_shows_open_reviews_of_the_store() {
    let e = Env::new();
    e.write_plan("plan.html", "<html>v1</html>");
    assert_eq!(e.publish("plan.html", "Store review title").code, 0);
    let id = e.ids().remove(0);
    let token = e.meta(&id)["token"].as_str().unwrap().to_string();
    let b = get(&e.addr, "/").body;
    assert!(b.contains("Store review title"), "{b}");
    assert!(b.contains(&format!("/r/{id}?t={token}")), "{b}");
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
fn page_references_the_dashboard_script() {
    let e = Env::new();
    assert!(get(&e.addr, "/").body.contains("/assets/dashboard.js"));
}

#[test]
fn events_stream_sends_every_section_on_connect() {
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
    assert!(section(&ev, "sessions").contains("s-1215-104657"));
    assert!(section(&ev, "sessions").contains("Owned change title"));
    assert!(section(&ev, "sessions").contains("busy"));
    assert!(section(&ev, "waiting").contains("Please review me"));
    assert!(!section(&ev, "others").contains("Please review me"));
    assert!(section(&ev, "others").contains("Nobody owns this change"));
    let todos = section(&ev, "todos");
    assert!(todos.find("active todo item").unwrap() < todos.find("plain todo item").unwrap());
    assert!(section(&ev, "usage").contains("61"));
    assert!(section(&ev, "usage").contains("37"));
    assert!(section(&ev, "status").contains("boom happened"));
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

#[test]
fn events_stream_without_snapshot_still_sends_every_section() {
    let e = Env::new();
    let mut sse = Sse::connect(&e.addr);
    let ev = sse.initial();
    for s in SECTIONS {
        assert!(ev.iter().any(|(n, _)| n == s), "missing {s}");
    }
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
    let todos = new
        .iter()
        .find(|(n, _)| n == "todos")
        .unwrap_or_else(|| panic!("no todos event: {new:?}"));
    assert!(todos.1.contains("renamed todo item"));
    for (n, _) in &new {
        assert!(
            n == "todos" || n == "status",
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
fn events_publish_sends_waiting_listing_the_review() {
    let e = Env::new();
    assert_eq!(post_snapshot(&e.addr, &snap()).status, 204);
    let mut sse = Sse::connect(&e.addr);
    let ev = sse.initial();
    assert!(!section(&ev, "waiting").contains("Fresh plan title"));
    e.write_plan("plan.html", "<html>v1</html>");
    assert_eq!(
        e.publish_as("sess-pub", "plan.html", "Fresh plan title")
            .code,
        0
    );
    let id = e.ids().remove(0);
    let token = e.meta(&id)["token"].as_str().unwrap().to_string();
    let waiting = sse.wait_for("waiting", 10).expect("no waiting event");
    assert!(waiting.contains("Fresh plan title"), "{waiting}");
    assert!(waiting.contains("sess-pub"), "{waiting}");
    assert!(waiting.contains(&format!("/r/{id}?t={token}")), "{waiting}");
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
fn events_waiting_puts_questions_pages_first_and_plans_newest_first() {
    let e = Env::new();
    let mut sse = Sse::connect(&e.addr);
    sse.initial();
    publish_api(&e, "sess-1", "/work/old-plan.html", "Older plan");
    std::thread::sleep(Duration::from_millis(1200));
    publish_api(&e, "sess-1", "/work/new-plan.html", "Newer plan");
    std::thread::sleep(Duration::from_millis(1200));
    let asked = ask_api(
        &e,
        &json!({"session": "sess-2", "questions": [
            {"question": "Which database", "session": "s-child", "options": ["pg", "sqlite"]},
            {"question": "Ship today", "options": ["yes", "no"]}
        ]}),
    );
    let (qid, qtoken) = (
        asked["review"].as_str().unwrap(),
        asked["token"].as_str().unwrap(),
    );
    let waiting = wait_waiting(&mut sse, |w| w.contains("Which database"));
    assert!(waiting.contains("Which database"), "{waiting}");
    assert!(waiting.contains("Ship today"), "{waiting}");
    assert!(waiting.contains("2 open"), "{waiting}");
    assert!(waiting.contains("sess-2"), "{waiting}");
    assert!(
        waiting.contains(&format!("/r/{qid}?t={qtoken}")),
        "{waiting}"
    );
    assert!(!waiting.contains("sqlite"), "{waiting}");
    assert_eq!(
        waiting.matches(&format!("/r/{qid}?")).count(),
        1,
        "{waiting}"
    );
    let questions = waiting.find("Questions").expect("Questions heading");
    let plans = waiting.find("Plan reviews").expect("Plan reviews heading");
    let q = waiting.find("Which database").unwrap();
    let newer = waiting.find("Newer plan").unwrap();
    let older = waiting.find("Older plan").unwrap();
    assert!(questions < q && q < plans, "{waiting}");
    assert!(plans < newer && newer < older, "{waiting}");
}

#[test]
fn events_waiting_drops_a_questions_page_once_its_questions_are_removed() {
    let e = Env::new();
    let mut sse = Sse::connect(&e.addr);
    sse.initial();
    let asked = ask_api(
        &e,
        &json!({"session": "sess-3", "questions": [{"question": "Rename it", "options": ["yes", "no"]}]}),
    );
    let waiting = wait_waiting(&mut sse, |w| w.contains("Rename it"));
    assert!(waiting.contains("1 open"), "{waiting}");
    ask_api(
        &e,
        &json!({"session": "sess-3", "remove": [asked["ids"][0]]}),
    );
    let waiting = wait_waiting(&mut sse, |w| !w.is_empty() && !w.contains("Rename it"));
    assert!(!waiting.contains("Rename it"), "{waiting}");
    assert!(!waiting.contains("Questions"), "{waiting}");
    assert!(waiting.contains("nothing needs you"), "{waiting}");
    let page = get(&e.addr, "/").body;
    assert!(!page.contains("Rename it"), "{page}");
}

const FEED_OUTPUT_NO_KIND: &str = r#"{"generated_at":1797339217,"usage":null,"sessions":[{"name":"s-nokind","title":null,"status":"busy","running":true,"reports_to":null,"mrs":[{"forge":"github","host":"github.com","project":"o/r","number":3,"ref":"o/r#3","url":"https://github.com/o/r/pull/3","title":"Github change","draft":false,"updated_at":1797339000,"status":{"pipeline":null,"approvals":{"approved":false,"given":0,"left":null},"unresolved_threads":0,"mergeable":null}}]}],"unowned_mrs":[],"review_requests":[],"todos":[],"errors":[]}"#;

const FEED_OUTPUT_NULL_KIND: &str = r#"{"generated_at":1797339217,"usage":null,"sessions":[{"name":"s-nullkind","kind":null,"title":null,"status":"idle","running":false,"reports_to":null,"mrs":[]}],"unowned_mrs":[],"review_requests":[],"todos":[],"errors":[]}"#;

#[test]
fn snapshot_with_explicit_nulls_is_accepted_and_renders() {
    let e = Env::new();
    let mut s = snap();
    s["sessions"][0]["kind"] = Value::Null;
    s["sessions"][0]["mrs"][0]["title"] = Value::Null;
    s["sessions"][0]["mrs"][0]["status"]["pipeline"] = Value::Null;
    s["sessions"][0]["mrs"][0]["status"]["mergeable"] = Value::Null;
    s["sessions"][0]["mrs"][0]["status"]["unresolved_threads"] = Value::Null;
    s["sessions"][0]["mrs"][0]["draft"] = Value::Null;
    s["sessions"][0]["mrs"][1]["status"]["approvals"]["left"] = Value::Null;
    let r = post_snapshot(&e.addr, &s);
    assert_eq!(r.status, 204, "{}", r.body);
    let b = get(&e.addr, "/").body;
    assert!(b.contains("s-1215-104657"), "{b}");
    assert!(b.contains("Approved owned change"), "{b}");
    assert!(b.contains("Please review me"), "{b}");
}

#[test]
fn snapshot_as_the_feed_writes_it_without_kind_is_accepted_and_renders() {
    let e = Env::new();
    let r = request(&e.addr, "POST", "/api/dashboard", &[], FEED_OUTPUT_NO_KIND);
    assert_eq!(r.status, 204, "{}", r.body);
    let b = get(&e.addr, "/").body;
    assert!(b.contains("s-nokind"), "{b}");
    assert!(b.contains("Github change"), "{b}");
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
    assert!(get(&e.addr, "/").body.contains("s-nullkind"));
}

#[test]
fn snapshot_with_every_optional_scalar_null_is_accepted() {
    let e = Env::new();
    let s = json!({
        "generated_at": 1797339217,
        "usage": {"updated_at": null, "five_hour": {"used_pct": null, "resets_at": null},
                  "seven_day": null, "limited": null, "limited_until": null},
        "sessions": [{"name": "s-n", "kind": null, "title": null, "status": null,
                      "running": null, "reports_to": null, "mrs": []}],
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
    assert!(get(&e.addr, "/").body.contains("s-n"));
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
    assert!(!d.contains("73"), "{d}");
    assert!(d.contains("reset"), "{d}");
    assert!(d.contains("37"), "{d}");
}

#[test]
fn usage_window_before_resets_at_keeps_its_percentage() {
    let e = Env::new();
    let future = json!({"updated_at": 1797339217u64,
        "five_hour": {"used_pct": 73, "resets_at": 4102444800u64},
        "seven_day": null, "limited": false, "limited_until": null});
    let d = usage_section(&e, future);
    assert!(d.contains("73"), "{d}");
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
fn lone_carriage_return_in_a_fragment_does_not_forge_an_sse_field() {
    let e = Env::new();
    let mut s = snap();
    s["sessions"][0]["title"] = json!("before\revent: forged\rdata: forged");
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
    let log = e.log("event-pub.log");
    let mut out = vec![];
    let mut kind = String::new();
    for line in log.lines() {
        if let Some(t) = line.strip_prefix("type=") {
            kind = t.to_string();
        } else if let Some(s) = line.strip_prefix("stdin=") {
            out.push((kind.clone(), serde_json::from_str(s).unwrap()));
        }
    }
    out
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
    assert_eq!(e.log("event-pub.log"), "");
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
    assert_eq!(e.log("event-pub.log"), "");
}

#[test]
fn action_without_origin_is_403() {
    let e = Env::new();
    let body = form(&[("kind", "tell"), ("text", "hi")]);
    let r = request(&e.addr, "POST", "/action", &[FORM], &body);
    assert_eq!(r.status, 403, "{}", r.body);
    assert_eq!(e.log("event-pub.log"), "");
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
    assert_eq!(e.log("event-pub.log"), "");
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
    assert_eq!(e.log("event-pub.log"), "");
}

#[test]
fn action_event_pub_failure_is_502_with_error_fragment() {
    let e = Env::new();
    e.set_flag("event-pub.fail", "");
    let r = action(&e, &[("kind", "tell"), ("text", "hi")]);
    assert_eq!(r.status, 502, "{}", r.body);
    assert!(r.header("content-type").unwrap().starts_with("text/html"));
    assert!(r.body.contains("could not send"), "{}", r.body);
    assert!(r.body.contains("event-pub failed"), "{}", r.body);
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
            b.find("<textarea").unwrap() < b.find("sse-swap=\"sessions\"").unwrap(),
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

fn row_pills(m: Value) -> String {
    let e = Env::new();
    let s = base(
        json!([session_with("s-row", "busy", true, vec![m])]),
        json!([]),
    );
    section(&sse_sections(&e, &s), "sessions").to_string()
}

#[test]
fn waiting_has_act_now_blocks_in_order_with_owner_of_failing() {
    let e = Env::new();
    let failing = mr_with(
        "Broken change",
        json!("failed"),
        left(1),
        0,
        json!(false),
        false,
    );
    let ready = mr_with(
        "Shippable change",
        json!("success"),
        approved(),
        0,
        json!(true),
        false,
    );
    let mut s = base(
        json!([session_with("s-owner", "busy", true, vec![failing, ready])]),
        json!([mr_with(
            "Unowned broken",
            json!("failed"),
            left(1),
            0,
            json!(false),
            false
        )]),
    );
    s["review_requests"] = json!([{"forge": "gitlab", "host": "gitlab.example.com", "project": "grp/other",
        "number": 4, "ref": "grp/other!4", "url": "https://gitlab.example.com/grp/other/-/merge_requests/4",
        "title": "Please review me", "author": "alice", "draft": false}]);
    let ev = sse_sections(&e, &s);
    let w = section(&ev, "waiting");
    let pos = |n: &str| w.find(n).unwrap_or_else(|| panic!("no {n:?} in {w}"));
    assert!(w.contains("Act now"), "{w}");
    assert!(
        !w.contains("Questions") && !w.contains("Plan reviews"),
        "{w}"
    );
    assert!(!w.contains("nothing needs you"), "{w}");
    assert!(pos("Failing") < pos("Broken change"), "{w}");
    assert!(pos("Broken change") < pos("Ready to merge"), "{w}");
    assert!(pos("Unowned broken") < pos("Ready to merge"), "{w}");
    assert!(pos("Ready to merge") < pos("Shippable change"), "{w}");
    assert!(pos("Shippable change") < pos("Review requests"), "{w}");
    assert!(pos("Review requests") < pos("Please review me"), "{w}");
    assert!(w.contains("s-owner"), "{w}");
}

#[test]
fn waiting_with_nothing_to_do_says_nothing_needs_you() {
    let e = Env::new();
    let ev = sse_sections(&e, &base(json!([]), json!([])));
    let w = section(&ev, "waiting");
    assert!(w.contains("nothing needs you"), "{w}");
    for h in [
        "Questions",
        "Plan reviews",
        "Failing",
        "Ready to merge",
        "Review requests",
    ] {
        assert!(!w.contains(h), "{h}: {w}");
    }
}

#[test]
fn ready_to_merge_excludes_mrs_that_are_not_fully_ready() {
    let e = Env::new();
    let unowned = json!([
        mr_with(
            "Is draft",
            json!("success"),
            approved(),
            0,
            json!(true),
            true
        ),
        mr_with(
            "Has threads",
            json!("success"),
            approved(),
            2,
            json!(true),
            false
        ),
        mr_with(
            "Not mergeable",
            json!("success"),
            approved(),
            0,
            json!(false),
            false
        ),
        mr_with(
            "Pending pipeline",
            json!("pending"),
            approved(),
            0,
            json!(true),
            false
        ),
        mr_with(
            "Needs approval",
            json!("success"),
            left(1),
            0,
            json!(true),
            false
        ),
    ]);
    let ev = sse_sections(&e, &base(json!([]), unowned));
    let w = section(&ev, "waiting");
    assert!(!w.contains("Ready to merge"), "{w}");
    assert!(w.contains("nothing needs you"), "{w}");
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
    assert!(!d.contains("pipeline"), "{d}");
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
        assert!(!d.contains("pipeline"), "{pipeline}: {d}");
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
fn ready_to_merge_lists_the_mrs_whose_row_is_ready() {
    let e = Env::new();
    let unowned = json!([
        mr_with(
            "Ready none",
            json!("none"),
            approved(),
            0,
            Value::Null,
            false
        ),
        mr_with(
            "Ready success",
            json!("success"),
            approved(),
            0,
            json!(true),
            false
        ),
    ]);
    let ev = sse_sections(&e, &base(json!([]), unowned));
    let w = section(&ev, "waiting");
    assert!(w.contains("Ready to merge"), "{w}");
    assert!(
        w.contains("Ready none") && w.contains("Ready success"),
        "{w}"
    );
}

#[test]
fn unowned_mrs_sort_failed_then_problems_then_ready() {
    let e = Env::new();
    let unowned = json!([
        mr_with(
            "mr-ready",
            json!("success"),
            approved(),
            0,
            json!(true),
            false
        ),
        mr_with(
            "mr-problem",
            json!("pending"),
            approved(),
            0,
            json!(true),
            false
        ),
        mr_with(
            "mr-failed",
            json!("failed"),
            approved(),
            0,
            json!(true),
            false
        ),
    ]);
    let ev = sse_sections(&e, &base(json!([]), unowned));
    let d = section(&ev, "others");
    let pos = |n: &str| d.find(n).unwrap_or_else(|| panic!("no {n:?} in {d}"));
    assert!(pos("mr-failed") < pos("mr-problem"), "{d}");
    assert!(pos("mr-problem") < pos("mr-ready"), "{d}");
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
fn waiting_failing_excludes_stacked_archived_and_draft() {
    let e = Env::new();
    let mut draft = failed_mr("Failing draft");
    draft["draft"] = json!(true);
    let unowned = json!([
        stacked(failed_mr("Failing stacked")),
        archived(failed_mr("Failing archived")),
        draft,
        failed_mr("Failing plain"),
    ]);
    let ev = sse_sections(&e, &base(json!([]), unowned));
    let w = section(&ev, "waiting");
    assert!(w.contains("Failing plain"), "{w}");
    for t in ["Failing stacked", "Failing archived", "Failing draft"] {
        assert!(!w.contains(t), "{t}: {w}");
    }
    let sessions = section(&ev, "others");
    for t in ["Failing stacked", "Failing archived", "Failing draft"] {
        assert!(sessions.contains(t), "{t}: {sessions}");
    }
    assert!(sessions.contains(NEUTRAL_STACKED), "{sessions}");
    assert!(sessions.contains(NEUTRAL_ARCHIVED), "{sessions}");
}

#[test]
fn waiting_with_only_stacked_or_archived_failing_says_nothing_needs_you() {
    let e = Env::new();
    let unowned = json!([
        stacked(failed_mr("Failing stacked")),
        archived(failed_mr("Failing archived")),
        stacked(ready_mr("Ready stacked")),
        archived(ready_mr("Ready archived")),
    ]);
    let ev = sse_sections(&e, &base(json!([]), unowned));
    let w = section(&ev, "waiting");
    assert!(w.contains("nothing needs you"), "{w}");
    assert!(
        !w.contains("Failing") && !w.contains("Ready to merge"),
        "{w}"
    );
}

#[test]
fn waiting_ready_to_merge_excludes_stacked_and_archived() {
    let e = Env::new();
    let unowned = json!([
        stacked(ready_mr("Ready stacked")),
        archived(ready_mr("Ready archived")),
        ready_mr("Ready plain"),
    ]);
    let ev = sse_sections(&e, &base(json!([]), unowned));
    let w = section(&ev, "waiting");
    assert!(
        w.contains("Ready to merge") && w.contains("Ready plain"),
        "{w}"
    );
    assert!(!w.contains("Ready stacked"), "{w}");
    assert!(!w.contains("Ready archived"), "{w}");
}

#[test]
fn stacked_and_archived_session_mrs_stay_in_the_session_with_pills() {
    let e = Env::new();
    let s = base(
        json!([session_with(
            "s-own",
            "busy",
            true,
            vec![
                stacked(failed_mr("Own stacked")),
                archived(ready_mr("Own archived"))
            ]
        )]),
        json!([]),
    );
    let ev = sse_sections(&e, &s);
    let sessions = section(&ev, "sessions");
    assert!(sessions.contains("Own stacked") && sessions.contains("Own archived"));
    assert!(sessions.contains(NEUTRAL_STACKED), "{sessions}");
    assert!(sessions.contains(NEUTRAL_ARCHIVED), "{sessions}");
    let w = section(&ev, "waiting");
    assert!(
        !w.contains("Own stacked") && !w.contains("Own archived"),
        "{w}"
    );
}

fn review_request(title: &str, number: u64, draft: bool) -> Value {
    json!({"forge": "gitlab", "host": "gitlab.example.com", "project": "grp/other",
           "number": number, "ref": format!("grp/other!{number}"),
           "url": format!("https://gitlab.example.com/grp/other/-/merge_requests/{number}"),
           "title": title, "author": "alice", "draft": draft})
}

fn review_request_with_session(title: &str, number: u64, draft: bool, session: Value) -> Value {
    let mut r = review_request(title, number, draft);
    r["session"] = session;
    r
}

fn request_waiting(r: Value) -> String {
    let e = Env::new();
    let mut s = base(json!([]), json!([]));
    s["review_requests"] = json!([r]);
    let ev = sse_sections(&e, &s);
    section(&ev, "waiting").to_string()
}

fn pill(class: &str, text: &str) -> String {
    format!("<span class=\"pill {class}\">{text}</span>")
}

#[test]
fn review_request_session_pill_follows_status_and_running() {
    let cases = [
        (
            json!({"name": "s-rev", "status": "done", "running": false}),
            "ok",
            "drafts ready",
        ),
        (
            json!({"name": "s-rev", "status": "done", "running": true}),
            "ok",
            "drafts ready",
        ),
        (
            json!({"name": "s-rev", "status": "died", "running": false}),
            "bad",
            "died",
        ),
        (
            json!({"name": "s-rev", "status": "idle", "running": false}),
            "neutral",
            "not running",
        ),
        (
            json!({"name": "s-rev", "status": "busy", "running": false}),
            "neutral",
            "not running",
        ),
        (
            json!({"name": "s-rev", "running": false}),
            "neutral",
            "not running",
        ),
        (
            json!({"name": "s-rev", "status": "busy", "running": true}),
            "info",
            "busy",
        ),
        (
            json!({"name": "s-rev", "status": "idle", "running": true}),
            "ok",
            "idle",
        ),
        (
            json!({"name": "s-rev", "status": "waiting", "running": true}),
            "warn",
            "waiting",
        ),
        (
            json!({"name": "s-rev", "running": true}),
            "neutral",
            "no status",
        ),
    ];
    for (session, class, text) in cases {
        let w = request_waiting(review_request_with_session(
            "Open request",
            4,
            false,
            session.clone(),
        ));
        assert!(
            w.contains("<span class=\"meta nowrap\">s-rev</span>"),
            "{session}: {w}"
        );
        assert!(w.contains(&pill(class, text)), "{session}: {w}");
        assert_eq!(
            w.matches("<span class=\"pill ").count(),
            1,
            "{session}: {w}"
        );
    }
}

#[test]
fn review_request_session_follows_the_author() {
    let w = request_waiting(review_request_with_session(
        "Open request",
        4,
        false,
        json!({"name": "s-rev", "status": "idle", "running": true}),
    ));
    let author = w.find("by alice").unwrap();
    assert!(author < w.find("s-rev").unwrap(), "{w}");
    assert!(
        w.find("s-rev").unwrap() < w.find(&pill("ok", "idle")).unwrap(),
        "{w}"
    );
}

#[test]
fn review_request_without_a_usable_session_has_no_name_or_pill() {
    let sessions = [
        None,
        Some(Value::Null),
        Some(json!({"name": "", "status": "idle", "running": true})),
    ];
    for session in sessions {
        let r = match &session {
            Some(s) => review_request_with_session("Open request", 4, false, s.clone()),
            None => review_request("Open request", 4, false),
        };
        let w = request_waiting(r);
        assert!(w.contains("Open request"), "{session:?}: {w}");
        assert!(!w.contains("<span class=\"pill "), "{session:?}: {w}");
        assert_eq!(
            w.matches("<span class=\"meta nowrap\">").count(),
            1,
            "{session:?}: {w}"
        );
    }
}

#[test]
fn review_request_session_name_is_escaped() {
    let w = request_waiting(review_request_with_session(
        "Open request",
        4,
        false,
        json!({"name": "<script>alert(1)</script>", "status": "idle", "running": true}),
    ));
    assert!(!w.contains("<script>alert(1)"), "{w}");
    assert!(w.contains(XSS_ESCAPED), "{w}");
}

#[test]
fn draft_review_request_shows_its_session_pill_inside_the_draft_details() {
    let w = request_waiting(review_request_with_session(
        "Draft request",
        5,
        true,
        json!({"name": "s-rev", "status": "done", "running": false}),
    ));
    let details = w.find("<details id=\"requests-draft\"").unwrap();
    assert!(w.find("s-rev").unwrap() > details, "{w}");
    assert!(
        w.find(&pill("ok", "drafts ready")).unwrap() > details,
        "{w}"
    );
}

#[test]
fn review_requests_list_only_non_draft_and_fold_drafts() {
    let e = Env::new();
    let mut s = base(json!([]), json!([]));
    s["review_requests"] = json!([
        review_request("Open request", 4, false),
        review_request("Draft request", 5, true),
    ]);
    let ev = sse_sections(&e, &s);
    let w = section(&ev, "waiting");
    let details = w
        .find("<details id=\"requests-draft\"")
        .unwrap_or_else(|| panic!("no draft details in {w}"));
    assert!(w.contains("1 draft review request"), "{w}");
    assert!(!w.contains("1 draft review requests"), "{w}");
    assert!(
        w.find("Review requests").unwrap() < w.find("Open request").unwrap(),
        "{w}"
    );
    assert!(w.find("Open request").unwrap() < details, "{w}");
    assert!(w.find("Draft request").unwrap() > details, "{w}");
    assert!(!w.contains("nothing needs you"), "{w}");
}

#[test]
fn review_requests_draft_summary_is_plural_for_several() {
    let e = Env::new();
    let mut s = base(json!([]), json!([]));
    s["review_requests"] = json!([
        review_request("Draft one", 5, true),
        review_request("Draft two", 6, true),
    ]);
    let ev = sse_sections(&e, &s);
    let w = section(&ev, "waiting");
    assert!(w.contains("<details id=\"requests-draft\""), "{w}");
    assert!(w.contains("2 draft review requests"), "{w}");
}

#[test]
fn only_draft_requests_say_nothing_needs_you() {
    let e = Env::new();
    let mut s = base(json!([]), json!([]));
    s["review_requests"] = json!([review_request("Draft one", 5, true)]);
    let ev = sse_sections(&e, &s);
    let w = section(&ev, "waiting");
    assert!(w.contains("nothing needs you"), "{w}");
    assert!(w.contains("1 draft review request"), "{w}");
}

#[test]
fn no_draft_requests_has_no_draft_details() {
    let e = Env::new();
    let mut s = base(json!([]), json!([]));
    s["review_requests"] = json!([review_request("Open request", 4, false)]);
    let ev = sse_sections(&e, &s);
    let w = section(&ev, "waiting");
    assert!(!w.contains("requests-draft"), "{w}");
    assert!(!w.contains("draft review request"), "{w}");
}

#[test]
fn mr_row_with_no_problem_shows_a_single_ready_pill() {
    let d = row_pills(mr_with(
        "T",
        json!("success"),
        approved(),
        0,
        json!(true),
        false,
    ));
    assert_eq!(d.matches(">ready<").count(), 1, "{d}");
    for p in ["pipeline", "left", "thread", "draft", "not "] {
        assert!(!d.contains(p), "{p}: {d}");
    }
}

#[test]
fn mr_row_has_the_full_title_in_a_title_attribute() {
    let t = "A very long merge request title that should be fully available on hover";
    let d = row_pills(mr_with(t, json!("failed"), left(1), 0, json!(false), false));
    assert!(d.contains(&format!("title=\"{t}\"")), "{d}");
}

#[test]
fn sessions_active_first_by_urgency_and_idle_in_details() {
    let e = Env::new();
    let sessions = json!([
        session_with("s-idle-1", "idle", false, vec![]),
        session_with("s-busy", "busy", true, vec![]),
        session_with("s-idle-2", "idle", false, vec![]),
        session_with("s-running", "idle", true, vec![]),
        session_with("s-waiting", "waiting", true, vec![]),
        session_with("s-died", "died", false, vec![]),
    ]);
    let ev = sse_sections(&e, &base(sessions, json!([])));
    let d = section(&ev, "sessions");
    let pos = |n: &str| d.find(n).unwrap_or_else(|| panic!("no {n:?} in {d}"));
    let idle = pos("<details id=\"sessions-idle\"");
    assert!(pos("s-died") < pos("s-waiting"), "{d}");
    assert!(pos("s-waiting") < pos("s-busy"), "{d}");
    assert!(pos("s-busy") < pos("s-running"), "{d}");
    assert!(pos("s-running") < idle, "{d}");
    assert!(idle < pos("s-idle-1") && idle < pos("s-idle-2"), "{d}");
    assert!(d.contains("2 idle sessions"), "{d}");
}

#[test]
fn sessions_with_mrs_are_active_and_one_idle_is_singular() {
    let e = Env::new();
    let m = mr_with(
        "Held MR",
        json!("success"),
        approved(),
        0,
        json!(true),
        false,
    );
    let sessions = json!([
        session_with("s-idle", "idle", false, vec![]),
        session_with("s-has-mr", "idle", false, vec![m]),
    ]);
    let ev = sse_sections(&e, &base(sessions, json!([])));
    let d = section(&ev, "sessions");
    let idle = d
        .find("<details id=\"sessions-idle\"")
        .expect("idle details");
    assert!(d.find("s-has-mr").unwrap() < idle, "{d}");
    assert!(d.find("s-idle").unwrap() > idle, "{d}");
    assert!(
        d.contains("1 idle session") && !d.contains("1 idle sessions"),
        "{d}"
    );
}

#[test]
fn others_shows_six_mrs_and_folds_the_rest() {
    let e = Env::new();
    let unowned: Vec<Value> = (1..=8)
        .map(|i| {
            mr_with(
                &format!("orphan-mr-{i}"),
                json!("success"),
                approved(),
                0,
                json!(true),
                false,
            )
        })
        .collect();
    let ev = sse_sections(&e, &base(json!([]), json!(unowned)));
    let d = section(&ev, "others");
    assert!(d.contains("My MRs without a session"), "{d}");
    assert!(d.contains('8'), "{d}");
    let more = d.find("<details id=\"mrs-more\"").expect("mrs-more");
    for i in 1..=6 {
        assert!(
            d.find(&format!("orphan-mr-{i}")).unwrap() < more,
            "{i}: {d}"
        );
    }
    for i in 7..=8 {
        assert!(
            d.find(&format!("orphan-mr-{i}")).unwrap() > more,
            "{i}: {d}"
        );
    }
}

#[test]
fn others_with_few_mrs_has_no_fold() {
    let e = Env::new();
    let one = vec![mr_with(
        "orphan-only",
        json!("success"),
        approved(),
        0,
        json!(true),
        false,
    )];
    let ev = sse_sections(&e, &base(json!([]), json!(one)));
    assert!(!section(&ev, "others").contains("mrs-more"));
}

#[test]
fn todos_show_count_doing_first_and_fold_after_ten() {
    let e = Env::new();
    let mut todos: Vec<Value> = (1..=11)
        .map(|i| json!({"line": i, "status": "todo", "text": format!("todo-item-{i:02}"), "due": null}))
        .collect();
    todos.push(json!({"line": 20, "status": "doing", "text": "doing-item", "due": null}));
    let mut s = base(json!([]), json!([]));
    s["todos"] = json!(todos);
    let ev = sse_sections(&e, &s);
    let d = section(&ev, "todos");
    assert!(d.contains("12"), "{d}");
    assert!(d.contains("1 doing"), "{d}");
    let more = d.find("<details id=\"todos-more\"").expect("todos-more");
    assert!(
        d.find("doing-item").unwrap() < d.find("todo-item-01").unwrap(),
        "{d}"
    );
    assert!(d.find("doing-item").unwrap() < more, "{d}");
    assert!(d.find("todo-item-09").unwrap() < more, "{d}");
    assert!(d.find("todo-item-10").unwrap() > more, "{d}");
    assert!(d.find("todo-item-11").unwrap() > more, "{d}");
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
