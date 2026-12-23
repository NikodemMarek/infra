mod common;

use std::fs;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};

use common::{now, Env};
use serde_json::{json, Value};

const MAX: usize = 2_097_152;
const SESSION_ERR: &str = "plan-review: $AGENT_SESSION is unset or not a valid session name\n";

fn is_hex(s: &str, n: usize) -> bool {
    s.len() == n && s.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

fn mode(p: &std::path::Path) -> u32 {
    fs::metadata(p).unwrap().permissions().mode() & 0o777
}

const IID: &str = "0123456789abcdef";
const ITOKEN: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90";
const IURL: &str = "https://plan.example.com/r/0123456789abcdef?t=a1b2c3d4e5f60718293a4b5c6d7e8f90";

fn event(id: &str, revision: Value) -> String {
    event_with(json!({"review": id, "revision": revision}))
}

fn event_with(fields: Value) -> String {
    let mut v = json!({"type": "review.requested", "review": IID, "revision": 1,
                       "session": "sess-1", "title": "My plan", "token": ITOKEN,
                       "url": IURL});
    for (k, x) in fields.as_object().unwrap() {
        if x.is_null() {
            v.as_object_mut().unwrap().remove(k);
        } else {
            v[k] = x.clone();
        }
    }
    v.to_string()
}

fn dead_addr() -> String {
    "127.0.0.1:1".to_string()
}

fn publish_one(e: &Env) -> String {
    e.write_plan("plan.html", "<html>v1</html>");
    let o = e.publish("plan.html", "My plan");
    assert_eq!(o.code, 0, "{}", o.stderr);
    let ids = e.ids();
    assert_eq!(ids.len(), 1);
    ids[0].clone()
}

fn assert_no_side_effects(e: &Env) {
    assert!(e.ids().is_empty(), "no review dir expected: {:?}", e.ids());
    assert!(outbox(e).is_empty());
}

#[test]
fn publish_creates_review_revision_1() {
    let e = Env::new();
    e.write_plan("plan.html", "<html>v1</html>");
    let o = e.publish("plan.html", "My plan");
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(o.stdout, "");
    let ids = e.ids();
    assert_eq!(ids.len(), 1);
    let id = &ids[0];
    assert!(is_hex(id, 16), "id {id}");
    let m = e.meta(id);
    assert!(is_hex(m["token"].as_str().unwrap(), 32));
    assert_eq!(m["session"], "sess-1");
    assert_eq!(m["title"], "My plan");
    assert_eq!(m["revision"], 1);
    assert_eq!(
        m["path"].as_str().unwrap(),
        e.work.join("plan.html").to_str().unwrap()
    );
    let updated = m["updated"].as_u64().unwrap();
    assert!(updated + 60 >= now() && updated <= now() + 60);
    assert_eq!(
        fs::read_to_string(e.root().join(id).join("r1.html")).unwrap(),
        "<html>v1</html>"
    );
}

#[test]
fn publish_absolute_path_is_stored_as_given() {
    let e = Env::new();
    e.write_plan("plan.html", "x");
    let abs = e.work.join("plan.html");
    let o = e.publish(abs.to_str().unwrap(), "t");
    assert_eq!(o.code, 0, "{}", o.stderr);
    let id = &e.ids()[0];
    assert_eq!(e.meta(id)["path"].as_str().unwrap(), abs.to_str().unwrap());
}

#[test]
fn publish_snapshots_exact_utf8_text() {
    let e = Env::new();
    let text = "<p>é\0\r\n\"q\" \\ \u{1F600} \u{2028}</p>\n\n";
    fs::write(e.work.join("plan.html"), text).unwrap();
    let o = e.publish("plan.html", "t");
    assert_eq!(o.code, 0, "{}", o.stderr);
    let id = &e.ids()[0];
    assert_eq!(
        fs::read(e.root().join(id).join("r1.html")).unwrap(),
        text.as_bytes()
    );
}

#[test]
fn publish_rejects_file_that_is_not_utf8() {
    let e = Env::new();
    let path = e.work.join("plan.html");
    fs::write(&path, [b'<', 0xff, 0xfe, b'>']).unwrap();
    let o = e.publish(path.to_str().unwrap(), "t");
    assert_eq!(o.code, 1);
    assert_eq!(o.stdout, "");
    assert_eq!(
        o.stderr,
        format!("plan-review: {} is not valid UTF-8\n", path.display())
    );
    assert_no_side_effects(&e);
}

#[test]
fn publish_server_down_exits_1_naming_the_address() {
    let e = Env::new();
    e.write_plan("plan.html", "x");
    let dead = dead_addr();
    let o = e.run(
        &e.work,
        &[("AGENT_SESSION", "sess-1"), ("PLAN_REVIEW_ADDR", &dead)],
        "",
        &["publish", "plan.html", "t"],
    );
    assert_eq!(o.code, 1);
    assert_eq!(o.stdout, "");
    assert!(
        o.stderr.starts_with(&format!(
            "plan-review: cannot reach the plan-review server at {dead}: "
        )),
        "{}",
        o.stderr
    );
    assert_no_side_effects(&e);
}

#[test]
fn publish_again_makes_revision_2_with_same_id_and_token() {
    let e = Env::new();
    let id = publish_one(&e);
    let m1 = e.meta(&id);
    e.write_plan("plan.html", "<html>v2</html>");
    let o = e.publish("plan.html", "My plan 2");
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(e.ids(), vec![id.clone()]);
    let m2 = e.meta(&id);
    assert_eq!(m2["revision"], 2);
    assert_eq!(m2["token"], m1["token"]);
    assert_eq!(m2["title"], "My plan 2");
    let dir = e.root().join(&id);
    assert_eq!(
        fs::read_to_string(dir.join("r1.html")).unwrap(),
        "<html>v1</html>"
    );
    assert_eq!(
        fs::read_to_string(dir.join("r2.html")).unwrap(),
        "<html>v2</html>"
    );
}

#[test]
fn publish_other_path_makes_a_new_review() {
    let e = Env::new();
    let id1 = publish_one(&e);
    e.write_plan("other.html", "<html>o</html>");
    assert_eq!(e.publish("other.html", "Other").code, 0);
    let ids = e.ids();
    assert_eq!(ids.len(), 2);
    let id2 = ids.iter().find(|i| **i != id1).unwrap();
    assert_eq!(e.meta(id2)["revision"], 1);
    assert_ne!(e.meta(id2)["token"], e.meta(&id1)["token"]);
    assert_eq!(e.meta(&id1)["revision"], 1);
}

#[test]
fn publish_other_session_same_path_makes_a_new_review() {
    let e = Env::new();
    let id1 = publish_one(&e);
    assert_eq!(e.publish_as("sess-2", "plan.html", "t").code, 0);
    let ids = e.ids();
    assert_eq!(ids.len(), 2);
    let id2 = ids.iter().find(|i| **i != id1).unwrap();
    assert_eq!(e.meta(id2)["session"], "sess-2");
    assert_eq!(e.meta(id2)["revision"], 1);
}

#[test]
fn publish_prunes_reviews_older_than_7_days() {
    let e = Env::new();
    let old = publish_one(&e);
    e.write_plan("fresh.html", "f");
    assert_eq!(e.publish("fresh.html", "Fresh").code, 0);
    let fresh = e.ids().into_iter().find(|i| *i != old).unwrap();
    e.write_plan("third.html", "t");
    assert_eq!(e.publish("third.html", "Third").code, 0);
    assert_eq!(e.ids().len(), 3);

    e.set_meta(&old, "updated", json!(now() - 8 * 86400));
    e.set_meta(&fresh, "updated", json!(now() - 6 * 86400));
    e.write_plan("fourth.html", "4");
    assert_eq!(e.publish("fourth.html", "Fourth").code, 0);

    let ids = e.ids();
    assert!(!ids.contains(&old), "old review kept");
    assert!(ids.contains(&fresh), "6 day old review pruned");
    assert_eq!(ids.len(), 3);
}

#[test]
fn publish_prunes_old_review_dir_entirely() {
    let e = Env::new();
    let old = publish_one(&e);
    e.set_meta(&old, "updated", json!(now() - 8 * 86400));
    e.write_plan("b.html", "b");
    assert_eq!(e.publish("b.html", "B").code, 0);
    assert!(!e.root().join(&old).exists());
}

#[test]
fn publish_of_an_old_review_itself_makes_next_revision() {
    let e = Env::new();
    let id = publish_one(&e);
    e.set_meta(&id, "updated", json!(now() - 8 * 86400));
    e.write_plan("plan.html", "v2");
    assert_eq!(e.publish("plan.html", "t").code, 0);
    assert_eq!(e.ids(), vec![id.clone()]);
    assert_eq!(e.meta(&id)["revision"], 2);
}

#[test]
fn publish_sends_review_requested_event() {
    let e = Env::new();
    let id = publish_one(&e);
    let token = e.meta(&id)["token"].clone();
    let url = format!("{}/r/{id}?t={}", e.origin(), token.as_str().unwrap());
    assert_eq!(
        outbox(&e),
        vec![
            json!({"seq": 1, "type": "review.requested", "payload": {"review": id, "revision": 1, "session": "sess-1", "title": "My plan", "token": token, "url": url}})
        ]
    );

    e.write_plan("plan.html", "v2");
    assert_eq!(e.publish("plan.html", "Second").code, 0);
    assert_eq!(
        outbox(&e).last().unwrap(),
        &json!({"seq": 2, "type": "review.requested", "payload": {"review": id, "revision": 2, "session": "sess-1", "title": "Second", "token": token, "url": url}})
    );
}

#[test]
fn publish_outbox_failure_exits_1_and_keeps_snapshot() {
    let e = Env::new();
    fs::create_dir_all(e.root().join("outbox.jsonl")).unwrap();
    e.write_plan("plan.html", "v1");
    let o = e.publish("plan.html", "t");
    assert_eq!(o.code, 1);
    assert!(
        o.stderr
            .starts_with("plan-review: cannot write the outbox: "),
        "{}",
        o.stderr
    );
    assert!(
        o.stderr
            .contains("(the snapshot r1 is kept, publish again for the next revision)"),
        "{}",
        o.stderr
    );
    assert_eq!(o.stdout, "");
    let ids: Vec<String> = e
        .ids()
        .into_iter()
        .filter(|id| id != "outbox.jsonl")
        .collect();
    assert_eq!(ids.len(), 1);
    let id = &ids[0];
    assert_eq!(e.meta(id)["revision"], 1);
    assert_eq!(
        fs::read_to_string(e.root().join(id).join("r1.html")).unwrap(),
        "v1"
    );

    fs::remove_dir(e.root().join("outbox.jsonl")).unwrap();
    e.write_plan("plan.html", "v2");
    assert_eq!(e.publish("plan.html", "t").code, 0);
    assert_eq!(e.ids(), vec![id.clone()]);
    assert_eq!(e.meta(id)["revision"], 2);
}

#[test]
fn publish_modes_are_0700_dirs_and_0600_files() {
    let e = Env::new();
    let id = publish_one(&e);
    let root = e.root();
    let dir = root.join(&id);
    assert_eq!(mode(&root), 0o700);
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join("meta.json")), 0o600);
    assert_eq!(mode(&dir.join("r1.html")), 0o600);
    assert_eq!(mode(&root.join(".lock")), 0o600);
}

