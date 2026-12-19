//! End-to-end: drive the real `leima hook` with tool calls on stdin.

// A test runs programs directly; only the code must use `platform::command` (clippy.toml).
#![allow(clippy::disallowed_methods)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// `path` (`/w/...`) as an absolute path on this platform: on a drive on Windows.
fn w(path: &str) -> String {
    if cfg!(windows) {
        format!("C:{}", path.replace('/', "\\"))
    } else {
        path.to_string()
    }
}

/// Run `leima hook <args>` with `input` on stdin; returns its exit code and stderr.
fn hook(args: &[&str], input: &str) -> (Option<i32>, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_leima"))
        .arg("hook")
        .args(args)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn leima_hook_blocks_a_push_and_allows_local_git() {
    let (root, home) = (w("/w/env"), w("/w/home"));
    let args = ["--root", &root, "--home", &home, "--programs", "cargo,"];
    let (blocked, build) = leima::hook::self_test_inputs(Path::new(&root), false, &[]);
    for input in &blocked {
        let (code, why) = hook(&args, input);
        assert_eq!(code, Some(2), "{input}: {why}");
        assert!(why.contains("git push"), "{why}");
    }
    let (code, why) = hook(&args, &build);
    assert_eq!(code, Some(0), "{why}");
    // Without its bounds it fails closed.
    let (code, why) = hook(&[], &build);
    assert_eq!(code, Some(2), "{why}");
    assert!(why.contains("--root"), "{why}");
}

#[test]
fn leima_hook_leaves_the_stop_hook_to_paja() {
    let (code, why) = hook(&["--stop", &w("/w/stop.json")], "{}");
    assert_eq!(code, Some(1), "{why}");
    assert!(why.contains("paja hook --stop"), "{why}");
}
