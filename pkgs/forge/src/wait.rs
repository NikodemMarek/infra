use std::iter;
use std::ops::ControlFlow;
use std::thread;
use std::time::Instant;

use serde::Serialize;

use crate::api::Api;
use crate::cli::{Timing, WaitFor};
use crate::cmd::Result;
use crate::pr::{self, Checks, FailedJob, Pr};
use crate::target::Target;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Passed,
    Failed,
    Cancelled,
    TimedOut,
    Merged,
    Closed,
}

#[derive(Serialize)]
pub struct Snapshot {
    pub sha: Option<String>,
    pub url: Option<String>,
    pub failed: Vec<FailedJob>,
}

#[derive(Serialize)]
pub struct Waited {
    pub outcome: Outcome,
    #[serde(flatten)]
    pub snapshot: Snapshot,
}

type Observation = (Option<Outcome>, Snapshot);

fn observe_checks(checks: Checks) -> Observation {
    let outcome = match checks.state.as_str() {
        "success" => Some(Outcome::Passed),
        "failed" => Some(Outcome::Failed),
        "canceled" => Some(Outcome::Cancelled),
        _ => None,
    };
    let snapshot = Snapshot {
        sha: checks.sha,
        url: checks.url,
        failed: checks.failed,
    };
    (outcome, snapshot)
}

fn observe_merge(pr: Pr) -> Observation {
    let outcome = match pr.state.as_str() {
        "merged" => Some(Outcome::Merged),
        "closed" => Some(Outcome::Closed),
        _ => None,
    };
    let landed = pr.landed.into_iter().next();
    let sha = match outcome {
        Some(Outcome::Merged) => landed.or(pr.head_sha),
        _ => pr.head_sha,
    };
    let snapshot = Snapshot {
        sha,
        url: Some(pr.url),
        failed: Vec::new(),
    };
    (outcome, snapshot)
}

fn until_done(timing: Timing, poll: impl Fn() -> Result<Observation>) -> Result<Waited> {
    let deadline = Instant::now() + timing.timeout;
    let finished = iter::repeat(()).try_for_each(|()| match poll() {
        Err(e) => ControlFlow::Break(Err(e)),
        Ok((Some(outcome), snapshot)) => ControlFlow::Break(Ok(Waited { outcome, snapshot })),
        Ok((None, snapshot)) => {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                let outcome = Outcome::TimedOut;
                ControlFlow::Break(Ok(Waited { outcome, snapshot }))
            } else {
                thread::sleep(timing.interval.min(remaining));
                ControlFlow::Continue(())
            }
        }
    });
    match finished {
        ControlFlow::Break(result) => result,
        ControlFlow::Continue(()) => unreachable!("polling repeats until it breaks"),
    }
}

pub fn pull_request(
    target: &Target,
    number: u64,
    wait_for: WaitFor,
    timing: Timing,
) -> Result<Waited> {
    let api = Api::connect(target)?;
    until_done(timing, || match wait_for {
        WaitFor::Checks => pr::checks_on(&api, target, number).map(observe_checks),
        WaitFor::Merge => pr::fetch(&api, target, number).map(observe_merge),
    })
}

pub fn run(target: &Target, id: u64, timing: Timing) -> Result<Waited> {
    let api = Api::connect(target)?;
    until_done(timing, || {
        pr::run_checks(&api, target, id).map(observe_checks)
    })
}

pub fn commit(target: &Target, sha: &str, timing: Timing) -> Result<Waited> {
    let api = Api::connect(target)?;
    let checks = pr::commit_poller(&api, target, sha)?;
    until_done(timing, || checks().map(observe_checks))
}