#[test]
fn publish_title_is_flattened_to_one_line() {
    let e = Env::new();
    e.write_plan("plan.html", "x");
    let o = e.publish("plan.html", "  a\n\tb \u{2028} c\u{1}d\u{85}e  ");
    assert_eq!(o.code, 0, "{}", o.stderr);
    let id = &e.ids()[0];
    assert_eq!(e.meta(id)["title"], "a b cd e");
}

#[test]
fn publish_title_is_cut_to_200_chars() {
    let e = Env::new();
    e.write_plan("plan.html", "x");
    let long: String = "é".repeat(300);
    assert_eq!(e.publish("plan.html", &long).code, 0);
    let id = &e.ids()[0];
    let t = e.meta(id)["title"].as_str().unwrap().to_string();
    assert_eq!(t.chars().count(), 200);
    assert_eq!(t, "é".repeat(200));
}

#[test]
fn publish_rejects_empty_title_after_oneline() {
    for title in ["", "   ", "\n\t", "\u{1}\u{2028}", "\u{7}"] {
        let e = Env::new();
        e.write_plan("plan.html", "x");
        let o = e.publish("plan.html", title);
        assert_eq!(o.code, 1, "title {title:?}");
        assert_eq!(o.stderr, "plan-review: the title is empty\n");
        assert_eq!(o.stdout, "");
        assert_no_side_effects(&e);
    }
}

#[test]
fn publish_rejects_unset_session() {
    let e = Env::new();
    e.write_plan("plan.html", "x");
    let o = e.run(&e.work, &[], "", &["publish", "plan.html", "t"]);
    assert_eq!(o.code, 1);
    assert_eq!(o.stderr, SESSION_ERR);
    assert_no_side_effects(&e);
}

#[test]
fn publish_rejects_empty_and_invalid_session() {
    for s in ["", "-x", ".x", "a b", "a/b", "../x", "a\nb", "é", "a:b"] {
        let e = Env::new();
        e.write_plan("plan.html", "x");
        let o = e.publish_as(s, "plan.html", "t");
        assert_eq!(o.code, 1, "session {s:?}");
        assert_eq!(o.stderr, SESSION_ERR, "session {s:?}");
        assert_no_side_effects(&e);
    }
}

#[test]
fn publish_accepts_valid_session_names() {
    for s in ["a", "0", "s-1126-155455", "a.b_c-d", "A1"] {
        let e = Env::new();
        e.write_plan("plan.html", "x");
        let o = e.publish_as(s, "plan.html", "t");
        assert_eq!(o.code, 0, "session {s:?}: {}", o.stderr);
        assert_eq!(e.meta(&e.ids()[0])["session"], s);
    }
}

#[test]
fn publish_rejects_symlink() {
    let e = Env::new();
    e.write_plan("real.html", "x");
    symlink(e.work.join("real.html"), e.work.join("link.html")).unwrap();
    let o = e.publish("link.html", "t");
    assert_eq!(o.code, 1);
    assert!(o.stderr.contains("plan-review:"), "{}", o.stderr);
    assert_no_side_effects(&e);
}

#[test]
fn publish_rejects_fifo_without_blocking() {
    let e = Env::new();
    let p = std::ffi::CString::new(e.work.join("pipe.html").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(p.as_ptr(), 0o600) }, 0);
    let o = e.publish("pipe.html", "t");
    assert_eq!(o.code, 1);
    assert_no_side_effects(&e);
}

#[test]
fn publish_rejects_directory_and_missing_file() {
    let e = Env::new();
    fs::create_dir(e.work.join("dir.html")).unwrap();
    assert_eq!(e.publish("dir.html", "t").code, 1);
    assert_eq!(e.publish("missing.html", "t").code, 1);
    assert_no_side_effects(&e);
}

#[test]
fn publish_rejects_file_over_2_mib() {
    let e = Env::new();
    fs::write(e.work.join("big.html"), vec![b'a'; MAX + 1]).unwrap();
    let o = e.publish("big.html", "t");
    assert_eq!(o.code, 1);
    assert!(o.stderr.contains("plan-review:"), "{}", o.stderr);
    assert_no_side_effects(&e);
}

#[test]
fn publish_accepts_file_of_exactly_2_mib() {
    let e = Env::new();
    fs::write(e.work.join("big.html"), vec![b'a'; MAX]).unwrap();
    let o = e.publish("big.html", "t");
    assert_eq!(o.code, 0, "{}", o.stderr);
    let id = &e.ids()[0];
    assert_eq!(
        fs::metadata(e.root().join(id).join("r1.html"))
            .unwrap()
            .len(),
        MAX as u64
    );
}

#[test]
fn publish_rejects_non_html_extension() {
    for name in ["plan.txt", "plan.html.bak", "plan", "plan.htm"] {
        let e = Env::new();
        e.write_plan(name, "x");
        let o = e.publish(name, "t");
        assert_eq!(o.code, 1, "{name}");
        assert!(o.stderr.contains("plan-review:"), "{}", o.stderr);
        assert_no_side_effects(&e);
    }
}

#[test]
fn publish_rejection_keeps_existing_review_untouched() {
    let e = Env::new();
    let id = publish_one(&e);
    e.write_plan("plan.html", "v2");
    assert_eq!(e.publish("plan.html", "").code, 1);
    assert_eq!(e.meta(&id)["revision"], 1);
    assert!(!e.root().join(&id).join("r2.html").exists());
}

fn url_prefix(e: &Env) -> String {
    format!("{}/r/", e.origin())
}

fn assert_intake_nothing(e: &Env, stdin: &str, what: &str) {
    let o = e.intake(stdin);
    assert_eq!(o.code, 0, "{what}: {}", o.stderr);
    assert_eq!(o.stdout, "", "{what}");
    assert_eq!(e.log("notify-send.log"), "", "{what}");
    assert_eq!(e.log("xdg-open.log"), "", "{what}");
}

#[test]
fn intake_notifies_with_expected_argv() {
    let e = Env::new();
    let o = e.intake(&event(IID, json!(1)));
    assert_eq!(o.code, 0, "{}", o.stderr);
    let calls = e.calls("notify-send.log");
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0],
        vec![
            "-a",
            "plan-review",
            "-A",
            "open=Open",
            "--",
            "Plan review: My plan",
            "sess-1 \u{b7} r1",
        ]
    );
    assert!(e.calls("xdg-open.log").is_empty());
}

#[test]
fn intake_needs_no_store() {
    let e = Env::new();
    assert!(e.ids().is_empty());
    let o = e.intake(&event("fedcba9876543210", json!(7)));
    assert_eq!(o.code, 0, "{}", o.stderr);
    let calls = e.calls("notify-send.log");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0][6], "sess-1 \u{b7} r7");
}

#[test]
fn intake_body_is_markup_escaped() {
    let e = Env::new();
    let o = e.intake(&event_with(json!({"session": "a&b<c>"})));
    assert_eq!(o.code, 0, "{}", o.stderr);
    let calls = e.calls("notify-send.log");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0][6], "a&amp;b&lt;c&gt; \u{b7} r1");
}

#[test]
fn intake_title_and_session_are_flattened_to_one_line() {
    let e = Env::new();
    let o = e.intake(&event_with(
        json!({"title": "  A\n\tB \u{2028} c\u{1}d  ", "session": "x\ny\tz"}),
    ));
    assert_eq!(o.code, 0, "{}", o.stderr);
    let calls = e.calls("notify-send.log");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0][5], "Plan review: A B cd");
    assert_eq!(calls[0][6], "x y z \u{b7} r1");
}

