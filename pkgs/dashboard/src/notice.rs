use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::client::{self, api_error};
use crate::store::{review_ref, ReviewRef};

#[derive(Serialize, Deserialize)]
struct SessionMessage {
    to: String,
    text: String,
}

pub fn notice(event: &str) -> Result<Option<String>, String> {
    let fields: Map<String, Value> =
        serde_json::from_str(event).map_err(|_| "the event is not a JSON object")?;
    if fields.get("type").and_then(Value::as_str) != Some("review.submitted") {
        return Ok(None);
    }
    let Some(ReviewRef {
        review: id,
        revision,
    }) = review_ref(event)?
    else {
        return Ok(None);
    };
    let (status, body) = client::request("GET", &format!("/api/feedback/{id}/{revision}"), b"")?;
    match status {
        200 => {}
        404 => return Ok(None),
        _ => return Err(api_error(status, &body)),
    }
    let feedback: SessionMessage = serde_json::from_slice(&body)
        .map_err(|e| format!("the dashboard server sent a malformed answer: {e}"))?;
    serde_json::to_string(&feedback)
        .map(Some)
        .map_err(|e| e.to_string())
}
