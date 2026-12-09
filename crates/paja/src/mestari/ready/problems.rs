//! The check for a problem agents keep reporting with their environment.

use super::{ok, warning, Check, Name, Part};
use crate::home::Home;

const PROBLEMS: Name = (Part::Mestari, "reported problems");

/// A warning that quotes each problem two or more runs reported in the last week, so it is
/// fixed once instead of costing every run.
pub(super) fn repeated_problems(home: &Home) -> Check {
    let events = match home.events().read_all() {
        Ok(events) => events,
        Err(err) => {
            let fix = format!("check {}", home.root().display());
            return warning(PROBLEMS, format!("couldn't check: {err:#}"), fix);
        }
    };
    let repeated = crate::mestari::problems::repeated(&events, crate::events::now_ms());
    if repeated.is_empty() {
        return ok(
            PROBLEMS,
            "no problem was reported by two runs in the last week",
        );
    }
    let quoted: Vec<String> = repeated
        .iter()
        .map(|(text, runs)| format!("{runs} runs reported {text:?}"))
        .collect();
    warning(
        PROBLEMS,
        format!(
            "agents keep reporting the same problem with their environment: {}",
            quoted.join("; ")
        ),
        "fix what the report names (install the program, fix the check or the file), then run \
         again; `paja work record <number>` shows each report under its step",
    )
}