#[test]
fn intake_uses_revision_title_and_session_of_the_event() {
    let e = Env::new();
    let o = e.intake(&event_with(
        json!({"revision": 12, "title": "Second title", "session": "s-2"}),
    ));
    assert_eq!(o.code, 0, "{}", o.stderr);
    let calls = e.calls("notify-send.log");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0][5], "Plan review: Second title");
    assert_eq!(calls[0][6], "s-2 \u{b7} r12");
}

#[test]
fn intake_open_action_runs_xdg_open_with_url() {
    let e = Env::new();
    e.set_flag("notify-send.out", "open\n");
    let o = e.intake(&event(IID, json!(1)));
    assert_eq!(o.code, 0, "{}", o.stderr);
    let calls = e.calls("xdg-open.log");
    assert_eq!(calls, vec![vec![IURL.to_string()]]);
    assert!(!o.stdout.contains(ITOKEN));
    assert!(!o.stderr.contains(ITOKEN));
}

#[test]
fn intake_without_an_http_url_does_nothing() {
    let e = Env::new();
    e.set_flag("notify-send.out", "open\n");
    for url in [
        json!(null),
        json!(""),
        json!("--help"),
        json!("file:///etc/passwd"),
        json!(5),
    ] {
        assert_intake_nothing(
            &e,
            &event_with(json!({ "url": url })),
            &format!("url {url}"),
        );
    }
}

#[test]
fn intake_other_action_output_does_not_open() {
    for out in ["", "close", "opened", "x open"] {
        let e = Env::new();
        e.set_flag("notify-send.out", &format!("{out}\n"));
        let o = e.intake(&event(IID, json!(1)));
        assert_eq!(o.code, 0, "{out:?}: {}", o.stderr);
        assert_eq!(e.calls("notify-send.log").len(), 1);
        assert!(e.calls("xdg-open.log").is_empty(), "{out:?}");
    }
}

#[test]
fn intake_never_prints_the_url() {
    let e = Env::new();
    e.set_flag("notify-send.out", "open\n");
    let o = e.intake(&event(IID, json!(1)));
    assert_eq!(o.stdout, "");
    assert!(!o.stderr.contains(ITOKEN));
    assert!(!o.stderr.contains(IURL));
}

#[test]
fn intake_bad_token_does_nothing() {
    let e = Env::new();
    for token in [
        json!(""),
        json!("A1B2C3D4E5F60718293A4B5C6D7E8F90"),
        json!("a1b2c3d4e5f60718293a4b5c6d7e8f9"),
        json!("a1b2c3d4e5f60718293a4b5c6d7e8f900"),
        json!("g1b2c3d4e5f60718293a4b5c6d7e8f90"),
        json!("a1b2c3d4e5f60718293a4b5c6d7e8f9\n"),
        json!(12345),
        json!(["a1b2c3d4e5f60718293a4b5c6d7e8f90"]),
    ] {
        e.set_flag("notify-send.out", "open\n");
        assert_intake_nothing(
            &e,
            &event_with(json!({ "token": token })),
            &format!("token {token}"),
        );
    }
    assert_intake_nothing(&e, &event_with(json!({"token": null})), "missing token");
}

#[test]
fn intake_title_or_session_not_a_string_does_nothing() {
    let e = Env::new();
    for v in [json!(1), json!(["x"]), json!({"a": 1}), json!(true)] {
        assert_intake_nothing(
            &e,
            &event_with(json!({ "title": v })),
            &format!("title {v}"),
        );
        assert_intake_nothing(
            &e,
            &event_with(json!({ "session": v })),
            &format!("session {v}"),
        );
    }
    assert_intake_nothing(&e, &event_with(json!({"title": null})), "missing title");
    assert_intake_nothing(&e, &event_with(json!({"session": null})), "missing session");
}

#[test]
fn intake_bad_id_does_nothing() {
    for id in [
        "../x",
        "..",
        "0123456789ABCDEF",
        "0123456789abcde",
        "0123456789abcdef0",
        "",
        "0123456789abcdeg",
        "0123456789abcde/",
    ] {
        let e = Env::new();
        e.set_flag("notify-send.out", "open\n");
        assert_intake_nothing(&e, &event(id, json!(1)), &format!("id {id:?}"));
    }
    let e = Env::new();
    assert_intake_nothing(&e, &event_with(json!({"review": 5})), "numeric id");
    assert_intake_nothing(&e, &event_with(json!({"review": null})), "no id");
}

#[test]
fn intake_bad_revision_does_nothing() {
    let e = Env::new();
    for rev in [
        json!(0),
        json!(-1),
        json!("1"),
        json!(1.5),
        json!([1]),
        json!(true),
    ] {
        assert_intake_nothing(&e, &event(IID, rev.clone()), &format!("revision {rev}"));
    }
    assert_intake_nothing(
        &e,
        &event_with(json!({"revision": null})),
        "missing revision",
    );
}

#[test]
fn intake_notify_failure_exits_0_without_opening() {
    let e = Env::new();
    e.set_flag("notify-send.fail", "");
    e.set_flag("notify-send.out", "open\n");
    let o = e.intake(&event(IID, json!(1)));
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(e.calls("notify-send.log").len(), 1);
    assert_eq!(e.log("xdg-open.log"), "");
}

#[test]
fn intake_xdg_open_failure_exits_0() {
    let e = Env::new();
    e.set_flag("xdg-open.fail", "");
    e.set_flag("notify-send.out", "open\n");
    let o = e.intake(&event(IID, json!(1)));
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(e.calls("xdg-open.log").len(), 1);
}

#[test]
fn intake_non_object_exits_1() {
    for input in ["", "nope", "{", "[1]", "\"str\"", "42", "null"] {
        let e = Env::new();
        let o = e.intake(input);
        assert_eq!(o.code, 1, "input {input:?}");
        assert!(o.stderr.contains("plan-review:"), "{}", o.stderr);
        assert_eq!(e.log("notify-send.log"), "");
    }
}

fn list_line(
    e: &Env,
    id: &str,
    token: &str,
    state: &str,
    session: &str,
    rev: u64,
    title: &str,
) -> String {
    format!(
        "{}{id}?t={token}\t{state}\t{session}\tr{rev}\t{title}",
        url_prefix(e)
    )
}

#[test]
fn list_server_down_fails() {
    let e = Env::new();
    let dead = dead_addr();
    let o = e.run(&e.work, &[("PLAN_REVIEW_ADDR", &dead)], "", &["list"]);
    assert_ne!(o.code, 0);
    assert_eq!(o.stdout, "");
    assert!(o.stderr.starts_with("plan-review: "), "{}", o.stderr);
}

#[test]
fn list_empty_store_prints_nothing() {
    let e = Env::new();
    let o = e.list();
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(o.stdout, "");

    fs::create_dir_all(e.root()).unwrap();
    let o = e.list();
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(o.stdout, "");
}

#[test]
fn list_line_format() {
    let e = Env::new();
    let id = publish_one(&e);
    let token = e.meta(&id)["token"].as_str().unwrap().to_string();
    let o = e.list();
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(
        o.stdout,
        format!(
            "{}\n",
            list_line(&e, &id, &token, "open", "sess-1", 1, "My plan")
        )
    );
}

#[test]
fn list_shows_latest_revision() {
    let e = Env::new();
    let id = publish_one(&e);
    let token = e.meta(&id)["token"].as_str().unwrap().to_string();
    e.write_plan("plan.html", "v2");
    assert_eq!(e.publish("plan.html", "Renamed").code, 0);
    assert_eq!(
        e.list().stdout,
        format!(
            "{}\n",
            list_line(&e, &id, &token, "open", "sess-1", 2, "Renamed")
        )
    );
}

#[test]
fn list_is_newest_updated_first() {
    let e = Env::new();
    let mut ids = vec![];
    for (name, title) in [("a.html", "A"), ("b.html", "B"), ("c.html", "C")] {
        e.write_plan(name, "x");
        assert_eq!(e.publish(name, title).code, 0);
        let id = e.ids().into_iter().find(|i| !ids.contains(i)).unwrap();
        ids.push(id);
    }
    let t = now();
    e.set_meta(&ids[0], "updated", json!(t - 100));
    e.set_meta(&ids[1], "updated", json!(t - 300));
    e.set_meta(&ids[2], "updated", json!(t - 200));
    let out = e.list().stdout;
    let titles: Vec<&str> = out
        .lines()
        .map(|l| l.rsplit('\t').next().unwrap())
        .collect();
    assert_eq!(titles, vec!["A", "C", "B"]);
}

#[test]
fn list_sent_iff_feedback_for_latest_revision_exists() {
    let e = Env::new();
    let id = publish_one(&e);
    let dir = e.root().join(&id);
    let state = |e: &Env| e.list().stdout.split('\t').nth(1).unwrap().to_string();
    assert_eq!(state(&e), "open");

    fs::write(dir.join("feedback-r1.json"), "{}").unwrap();
    assert_eq!(state(&e), "sent");

    e.write_plan("plan.html", "v2");
    assert_eq!(e.publish("plan.html", "t").code, 0);
    assert_eq!(state(&e), "open");

    fs::write(dir.join("feedback-r2.json"), "{}").unwrap();
    assert_eq!(state(&e), "sent");
}

