//! Owns the progress lines `paja run` writes on stderr, and how a time is shown in them.
//!
//! Used by: `mod` (which re-exports it for `pool`, `publish` and `resume`), `agent`, `arbiter`,
//! `land`, `records`, `triage`, and `init`, whose lines Paja Desk's New project hears through
//! `listening`.

/// Tell the person watching what `paja run` is doing now: one line on stderr, so stdout keeps
/// its one JSON value per item. A long step says so, since silence reads as broken.
/// Text from outside (an issue title, a verdict) can carry terminal escapes or line breaks
/// that would fake or rewrite earlier lines, so control characters become spaces and a long
/// message is cut.
pub fn progress(message: &str) {
    use std::io::Write;
    let line = shown_line(message);
    // A closed stderr must never abort a run halfway, for example between merge and record.
    let _ = writeln!(std::io::stderr(), "paja: {line}");
    LISTENER.with(|listener| {
        if let Some(listener) = listener.borrow().as_ref() {
            listener(&line);
        }
    });
}

type Listener = std::rc::Rc<dyn Fn(&str)>;

std::thread_local! {
    /// Who else hears this thread's progress lines, besides stderr: see [`listening`].
    static LISTENER: std::cell::RefCell<Option<Listener>> = const { std::cell::RefCell::new(None) };
}

/// Run `call`, handing `listener` each progress line it writes on this thread, as stderr shows
/// it (terminal-safe, without the `paja: ` prefix), for a window that has no stderr to read.
/// Stderr still gets every line; lines from threads `call` starts are not heard.
pub fn listening<T>(listener: impl Fn(&str) + 'static, call: impl FnOnce() -> T) -> T {
    /// Puts back the listener that was there before, even when `call` panics.
    struct Restore(Option<Listener>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0.take();
            LISTENER.with(|listener| *listener.borrow_mut() = before);
        }
    }
    let before = LISTENER.with(|l| l.borrow_mut().replace(std::rc::Rc::new(listener)));
    let _restore = Restore(before);
    call()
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

    #[test]
    fn a_listener_hears_this_threads_lines_as_shown_until_its_call_ends() {
        let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let into = heard.clone();
        let answer = listening(
            move |line| into.borrow_mut().push(line.to_string()),
            || {
                progress("init: cloning\x1b[2K");
                std::thread::spawn(|| progress("elsewhere")).join().unwrap();
                42
            },
        );
        progress("after");
        assert_eq!(answer, 42);
        assert_eq!(*heard.borrow(), ["init: cloning [2K"]);
    }
}
