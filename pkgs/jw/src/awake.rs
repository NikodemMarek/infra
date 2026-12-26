use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::record::RECORD_DAYS;
use crate::repos::{state_dir, write_atomically};

const BOOT_ID: &str = "/proc/sys/kernel/random/boot_id";
const SHORTEST_SUSPENSION: f64 = 1.0;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct Suspension {
    pub noticed_at: f64,
    pub length: f64,
}

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
pub(crate) struct Suspensions {
    pub boot_id: String,
    pub total_since_boot: f64,
    pub noticed: Vec<Suspension>,
}

impl Suspensions {
    pub(crate) fn updated(
        last: Option<Suspensions>,
        boot_id: &str,
        total_since_boot: f64,
        now: f64,
    ) -> Suspensions {
        let accounted = match &last {
            Some(last) if last.boot_id == boot_id => last.total_since_boot,
            Some(_) => 0.0,
            None => total_since_boot,
        };
        let mut noticed = last.map(|last| last.noticed).unwrap_or_default();
        let length = total_since_boot - accounted;
        if length > SHORTEST_SUSPENSION {
            noticed.push(Suspension {
                noticed_at: now,
                length,
            });
        }
        let oldest_kept = now - (RECORD_DAYS * 86400) as f64;
        noticed.retain(|suspension| suspension.noticed_at >= oldest_kept);
        Suspensions {
            boot_id: boot_id.to_string(),
            total_since_boot,
            noticed,
        }
    }

    pub(crate) fn awake_age(&self, since: f64, now: f64) -> f64 {
        let asleep: f64 = self
            .noticed
            .iter()
            .map(|suspension| {
                suspension
                    .length
                    .min(suspension.noticed_at - since)
                    .max(0.0)
            })
            .sum();
        (now - since - asleep).max(0.0)
    }
}

fn state_path() -> PathBuf {
    state_dir().join("suspensions.json")
}

fn clock_seconds(clock: libc::clockid_t) -> f64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(clock, &mut time) };
    time.tv_sec as f64 + time.tv_nsec as f64 / 1e9
}

fn suspended_since_boot() -> f64 {
    clock_seconds(libc::CLOCK_BOOTTIME) - clock_seconds(libc::CLOCK_MONOTONIC)
}

pub(crate) fn observe(now: f64) -> Suspensions {
    let path = state_path();
    let last = fs::read(&path)
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok());
    let boot_id = fs::read_to_string(BOOT_ID).unwrap_or_default();
    let current = Suspensions::updated(last, boot_id.trim(), suspended_since_boot(), now);
    let stored = serde_json::to_string(&current)
        .map_err(|e| e.to_string())
        .and_then(|json| write_atomically(&path, &json));
    if let Err(e) = stored {
        eprintln!("jw: poll: {e}");
    }
    current
}