#[test]
fn list_mixed_states_and_sessions() {
    let e = Env::new();
    e.write_plan("a.html", "x");
    e.write_plan("b.html", "x");
    assert_eq!(e.publish_as("s-one", "a.html", "First").code, 0);
    let a = e.ids()[0].clone();
    assert_eq!(e.publish_as("s-two", "b.html", "Second").code, 0);
    let b = e.ids().into_iter().find(|i| *i != a).unwrap();
    let t = now();
    e.set_meta(&a, "updated", json!(t - 10));
    e.set_meta(&b, "updated", json!(t - 5));
    fs::write(e.root().join(&a).join("feedback-r1.json"), "{}").unwrap();
    let ta = e.meta(&a)["token"].as_str().unwrap().to_string();
    let tb = e.meta(&b)["token"].as_str().unwrap().to_string();
    assert_eq!(
        e.list().stdout,
        format!(
            "{}\n{}\n",
            list_line(&e, &b, &tb, "open", "s-two", 1, "Second"),
            list_line(&e, &a, &ta, "sent", "s-one", 1, "First")
        )
    );
}

#[test]
fn list_does_not_modify_the_store() {
    let e = Env::new();
    let id = publish_one(&e);
    let before = fs::metadata(e.root().join(&id).join("meta.json"))
        .unwrap()
        .mtime();
    e.list();
    let after = fs::metadata(e.root().join(&id).join("meta.json"))
        .unwrap()
        .mtime();
    assert_eq!(before, after);
    assert_eq!(outbox(&e).len(), 1);
}

#[test]
fn store_falls_back_to_home_local_state_when_xdg_unset_or_relative() {
    let e = Env::new();
    e.write_plan("plan.html", "x");
    let home = e.dir.join("home");
    for xdg in [None, Some("relative/dir")] {
        let unset: &[&str] = if xdg.is_none() {
            &["XDG_STATE_HOME"]
        } else {
            &[]
        };
        let server_envs: Vec<(&str, &str)> =
            xdg.map(|x| ("XDG_STATE_HOME", x)).into_iter().collect();
        let server = e.start_server(unset, &server_envs);
        let o = e.run(
            &e.work,
            &[
                ("AGENT_SESSION", "sess-1"),
                ("PLAN_REVIEW_ADDR", &server.addr),
            ],
            "",
            &["publish", "plan.html", "t"],
        );
        assert_eq!(o.code, 0, "{}", o.stderr);
        let root = home.join(".local/state/plan-review");
        assert!(root.is_dir(), "xdg {xdg:?}");
        assert!(!e.work.join("relative").exists());
        fs::remove_dir_all(&root).unwrap();
    }
}

#[test]
fn concurrent_publishes_are_serialized() {
    let e = Env::new();
    e.write_plan("plan.html", "<html>v</html>");
    std::thread::scope(|s| {
        let hs: Vec<_> = (0..8)
            .map(|_| s.spawn(|| e.publish("plan.html", "t")))
            .collect();
        for h in hs {
            let o = h.join().unwrap();
            assert_eq!(o.code, 0, "{}", o.stderr);
        }
    });
    let ids = e.ids();
    assert_eq!(ids.len(), 1, "{ids:?}");
    assert_eq!(e.meta(&ids[0])["revision"], json!(8));
    for n in 1..=8 {
        let f = e.root().join(&ids[0]).join(format!("r{n}.html"));
        assert!(f.is_file(), "r{n}.html");
    }
}

const NID: &str = "0123456789abcdef";
const TRUNC: &str = "… truncated, read the full feedback";

fn notice_meta(e: &Env, id: &str, session: &str, path: &str, title: &str, revision: u64) {
    let d = e.root().join(id);
    fs::create_dir_all(&d).unwrap();
    fs::write(
        d.join("meta.json"),
        json!({"session": session, "path": path, "title": title, "token": "t".repeat(32),
               "revision": revision, "updated": now()})
        .to_string(),
    )
    .unwrap();
}

fn notice_feedback(e: &Env, id: &str, n: u64, session: &str, path: &str, title: &str, rest: Value) {
    let mut f = json!({"review": id, "revision": n, "session": session, "title": title,
                       "path": path, "submitted": now(),
                       "notes": [], "answers": {}, "message": ""});
    for (k, v) in rest.as_object().unwrap() {
        f[k] = v.clone();
    }
    fs::write(
        e.root().join(id).join(format!("feedback-r{n}.json")),
        f.to_string(),
    )
    .unwrap();
}

fn notice_setup(e: &Env, rest: Value) {
    notice_meta(e, NID, "sess-1", "/w/plan.html", "My plan", 1);
    notice_feedback(e, NID, 1, "sess-1", "/w/plan.html", "My plan", rest);
}

fn submitted(id: &str, revision: Value) -> String {
    json!({"type": "review.submitted", "review": id, "revision": revision}).to_string()
}

fn notice_run(e: &Env, stdin: &str) -> common::Out {
    e.run(&e.work, &[], stdin, &["notice"])
}

fn notice_ok(e: &Env, stdin: &str) -> (String, String) {
    let o = notice_run(e, stdin);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(o.stdout.lines().count(), 1, "{:?}", o.stdout);
    let v: Value = serde_json::from_str(o.stdout.trim_end_matches('\n')).unwrap();
    let obj = v.as_object().unwrap();
    assert_eq!(obj.len(), 2, "{v}");
    (
        obj["to"].as_str().unwrap().to_string(),
        obj["text"].as_str().unwrap().to_string(),
    )
}

fn notice_text(e: &Env, rest: Value) -> String {
    notice_setup(e, rest);
    notice_ok(e, &submitted(NID, json!(1))).1
}

fn assert_nothing(e: &Env, stdin: &str) {
    let o = notice_run(e, stdin);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(o.stdout, "", "stdin {stdin}");
}

fn framed(t: &str) -> usize {
    22 + t.chars().count() + 2 * (t.matches('\n').count() + 1)
}

fn header() -> String {
    format!(
        "Feedback from the user on plan review \"My plan\" (r1 of /w/plan.html), sent from the plan-review page.\n\
         Full feedback: /api/feedback/{NID}/1 (the text field)\n\
         Revise, then edit /w/plan.html and run plan-review publish again for the next revision."
    )
}

#[test]
fn notice_full_text_exact() {
    let e = Env::new();
    let t = notice_text(
        &e,
        json!({
            "notes": [
                {"selector": "#a > p:nth-of-type(2)", "excerpt": "some words", "cell": null, "text": "fix this"},
                {"selector": "td", "excerpt": "ignored", "cell": {"table": "Costs", "row": "Rent", "col": "Q1"}, "text": "wrong number"},
                {"selector": "#b", "excerpt": "", "cell": null, "text": "no excerpt"},
            ],
            "answers": {"zeta": "1", "alpha": "yes", "mid": "x y"},
            "message": "first\n\nthird",
        }),
    );
    let want = format!(
        "{}\nNotes:\n\
         - [#a > p:nth-of-type(2) \"some words\"] fix this\n\
         - [table \"Costs\" row \"Rent\" col \"Q1\"] wrong number\n\
         - [#b] no excerpt\n\
         Page answers (chosen by the user): alpha=yes, mid=x y, zeta=1\n\
         Message typed by the user:\n  > first\n  >\n  > third",
        header()
    );
    assert_eq!(t.trim_end_matches('\n'), want);
}

#[test]
fn notice_to_is_meta_session_not_event() {
    let e = Env::new();
    notice_setup(&e, json!({"message": "hi"}));
    let ev = json!({"type": "review.submitted", "review": NID, "revision": 1,
                    "session": "evil", "to": "evil"})
    .to_string();
    let (to, _) = notice_ok(&e, &ev);
    assert_eq!(to, "sess-1");
}

#[test]
fn notice_to_ignores_feedback_session() {
    let e = Env::new();
    notice_meta(&e, NID, "sess-meta", "/w/plan.html", "My plan", 1);
    notice_feedback(
        &e,
        NID,
        1,
        "sess-other",
        "/w/plan.html",
        "My plan",
        json!({"message": "hi"}),
    );
    let (to, _) = notice_ok(&e, &submitted(NID, json!(1)));
    assert_eq!(to, "sess-meta");
}

#[test]
fn notice_message_only() {
    let e = Env::new();
    let t = notice_text(&e, json!({"message": "hello"}));
    assert_eq!(
        t.trim_end_matches('\n'),
        format!("{}\nMessage typed by the user:\n  > hello", header())
    );
}

#[test]
fn notice_notes_only_omits_answers_and_message() {
    let e = Env::new();
    let t = notice_text(
        &e,
        json!({"notes": [{"selector": "#x", "excerpt": "", "cell": null, "text": "n"}]}),
    );
    assert_eq!(
        t.trim_end_matches('\n'),
        format!("{}\nNotes:\n- [#x] n", header())
    );
    assert!(!t.contains("Page answers"));
    assert!(!t.contains("Message typed"));
}

#[test]
fn notice_answers_only_label_and_sorted() {
    let e = Env::new();
    let t = notice_text(&e, json!({"answers": {"b": "2", "c": "3", "a": "1"}}));
    assert_eq!(
        t.trim_end_matches('\n'),
        format!(
            "{}\nPage answers (chosen by the user): a=1, b=2, c=3",
            header()
        )
    );
    assert!(!t.contains("Notes:"));
}

