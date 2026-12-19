//! The path globs of the structure rules (and of `.paja/huolto`): from the top of the tree,
//! written with `/`; `*` and `?` within one folder, `**` for any number of folders.

/// Why `glob` is not a path from the top of the tree written with `/`, if it isn't.
pub fn invalid(glob: &str) -> Option<String> {
    (glob.starts_with('/')
        || glob.contains('\\')
        || glob.split('/').any(|p| matches!(p, "" | "." | "..")))
    .then(|| format!("`{glob}` is not a path from the top of the tree written with `/`"))
}

/// Whether `path` matches `glob`: `**` is any number of folders, `*` any characters within
/// one name and `?` one character.
pub fn matches(glob: &str, path: &str) -> bool {
    let glob: Vec<&str> = glob.split('/').collect();
    let path: Vec<&str> = path.split('/').collect();
    parts_match(&glob, &path)
}

fn parts_match(glob: &[&str], path: &[&str]) -> bool {
    match glob.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| parts_match(rest, &path[skip..])),
        Some((part, rest)) => path.split_first().is_some_and(|(name, names)| {
            let (part, name): (Vec<char>, Vec<char>) =
                (part.chars().collect(), name.chars().collect());
            name_matches(&part, &name) && parts_match(rest, names)
        }),
    }
}

fn name_matches(glob: &[char], name: &[char]) -> bool {
    match glob.split_first() {
        None => name.is_empty(),
        Some(('*', rest)) => (0..=name.len()).any(|skip| name_matches(rest, &name[skip..])),
        Some(('?', rest)) => !name.is_empty() && name_matches(rest, &name[1..]),
        Some((c, rest)) => name.first() == Some(c) && name_matches(rest, &name[1..]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_match_within_a_folder_and_across_folders() {
        assert!(matches("crates/paja/src/**", "crates/paja/src/main.rs"));
        assert!(matches(
            "crates/paja/src/**",
            "crates/paja/src/mestari/mod.rs"
        ));
        assert!(!matches("crates/paja/src/**", "crates/paja/tests/smoke.rs"));
        assert!(matches("desk/ui/*.js", "desk/ui/view.js"));
        assert!(!matches("desk/ui/*.js", "desk/ui/lib/view.js"));
        assert!(!matches("desk/ui/*.js", "desk/ui/view.json"));
        assert!(matches("**/*.rs", "a.rs") && matches("**/*.rs", "a/b/c.rs"));
        assert!(matches("src/?.rs", "src/ä.rs") && !matches("src/?.rs", "src/ab.rs"));
    }

    #[test]
    fn a_glob_is_a_path_from_the_top_of_the_tree() {
        assert_eq!(invalid("src/**"), None);
        for glob in ["/src/**", "src\\x.rs", "src//a", "./src", "src/../x"] {
            assert!(invalid(glob).is_some(), "{glob}");
        }
    }
}
