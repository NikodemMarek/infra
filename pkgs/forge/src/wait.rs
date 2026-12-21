use std::iter;
use std::ops::ControlFlow;
use std::thread;
use std::time::{Duration, Instant};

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

trait Clock {
    fn now(&self) -> Instant;
    fn sleep(&self, duration: Duration);
}

struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn sleep(&self, duration: Duration) {
        thread::sleep(duration);
    }
}

fn until_done(timing: Timing, poll: impl Fn() -> Result<Observation>) -> Result<Waited> {
    until_done_on(&SystemClock, timing, poll)
}

fn until_done_on(
    clock: &impl Clock,
    timing: Timing,
    poll: impl Fn() -> Result<Observation>,
) -> Result<Waited> {
    let deadline = clock.now() + timing.timeout;
    let finished = iter::repeat(()).try_for_each(|()| match poll() {
        Err(e) => ControlFlow::Break(Err(e)),
        Ok((Some(outcome), snapshot)) => ControlFlow::Break(Ok(Waited { outcome, snapshot })),
        Ok((None, snapshot)) => {
            let remaining = deadline.saturating_duration_since(clock.now());
            if remaining.is_zero() {
                let outcome = Outcome::TimedOut;
                ControlFlow::Break(Ok(Waited { outcome, snapshot }))
            } else {
                clock.sleep(timing.interval.min(remaining));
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

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    struct FakeClock {
        start: Instant,
        elapsed: Cell<Duration>,
        sleeps: RefCell<Vec<Duration>>,
    }

    impl FakeClock {
        fn new() -> Self {
            Self {
                start: Instant::now(),
                elapsed: Cell::new(Duration::ZERO),
                sleeps: RefCell::new(Vec::new()),
            }
        }
    }

    impl Clock for FakeClock {
        fn now(&self) -> Instant {
            self.start + self.elapsed.get()
        }

        fn sleep(&self, duration: Duration) {
            self.elapsed.set(self.elapsed.get() + duration);
            self.sleeps.borrow_mut().push(duration);
        }
    }

    fn secs(count: u64) -> Duration {
        Duration::from_secs(count)
    }

    fn wait_while_pending(
        timeout: Duration,
        interval: Duration,
    ) -> (Outcome, usize, Vec<Duration>) {
        let clock = FakeClock::new();
        let polls = Cell::new(0);
        let snapshot = || Snapshot {
            sha: None,
            url: None,
            failed: Vec::new(),
        };
        let Ok(waited) = until_done_on(&clock, Timing { timeout, interval }, || {
            polls.set(polls.get() + 1);
            Ok((None, snapshot()))
        }) else {
            panic!("pending polls never fail");
        };
        (waited.outcome, polls.get(), clock.sleeps.into_inner())
    }

    #[test]
    fn polls_once_more_at_deadline() {
        let (outcome, polls, sleeps) = wait_while_pending(secs(2), secs(1));
        assert!(outcome == Outcome::TimedOut);
        assert_eq!(polls, 3);
        assert_eq!(sleeps, vec![secs(1), secs(1)]);
    }

    #[test]
    fn sleep_is_clamped_to_remaining_time() {
        let (outcome, polls, sleeps) = wait_while_pending(secs(1), secs(10));
        assert!(outcome == Outcome::TimedOut);
        assert_eq!(polls, 2);
        assert_eq!(sleeps, vec![secs(1)]);
    }
}
