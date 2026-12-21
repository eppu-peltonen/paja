//! The shapes of a single word of a command the hook allows.

/// A package, target, test filter or lint name: nothing a shell or a program would read as a
/// path or an option.
pub(super) fn is_name(word: &str) -> bool {
    !word.is_empty()
        && !word.starts_with('-')
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-:,".contains(c))
}

/// A revision or a path, with nothing a shell would expand (`~` or `=` at the start).
pub(super) fn is_plain(word: &str) -> bool {
    !word.is_empty()
        && !word.starts_with(['-', '~', '='])
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-./:,+@^~".contains(c))
}

/// A shell variable assignment, `NAME=value`.
pub(super) fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}
