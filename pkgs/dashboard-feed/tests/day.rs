use dashboard_feed::snapshot::{join, Day, Input, TmItem};
use serde_json::json;

const NOON_2026_12_20_UTC: u64 = 1_797_768_000;
const MIDNIGHT_2026_12_20_UTC: u64 = 1_797_724_800;

fn use_utc() {
    std::env::set_var("TZ", "UTC");
}

#[test]
fn local_day_in_utc_has_padded_date_and_midnight_start() {
    use_utc();
    assert_eq!(
        Day::local(NOON_2026_12_20_UTC),
        Day {
            date: "2026-12-20".to_string(),
            start: MIDNIGHT_2026_12_20_UTC,
        }
    );
}

#[test]
fn local_day_pads_single_digit_month_and_day() {
    use_utc();
    assert_eq!(Day::local(1_767_657_600).date, "2026-01-06");
}

#[test]
fn todo_done_on_the_local_date_lands_in_done_todos() {
    use_utc();
    let today = Day::local(NOON_2026_12_20_UTC);
    let item = |line: u64, done_on: &str| -> TmItem {
        serde_json::from_value(json!({
            "line": line, "status": "done", "description": "x", "done_on": done_on
        }))
        .unwrap()
    };
    let snap = join(
        NOON_2026_12_20_UTC,
        &today,
        Input {
            todos: vec![item(1, "2026-12-20"), item(2, "2026-12-19")],
            ..Input::default()
        },
    );
    let value = serde_json::to_value(snap).unwrap();
    assert_eq!(value["done_todos"].as_array().unwrap().len(), 1);
    assert_eq!(value["done_todos"][0]["line"], 1);
}