#[test]
fn notice_blank_message_block_omitted() {
    let e = Env::new();
    let t = notice_text(
        &e,
        json!({"answers": {"a": "1"}, "message": " \n\t\r\n  \n"}),
    );
    assert!(!t.contains("Message typed"), "{t}");
    assert!(!t.contains('>'), "{t}");
}

#[test]
fn notice_message_line_normalization() {
    let e = Env::new();
    let t = notice_text(
        &e,
        json!({"message": "a\r\nb\rc\u{2028}d\u{2029}e\u{85}f\u{1}g\th\n\nz\n\n\n"}),
    );
    let tail =
        "Message typed by the user:\n  > a\n  > b\n  > c\n  > d\n  > e\n  > fg\th\n  >\n  > z";
    assert!(t.trim_end_matches('\n').ends_with(tail), "{t:?}");
}

#[test]
fn notice_oneline_on_title_and_path() {
    let e = Env::new();
    let path = "/w/a\tb\nc\u{2028}d\u{85}e\u{1}f.html";
    let title = "T\nx\ty\u{2028}z\u{85}w\u{7}v  u";
    notice_meta(&e, NID, "sess-1", path, title, 1);
    notice_feedback(&e, NID, 1, "sess-1", path, title, json!({"message": "m"}));
    let (_, t) = notice_ok(&e, &submitted(NID, json!(1)));
    assert_eq!(
        t.lines().next().unwrap(),
        "Feedback from the user on plan review \"T x y z wv u\" (r1 of /w/a b c d ef.html), sent from the plan-review page."
    );
    assert!(
        t.lines()
            .nth(2)
            .unwrap()
            .starts_with("Revise, then edit /w/a b c d ef.html and run"),
        "{t}"
    );
}

#[test]
fn notice_oneline_on_note_fields() {
    let e = Env::new();
    let t = notice_text(
        &e,
        json!({"notes": [
            {"selector": "#a\n> p\u{2028}x\u{85}y\u{1}z", "excerpt": " ex\tc\r\nerpt\u{7} ", "cell": null,
             "text": "line1\nline2\u{2028}l3\u{85}l4\u{1}l5\t l6 "},
            {"selector": "td", "excerpt": "e", "text": "c",
             "cell": {"table": "Ta\nb\u{2028}le\u{1}", "row": "R\to\u{85}w", "col": "C\u{7}o\r\nl"}},
        ]}),
    );
    assert!(
        t.contains("\n- [#a > p x yz \"ex c erpt\"] line1 line2 l3 l4l5 l6\n"),
        "{t:?}"
    );
    assert!(
        t.contains("\n- [table \"Ta b le\" row \"R o w\" col \"Co l\"] c"),
        "{t:?}"
    );
}

#[test]
fn notice_oneline_on_answers() {
    let e = Env::new();
    let t = notice_text(
        &e,
        json!({"answers": {"k\ney\u{2028}x\u{1}": "v\u{85}a\tl\nue\u{7}"}}),
    );
    assert!(
        t.trim_end_matches('\n')
            .ends_with("(chosen by the user): k ey x=v a l ue"),
        "{t:?}"
    );
    assert_eq!(t.lines().count(), 4, "{t:?}");
}

fn assert_cut_fills_budget(t: &str, filler: usize) {
    let body = t.strip_suffix(&format!("\n{TRUNC}")).expect("marker line");
    let last = body.lines().last().unwrap();
    let c = last.chars().last().unwrap();
    let tail = last.chars().rev().take_while(|x| *x == c).count();
    if tail < filler {
        assert_eq!(
            framed(t),
            7900,
            "partial cut must fill the budget: {last:?}"
        );
    }
}

#[test]
fn notice_budget_exactly_at_limit_is_unchanged() {
    let e = Env::new();
    let base = notice_text(&e, json!({"message": "x".repeat(10)}));
    let pad = 7900 - framed(base.trim_end_matches('\n'));
    let msg = "x".repeat(10 + pad);
    let t = notice_text(&e, json!({"message": msg}));
    let t = t.trim_end_matches('\n');
    assert_eq!(framed(t), 7900);
    assert!(!t.contains("truncated"));
    assert!(t.ends_with(&format!("  > {msg}")));
}

#[test]
fn notice_budget_one_over_limit_is_truncated() {
    let e = Env::new();
    let base = notice_text(&e, json!({"message": "x".repeat(10)}));
    let pad = 7900 - framed(base.trim_end_matches('\n')) + 1;
    let t = notice_text(&e, json!({"message": "x".repeat(10 + pad)}));
    assert!(t.ends_with(TRUNC), "{t:?}");
    assert_eq!(framed(&t), 7900, "partial cut must fill the budget exactly");
}

#[test]
fn notice_budget_huge_notes_and_message() {
    let e = Env::new();
    let notes: Vec<Value> = (0..60)
        .map(|i| {
            json!({"selector": format!("#n{i}"), "excerpt": "", "cell": null,
                        "text": format!("note {i} {}", "w".repeat(400))})
        })
        .collect();
    let msg: String = (0..40)
        .map(|i| format!("message line {i} {}", "m".repeat(200)))
        .collect::<Vec<_>>()
        .join("\n");
    let t = notice_text(
        &e,
        json!({"notes": notes, "message": msg, "answers": {"a": "b"}}),
    );
    assert!(t.ends_with(TRUNC), "{t:?}");
    assert!(framed(&t) <= 7900, "framed {}", framed(&t));
    assert!(
        framed(&t) >= 7800,
        "not the longest prefix: framed {}",
        framed(&t)
    );
    assert_cut_fills_budget(&t, 400);
    assert!(t.starts_with(&header()), "{t:?}");
    assert!(t.contains("\nNotes:\n- [#n0] note 0 "));
}

#[test]
fn notice_budget_huge_message_only() {
    let e = Env::new();
    let msg: String = (0..300)
        .map(|i| format!("line {i} {}", "z".repeat(50)))
        .collect::<Vec<_>>()
        .join("\n");
    let t = notice_text(&e, json!({"message": msg}));
    assert!(t.ends_with(TRUNC), "{t:?}");
    assert!(framed(&t) <= 7900, "framed {}", framed(&t));
    assert!(framed(&t) >= 7800, "framed {}", framed(&t));
    assert_cut_fills_budget(&t, 50);
    assert!(t.contains("Message typed by the user:\n  > line 0 "));
}

#[test]
fn notice_truncated_text_is_prefix_of_full_rendering() {
    let e = Env::new();
    let big: Vec<Value> = (0..80)
        .map(|i| {
            json!({"selector": format!("#s{i}"), "excerpt": "", "cell": null,
                        "text": format!("t{i} {}", "q".repeat(300))})
        })
        .collect();
    let t = notice_text(&e, json!({"notes": big.clone()}));
    let prefix = t
        .strip_suffix(&format!("\n{TRUNC}"))
        .expect("marker on its own line");
    let mut full = format!("{}\nNotes:", header());
    for (i, n) in big.iter().enumerate() {
        full.push_str(&format!("\n- [#s{i}] {}", n["text"].as_str().unwrap()));
    }
    assert!(
        full.starts_with(prefix),
        "not a prefix of the full rendering"
    );
}

#[test]
fn notice_other_event_type_is_nothing() {
    let e = Env::new();
    notice_setup(&e, json!({"message": "hi"}));
    for ty in ["review.requested", "review.other", ""] {
        let ev = json!({"type": ty, "review": NID, "revision": 1}).to_string();
        assert_nothing(&e, &ev);
    }
    assert_nothing(&e, &json!({"review": NID, "revision": 1}).to_string());
}

#[test]
fn notice_bad_review_id_is_nothing() {
    let e = Env::new();
    notice_setup(&e, json!({"message": "hi"}));
    for id in [
        "0123456789ABCDEF",
        "0123456789abcde",
        "0123456789abcdef0",
        "../0123456789abcdef",
        "0123456789abcdeg",
        "",
    ] {
        assert_nothing(&e, &submitted(id, json!(1)));
    }
    assert_nothing(
        &e,
        &json!({"type": "review.submitted", "review": 5, "revision": 1}).to_string(),
    );
    assert_nothing(
        &e,
        &json!({"type": "review.submitted", "revision": 1}).to_string(),
    );
}

#[test]
fn notice_bad_revision_is_nothing() {
    let e = Env::new();
    notice_setup(&e, json!({"message": "hi"}));
    for r in [
        json!(0),
        json!("1"),
        json!(1.0),
        json!(-1),
        json!(null),
        json!(1.5),
        json!([1]),
    ] {
        assert_nothing(&e, &submitted(NID, r));
    }
    assert_nothing(
        &e,
        &json!({"type": "review.submitted", "review": NID}).to_string(),
    );
}

#[test]
fn notice_missing_dir_meta_or_feedback_is_nothing() {
    let e = Env::new();
    assert_nothing(&e, &submitted(NID, json!(1)));
    fs::create_dir_all(e.root().join(NID)).unwrap();
    assert_nothing(&e, &submitted(NID, json!(1)));
    notice_meta(&e, NID, "sess-1", "/w/plan.html", "My plan", 1);
    assert_nothing(&e, &submitted(NID, json!(1)));
    notice_feedback(
        &e,
        NID,
        1,
        "sess-1",
        "/w/plan.html",
        "My plan",
        json!({"message": "hi"}),
    );
    assert_nothing(&e, &submitted(NID, json!(2)));
    let (to, _) = notice_ok(&e, &submitted(NID, json!(1)));
    assert_eq!(to, "sess-1");
}

