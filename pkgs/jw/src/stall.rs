use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::awake::Suspensions;
use crate::cmd::event_pub;
use crate::reap::released;
use crate::record::{now, write_error, Queued, Record, Records, MATE_KIND};
use crate::systemd::Systemd;
use crate::worker;

pub(crate) const STALLED: &str = "session.stalled";
pub(crate) const MINUTE: f64 = 60.0;
pub(crate) const STALL_AFTER: f64 = 45.0 * MINUTE;
pub(crate) const STALL_REPEAT: f64 = 60.0 * MINUTE;

pub(crate) type Listed = Result<HashMap<String, String>, String>;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Stall {
    Busy,
    Waiting,
    Queued,
    Unhandled,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct StallEvent {
    #[serde(rename = "type")]
    pub kind: String,
    pub session: String,
    pub stall: Stall,
    pub minutes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
}

pub(crate) struct Observed {
    pub running: Option<bool>,
    pub attached: bool,
    pub oldest_queued: Option<f64>,
    pub last_unacked: Option<(u64, f64)>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Stalled {
    pub stall: Stall,
    pub since: f64,
    pub seq: Option<u64>,
}

pub(crate) fn silenced(child: &Record, supervisor: &Record, now: f64) -> bool {
    child.finished()
        || released(child, Some(supervisor))
        || child
            .stall_reported
            .is_some_and(|at| now - at < STALL_REPEAT)
}

pub(crate) fn stall(
    child: &Record,
    supervisor: &Record,
    seen: &Observed,
    now: f64,
    suspensions: &Suspensions,
) -> Option<Stalled> {
    if seen.running.is_none() || seen.attached {
        return None;
    }
    let old = |at: &f64| suspensions.awake_age(*at, now) >= STALL_AFTER;
    let turn_open = child.turn_base == Some(child.result_seq);
    let stuck = |stall: Stall, open: bool| {
        child
            .status_at
            .filter(old)
            .filter(|_| open && seen.running == Some(true))
            .map(|since| Stalled {
                stall,
                since,
                seq: None,
            })
    };
    let status = child.status.as_deref();
    let busy_open = match (child.headless, status) {
        (true, _) => turn_open,
        (false, status) => status == Some("busy"),
    };
    let busy = stuck(Stall::Busy, busy_open);
    let waiting = stuck(Stall::Waiting, !child.headless && status == Some("waiting"));
    let queued = seen
        .oldest_queued
        .filter(old)
        .filter(|_| child.headless && seen.running == Some(false) && !turn_open)
        .map(|since| Stalled {
            stall: Stall::Queued,
            since,
            seq: None,
        });
    let unhandled = seen
        .last_unacked
        .filter(|(_, at)| old(at))
        .filter(|_| {
            seen.running == Some(false)
                && seen.oldest_queued.is_none()
                && (supervisor.kind.as_deref() == Some(MATE_KIND) || child.agent.is_some())
        })
        .map(|(seq, at)| Stalled {
            stall: Stall::Unhandled,
            since: at,
            seq: Some(seq),
        });
    busy.or(waiting).or(queued).or(unhandled)
}

fn observe(
    records: &Records,
    name: &str,
    child: &Record,
    listed: &Listed,
    unacked: &BTreeMap<String, Vec<u64>>,
) -> Observed {
    let state = listed
        .as_ref()
        .ok()
        .and_then(|list| list.get(name))
        .map(String::as_str);
    let running = if child.headless {
        Systemd.is_active(&worker::unit(name))
    } else {
        listed.as_ref().ok().map(|_| state.is_some())
    };
    let oldest_queued = (child.headless && running == Some(false))
        .then(|| records.queued(name))
        .and_then(|queued| queued.map_err(|e| eprintln!("jw: {name}: {e}")).ok())
        .and_then(|queued| {
            queued
                .iter()
                .filter_map(Queued::queued_at)
                .min_by(f64::total_cmp)
        });
    let last_unacked = unacked
        .get(name)
        .and_then(|seqs| seqs.last().copied())
        .and_then(|seq| {
            records
                .result(name, seq)
                .map_err(|e| eprintln!("jw: {name}: {e}"))
                .ok()
                .flatten()
        })
        .map(|result| (result.seq, result.at));
    Observed {
        running,
        attached: state == Some("attached"),
        oldest_queued,
        last_unacked,
    }
}

fn payload(
    name: &str,
    stalled: &Stalled,
    now: f64,
    suspensions: &Suspensions,
) -> Result<String, String> {
    serde_json::to_string(&StallEvent {
        kind: STALLED.to_string(),
        session: name.to_string(),
        stall: stalled.stall,
        minutes: (suspensions.awake_age(stalled.since, now) / MINUTE).floor() as u64,
        seq: stalled.seq,
    })
    .map_err(|e| e.to_string())
}

fn report(records: &Records, name: &str, stalled: &Stalled, now: f64, suspensions: &Suspensions) {
    let published =
        payload(name, stalled, now, suspensions).and_then(|payload| event_pub(STALLED, &payload));
    if let Err(e) = published {
        eprintln!("jw: {name}: {e}");
        return;
    }
    let marked = records.update(name, |r| {
        if r.workspace.is_none() {
            return false;
        }
        r.stall_reported = Some(now);
        true
    });
    if let Err(e) = marked {
        eprintln!("jw: {name}: {}", write_error(&e));
    }
    println!("stalled {name}");
}

pub(crate) fn supervised(all: &[(String, Record)], now: f64) -> Vec<(&str, &Record, &Record)> {
    all.iter()
        .filter_map(|(name, child)| {
            let to = child.supervisor(name)?;
            let supervisor = all.iter().find(|(n, _)| n == to).map(|(_, r)| r)?;
            Some((name.as_str(), child, supervisor))
        })
        .filter(|(_, child, supervisor)| !silenced(child, supervisor, now))
        .collect()
}

pub(crate) fn report_stalls(all: &[(String, Record)], listed: &Listed, suspensions: &Suspensions) {
    let now = now();
    let supervised = supervised(all, now);
    if supervised.is_empty() {
        return;
    }
    let records = match Records::open() {
        Ok(records) => records,
        Err(e) => return eprintln!("jw: stall: {e}"),
    };
    let unacked = records.unacked().unwrap_or_else(|e| {
        eprintln!("jw: stall: {e}");
        BTreeMap::new()
    });
    for (name, child, supervisor) in supervised {
        let seen = observe(&records, name, child, listed, &unacked);
        if let Some(stalled) = stall(child, supervisor, &seen, now, suspensions) {
            report(&records, name, &stalled, now, suspensions);
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/stall.rs"]
mod unit_tests;
