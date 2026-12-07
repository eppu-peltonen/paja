//! Desk's Huolto page: each axis's record (`paja --json huolto status`), a run of one axis
//! (`paja --json huolto --axis <slug>`) and an open problem closed by hand (`paja --json huolto
//! close`), each in the checkout Desk uses for the repository. The JSON is the CLI's.

use std::path::Path;

use paja::home::Home;
use serde_json::Value;

use crate::{checkout_of, error};

/// Each axis of `repo` with its open problems and last measures: [`paja::mestari::huolto_status`].
pub fn status_in(home: &Home, repo: &str, cwd: &Path) -> Value {
    checkout_of(home, repo, cwd)
        .and_then(|path| paja::mestari::huolto_status(home, &path, None))
        .and_then(|status| Ok(serde_json::to_value(status)?))
        .unwrap_or_else(error)
}

/// Run `repo`'s axis `axis` now: [`paja::mestari::huolto`], one agent session or more, so slow.
pub fn run_in(home: &Home, repo: &str, axis: &str, cwd: &Path) -> Value {
    checkout_of(home, repo, cwd)
        .and_then(|path| paja::mestari::huolto(home, &path, axis))
        .and_then(|survey| Ok(serde_json::to_value(survey)?))
        .unwrap_or_else(error)
}

/// Close `repo`'s open problem `id` with the person's `note`: [`paja::mestari::huolto_close`].
pub fn close_in(home: &Home, repo: &str, id: &str, note: &str, cwd: &Path) -> Value {
    checkout_of(home, repo, cwd)
        .and_then(|path| paja::mestari::huolto_close(home, &path, id, note))
        .and_then(|closed| Ok(serde_json::to_value(closed)?))
        .unwrap_or_else(error)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::tests::fake_gh;
    use serde_json::json;

    /// A home with a git checkout of acme/app (the fake `gh` names it so) and a run of its
    /// `design` axis: two problems found, the second seen again regressed and cited by #40.
    fn recorded(dir: &Path) -> (Home, std::path::PathBuf) {
        fake_gh();
        let home = Home::at(dir.join("home")).unwrap();
        let checkout = dir.join("app");
        std::fs::create_dir_all(&checkout).unwrap();
        let init = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&checkout)
            .status()
            .unwrap();
        assert!(init.success());
        let found = |id: &str, locus: &str| {
            json!({"repo": "acme/app", "axis": "design", "id": id, "class": "long-function",
                   "locus": locus, "summary": "too long", "rule": "6", "base": "b1"})
        };
        let ran = |base: &str, measure: f64, proposals: Value| {
            json!({"repo": "acme/app", "axis": "design", "base": base, "measure": measure,
                   "new": 2, "seen": 0, "gone": 0, "proposals": proposals})
        };
        let events = [
            ("huolto.found", found("design-1", "a.rs:1")),
            ("huolto.found", found("design-2", "b.rs:2")),
            (
                "huolto.ran",
                ran(
                    "b1",
                    2.0,
                    json!([{"kind": "fix", "title": "t", "number": 40,
                                    "problems": ["design-2"], "issue": {"state": "filed"}}]),
                ),
            ),
            (
                "huolto.seen",
                json!({"repo": "acme/app", "axis": "design", "id": "design-2", "base": "b2",
                       "regressed": true}),
            ),
            ("huolto.ran", ran("b2", 1.0, json!([]))),
        ];
        let lock = home.lock().unwrap();
        for (kind, data) in events {
            home.events().append(&lock, kind, data).unwrap();
        }
        (home, checkout)
    }

    #[test]
    fn the_page_gets_each_axis_with_its_measures_and_open_problems_regressed_first() {
        let dir = tempfile::tempdir().unwrap();
        let (home, checkout) = recorded(dir.path());
        let status = status_in(&home, "acme/app", &checkout);
        assert_eq!(status["repo"], "acme/app", "{status}");
        // No `.paja/huolto` on the default branch: the design axis alone.
        let axes = status["axes"].as_array().unwrap();
        assert_eq!(axes.len(), 1, "{status}");
        let design = &axes[0];
        assert_eq!(design["axis"], "design", "{status}");
        let measures: Vec<&Value> = design["measures"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| &m["measure"])
            .collect();
        assert_eq!(measures, [&json!(2.0), &json!(1.0)], "{status}");
        let open = design["open"].as_array().unwrap();
        let shown: Vec<(&Value, &Value, &Value)> = open
            .iter()
            .map(|p| (&p["id"], &p["regressed"], &p["issue"]))
            .collect();
        assert_eq!(
            shown,
            [
                (&json!("design-2"), &json!(true), &json!(40)),
                (&json!("design-1"), &json!(false), &Value::Null),
            ],
            "{status}"
        );
        assert!(open[0]["found_ms"].as_u64().unwrap() > 0, "{status}");
        assert_eq!(open[0]["found"], "b1", "{status}");
    }

    #[test]
    fn close_records_the_note_and_the_page_shows_one_problem_fewer() {
        let dir = tempfile::tempdir().unwrap();
        let (home, checkout) = recorded(dir.path());
        let refused = close_in(&home, "acme/app", "design-1", " ", &checkout);
        let cli = paja::mestari::huolto_close(&home, &checkout, "design-1", " ").unwrap_err();
        assert_eq!(refused, json!({ "error": format!("{cli:#}") }));
        let closed = close_in(&home, "acme/app", "design-1", "kept on purpose", &checkout);
        assert_eq!(
            closed,
            json!({"repo": "acme/app", "axis": "design", "id": "design-1",
                   "note": "kept on purpose"})
        );
        let status = status_in(&home, "acme/app", &checkout);
        let open = status["axes"][0]["open"].as_array().unwrap();
        assert_eq!(open.len(), 1, "{status}");
        assert_eq!(open[0]["id"], "design-2", "{status}");
    }

    #[test]
    fn a_run_that_cant_start_is_the_cores_error() {
        let dir = tempfile::tempdir().unwrap();
        let (home, checkout) = recorded(dir.path());
        // The checkout has no `origin` to fetch the default branch from. Git's own words name
        // the fetch's ref, which differs per call, so the core's context is what is compared.
        let ran = run_in(&home, "acme/app", "design", &checkout);
        let cli = paja::mestari::huolto(&home, &checkout, "design").unwrap_err();
        let error = ran["error"].as_str().unwrap_or_else(|| panic!("{ran}"));
        let context = |text: &str| text.split(": ").next().unwrap_or_default().to_string();
        assert_eq!(context(error), context(&format!("{cli:#}")), "{error}");
        assert!(error.starts_with("fetching origin/"), "{error}");
        let elsewhere = run_in(&home, "acme/other", "design", &checkout);
        let error = elsewhere["error"].as_str().unwrap();
        assert!(
            error.contains("doesn't know where acme/other is checked out"),
            "{error}"
        );
    }
}
