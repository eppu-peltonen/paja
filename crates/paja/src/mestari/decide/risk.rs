//! Which tier a change is reviewed at: whether a path it touches is high risk.

/// Whether a changed path is high risk: it starts with one of `prefixes`, or, for a prefix
/// that is a single name (`.cargo/`, `CLAUDE.md`), any directory or file in it is that name,
/// or that name with an extension (`rust-toolchain.toml`), in any letter case, since nested
/// configuration counts as much as the top level.
pub(crate) fn is_high_risk(path: &str, prefixes: &[String]) -> bool {
    prefixes.iter().any(|prefix| {
        path.to_lowercase().starts_with(&prefix.to_lowercase())
            || path.split('/').any(|part| names_part(prefix, part))
    })
}

/// Whether `prefix` is a single name that `part`, one directory or file name, is at any depth.
pub(crate) fn names_part(prefix: &str, part: &str) -> bool {
    let (name, part) = (
        prefix.trim_end_matches('/').to_lowercase(),
        part.to_lowercase(),
    );
    !name.contains('/') && (part == name || part.starts_with(&format!("{name}.")))
}
