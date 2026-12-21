//! Taito, the skill library in `plugin-leima/`, held to what the rest of Leima is: each skill's
//! front matter names it and says when to use it, every `leima` command it names exists in the
//! real binary, every "Next" line names a skill there is, and each skill the person starts is
//! marked so the model doesn't start it on its own. [`problems`] decides on the files' text;
//! the tests feed it the library as it is, and a broken copy for each of the four cases.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use leima::platform::command;

/// The skills the person starts, in the order the work goes.
const STARTED: [&str; 5] = ["setup", "plan", "build", "review", "land"];
/// The skills the model loads by itself.
const LOADED: [&str; 2] = ["writing-specs", "fixing-checks"];

fn library() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin-leima")
}

/// Each skill's `SKILL.md`, by its folder's name, its lines ending in `\n` alone: a Windows
/// checkout (`core.autocrlf`) ends them in `\r\n`, which the broken copies' edits wouldn't match.
fn skills() -> BTreeMap<String, String> {
    let mut skills = BTreeMap::new();
    for entry in std::fs::read_dir(library().join("skills")).unwrap() {
        let folder = entry.unwrap().path();
        let file = folder.join("SKILL.md");
        let text = std::fs::read_to_string(&file)
            .unwrap_or_else(|err| panic!("{}: {err}", file.display()));
        let name = folder.file_name().unwrap().to_string_lossy().into_owned();
        skills.insert(name, text.replace("\r\n", "\n"));
    }
    skills
}

/// The subcommands `leima --help` lists.
fn subcommands() -> Vec<String> {
    let out = command(env!("CARGO_BIN_EXE_leima"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let help = String::from_utf8(out.stdout).unwrap();
    let listed = help
        .lines()
        .skip_while(|line| !line.starts_with("Commands:"))
        .skip(1)
        .take_while(|line| line.starts_with("  "));
    let names: Vec<String> = listed
        .filter_map(|line| line.split_whitespace().next().map(str::to_string))
        .collect();
    assert!(names.iter().any(|n| n == "land"), "{help}");
    names
}

/// The front matter's fields: the `key: value` lines between the first two `---` lines.
fn front_matter(text: &str) -> BTreeMap<&str, &str> {
    let mut lines = text.lines();
    if lines.next() != Some("---") {
        return BTreeMap::new();
    }
    lines
        .take_while(|line| *line != "---")
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect()
}

/// The word after `leima` in each code span that starts with it: the subcommands a skill names.
fn named_subcommands(text: &str) -> Vec<&str> {
    text.split('`')
        .skip(1)
        .step_by(2)
        .filter_map(|span| {
            let mut words = span.split_whitespace();
            (words.next() == Some("leima"))
                .then(|| words.next())
                .flatten()
        })
        .collect()
}

/// The skills a "Next:" line names, each in a code span.
fn next_skills(text: &str) -> Vec<&str> {
    text.lines()
        .filter_map(|line| line.strip_prefix("Next:"))
        .flat_map(|line| line.split('`').skip(1).step_by(2))
        .collect()
}

/// What is wrong with `skills` (each `SKILL.md` by its folder) when the binary's subcommands
/// are `commands`; empty when nothing is.
fn problems(skills: &BTreeMap<String, String>, commands: &[String]) -> Vec<String> {
    let mut found = Vec::new();
    for (folder, text) in skills {
        let fields = front_matter(text);
        if fields.get("name").is_none_or(|name| name.is_empty()) {
            found.push(format!("{folder}: the front matter has no name"));
        }
        if fields.get("description").is_none_or(|d| d.is_empty()) {
            found.push(format!("{folder}: the front matter has no description"));
        }
        for name in named_subcommands(text) {
            if !commands.iter().any(|c| c == name) {
                found.push(format!(
                    "{folder}: names `leima {name}`, which leima doesn't have"
                ));
            }
        }
        for next in next_skills(text) {
            if !skills.contains_key(next) {
                found.push(format!("{folder}: its Next line names `{next}`, no skill"));
            }
        }
        if STARTED.contains(&folder.as_str()) {
            if fields.get("disable-model-invocation") != Some(&"true") {
                found.push(format!(
                    "{folder}: the person starts it, but it isn't marked \
                     `disable-model-invocation: true`"
                ));
            }
            if next_skills(text).is_empty() {
                found.push(format!(
                    "{folder}: it ends with no Next line naming a skill"
                ));
            }
        }
    }
    found
}

#[test]
fn the_library_holds() {
    let skills = skills();
    let names: Vec<&str> = skills.keys().map(String::as_str).collect();
    let mut want: Vec<&str> = STARTED.iter().chain(&LOADED).copied().collect();
    want.sort_unstable();
    assert_eq!(
        names, want,
        "plugin-leima/skills holds a skill folder per step"
    );
    for loaded in LOADED {
        let fields = front_matter(&skills[loaded]);
        assert_eq!(fields.get("user-invocable"), Some(&"false"), "{loaded}");
    }
    for (folder, text) in &skills {
        assert_eq!(front_matter(text).get("name"), Some(&folder.as_str()));
    }
    assert_eq!(problems(&skills, &subcommands()), Vec::<String>::new());
}

#[test]
fn the_marketplace_lists_the_library() {
    let root = library().join("..");
    let text = std::fs::read_to_string(root.join(".claude-plugin/marketplace.json")).unwrap();
    let market: serde_json::Value = serde_json::from_str(&text).unwrap();
    let listed = market["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .any(|plugin| plugin["name"] == "leima" && plugin["source"] == "./plugin-leima");
    assert!(listed, "{text}");
    let manifest = library().join(".claude-plugin/plugin.json");
    let plugin: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(manifest).unwrap()).unwrap();
    assert_eq!(plugin["name"], "leima");
}

/// The library with `skill`'s text changed by `edit`.
fn broken(skill: &str, edit: impl Fn(&str) -> String) -> BTreeMap<String, String> {
    let mut skills = skills();
    let text = edit(&skills[skill]);
    assert_ne!(text, skills[skill], "the edit changed nothing in {skill}");
    skills.insert(skill.to_string(), text);
    skills
}

#[test]
fn each_case_is_found() {
    let commands = subcommands();
    let cases = [
        (
            broken("plan", |t| t.replacen("name: plan\n", "", 1)),
            "has no name",
        ),
        (
            broken("fixing-checks", |t| {
                let at = t.find("description:").unwrap();
                let end = at + t[at..].find('\n').unwrap() + 1;
                format!("{}{}", &t[..at], &t[end..])
            }),
            "has no description",
        ),
        (
            broken("land", |t| t.replace("`leima status`", "`leima state`")),
            "names `leima state`",
        ),
        (
            broken("build", |t| {
                t.replace("Next: `review`", "Next: `reviewing`")
            }),
            "names `reviewing`, no skill",
        ),
        (
            broken("review", |t| {
                t.replace("disable-model-invocation: true\n", "")
            }),
            "isn't marked",
        ),
    ];
    for (skills, want) in cases {
        let found = problems(&skills, &commands);
        assert!(
            found.iter().any(|p| p.contains(want)),
            "wanted a problem with {want:?}, got {found:?}"
        );
    }
}
