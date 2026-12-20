use super::{choose, leave, take, Choice, Harness, Ticket, LIFETIME_SECS};

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| w.to_string()).collect()
}

fn ticket(session: &str, words: &[&str], at: u64) -> Ticket {
    Ticket {
        session: session.into(),
        harness: Harness::ClaudeCode,
        args: args(words),
        at,
    }
}

const APPROVE: &[&str] = &["review", "--approve"];

#[test]
fn one_match_is_taken_and_then_gone() {
    let tmp = tempfile::tempdir().unwrap();
    let mine = ticket("s1", APPROVE, 1000);
    leave(tmp.path(), &mine).unwrap();
    leave(
        tmp.path(),
        &ticket("s2", &["review", "--changes", "x"], 1000),
    )
    .unwrap();
    assert_eq!(take(tmp.path(), &args(APPROVE), 1010).unwrap(), mine);
    let again = take(tmp.path(), &args(APPROVE), 1010).unwrap_err();
    assert!(format!("{again:#}").contains("no ticket"), "{again:#}");
}

#[test]
fn none_is_refused_with_what_to_do() {
    let tmp = tempfile::tempdir().unwrap();
    let err = take(tmp.path(), &args(APPROVE), 1000).unwrap_err();
    assert!(format!("{err:#}").contains("run it again"), "{err:#}");
    assert_eq!(choose(&[], &args(APPROVE), 1000), Choice::Missing);
}

#[test]
fn two_at_once_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    leave(tmp.path(), &ticket("s1", APPROVE, 1000)).unwrap();
    leave(tmp.path(), &ticket("s2", APPROVE, 1001)).unwrap();
    let err = take(tmp.path(), &args(APPROVE), 1002).unwrap_err();
    assert!(format!("{err:#}").contains("2 sessions"), "{err:#}");
}

#[test]
fn one_too_old_is_not_taken() {
    let old = [ticket("s1", APPROVE, 1000)];
    let late = 1000 + LIFETIME_SECS;
    assert_eq!(choose(&old, &args(APPROVE), late), Choice::Missing);
    assert_eq!(choose(&old, &args(APPROVE), late - 1), Choice::Take(0));
    // One from the future is no one's either.
    assert_eq!(choose(&old, &args(APPROVE), 999), Choice::Missing);
    let tmp = tempfile::tempdir().unwrap();
    leave(tmp.path(), &old[0]).unwrap();
    assert!(take(tmp.path(), &args(APPROVE), late).is_err());
    let left = std::fs::read_dir(tmp.path().join("leima").join("tickets")).unwrap();
    assert_eq!(left.count(), 0, "a stale ticket is cleared");
}

#[test]
fn makers_follow_the_harness() {
    assert_eq!(Harness::ClaudeCode.maker(), super::Maker::Anthropic);
    assert_eq!(Harness::Codex.maker(), super::Maker::OpenAI);
}
