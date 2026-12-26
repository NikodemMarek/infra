use super::{payload, silenced, supervised, Observed, Stall, StallEvent, Stalled, MINUTE};
use crate::awake::{Suspension, Suspensions};
use crate::record::Record;

const NOW: f64 = 1_000_000.0;

fn ago(minutes: f64) -> f64 {
    NOW - minutes * MINUTE
}

fn stall(child: &Record, supervisor: &Record, seen: &Observed, now: f64) -> Option<Stalled> {
    super::stall(child, supervisor, seen, now, &Suspensions::default())
}

fn suspension(noticed_minutes_ago: f64, minutes: f64) -> Suspension {
    Suspension {
        noticed_at: ago(noticed_minutes_ago),
        length: minutes * MINUTE,
    }
}

fn suspended(noticed: &[Suspension]) -> Suspensions {
    Suspensions {
        noticed: noticed.to_vec(),
        ..Suspensions::default()
    }
}

fn busy_after(status_minutes: f64, noticed: &[Suspension]) -> Option<Stalled> {
    super::stall(
        &headless_open(status_minutes),
        &mate(),
        &seen(true),
        NOW,
        &suspended(noticed),
    )
}

#[test]
fn a_turn_mostly_spent_suspended_is_not_stalled() {
    assert_eq!(busy_after(300.0, &[suspension(1.0, 280.0)]), None);
}

#[test]
fn a_turn_with_45_awake_minutes_reports_awake_minutes() {
    let suspensions = suspended(&[suspension(20.0, 100.0), suspension(1.0, 10.0)]);
    let stalled = busy_after(155.0, &suspensions.noticed);
    assert_eq!(stalled, Some(busy(155.0)));
    let event = payload("child", &busy(155.0), NOW, &suspensions).unwrap();
    let event: StallEvent = serde_json::from_str(&event).unwrap();
    assert_eq!(event.minutes, 45);
}

#[test]
fn a_suspension_noticed_before_the_turn_does_not_count() {
    assert_eq!(
        busy_after(46.0, &[suspension(50.0, 300.0)]),
        Some(busy(46.0))
    );
}

#[test]
fn a_turn_begun_after_resume_counts_from_when_the_suspension_was_noticed() {
    assert_eq!(busy_after(50.0, &[suspension(40.0, 300.0)]), None);
    assert_eq!(
        busy_after(50.0, &[suspension(49.0, 300.0)]),
        Some(busy(50.0))
    );
}

#[test]
fn every_stall_ignores_suspended_time() {
    let suspensions = suspended(&[suspension(1.0, 30.0)]);
    let cases = [
        (interactive("waiting", Some(50.0)), seen(true)),
        (
            headless_closed(),
            Observed {
                oldest_queued: Some(ago(50.0)),
                ..seen(false)
            },
        ),
        (headless_closed(), unacked(None)),
    ];
    cases.iter().for_each(|(child, observed)| {
        assert_eq!(
            super::stall(child, &mate(), observed, NOW, &suspensions),
            None
        )
    });
}

fn stored(boot_id: &str, total_since_boot: f64) -> Suspensions {
    Suspensions {
        boot_id: boot_id.to_string(),
        total_since_boot,
        noticed: vec![suspension(60.0, 5.0)],
    }
}

#[test]
fn growth_of_the_suspended_total_is_recorded() {
    let updated = Suspensions::updated(Some(stored("a", 100.0)), "a", 700.0, NOW);
    assert_eq!(updated.total_since_boot, 700.0);
    assert_eq!(
        updated.noticed,
        vec![suspension(60.0, 5.0), suspension(0.0, 10.0)]
    );
}

#[test]
fn an_unchanged_total_records_nothing() {
    let updated = Suspensions::updated(Some(stored("a", 100.0)), "a", 100.5, NOW);
    assert_eq!(updated.noticed, vec![suspension(60.0, 5.0)]);
}

#[test]
fn on_a_new_boot_all_its_suspended_time_is_new() {
    let updated = Suspensions::updated(Some(stored("a", 5000.0)), "b", 120.0, NOW);
    assert_eq!(updated.boot_id, "b");
    assert_eq!(
        updated.noticed,
        vec![suspension(60.0, 5.0), suspension(0.0, 2.0)]
    );
}

#[test]
fn without_a_stored_state_the_total_is_the_baseline() {
    let updated = Suspensions::updated(None, "a", 700.0, NOW);
    assert_eq!(updated.total_since_boot, 700.0);
    assert_eq!(updated.noticed, vec![]);
}

