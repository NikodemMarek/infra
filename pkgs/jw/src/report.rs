use std::io::{self, Read};

use serde_json::{Map, Value};

use crate::msg::MSG_MAX;
use crate::poll::quoted_head;
use crate::record::{valid_name, Record, Records, ResultKind};
use crate::shpool::Shpool;
use crate::stall::{Stall, StallEvent, STALLED};

const WAITING: &str = "waiting";
const WAITING_EVENT: &str = "claude.waiting";
const RESULT_EVENT: &str = "session.result";

const QUOTE_MAX: usize = MSG_MAX - 1000;

fn waiting_text(child: &str, record: &Record, event: &Map<String, Value>) -> Option<String> {
    let attached = Shpool
        .list()
        .is_ok_and(|state| state.get(child).map(String::as_str) == Some("attached"));
    if attached {
        return None;
    }
    let body = event
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let done = record.status.as_deref() == Some("done");
    if !done && body.trim() == WAITING {
        return None;
    }
    let quoted = quoted_head(body, QUOTE_MAX);
    let mut quoted = quoted
        .strip_prefix('\n')
        .unwrap_or("  > (no message)")
        .to_string();
    if body.trim().chars().count() > QUOTE_MAX {
        quoted.push_str(&format!(
            "\n\nThe message is cut at {QUOTE_MAX} chars: ask {child} for the rest (`jw msg {child} -- …`)."
        ));
    }
    Some(if done {
        format!(
            "Session {child}, which reports to you, is done (jw done); its last message:\n\n{quoted}\n\nIt is stopped once it is idle and nobody is attached."
        )
    } else {
        format!(
            "Session {child}, which reports to you, ended its turn with this message:\n\n{quoted}"
        )
    })
}

fn result_text(
    records: &Records,
    child: &str,
    event: &Map<String, Value>,
) -> Result<Option<String>, String> {
    let Some(seq) = event.get("seq").and_then(Value::as_u64) else {
        return Ok(None);
    };
    let Some(result) = records.results(child)?.into_iter().find(|r| r.seq == seq) else {
        return Ok(None);
    };
    let quoted = quoted_head(&result.text, QUOTE_MAX);
    let quoted = quoted.strip_prefix('\n').unwrap_or("  > (no message)");
    let what = match result.kind {
        ResultKind::Result => "finished a turn",
        ResultKind::Died => "died during a turn",
    };
    Ok(Some(format!(
        "Session {child}, which reports to you, {what} (result {seq}; full text: `jw session results -s {child}`; once handled: `jw session ack {child} {seq}`):\n\n{quoted}"
    )))
}

fn stall_text(
    records: &Records,
    child: &str,
    record: &Record,
    event: &Map<String, Value>,
) -> Result<Option<String>, String> {
    let Ok(StallEvent {
        stall,
        minutes,
        seq,
        ..
    }) = serde_json::from_value(Value::Object(event.clone()))
    else {
        return Ok(None);
    };
    if record.status.as_deref() == Some("done") {
        return Ok(None);
    }
    Ok(match (stall, seq) {
        (Stall::Busy, _) => Some(format!(
            "Session {child}, which reports to you, has been in the same turn for {minutes} min and may hang: check it (`jw session get {child}`) and report it if it still hangs."
        )),
        (Stall::Waiting, _) => Some(format!(
            "Session {child}, which reports to you, has been waiting for an answer for {minutes} min: check it (`jw session get {child}`)."
        )),
        (Stall::Queued, _) => Some(format!(
            "Session {child}, which reports to you, has had messages queued for {minutes} min with no turn running them: start one with `jw msg {child} -- continue`."
        )),
        (Stall::Unhandled, None) => None,
        (Stall::Unhandled, Some(seq)) => {
            let pending = records.result_seqs(child)?.contains(&seq);
            match (pending, record.agent.is_some()) {
                (false, _) => None,
                (true, false) => Some(format!(
                    "Session {child}, which reports to you, ended a turn {minutes} min ago and nothing has handled it: read it with `jw session results -s {child}`, handle it, then `jw session ack {child} {seq}`."
                )),
                (true, true) => Some(format!(
                    "Worker {child}, which reports to you, finished {minutes} min ago and is not taken: `jw session take {child}` (or `--discard`)."
                )),
            }
        }
    })
}

fn notice(input: &str) -> Result<Option<String>, String> {
    let event = match serde_json::from_str::<Value>(input) {
        Ok(Value::Object(map)) if map.get("type").is_some_and(Value::is_string) => map,
        _ => return Err("invalid claude event".to_string()),
    };
    if ![WAITING_EVENT, RESULT_EVENT, STALLED]
        .iter()
        .any(|kind| event["type"] == *kind)
    {
        return Ok(None);
    }
    let Some(child) = event
        .get("session")
        .and_then(Value::as_str)
        .filter(|s| valid_name(s))
    else {
        return Ok(None);
    };
    let records = Records::open()?;
    let Some(record) = records.read(child)? else {
        return Ok(None);
    };
    let Some(to) = record.supervisor(child) else {
        return Ok(None);
    };
    let Some(supervisor) = records.read(to)? else {
        return Ok(None);
    };
    if supervisor.finished() {
        return Ok(None);
    }
    let text = match event["type"].as_str() {
        Some(RESULT_EVENT) => result_text(&records, child, &event)?,
        Some(STALLED) => stall_text(&records, child, &record, &event)?,
        _ => waiting_text(child, &record, &event),
    };
    Ok(text.map(|text| serde_json::json!({"to": to, "text": text}).to_string()))
}

pub fn cmd_report_notice() -> Result<(), String> {
    let mut input = String::new();
    io::stdin()
        .read_to_string(&mut input)
        .map_err(|e| e.to_string())?;
    if let Some(line) = notice(&input)? {
        println!("{line}");
    }
    Ok(())
}
