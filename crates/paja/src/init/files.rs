//! The standard's files `paja init` proposes in `.paja/`, as Leima writes them
//! (`leima::stacks::files`), from the stacks it found and their checks.

use leima::kaava::Folder;
use leima::stacks::files;

use super::table::Stack;
use super::Detected;

fn commands_of(d: &Detected) -> Vec<String> {
    d.checks.iter().map(|check| check.command.clone()).collect()
}

pub(super) fn checks_file(d: &Detected) -> String {
    files::checks_file(&commands_of(d))
}

/// The quick checks file, when a check is quick: with none, Paja's stop hook doesn't run.
pub(super) fn quick_file(d: &Detected) -> Option<String> {
    let checks = commands_of(d);
    (!files::quick(&checks).is_empty()).then(|| files::quick_file(&checks, Folder::Paja))
}

pub(super) fn commands_file(d: &Detected) -> String {
    files::commands_file(&d.commands)
}

/// Every stack's high-risk paths, then its protected names, so each protected name is high
/// risk too: in a sandbox, where the hook doesn't run, the reviewers guard those files.
pub(super) fn high_risk_file(stacks: &[Stack]) -> String {
    high_risk_listing(stacks, |_| true)
}

/// [`high_risk_file`] for a new project's skeleton, whose `files` (paths from its root) are
/// all there is: a stack's high-risk path no file in it matches is left out, so the list never
/// names what isn't there. Its protected names stay: they guard a file of that name made later.
pub(super) fn skeleton_high_risk_file(stacks: &[Stack], files: &[String]) -> String {
    // Matched as Paja matches a changed path against the high-risk list: one rule, Mestari's.
    high_risk_listing(stacks, |entry| {
        let entry = [entry.to_string()];
        files
            .iter()
            .any(|file| leima::kaava::is_high_risk(file, &entry))
    })
}

/// The high-risk text: each stack entry `keep` takes, then the protected names.
fn high_risk_listing(stacks: &[Stack], keep: impl Fn(&str) -> bool) -> String {
    let paths = stacks
        .iter()
        .flat_map(|s| s.high_risk.iter().filter(|p| keep(p)));
    let entries = paths.chain(stacks.iter().flat_map(|s| &s.protected));
    files::high_risk_file(Folder::Paja, entries.map(String::as_str))
}

/// Every stack's protected names, each once whatever its letter case.
pub(super) fn protected_file(stacks: &[Stack]) -> String {
    let names: Vec<String> = stacks.iter().flat_map(|s| s.protected.clone()).collect();
    files::protected_file(&names, Folder::Paja)
}

#[cfg(test)]
mod tests {
    use super::super::table::detect_stacks;
    use super::*;

    #[test]
    fn a_skeletons_high_risk_list_names_only_paths_it_has() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "{}").unwrap();
        let mut stacks = detect_stacks(dir.path());
        stacks[0].high_risk = vec![
            "Cargo.toml".into(),
            "Old.Solver/".into(),
            "src/Core/Core.csproj".into(),
            "Directory.Build.props".into(),
        ];
        let files = ["Cargo.toml".to_string(), "src/Core/Core.csproj".into()];
        let text = skeleton_high_risk_file(&stacks, &files);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.contains(&"Cargo.toml") && lines.contains(&"src/Core/Core.csproj"));
        assert!(!text.contains("Old.Solver") && !text.contains("Directory.Build.props"));
        // Protected names stay, there or not.
        assert!(lines.contains(&crate::hook::RUST_NAMES[0]), "{text}");
        assert!(high_risk_file(&stacks).contains("Old.Solver/"));

        // Kept as Mestari matches a path: a single name that names `Core.csproj`, and a prefix
        // in another letter case.
        stacks[0].high_risk = vec!["Core".into(), "src/core/".into(), "Old.Solver/".into()];
        let files = ["Core.csproj".to_string(), "src/Core/Core.csproj".into()];
        let text = skeleton_high_risk_file(&stacks, &files);
        let lines: Vec<&str> = text.lines().collect();
        assert!(
            lines.contains(&"Core") && lines.contains(&"src/core/"),
            "{text}"
        );
        assert!(!text.contains("Old.Solver"), "{text}");
    }
}