#[test]
fn suspensions_older_than_the_records_are_dropped() {
    let eight_days = 8.0 * 24.0 * 60.0;
    let last = Suspensions {
        noticed: vec![suspension(eight_days, 5.0)],
        ..stored("a", 100.0)
    };
    let updated = Suspensions::updated(Some(last), "a", 100.0, NOW);
    assert_eq!(updated.noticed, vec![]);
}

fn text(value: &str) -> Option<String> {
    Some(value.to_string())
}

fn mate() -> Record {
    Record {
        kind: text("mate"),
        ..Record::default()
    }
}

fn task() -> Record {
    Record {
        kind: text("task"),
        ..Record::default()
    }
}

fn headless_open(minutes: f64) -> Record {
    Record {
        kind: text("task"),
        headless: true,
        status: text("busy"),
        status_at: Some(ago(minutes)),
        turn_base: Some(4),
        result_seq: 4,
        ..Record::default()
    }
}

fn headless_closed() -> Record {
    Record {
        kind: text("task"),
        headless: true,
        status: text("idle"),
        turn_base: None,
        result_seq: 4,
        ..Record::default()
    }
}

fn interactive(status: &str, status_minutes: Option<f64>) -> Record {
    Record {
        kind: text("task"),
        status: text(status),
        status_at: status_minutes.map(ago),
        ..Record::default()
    }
}

fn seen(running: bool) -> Observed {
    Observed {
        running: Some(running),
        attached: false,
        oldest_queued: None,
        last_unacked: None,
    }
}

fn busy(minutes: f64) -> Stalled {
    Stalled {
        stall: Stall::Busy,
        since: ago(minutes),
        seq: None,
    }
}

fn waiting(minutes: f64) -> Stalled {
    Stalled {
        stall: Stall::Waiting,
        since: ago(minutes),
        seq: None,
    }
}

#[test]
fn headless_open_turn_running_for_46_minutes_is_busy() {
    assert_eq!(
        stall(&headless_open(46.0), &mate(), &seen(true), NOW),
        Some(busy(46.0))
    );
}

#[test]
fn headless_open_turn_running_for_44_minutes_is_not_stalled() {
    assert_eq!(stall(&headless_open(44.0), &mate(), &seen(true), NOW), None);
}

#[test]
fn exactly_45_minutes_counts_as_old() {
    assert_eq!(
        stall(&headless_open(45.0), &mate(), &seen(true), NOW),
        Some(busy(45.0))
    );
}

#[test]
fn running_headless_with_a_closed_turn_is_not_busy() {
    let child = Record {
        status_at: Some(ago(60.0)),
        ..headless_closed()
    };
    assert_eq!(stall(&child, &mate(), &seen(true), NOW), None);
}

#[test]
fn interactive_busy_for_50_minutes_is_busy() {
    assert_eq!(
        stall(&interactive("busy", Some(50.0)), &mate(), &seen(true), NOW),
        Some(busy(50.0))
    );
}

#[test]
fn interactive_waiting_for_50_minutes_is_waiting() {
    assert_eq!(
        stall(
            &interactive("waiting", Some(50.0)),
            &mate(),
            &seen(true),
            NOW
        ),
        Some(waiting(50.0))
    );
}

#[test]
fn interactive_waiting_for_44_minutes_is_not_stalled() {
    assert_eq!(
        stall(
            &interactive("waiting", Some(44.0)),
            &mate(),
            &seen(true),
            NOW
        ),
        None
    );
}

#[test]
fn headless_waiting_is_not_waiting() {
    let child = Record {
        status: text("waiting"),
        status_at: Some(ago(50.0)),
        ..headless_closed()
    };
    assert_eq!(stall(&child, &mate(), &seen(true), NOW), None);
}

#[test]
fn interactive_busy_not_running_is_not_stalled() {
    assert_eq!(
        stall(&interactive("busy", Some(50.0)), &mate(), &seen(false), NOW),
        None
    );
}

#[test]
fn old_queue_entry_while_the_unit_is_active_is_not_queued() {
    let observed = Observed {
        oldest_queued: Some(ago(50.0)),
        ..seen(true)
    };
    assert_eq!(stall(&headless_closed(), &mate(), &observed, NOW), None);
}

#[test]
fn attached_interactive_is_not_stalled() {
    let observed = Observed {
        attached: true,
        ..seen(true)
    };
    assert_eq!(
        stall(&interactive("busy", Some(50.0)), &mate(), &observed, NOW),
        None
    );
}

#[test]
fn idle_interactive_is_not_stalled() {
    assert_eq!(
        stall(&interactive("idle", Some(50.0)), &mate(), &seen(true), NOW),
        None
    );
}

#[test]
fn interactive_without_status_at_is_never_busy() {
    assert_eq!(
        stall(&interactive("busy", None), &mate(), &seen(true), NOW),
        None
    );
}

