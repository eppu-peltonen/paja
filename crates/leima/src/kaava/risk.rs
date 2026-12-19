//! Which paths the standard's lists name: a change touching a high-risk path is reviewed by
//! two, and one touching a boundary path waits for the person.

/// Whether a changed path is high risk: it starts with one of `prefixes`, or, for a prefix
/// that is a single name (`.cargo/`, `CLAUDE.md`), any directory or file in it is that name,
/// or that name with an extension (`rust-toolchain.toml`), in any letter case, since nested
/// configuration counts as much as the top level.
pub fn is_high_risk(path: &str, prefixes: &[String]) -> bool {
    prefixes.iter().any(|prefix| {
        path.to_lowercase().starts_with(&prefix.to_lowercase())
            || path.split('/').any(|part| names_part(prefix, part))
    })
}

/// Whether `prefix` is a single name that `part`, one directory or file name, is at any depth.
pub fn names_part(prefix: &str, part: &str) -> bool {
    let (name, part) = (
        prefix.trim_end_matches('/').to_lowercase(),
        part.to_lowercase(),
    );
    !name.contains('/') && (part == name || part.starts_with(&format!("{name}.")))
}

/// The safety boundary paths among `paths`, the files a change touches: each that an entry of
/// `list` (the boundary file's lines) names, matched as a high-risk path is. A change that
/// touches any lands only once the person approves it.
pub fn boundary_touched(paths: &[impl AsRef<str>], list: &[String]) -> Vec<String> {
    paths
        .iter()
        .map(AsRef::as_ref)
        .filter(|path| is_high_risk(path, list))
        .map(str::to_string)
        .collect()
}
