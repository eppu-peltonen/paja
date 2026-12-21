//! The tests' fake programs, such as `gh` and `claude`: a shell script, run as a program.

use std::path::{Path, PathBuf};

/// The script `body` as the program `name` in `dir`: on Unix the script itself, made
/// executable; on Windows a copy of the `leima_fake_tool` example beside it, which runs it.
pub fn program(dir: &Path, name: &str, body: &str) -> PathBuf {
    let script = dir.join(name);
    std::fs::write(&script, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script
    }
    #[cfg(windows)]
    {
        let tool = Path::new(env!("CARGO_BIN_EXE_leima"))
            .parent()
            .unwrap()
            .join("examples")
            .join("leima_fake_tool.exe");
        let exe = dir.join(format!("{name}.exe"));
        std::fs::copy(&tool, &exe).unwrap_or_else(|e| {
            panic!(
                "copying {} (run `cargo test -p leima`, which builds it): {e}",
                tool.display()
            )
        });
        exe
    }
}

/// `path` as a shell script can name it: with `/`, which Git Bash on Windows reads too.
pub fn slash(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}