#[test]
fn unknown_running_is_not_stalled() {
    let observed = Observed {
        running: None,
        ..seen(true)
    };
    assert_eq!(stall(&headless_open(60.0), &mate(), &observed, NOW), None);
}

#[test]
fn old_queue_entry_on_a_stopped_headless_child_is_queued() {
    let observed = Observed {
        oldest_queued: Some(ago(50.0)),
        ..seen(false)
    };
    assert_eq!(
        stall(&headless_closed(), &mate(), &observed, NOW),
        Some(Stalled {
            stall: Stall::Queued,
            since: ago(50.0),
            seq: None
        })
    );
}

#[test]
fn recent_queue_entry_is_not_stalled() {
    let observed = Observed {
        oldest_queued: Some(ago(10.0)),
        ..seen(false)
    };
    assert_eq!(stall(&headless_closed(), &mate(), &observed, NOW), None);
}

#[test]
fn old_queue_entry_with_an_open_turn_is_not_queued() {
    let observed = Observed {
        oldest_queued: Some(ago(50.0)),
        ..seen(false)
    };
    assert_eq!(stall(&headless_open(1.0), &mate(), &observed, NOW), None);
}

fn limited(record: Record, minutes: f64) -> Record {
    Record {
        status: text("limited"),
        status_at: Some(ago(minutes)),
        ..record
    }
}

#[test]
fn interactive_limited_is_never_stalled() {
    let child = limited(interactive("busy", None), 50.0);
    assert_eq!(stall(&child, &mate(), &seen(true), NOW), None);
}

fn unacked(queued_minutes: Option<f64>) -> Observed {
    Observed {
        oldest_queued: queued_minutes.map(ago),
        last_unacked: Some((3, ago(50.0))),
        ..seen(false)
    }
}

fn unhandled() -> Stalled {
    Stalled {
        stall: Stall::Unhandled,
        since: ago(50.0),
        seq: Some(3),
    }
}

#[test]
fn old_unacked_result_under_a_mate_is_unhandled() {
    assert_eq!(
        stall(&headless_closed(), &mate(), &unacked(None), NOW),
        Some(unhandled())
    );
}

#[test]
fn old_unacked_result_of_a_non_worker_under_a_task_supervisor_is_not_stalled() {
    assert_eq!(
        stall(&headless_closed(), &task(), &unacked(None), NOW),
        None
    );
}

#[test]
fn old_unacked_result_of_a_worker_under_a_task_supervisor_is_unhandled() {
    let worker = Record {
        agent: text("coder"),
        ..headless_closed()
    };
    assert_eq!(
        stall(&worker, &task(), &unacked(None), NOW),
        Some(unhandled())
    );
}

#[test]
fn queued_message_hides_an_unhandled_result() {
    assert_eq!(
        stall(&headless_closed(), &mate(), &unacked(Some(10.0)), NOW),
        None
    );
}

#[test]
fn done_reaped_or_taken_child_is_not_stalled() {
    let children = [
        Record {
            status: text("done"),
            ..headless_open(60.0)
        },
        Record {
            reaped: Some(1.0),
            ..headless_open(60.0)
        },
        Record {
            taken: Some(1.0),
            ..headless_open(60.0)
        },
    ];
    children
        .iter()
        .for_each(|child| assert!(silenced(child, &mate(), NOW)));
}

#[test]
fn done_or_reaped_supervisor_is_not_stalled() {
    let supervisors = [
        Record {
            status: text("done"),
            ..mate()
        },
        Record {
            reaped: Some(1.0),
            ..mate()
        },
    ];
    supervisors
        .iter()
        .for_each(|s| assert!(silenced(&headless_open(60.0), s, NOW)));
}

#[test]
fn a_recent_report_silences_and_an_old_one_does_not() {
    let reported = |minutes: f64| Record {
        stall_reported: Some(ago(minutes)),
        ..headless_open(60.0)
    };
    assert!(silenced(&reported(30.0), &mate(), NOW));
    assert!(!silenced(&reported(61.0), &mate(), NOW));
}

#[test]
fn a_live_child_is_not_silenced() {
    assert!(!silenced(&headless_open(60.0), &mate(), NOW));
}

#[test]
fn self_reporting_and_missing_supervisor_records_are_skipped() {
    let reporting = |to: &str| Record {
        reports_to: text(to),
        ..headless_open(60.0)
    };
    let all = vec![
        ("A".to_string(), reporting("A")),
        ("B".to_string(), reporting("nobody")),
        ("C".to_string(), reporting("M")),
        ("M".to_string(), mate()),
    ];
    let names: Vec<&str> = supervised(&all, NOW)
        .into_iter()
        .map(|(name, _, _)| name)
        .collect();
    assert_eq!(names, vec!["C"]);
}
