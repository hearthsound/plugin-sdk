//! Lyrics suite: lyric lookup for a known track.
//!
//! A lyrics provider answers with documents (each with text) or flags the
//! track as instrumental, or reports `not-found`, `unavailable` or
//! `rate-limited` for a track it does not serve.

use serde_json::{Value, json};

use super::Report;
use super::helpers::{Reply, call, error_name, field};
use crate::run::Session;

/// Runs the lyrics checks in order.
///
/// # Parameters
///
/// - `session`: the open component on the mock host.
/// - `report`: the report the checks are recorded in.
pub(super) fn run(session: &mut Session, report: &mut Report) {
    report.check("find-lyrics answers for a known track", || {
        let input = request("Hysteria", &["Muse"]);
        let reply = call(session, "lyrics", "find-lyrics", Some(input))?;
        match reply {
            Reply::Ok(value) => {
                let documents = field(&value, "documents")?;
                let instrumental = value
                    .get("instrumental")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| format!("answer has no boolean `instrumental`: {value}"))?;
                if instrumental && !documents.is_empty() {
                    return Err(format!(
                        "instrumental answer carries {} documents",
                        documents.len()
                    ));
                }
                for document in documents {
                    let text = document.get("text").and_then(Value::as_str).unwrap_or("");
                    if text.is_empty() {
                        return Err(format!("document has empty text: {document}"));
                    }
                }
                Ok(())
            }
            Reply::Err(error) => {
                let name = error_name(&error);
                if ["not_found", "unavailable", "rate_limited"].contains(&name.as_str()) {
                    Ok(())
                } else {
                    Err(format!("unexpected provider error `{name}`"))
                }
            }
        }
    });
    report.check(
        "find-lyrics with an empty title and no artists answers",
        || {
            let input = request("", &[]);
            let _ = call(session, "lyrics", "find-lyrics", Some(input))?;
            Ok(())
        },
    );
}

/// Builds a lyrics request with an album, a duration and no external ids.
fn request(title: &str, artists: &[&str]) -> Value {
    json!({
        "title": title,
        "artists": artists,
        "album": "Absolution",
        "duration_ms": 227000,
        "ids": [],
    })
}
