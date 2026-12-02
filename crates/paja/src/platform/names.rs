//! Path and pattern spellings the hook can't judge on Windows, where the file system reads some
//! of them differently from how they look.

/// Why the hook can't judge `text` as a path here, if it can't. On Windows the file system
/// reads some spellings differently from how they look: device and UNC paths (`\\?\`,
/// `\\server\share`), drive-relative paths (`C:foo`), paths rooted without a drive (`\x`,
/// which a tool may map to another drive or Git's own directory), names with a trailing dot
/// or space (`.git.` is `.git`), alternate data streams (`a:stream`), reserved device names (`NUL`, `COM1`) and characters
/// Windows forbids in names. All are refused rather than interpreted. `revisions` lifts only
/// the stream and trailing-dot rules, for git's revision forms (`HEAD:path`, `main..`). (8.3
/// short names such as `GIT~1` are the hook's to refuse, for protected names only.)
/// Nothing is refused on Unix.
pub fn path_problem(text: &str, revisions: bool) -> Option<String> {
    if !cfg!(windows) || text.is_empty() {
        return None;
    }
    let refuse = |why: &str| {
        Some(format!(
            "`{text}` {why}; give a plain path such as C:\\dir\\file or dir\\file"
        ))
    };
    let bytes = text.as_bytes();
    let sep = |b: u8| b == b'/' || b == b'\\';
    if sep(bytes[0]) && bytes.get(1).copied().is_some_and(sep) {
        return refuse("is a device or network path");
    }
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if drive && !bytes.get(2).copied().is_some_and(sep) {
        return refuse("is relative to a drive's current directory");
    }
    if sep(bytes[0]) {
        return refuse("is rooted without a drive letter");
    }
    let rest = if drive { &text[2..] } else { text };
    for name in rest.split(['/', '\\']).filter(|n| !n.is_empty()) {
        if name == "." || name == ".." {
            continue;
        }
        // In git's words `main..` is a range, not a name.
        let range = revisions && name.contains("..");
        if name.ends_with(['.', ' ']) && !range {
            return refuse("has a name ending in a dot or space, which Windows drops");
        }
        if name.contains(':') && !revisions {
            return refuse("names an alternate data stream");
        }
        if name.contains(['<', '>', '"', '|', '?', '*']) || name.chars().any(|c| c.is_control()) {
            return refuse("holds a character Windows doesn't allow in names");
        }
        let stem = name
            .split('.')
            .next()
            .unwrap_or(name)
            .trim_end()
            .to_ascii_uppercase();
        let chars: Vec<char> = stem.chars().collect();
        let reserved = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || (chars.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && (chars[3].is_ascii_digit() || "¹²³".contains(chars[3])));
        if reserved {
            return refuse("names a device");
        }
    }
    None
}

/// Why a search pattern (Glob's `pattern`, Grep's `glob`) can't be judged here, if it can't:
/// on Windows `\\` and `C:` would start a path the hook's `/` split doesn't see.
pub fn pattern_problem(pattern: &str) -> Option<String> {
    (cfg!(windows) && pattern.contains(['\\', ':'])).then(|| {
        format!(
            "the pattern `{pattern}` uses `\\` or a drive; write it with `/`, relative to the \
             worktree"
        )
    })
}
