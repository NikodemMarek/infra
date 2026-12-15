use crate::ask;
use crate::server::{Cell, Note, Submission};
use crate::store::{oneline, Meta};

pub fn render(origin: &str, id: &str, revision: u64, meta: &Meta, feedback: &Submission) -> String {
    let path = oneline(&meta.path);
    let (location, next) = if ask::is_ask(&meta.path) {
        (
            format!("r{revision}, questions page"),
            "These are answers to questions you asked with plan-review ask (key <id>, or <id>.text for typed text); answered questions left the page, the rest stay open. Withdraw a question answered elsewhere with plan-review ask --remove <id>.".to_string(),
        )
    } else {
        (
            format!("r{revision} of {path}"),
            format!(
                "Revise, then edit {path} and run plan-review publish again for the next revision."
            ),
        )
    };
    let mut lines = vec![
        format!(
            "Feedback from the user on plan review \"{}\" ({location}), sent from the plan-review page.",
            oneline(&meta.title)
        ),
        format!("Full feedback: curl -s {origin}/api/feedback/{id}/{revision} | jq -r .text"),
        next,
    ];
    if !feedback.notes.is_empty() {
        lines.push("Notes:".to_string());
        lines.extend(
            feedback
                .notes
                .iter()
                .map(|note| format!("- [{}] {}", target(note), oneline(&note.text))),
        );
    }
    if !feedback.answers.is_empty() {
        let answers: Vec<String> = feedback
            .answers
            .iter()
            .map(|(key, value)| match feedback.labels.get(key) {
                Some(label) => format!("{} ({})={}", oneline(key), oneline(label), oneline(value)),
                None => format!("{}={}", oneline(key), oneline(value)),
            })
            .collect();
        lines.push(format!(
            "Page answers (chosen by the user): {}",
            answers.join(", ")
        ));
    }
    let message = message_lines(&feedback.message);
    if !message.is_empty() {
        lines.push("Message typed by the user:".to_string());
        lines.extend(message);
    }
    lines.join("\n")
}

fn target(note: &Note) -> String {
    let selector = oneline(&note.selector);
    let excerpt = oneline(&note.excerpt);
    match &note.cell {
        Some(Cell { table, row, col }) => format!(
            "table \"{}\" row \"{}\" col \"{}\"",
            oneline(table),
            oneline(row),
            oneline(col)
        ),
        None if !excerpt.is_empty() => format!("{selector} \"{excerpt}\""),
        None => selector,
    }
}

fn message_lines(message: &str) -> Vec<String> {
    let message: String = message
        .replace("\r\n", "\n")
        .replace(['\r', '\u{2028}', '\u{2029}', '\u{85}'], "\n")
        .chars()
        .filter(|&c| c == '\n' || c == '\t' || !c.is_control())
        .collect();
    let message = message.trim_end_matches('\n');
    if message.trim().is_empty() {
        return vec![];
    }
    message
        .split('\n')
        .map(|line| match line {
            "" => "  >".to_string(),
            _ => format!("  > {line}"),
        })
        .collect()
}
