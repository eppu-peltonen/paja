//! Which `sbx` sandbox a repository's agents and checks run in: one per repository, since a
//! sandbox's mounts are fixed when it is made and one repository's sandbox can't reach another's
//! git data.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::super::{sandbox_name, script_hash, NAME};

/// The sandbox for the repository whose git data is `git_dir`, which `mounts` must reach.
/// `PAJA_SBX_NAME` decides when it is set. Otherwise the shared `paja` sandbox, when `listed`
/// (`sbx ls --json`, or None when that failed) shows it reaches every mount, as one made before
/// sandboxes were per repository does for its repository; else the repository's own
/// ([`for_repository`]).
pub(super) fn choose(listed: Option<&str>, mounts: &[PathBuf], git_dir: &Path) -> String {
    let chosen = sandbox_name();
    if chosen != NAME {
        return chosen;
    }
    if listed.is_some_and(|text| reaches(text, NAME, mounts)) {
        return NAME.to_string();
    }
    for_repository(git_dir)
}

/// `paja-<folder>-<hash>`: the repository's folder name, in the letters, digits and `-` a
/// sandbox name allows, and a hash of the whole path, so two folders of one name differ.
pub(super) fn for_repository(git_dir: &Path) -> String {
    let folder = if git_dir.file_name().is_some_and(|n| n == ".git") {
        git_dir.parent().unwrap_or(git_dir)
    } else {
        git_dir
    };
    let raw = folder
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let mut short = String::new();
    for c in raw.chars() {
        let c = if c.is_ascii_alphanumeric() { c } else { '-' };
        if !(c == '-' && (short.is_empty() || short.ends_with('-'))) {
            short.push(c);
        }
        if short.len() >= 24 {
            break;
        }
    }
    let short = short.trim_end_matches('-');
    let hash = &script_hash(&spelled(git_dir))[..8];
    if short.is_empty() {
        format!("{NAME}-{hash}")
    } else {
        format!("{NAME}-{short}-{hash}")
    }
}

/// Whether the sandbox `name` in `listed` (`sbx ls --json`) has every one of `mounts` among its
/// workspaces.
fn reaches(listed: &str, name: &str, mounts: &[PathBuf]) -> bool {
    let Ok(Value::Array(all)) = serde_json::from_str::<Value>(listed) else {
        return false;
    };
    let Some(sandbox) = all.iter().find(|s| s["name"].as_str() == Some(name)) else {
        return false;
    };
    let workspaces: Vec<String> = sandbox["workspaces"]
        .as_array()
        .map(|w| w.iter().filter_map(Value::as_str).map(same_path).collect())
        .unwrap_or_default();
    mounts
        .iter()
        .all(|m| workspaces.contains(&same_path(&spelled(m))))
}

fn spelled(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// `path` as compared: slashes one way, no trailing one, and on Windows, whose paths ignore
/// case, lower-cased.
fn same_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    let path = path.trim_end_matches('/');
    if cfg!(windows) {
        path.to_lowercase()
    } else {
        path.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repository_gets_a_sandbox_named_for_its_folder_and_path() {
        let a = for_repository(Path::new("/c/Projektit/sääasema/.git"));
        assert!(a.starts_with("paja-s-asema-"), "{a}");
        assert_eq!(a, for_repository(Path::new("/c/Projektit/sääasema/.git")));
        assert_ne!(a, for_repository(Path::new("/d/other/sääasema/.git")));
        let odd = for_repository(Path::new("/x/My Repo.v2!/.git"));
        assert!(odd.starts_with("paja-my-repo-v2-"), "{odd}");
        for name in [&a, &odd, &for_repository(Path::new("/x/---/.git"))] {
            assert!(
                name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !name.contains("--"),
                "{name}"
            );
        }
        let bare = for_repository(Path::new("/srv/repo.git"));
        assert!(bare.starts_with("paja-repo-git-"), "{bare}");
    }

    #[test]
    fn the_shared_sandbox_is_kept_only_while_it_reaches_every_mount() {
        let listed = r#"[
          {"name": "other", "workspaces": ["/home/p/.paja/envs", "/w/b/.git"]},
          {"name": "paja", "workspaces": ["/home/p/.paja/envs/", "/w/a/.git"]}
        ]"#;
        let envs = PathBuf::from("/home/p/.paja/envs");
        let a = [envs.clone(), PathBuf::from("/w/a/.git")];
        let b = [envs, PathBuf::from("/w/b/.git")];
        assert!(reaches(listed, NAME, &a));
        assert!(!reaches(listed, NAME, &b));
        assert!(!reaches("not json", NAME, &a));
        assert!(!reaches("[]", NAME, &a));
        // Without PAJA_SBX_NAME (the smoke tests set it, not these), `b` gets its own.
        if sandbox_name() == NAME {
            assert_eq!(choose(Some(listed), &a, Path::new("/w/a/.git")), NAME);
            let own = choose(Some(listed), &b, Path::new("/w/b/.git"));
            assert_eq!(own, for_repository(Path::new("/w/b/.git")));
            assert_eq!(
                choose(None, &a, Path::new("/w/a/.git")),
                for_repository(Path::new("/w/a/.git"))
            );
        }
    }
}