#[test]
fn notice_non_object_stdin_exits_1() {
    let e = Env::new();
    notice_setup(&e, json!({"message": "hi"}));
    for s in ["[]", "\"x\"", "42", "null", "not json", ""] {
        let o = notice_run(&e, s);
        assert_eq!(o.code, 1, "stdin {s:?}: {}", o.stderr);
        assert_eq!(o.stdout, "", "stdin {s:?}");
        assert!(o.stderr.starts_with("plan-review: "), "{}", o.stderr);
    }
}

#[test]
fn notice_old_revision_is_still_delivered() {
    let e = Env::new();
    notice_meta(&e, NID, "sess-1", "/w/plan.html", "My plan", 2);
    notice_feedback(
        &e,
        NID,
        1,
        "sess-1",
        "/w/plan.html",
        "My plan",
        json!({"message": "old words"}),
    );
    let (to, t) = notice_ok(&e, &submitted(NID, json!(1)));
    assert_eq!(to, "sess-1");
    assert!(t.contains("(r1 of /w/plan.html)"), "{t:?}");
    assert!(
        t.contains(&format!("/api/feedback/{NID}/1 (the text field)")),
        "{t:?}"
    );
    assert!(t.ends_with("  > old words"), "{t:?}");
}

#[test]
fn notice_server_down_exits_1_without_output() {
    let e = Env::new();
    notice_setup(&e, json!({"message": "hi"}));
    let dead = dead_addr();
    let o = e.run(
        &e.work,
        &[("PLAN_REVIEW_ADDR", &dead)],
        &submitted(NID, json!(1)),
        &["notice"],
    );
    assert_eq!(o.code, 1);
    assert_eq!(o.stdout, "");
    assert!(o.stderr.starts_with("plan-review: "), "{}", o.stderr);
}

#[test]
fn notice_nothing_to_do_needs_no_server() {
    let e = Env::new();
    let dead = dead_addr();
    for ev in [
        json!({"type": "review.requested", "review": NID, "revision": 1}),
        json!({"type": "review.submitted", "review": "../x", "revision": 1}),
        json!({"type": "review.submitted", "review": NID, "revision": 0}),
    ] {
        let o = e.run(
            &e.work,
            &[("PLAN_REVIEW_ADDR", &dead)],
            &ev.to_string(),
            &["notice"],
        );
        assert_eq!(o.code, 0, "{ev}: {}", o.stderr);
        assert_eq!(o.stdout, "", "{ev}");
    }
}

#[test]
fn notice_text_is_the_servers_untruncated_text_cut_by_the_cli() {
    let e = Env::new();
    let msg = "w".repeat(20_000);
    notice_setup(&e, json!({"message": msg}));
    let (_, t) = notice_ok(&e, &submitted(NID, json!(1)));
    assert!(t.ends_with(TRUNC), "{t:?}");
    assert_eq!(framed(&t), 7900);
}

#[test]
fn notice_budget_truncation_on_whole_line_boundary() {
    let e = Env::new();
    let base = notice_text(&e, json!({"message": "x".repeat(10)}));
    let marker_cost = 1 + TRUNC.chars().count() + 2;
    let k = 7900 - framed(base.trim_end_matches('\n')) - marker_cost;
    let first = "x".repeat(10 + k);
    let prefix = notice_text(&e, json!({"message": first.clone()}));
    let prefix = prefix.trim_end_matches('\n').to_string();
    let t = notice_text(
        &e,
        json!({"message": format!("{first}\n{}", "y".repeat(500))}),
    );
    assert_eq!(t, format!("{prefix}\n{TRUNC}"));
    assert_eq!(framed(&t), 7900);
}

#[test]
fn notice_multibyte_cut_counts_chars_and_does_not_panic() {
    for pad in 0..8 {
        let e = Env::new();
        let msg = format!("{}{}", "a".repeat(pad), "zażółć😀".repeat(3000));
        let t = notice_text(&e, json!({"message": msg}));
        assert!(t.ends_with(TRUNC), "pad {pad}");
        assert_eq!(framed(&t), 7900, "pad {pad}");
        assert!(t.contains("zażółć"), "pad {pad}");
    }
}

fn outbox(e: &Env) -> Vec<Value> {
    common::outbox(e, "?after=0")["events"]
        .as_array()
        .unwrap()
        .clone()
}

fn http_get(addr: &str, path: &str) -> String {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).unwrap();
    String::from_utf8_lossy(&buf).into_owned()
}

#[test]
fn artifact_overlay_posts_to_the_configured_origin() {
    let e = Env::new();
    let id = publish_one(&e);
    let token = e.meta(&id)["token"].as_str().unwrap().to_string();
    let resp = http_get(&e.addr, &format!("/r/{id}/1?t={token}"));
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    assert!(
        resp.contains(&e.origin()),
        "origin {} missing: {resp}",
        e.origin()
    );
    assert!(
        !resp.contains("127.0.0.1:4388"),
        "hardcoded origin left: {resp}"
    );
}

const ASK_IN: &str = r#"{"questions": [
  {"question": "Merge !12 now?", "session": "s-1215-131042",
   "options": ["merge now", "wait for review"], "free_text": true},
  {"question": "Free only?", "free_text": true},
  {"question": "Pick", "options": ["a", "b"]}
]}"#;

fn fnv_id(text: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.trim().bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:08x}", h >> 32)
}

fn ask_ok(e: &Env, stdin: &str) -> String {
    let o = e.ask(stdin);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(o.stderr, "");
    o.stdout
}

fn assert_ask_rejected(stdin: &str) {
    let e = Env::new();
    let o = e.ask(stdin);
    assert_eq!(o.code, 1, "input {stdin:?}: {}", o.stdout);
    assert!(o.stderr.starts_with("plan-review: "), "{}", o.stderr);
    assert_eq!(o.stdout, "", "input {stdin:?}");
    assert_no_side_effects(&e);
}

fn ask_html(e: &Env) -> String {
    let id = e.ids()[0].clone();
    let rev = e.meta(&id)["revision"].as_u64().unwrap();
    fs::read_to_string(e.root().join(&id).join(format!("r{rev}.html"))).unwrap()
}

fn requested_count(e: &Env) -> usize {
    outbox(e)
        .iter()
        .filter(|event| event["type"] == "review.requested")
        .count()
}

fn http_post_submit(e: &Env, path: &str, body: &str) -> String {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(&e.addr).unwrap();
    s.set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    write!(
        s,
        "POST {path} HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        e.addr,
        e.origin(),
        body.len()
    )
    .unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).unwrap();
    String::from_utf8_lossy(&buf).into_owned()
}

#[test]
fn ask_prints_url_then_id_and_question_lines() {
    let e = Env::new();
    let out = ask_ok(&e, ASK_IN);
    let ids = e.ids();
    assert_eq!(ids.len(), 1);
    let id = &ids[0];
    let m = e.meta(id);
    let token = m["token"].as_str().unwrap();
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines,
        vec![
            format!("{}{id}?t={token}", url_prefix(&e)).as_str(),
            format!(
                "s-1215-131042.{} Merge !12 now? [merge now / wait for review / free text]",
                fnv_id("Merge !12 now?")
            )
            .as_str(),
            format!("{} Free only? [free text]", fnv_id("Free only?")).as_str(),
            format!("{} Pick [a / b]", fnv_id("Pick")).as_str(),
        ]
    );
    assert!(out.ends_with('\n'));
    assert_eq!(m["revision"], 1);
    assert_eq!(m["title"], "Open questions");
    assert_eq!(m["session"], "sess-1");
    assert_eq!(m["path"], "ask:questions.html");
    let list = e.list().stdout;
    assert_eq!(list.lines().count(), 1);
    assert_eq!(
        list.lines().next().unwrap().split('\t').next().unwrap(),
        lines[0]
    );
    assert_eq!(requested_count(&e), 1);
}

#[test]
fn ask_url_is_stable_across_calls_and_pages_accumulate() {
    let e = Env::new();
    let a = ask_ok(
        &e,
        r#"{"questions":[{"question":"One?","free_text":true}]}"#,
    );
    let b = ask_ok(
        &e,
        r#"{"questions":[{"question":"Two?","free_text":true}]}"#,
    );
    assert_eq!(a.lines().next(), b.lines().next());
    assert_eq!(
        b.lines().skip(1).collect::<Vec<_>>(),
        vec![
            format!("{} One? [free text]", fnv_id("One?")).as_str(),
            format!("{} Two? [free text]", fnv_id("Two?")).as_str(),
        ],
        "every open question is printed, not only the input ones"
    );
    assert_eq!(e.ids().len(), 1);
    assert_eq!(e.meta(&e.ids()[0])["revision"], 2);
    let html = ask_html(&e);
    assert!(html.contains("data-label=\"One?\""), "{html}");
    assert!(html.contains("data-label=\"Two?\""), "{html}");
    assert_eq!(requested_count(&e), 2);
}

#[test]
fn ask_other_session_gets_its_own_page() {
    let e = Env::new();
    let a = ask_ok(&e, ASK_IN);
    let o = e.ask_as("sess-2", ASK_IN);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_ne!(a.lines().next(), o.stdout.lines().next());
    assert_eq!(e.ids().len(), 2);
}

