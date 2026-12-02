//! Owns the progress lines `paja run` writes on stderr, and how a time is shown in them.
//!
//! Used by: `mod` (which re-exports it for `pool`, `publish` and `resume`), `agent`, `arbiter`,
//! `land`, `records`, `triage`.

/// Tell the person watching what `paja run` is doing now: one line on stderr, so stdout keeps
/// its one JSON value per item. A long step says so, since silence reads as broken.
/// Text from outside (an issue title, a verdict) can carry terminal escapes or line breaks
/// that would fake or rewrite earlier lines, so control characters become spaces and a long
/// message is cut.
pub fn progress(message: &str) {
    use std::io::Write;
    // A closed stderr must never abort a run halfway, for example between merge and record.
    let _ = writeln!(std::io::stderr(), "paja: {}", shown_line(message));
}

/// Characters that can break, reorder or hide text on a terminal: controls, line and
/// paragraph separators, bidi overrides and isolates, and zero-width marks.
fn unsafe_on_a_terminal(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00AD}'
                | '\u{061C}'
                | '\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{FEFF}'
                | '\u{FFF9}'..='\u{FFFB}'
        )
}

pub(super) fn shown_line(message: &str) -> String {
    const MAX: usize = 300;
    let mut line: String = message
        .chars()
        .map(|c| if unsafe_on_a_terminal(c) { ' ' } else { c })
        .take(MAX)
        .collect();
    if message.chars().count() > MAX {
        line.push_str("...");
    }
    line
}

/// A time in milliseconds since the epoch as `2026-11-27 18:30 UTC`.
pub fn format_utc(ms: u64) -> String {
    let secs = ms / 1000;
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // Days since 1970-01-01 to a calendar date (proleptic Gregorian).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        rest / 3600,
        rest % 3600 / 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_lines_cannot_carry_terminal_controls() {
        let line = shown_line("Fix\r\x1b[2Kpaja: landed #5\nnext\u{2028}\u{202E}x\u{2067}y");
        assert!(!line.chars().any(unsafe_on_a_terminal), "{line:?}");
        assert!(shown_line(&"x".repeat(1000)).chars().count() <= 303);
    }
}