#[test]
fn ask_same_text_has_the_same_id_and_replaces_in_place() {
    let e = Env::new();
    let a = ask_ok(
        &e,
        r#"{"questions":[{"question":"Same?","options":["old"]}]}"#,
    );
    let b = ask_ok(
        &e,
        r#"{"questions":[{"question":" Same? ","options":["new"]}]}"#,
    );
    assert_eq!(
        a.lines().nth(1).unwrap(),
        format!("{} Same? [old]", fnv_id("Same?"))
    );
    assert_eq!(
        b.lines().nth(1).unwrap(),
        format!("{} Same? [new]", fnv_id("Same?"))
    );
    assert!(a
        .lines()
        .nth(1)
        .unwrap()
        .starts_with(&format!("{} ", fnv_id("Same?"))));
    let html = ask_html(&e);
    assert!(html.contains("value=\"new\""), "{html}");
    assert!(!html.contains("value=\"old\""), "{html}");
    assert_eq!(html.matches("class=\"card\"").count(), 1, "{html}");
    assert_eq!(requested_count(&e), 1, "replacing is not a new request");
}

#[test]
fn ask_requests_review_only_for_new_ids() {
    let e = Env::new();
    ask_ok(&e, r#"{"questions":[{"question":"A?","free_text":true}]}"#);
    ask_ok(&e, r#"{"questions":[{"question":"A?","free_text":true}]}"#);
    assert_eq!(requested_count(&e), 1);
    ask_ok(&e, r#"{"questions":[{"question":"B?","free_text":true}]}"#);
    assert_eq!(requested_count(&e), 2);
}

#[test]
fn ask_remove_withdraws_and_prints_the_url_and_the_remaining_questions() {
    let e = Env::new();
    let out = ask_ok(&e, ASK_IN);
    let url = out.lines().next().unwrap().to_string();
    let first = out
        .lines()
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .to_string();
    let o = e.ask_remove(&[&first, "unknown.00000000"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(o.stderr, "");
    assert_eq!(
        o.stdout,
        format!(
            "{url}\n{} Free only? [free text]\n{} Pick [a / b]\n",
            fnv_id("Free only?"),
            fnv_id("Pick")
        )
    );
    let html = ask_html(&e);
    assert!(!html.contains(&format!("id=\"{first}\"")), "{html}");
    assert!(!html.contains("data-label=\"Merge !12 now?\""), "{html}");
    assert!(html.contains("data-label=\"Pick\""), "{html}");
    assert_eq!(requested_count(&e), 1, "remove is not a request");
}

#[test]
fn ask_remove_of_unknown_ids_only_succeeds() {
    let e = Env::new();
    let o = e.ask_remove(&["nope.00000000"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(o.stdout.lines().count(), 1, "{}", o.stdout);
    assert!(o.stdout.starts_with(&url_prefix(&e)), "{}", o.stdout);
}

#[test]
fn ask_page_shows_no_open_questions_when_all_are_removed() {
    let e = Env::new();
    let out = ask_ok(&e, r#"{"questions":[{"question":"A?","free_text":true}]}"#);
    let id = out
        .lines()
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .to_string();
    let o = e.ask_remove(&[&id]);
    assert_eq!(o.code, 0);
    assert_eq!(o.stdout.lines().count(), 1, "{}", o.stdout);
    let html = ask_html(&e);
    assert!(html.contains("No open questions."), "{html}");
    assert!(!html.contains("class=\"card\""), "{html}");
}

#[test]
fn ask_answers_over_http_leave_the_page_and_stay_accepted_on_old_revisions() {
    let e = Env::new();
    let out = ask_ok(
        &e,
        r#"{"questions":[{"question":"A?","options":["x"]},{"question":"B?","options":["y"]}]}"#,
    );
    let id = e.ids()[0].clone();
    let token = e.meta(&id)["token"].as_str().unwrap().to_string();
    let a = out
        .lines()
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .to_string();
    let b = out
        .lines()
        .nth(2)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .to_string();

    let body = json!({"notes": [], "message": "", "answers": {a.clone(): "x"}}).to_string();
    let r = http_post_submit(&e, &format!("/r/{id}/1/submit?t={token}"), &body);
    assert!(r.starts_with("HTTP/1.1 200"), "{r}");
    assert!(e.root().join(&id).join("feedback-r1.json").exists());
    assert_eq!(e.meta(&id)["revision"], 2);
    assert!(outbox(&e)
        .iter()
        .any(|event| event["type"] == "review.submitted"));
    assert_eq!(requested_count(&e), 1);
    let html = ask_html(&e);
    assert!(!html.contains(&format!("id=\"{a}\"")), "{html}");
    assert!(html.contains(&format!("id=\"{b}\"")), "{html}");

    let r = http_post_submit(&e, &format!("/r/{id}/1/submit?t={token}"), &body);
    assert!(r.starts_with("HTTP/1.1 409"), "{r}");
    assert!(r.contains("these questions are already answered"), "{r}");
}

#[test]
fn ask_page_content() {
    let e = Env::new();
    ask_ok(&e, ASK_IN);
    let html = ask_html(&e);
    let q1 = format!("s-1215-131042.{}", fnv_id("Merge !12 now?"));
    let q2 = fnv_id("Free only?");
    let q3 = fnv_id("Pick");
    assert!(html.contains("Open questions"), "{html}");
    for key in [&q1, &q3] {
        assert!(html.contains(&format!("data-question=\"{key}\"")), "{key}");
    }
    for key in [&q1, &q2] {
        assert!(
            html.contains(&format!("data-question=\"{key}.text\"")),
            "{key}"
        );
    }
    assert!(!html.contains(&format!("{q3}.text")));
    for v in ["merge now", "wait for review", "a", "b"] {
        assert!(html.contains(&format!("value=\"{v}\"")), "{v}");
    }
    assert!(html.contains(&format!("name=\"{q1}\"")));
    for q in ["Merge !12 now?", "Free only?", "Pick"] {
        assert!(html.contains(&format!("data-label=\"{q}\"")), "{q}");
    }
    for id in [&q1, &q2, &q3] {
        assert!(html.contains(&format!("id=\"{id}\"")), "{id}");
    }
    assert_eq!(html.matches("class=\"card\"").count(), 3);
    assert_eq!(html.matches("<textarea").count(), 2);
    assert_eq!(html.matches("class=\"rec\"").count(), 2);
    assert!(!html.contains(" checked"));
}

#[test]
fn ask_first_option_is_recommended() {
    let e = Env::new();
    ask_ok(
        &e,
        r#"{"questions":[{"question":"Q","options":["first","second"]}]}"#,
    );
    let html = ask_html(&e);
    let first = html.find("value=\"first\"").unwrap();
    let second = html.find("value=\"second\"").unwrap();
    let rec = html.find("class=\"rec\"").unwrap();
    assert!(first < rec && rec < second, "{html}");
}

#[test]
fn ask_escapes_user_text() {
    let e = Env::new();
    ask_ok(
        &e,
        r#"{"questions":[{"question":"<script>alert(1)</script> & \"q\"","options":["<i>x</i>","it's"]}]}"#,
    );
    let html = ask_html(&e);
    assert!(!html.contains("<script>alert"), "{html}");
    assert!(!html.contains("<i>x</i>"));
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(html.contains("&lt;i&gt;x&lt;/i&gt;"));
    assert!(html.contains("&quot;q&quot;"), "{html}");
    assert!(html.contains("value=\"it&#39;s\""), "{html}");
}

#[test]
fn ask_validation_errors() {
    for stdin in [
        r#"{"questions": []}"#,
        r#"{}"#,
        r#"{"questions":[{"question":""},{"question":"ok","free_text":true}]}"#,
        r#"{"questions":[{"question":"   ","free_text":true}]}"#,
        r#"{"questions":[{"question":"Q"}]}"#,
        r#"{"questions":[{"question":"Q","options":[]}]}"#,
        r#"{"questions":[{"question":"Q","options":[""]}]}"#,
        r#"{"questions":[{"question":"Q","free_text":false}]}"#,
        r#"{"questions":[{"question":"Q","free_text":true,"extra":1}]}"#,
        r#"{"questions":[{"question":"Q","free_text":true}],"extra":1}"#,
        r#"{"questions":[{"question":"Q","free_text":true,"session":"bad name"}]}"#,
        r#"{"questions":[{"question":"Q","free_text":true,"session":""}]}"#,
        r#"{"questions":[{"question":"Q","free_text":true,"session":"a/b"}]}"#,
        r#"{"questions":[{"question":"Q","free_text":true,"session":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}]}"#,
        r#"{"questions":[{"question":"Q","free_text":true}"#,
        "not json",
        "",
    ] {
        assert_ask_rejected(stdin);
    }
}

#[test]
fn ask_list_prints_the_url_and_every_open_question_in_page_order() {
    let e = Env::new();
    let out = ask_ok(&e, ASK_IN);
    let o = e.ask_list();
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(o.stderr, "");
    assert_eq!(o.stdout, out);
}

#[test]
fn ask_list_without_a_page_creates_it_and_prints_only_the_url() {
    let e = Env::new();
    let o = e.ask_list();
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(o.stderr, "");
    assert_eq!(o.stdout.lines().count(), 1, "{}", o.stdout);
    assert!(o.stdout.starts_with(&url_prefix(&e)), "{}", o.stdout);
    assert_eq!(e.ids().len(), 1);
    let html = ask_html(&e);
    assert!(html.contains("No open questions."), "{html}");
    assert_eq!(e.ask_list().stdout, o.stdout);
}

#[test]
fn ask_list_makes_no_new_revision_and_no_event() {
    let e = Env::new();
    ask_ok(&e, ASK_IN);
    let id = e.ids()[0].clone();
    let before = e.meta(&id)["revision"].clone();
    let requested = requested_count(&e);
    e.ask_list();
    e.ask_list();
    assert_eq!(e.meta(&id)["revision"], before);
    assert_eq!(requested_count(&e), requested);
}

#[test]
fn ask_again_with_identical_questions_leaves_the_revision_unchanged() {
    let e = Env::new();
    let a = ask_ok(&e, ASK_IN);
    let id = e.ids()[0].clone();
    assert_eq!(e.meta(&id)["revision"], 1);
    let b = ask_ok(&e, ASK_IN);
    assert_eq!(a, b);
    assert_eq!(e.meta(&id)["revision"], 1);
    assert_eq!(requested_count(&e), 1);
}

#[test]
fn ask_rejects_unset_or_invalid_session() {
    let valid = r#"{"questions":[{"question":"Q","free_text":true}]}"#;
    let e = Env::new();
    let o = e.run(&e.work, &[], valid, &["ask"]);
    assert_eq!(o.code, 1);
    assert_eq!(o.stderr, SESSION_ERR);
    assert_eq!(o.stdout, "");
    let o = e.run(&e.work, &[], "", &["ask", "--remove", "abc"]);
    assert_eq!(o.code, 1);
    assert_eq!(o.stderr, SESSION_ERR);
    let o = e.run(&e.work, &[], "", &["ask", "--list"]);
    assert_eq!(o.code, 1);
    assert_eq!(o.stderr, SESSION_ERR);
    assert_no_side_effects(&e);
    for s in ["", "-x", ".x", "a b", "a/b", "../x", "a\nb", "é", "a:b"] {
        let o = e.ask_as(s, valid);
        assert_eq!(o.code, 1, "session {s:?}");
        assert_eq!(o.stderr, SESSION_ERR, "session {s:?}");
        let o = e.ask_remove_as(s, &["abc"]);
        assert_eq!(o.code, 1, "session {s:?}");
        assert_eq!(o.stderr, SESSION_ERR, "session {s:?}");
        let o = e.ask_list_as(s);
        assert_eq!(o.code, 1, "session {s:?}");
        assert_eq!(o.stderr, SESSION_ERR, "session {s:?}");
        assert_no_side_effects(&e);
    }
}

struct Sse {
    reader: std::io::BufReader<std::net::TcpStream>,
}

impl Sse {
    fn open(e: &Env, id: &str, token: &str) -> (String, Sse) {
        use std::io::{BufRead, Write};
        let mut s = std::net::TcpStream::connect(&e.addr).unwrap();
        s.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        write!(
            s,
            "GET /r/{id}/events?t={token} HTTP/1.1\r\nHost: {}\r\nAccept: text/event-stream\r\n\r\n",
            e.addr
        )
        .unwrap();
        let mut reader = std::io::BufReader::new(s);
        let mut head = String::new();
        loop {
            let mut l = String::new();
            let n = reader.read_line(&mut l).expect("sse header read");
            assert!(n > 0, "closed before headers end: {head}");
            if l == "\r\n" || l == "\n" {
                break;
            }
            head.push_str(&l);
        }
        (head, Sse { reader })
    }

    fn next(&mut self) -> Value {
        use std::io::BufRead;
        let mut name = String::new();
        let mut data = String::new();
        loop {
            let mut l = String::new();
            let n = self.reader.read_line(&mut l).expect("sse read (timeout?)");
            assert!(n > 0, "stream closed");
            let l = l.trim_end_matches(['\r', '\n']);
            if l.is_empty() {
                if name.is_empty() && data.is_empty() {
                    continue;
                }
                assert_eq!(name, "questions");
                return serde_json::from_str(&data).expect("event json");
            }
            if l.starts_with(':') {
                continue;
            }
            if let Some(v) = l.strip_prefix("event:") {
                name = v.trim().to_string();
            } else if let Some(v) = l.strip_prefix("data:") {
                data.push_str(v.trim_start());
            }
        }
    }
}

fn card_ids(ev: &Value) -> Vec<String> {
    ev["cards"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_string())
        .collect()
}

fn assert_cards_in_page(e: &Env, ev: &Value) {
    let page = ask_html(e);
    for c in ev["cards"].as_array().unwrap() {
        let qid = c["id"].as_str().unwrap();
        let html = c["html"].as_str().unwrap();
        assert!(html.contains("class=\"card\""), "{html}");
        assert!(html.contains(&format!("id=\"{qid}\"")), "{html}");
        assert!(page.contains(html), "card {qid} not in page: {html}");
    }
}

#[test]
fn ask_events_stream_current_state_then_each_change() {
    let e = Env::new();
    let out = ask_ok(&e, ASK_IN);
    let id = e.ids()[0].clone();
    let token = e.meta(&id)["token"].as_str().unwrap().to_string();
    let q1 = format!("s-1215-131042.{}", fnv_id("Merge !12 now?"));
    let q2 = fnv_id("Free only?");
    let q3 = fnv_id("Pick");
    assert!(out.contains(&q1), "{out}");

    let (head, mut sse) = Sse::open(&e, &id, &token);
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    let lower = head.to_ascii_lowercase();
    assert!(lower.contains("content-type: text/event-stream"), "{head}");
    assert!(lower.contains("cache-control: no-store"), "{head}");

    let ev = sse.next();
    assert_eq!(ev["revision"], json!(1));
    assert_eq!(card_ids(&ev), vec![q1.clone(), q2.clone(), q3.clone()]);
    assert_cards_in_page(&e, &ev);

    let o = e.ask(r#"{"questions":[{"question":"Brand new?","options":["yes"]}]}"#);
    assert_eq!(o.code, 0, "{}", o.stderr);
    let q4 = fnv_id("Brand new?");
    let ev = sse.next();
    assert_eq!(ev["revision"], json!(2));
    assert_eq!(
        card_ids(&ev),
        vec![q1.clone(), q2.clone(), q3.clone(), q4.clone()]
    );
    assert_cards_in_page(&e, &ev);

    let o = e.ask_remove(&[&q4]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    let ev = sse.next();
    assert_eq!(ev["revision"], json!(3));
    assert_eq!(card_ids(&ev), vec![q1, q2, q3]);
    assert!(!ev.to_string().contains(&q4), "{ev}");
}

#[test]
fn ask_events_empty_list_without_open_questions() {
    let e = Env::new();
    ask_ok(&e, r#"{"questions":[{"question":"A?","free_text":true}]}"#);
    let id = e.ids()[0].clone();
    let token = e.meta(&id)["token"].as_str().unwrap().to_string();
    let o = e.ask_remove(&[&fnv_id("A?")]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    let (head, mut sse) = Sse::open(&e, &id, &token);
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    let ev = sse.next();
    assert_eq!(ev["revision"], json!(2));
    assert_eq!(ev["cards"], json!([]));
}

#[test]
fn ask_events_answered_cards_leave_the_stream() {
    let e = Env::new();
    ask_ok(
        &e,
        r#"{"questions":[{"question":"A?","options":["x"]},{"question":"B?","options":["y"]}]}"#,
    );
    let id = e.ids()[0].clone();
    let token = e.meta(&id)["token"].as_str().unwrap().to_string();
    let (a, b) = (fnv_id("A?"), fnv_id("B?"));
    let (_, mut sse) = Sse::open(&e, &id, &token);
    assert_eq!(card_ids(&sse.next()), vec![a.clone(), b.clone()]);
    let body = json!({"notes": [], "message": "", "answers": {a: "x"}}).to_string();
    let r = http_post_submit(&e, &format!("/r/{id}/1/submit?t={token}"), &body);
    assert!(r.starts_with("HTTP/1.1 200"), "{r}");
    let ev = sse.next();
    assert_eq!(ev["revision"], json!(2));
    assert_eq!(card_ids(&ev), vec![b]);
}

#[test]
fn ask_events_and_latest_are_404_for_bad_requests() {
    let e = Env::new();
    ask_ok(&e, r#"{"questions":[{"question":"A?","free_text":true}]}"#);
    let id = e.ids()[0].clone();
    let token = e.meta(&id)["token"].as_str().unwrap().to_string();
    e.write_plan("plan.html", "<html>v1</html>");
    let o = e.publish_as("sess-2", "plan.html", "My plan");
    assert_eq!(o.code, 0, "{}", o.stderr);
    let plain = e.ids().into_iter().find(|i| *i != id).unwrap();
    let ptoken = e.meta(&plain)["token"].as_str().unwrap().to_string();
    for path in [
        format!("/r/{id}/events?t=wrong"),
        format!("/r/{id}/events"),
        format!("/r/{}/events?t={token}", "f".repeat(16)),
        format!("/r/{plain}/events?t={ptoken}"),
        format!("/r/{id}/latest?t={token}"),
    ] {
        let r = http_get(&e.addr, &path);
        assert!(r.starts_with("HTTP/1.1 404"), "{path}: {r}");
    }
}
