//! `paja init --new`: a new local git project with a walking skeleton for a stack.
//!
//! The skeleton is a minimal app with one passing test, a formatter and a linter, a workflow that
//! runs the checks on pull requests, and the `.paja/` files and `CLAUDE.md` that `paja init` writes
//! for the stack. For rust, node and python the templates are in the binary; any other stack gets
//! a skeleton an agent writes (see `generate`), and the first commit waits until its checks pass
//! here. Nothing reaches GitHub: the person creates the repository there and connects the project
//! to it with `paja init --connect` (see `connect`). `paja project make` makes a planned project
//! the same way, with the files its plan adds (see `make`).

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;

use super::*;

/// The stacks `--new` has a skeleton for.
pub const STACKS: [&str; 3] = ["rust", "node", "python"];

/// The branch a new project's first commit is on.
const DEFAULT_BRANCH: &str = "main";

/// What `paja init --new` was asked for.
#[derive(Debug, Clone)]
pub struct NewOptions {
    pub name: String,
    pub stack: String,
    /// Where to create it; `<name>` in the current directory when missing.
    pub dir: Option<PathBuf>,
}

/// What `paja init --new` did.
#[derive(Debug, Clone, Serialize)]
pub struct NewReport {
    /// The project's folder, an absolute path.
    pub directory: String,
    /// The stacks as given, joined with `, `.
    pub stack: String,
    /// Each stack, in the order given.
    pub stacks: Vec<String>,
    /// `built-in` (Paja's template for rust, node or python) or `generated` (an agent wrote it).
    pub skeleton: String,
    pub default_branch: String,
    /// The files of the first commit, relative to the directory.
    pub files: Vec<String>,
    pub checks: Vec<String>,
    pub next_steps: Vec<String>,
}

impl NewReport {
    /// What `paja init --new` prints without `--json`.
    pub fn text(&self) -> String {
        let text = format!(
            "made {} a git repository\nstack: {} ({} skeleton)\nchecks: {}\nwrote: {}\n\
             committed them on {}",
            self.directory,
            self.stack,
            self.skeleton,
            self.checks.join("; "),
            self.files.join(", "),
            self.default_branch
        );
        with_next_steps(text, &self.next_steps)
    }
}

/// What a planned project's first commit holds besides its skeleton (`paja project make`).
pub(super) struct Planned<'a> {
    /// The plan's summary, for `CLAUDE.md`'s "What this is".
    pub summary: &'a str,
    /// The summary fenced as inert data, for a generated skeleton's agent.
    pub brief: &'a str,
    /// The plan's file, which `CLAUDE.md` points to.
    pub plan_file: &'a str,
    /// The files the plan adds, its own among them: path in the repository and text.
    pub files: Vec<(&'a str, &'a str)>,
}

/// A skeleton file: its path in the repository, and its template (`{{name}}` and `{{crate}}`
/// are replaced).
type Template = (&'static str, &'static str);

const RUST: &[Template] = &[
    (
        "Cargo.toml",
        include_str!("../../templates/rust/Cargo.toml.tmpl"),
    ),
    (
        "src/main.rs",
        include_str!("../../templates/rust/main.rs.tmpl"),
    ),
    (
        "rustfmt.toml",
        include_str!("../../templates/rust/rustfmt.toml.tmpl"),
    ),
    (
        "clippy.toml",
        include_str!("../../templates/rust/clippy.toml.tmpl"),
    ),
    (
        ".gitignore",
        include_str!("../../templates/rust/gitignore.tmpl"),
    ),
];

const NODE: &[Template] = &[
    (
        "package.json",
        include_str!("../../templates/node/package.json.tmpl"),
    ),
    (
        "index.js",
        include_str!("../../templates/node/index.js.tmpl"),
    ),
    (
        "index.test.js",
        include_str!("../../templates/node/index.test.js.tmpl"),
    ),
    (
        "eslint.config.js",
        include_str!("../../templates/node/eslint.config.js.tmpl"),
    ),
    (
        ".prettierrc.json",
        include_str!("../../templates/node/prettierrc.json.tmpl"),
    ),
    (
        ".gitignore",
        include_str!("../../templates/node/gitignore.tmpl"),
    ),
];

const PYTHON: &[Template] = &[
    (
        "pyproject.toml",
        include_str!("../../templates/python/pyproject.toml.tmpl"),
    ),
    (
        "requirements.txt",
        include_str!("../../templates/python/requirements.txt.tmpl"),
    ),
    ("app.py", include_str!("../../templates/python/app.py.tmpl")),
    (
        "test_app.py",
        include_str!("../../templates/python/test_app.py.tmpl"),
    ),
    (
        ".gitignore",
        include_str!("../../templates/python/gitignore.tmpl"),
    ),
];

/// The `.paja/labels` text naming `labels`; a new project gets Jono's defaults.
fn labels_file(labels: &Labels) -> String {
    format!(
        "# The labels Paja's queue uses: `work` puts an issue in the queue, `follow-up` marks the\n\
         # non-blocking findings Paja files. Read from the default branch.\n\
         work {}\nfollow-up {}\n",
        labels.work, labels.follow_up
    )
}

fn skeleton(stack: &str) -> Result<&'static [Template]> {
    match stack {
        "rust" => Ok(RUST),
        "node" => Ok(NODE),
        "python" => Ok(PYTHON),
        _ => bail!("no built-in skeleton for the stack {stack:?}; Paja generates one instead"),
    }
}

/// A project name safe as a repository name, a directory and a package name, or the fix.
pub fn check_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 100
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !ok {
        bail!(
            "{name:?} is not a usable project name; use letters, digits, `-`, `_` and `.`, starting \
             with a letter or digit, for example `paja init --new my-app --stack rust`"
        );
    }
    // GitHub drops a `.git` ending, so the repository and the folder would differ.
    if name.to_ascii_lowercase().ends_with(".git") {
        bail!(
            "{name:?} ends in `.git`, which GitHub drops from a repository name; use {:?}",
            &name[..name.len() - 4]
        );
    }
    Ok(())
}

/// Lowercase letters and digits with `-` between, for package names.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

fn render(template: &str, name: &str) -> String {
    let slug = slug(name);
    let mut krate = slug.replace('-', "_");
    if krate.starts_with(|c: char| c.is_ascii_digit()) {
        krate.insert_str(0, "app_");
    }
    // A Windows checkout may embed the templates with CRLF; Prettier and ESLint want LF.
    template
        .replace("\r\n", "\n")
        .replace("{{name}}", &slug)
        .replace("{{crate}}", &krate)
}

/// Write `text` to `target`, creating its folders first.
fn write_new(target: &Path, text: &str) -> Result<()> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    std::fs::write(target, text).with_context(|| format!("writing {}", target.display()))
}

/// Have the init agent write the skeleton in the fresh repository `dir`, then detect its stacks and
/// checks the way `paja init` does. The files are staged and a commit object made for the
/// detection to read; no branch points at it, so nothing is committed.
fn generated(
    home: &Home,
    dir: &Path,
    chosen: &[String],
    toolchain: &SkeletonTools,
    prompt: &str,
    default_branch: &str,
) -> Result<(Vec<Stack>, Detected)> {
    let stack = chosen.join(", ");
    crate::mestari::progress(&format!(
        "init: asking the init agent to write a {stack} skeleton"
    ));
    let setup = toolchain.setup.as_deref();
    crate::mestari::skeleton_agent(home, dir, &toolchain.programs, setup, prompt)?;
    if git(dir, &["status", "--porcelain"])?.is_empty() {
        bail!(
            "the init agent wrote no files for the {stack} skeleton; to avoid it, use a stack with \
             a built-in skeleton (rust, node, python), which needs no init agent"
        );
    }
    // Paja writes these from what it finds; the agent's own copies would only disagree.
    let paja_dir = dir.join(".paja");
    if paja_dir.exists() {
        std::fs::remove_dir_all(&paja_dir)
            .with_context(|| format!("removing {}", paja_dir.display()))?;
    }
    git(dir, &["add", "-A"])?;
    let tree = git(dir, &["write-tree"])?;
    let base = git(
        dir,
        &[
            "-c",
            "user.name=paja",
            "-c",
            "user.email=paja@localhost",
            "commit-tree",
            &tree,
            "-m",
            "skeleton",
        ],
    )?;
    let (stacks, d) = find_stacks(home, dir, dir, &base, default_branch, Options::default())?;
    if d.checks.is_empty() {
        bail!(
            "no check could be found for the generated {stack} skeleton (a formatter, a linter and \
             a test command that files in it back up), so nothing was verified and nothing was \
             committed; write `.paja/checks` by hand in the folder, then commit"
        );
    }
    Ok((stacks, d))
}

/// The stacks `--new` scaffolds, as they will be named, and whether they are one built-in one: a
/// single built-in name in lower case, any other or several as the person typed them, trimmed,
/// or the fix when one can't be used.
fn chosen_stacks(stack: &str) -> Result<(Vec<String>, bool)> {
    if STACKS.contains(&stack.trim().to_ascii_lowercase().as_str()) {
        Ok((vec![stack.trim().to_ascii_lowercase()], true))
    } else {
        Ok((generate::check_stacks(stack)?, false))
    }
}

/// Refuse a project folder that exists and holds anything: the new project would mix with what
/// is there.
pub fn check_target(dir: &Path) -> Result<()> {
    if dir.exists() && std::fs::read_dir(dir).is_ok_and(|mut e| e.next().is_some()) {
        bail!(
            "{} exists and is not empty; pick another folder (--dir) or name, or remove it first",
            dir.display()
        );
    }
    Ok(())
}

/// What a generated skeleton is written and checked with: the programs its agent may run, and the
/// script that installs them in a sandbox, when the init agent gave one.
#[derive(Default)]
struct SkeletonTools {
    programs: Vec<String>,
    setup: Option<String>,
}

/// Ask the init agent which programs a generated skeleton for `stacks` needs and how to install
/// them; none for a built-in one.
fn skeleton_toolchain(home: &Home, stacks: &[String], builtin: bool) -> Result<SkeletonTools> {
    if builtin {
        return Ok(SkeletonTools::default());
    }
    crate::mestari::progress(&format!(
        "init: asking the init agent which programs a {} skeleton needs",
        stacks.join(", ")
    ));
    let answer = crate::mestari::scratch_agent(
        home,
        &generate::programs_prompt(stacks),
        &generate::programs_schema(),
    )?;
    let setup = super::toolchain::parse(&answer);
    if setup.is_none() {
        crate::mestari::progress(
            "init: the init agent gave no setup script, so a sandbox has only Rust's tools",
        );
    }
    Ok(SkeletonTools {
        setup,
        programs: generate::parse_programs(answer, stacks)?,
    })
}

/// The stacks and checks of a built-in skeleton just written in `dir`.
fn builtin_detected(dir: &Path, stack: &str) -> (Vec<Stack>, Detected) {
    let stacks = detect_stacks(dir);
    let mut d = detected(&stacks);
    if stack == "python" {
        d.checks.push(Check {
            command: "ruff format --check .".into(),
            source: Source::Table,
            file: Some("pyproject.toml".into()),
        });
    }
    (stacks, d)
}

/// Write the `.paja/` files, `CLAUDE.md`, the workflow and a planned project's files in `dir`;
/// the paths written.
fn write_paja_files(
    dir: &Path,
    stacks: &[Stack],
    d: &Detected,
    labels: &Labels,
    planned: Option<&Planned>,
    setup: Option<&str>,
) -> Result<Vec<String>> {
    let claude = match planned {
        Some(p) => planned_claude_file(dir, d, labels, p.summary, p.plan_file),
        None => new_claude_file(dir, d, labels),
    };
    let mut files: Vec<(String, String)> = vec![
        (CHECKS_FILE.into(), checks_file(d)),
        (COMMANDS_FILE.into(), commands_file(d)),
        (MODELS_FILE.into(), MODELS.into()),
        (HIGH_RISK_FILE.into(), high_risk_file(stacks)),
        (crate::hook::PROTECTED_FILE.into(), protected_file(stacks)),
        (LABELS_FILE.into(), labels_file(labels)),
        (STRUCTURE_FILE.into(), structure_file(stacks)),
        (CLAUDE_FILE.into(), claude),
        (WORKFLOW_FILE.into(), workflow_file(stacks, d)),
    ];
    if let Some(script) = setup {
        files.push((crate::sandbox::SETUP_FILE.into(), script.into()));
    }
    let added = planned.map_or(&[][..], |p| &p.files[..]);
    files.extend(added.iter().map(|(p, t)| (p.to_string(), t.to_string())));
    for (path, text) in &files {
        write_new(&dir.join(path), text)?;
    }
    Ok(files.into_iter().map(|(path, _)| path).collect())
}

/// Run a generated skeleton's checks in `dir`, set up by `toolchain`'s script. When one fails,
/// the init agent may fix the script, at most [`toolchain::MAX_REPAIRS`] times
/// ([`toolchain::after_failure`]); a fixed script replaces the staged `.paja/setup` and the
/// checks run again. An error names the check that still failed.
fn check_generated(
    home: &Home,
    dir: &Path,
    chosen: &[String],
    d: &Detected,
    toolchain: &mut SkeletonTools,
) -> Result<()> {
    use super::toolchain::{after_failure, AfterFailure};
    let commands: Vec<String> = d.checks.iter().map(|c| c.command.clone()).collect();
    let mut repairs = 0;
    loop {
        crate::mestari::progress("init: running the checks on the generated skeleton");
        let setup = toolchain.setup.as_deref();
        let Some(failed) = crate::mestari::skeleton_checks(home, dir, &commands, setup)? else {
            return Ok(());
        };
        let failure = failed.output;
        let fixed = match after_failure(failed.set_up, repairs) {
            AfterFailure::AskForFix => repaired_setup(home, chosen, toolchain, &failure)?,
            AfterFailure::GiveUp => None,
        };
        let Some(script) = fixed else {
            let tried = match repairs {
                0 => String::new(),
                1 => " (after the init agent fixed its setup script once)".to_string(),
                n => format!(" (after the init agent fixed its setup script {n} times)"),
            };
            bail!(
                "the generated {} skeleton fails its own check{tried}: {failure}\n\nNothing was \
                 committed. A program its checks can't find has to be installed where they run: \
                 in a sandbox by the init agent's setup script (`.paja/setup`), without one on \
                 this computer",
                chosen.join(", ")
            );
        };
        repairs += 1;
        write_new(&dir.join(crate::sandbox::SETUP_FILE), &script)?;
        // Only the script: what the checks wrote is never committed.
        git(dir, &["add", "--", crate::sandbox::SETUP_FILE])?;
        toolchain.setup = Some(script);
    }
}

/// The init agent's fix of `toolchain`'s setup script for a check that failed with `failure`;
/// none when it gave none or the same one, as when the failure is not the toolchain's.
fn repaired_setup(
    home: &Home,
    chosen: &[String],
    toolchain: &SkeletonTools,
    failure: &str,
) -> Result<Option<String>> {
    crate::mestari::progress("init: a check failed; asking the init agent to fix its setup script");
    let prompt = super::toolchain::repair_prompt(
        &generate::named(chosen),
        &toolchain.programs,
        toolchain.setup.as_deref(),
        failure,
    );
    let answer = crate::mestari::scratch_agent(home, &prompt, &super::toolchain::repair_schema())?;
    Ok(super::toolchain::fixed(&answer, toolchain.setup.as_deref()))
}

/// Commit what is staged in `dir` as the project's first commit.
fn commit(dir: &Path) -> Result<()> {
    git(
        dir,
        &[
            "commit",
            "-q",
            "-m",
            "Start the project from a walking skeleton",
        ],
    )
    .map_err(|err| {
        err.context(
            "committing the skeleton; set `user.name` and `user.email` in git, then commit by hand",
        )
    })?;
    Ok(())
}

/// The context of an error once the project's folder holds a git repository: what to do with it.
/// A `planned` project's folder, empty or missing before Paja wrote in it, is emptied again (the
/// folder itself stays, so a sandbox that mounts it still sees it), and the plan can be made once
/// more as it is.
fn left_behind(dir: &Path, planned: bool) -> impl Fn(anyhow::Error) -> anyhow::Error + '_ {
    move |err| {
        let shown = dir.display();
        if planned {
            let again = "make it once more (Make project in Paja Desk, or `paja project make`)";
            return match empty_out(dir) {
                Ok(()) => err.context(format!(
                    "the project was not made, and Paja emptied {shown} again; {again}, or send \
                     the plan back with a note first if the plan needs a change"
                )),
                Err(e) => err.context(format!(
                    "the project was not made, and emptying {shown} again failed ({e}); empty or \
                     remove {shown} by hand, then {again}"
                )),
            };
        }
        err.context(format!(
            "the project was not finished in {shown}; finish it by hand there (fix what failed, \
             then commit), or empty or remove {shown} before running `paja init --new` again with the same \
             name"
        ))
    }
}

/// Remove everything in `dir`, keeping `dir`.
fn empty_out(dir: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if std::fs::symlink_metadata(&path)?.is_dir() {
            std::fs::remove_dir_all(&path)?;
        } else {
            std::fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// The next steps of a project made in `dir`: create its repository on GitHub, connect it, then
/// file work.
fn next_steps(dir: &Path, name: &str, labels: &Labels) -> Vec<String> {
    vec![
        format!(
            "create an empty repository named `{name}` on GitHub yourself (no README, licence \
             or .gitignore)"
        ),
        format!(
            "cd {} and run `paja init --connect <owner>/{name}`: it pushes the first commit and \
             creates the `{}` label",
            dir.display(),
            labels.work
        ),
        format!(
            "file an issue with /paja:spec (it gets the `{}` label), then run `paja run --once`",
            labels.work
        ),
    ]
}

/// Make the project's folder a git repository, write the skeleton, and commit it. Nothing reaches
/// GitHub.
pub fn run_new(home: &Home, cwd: &Path, options: NewOptions) -> Result<NewReport> {
    let NewOptions { name, stack, dir } = options;
    check_name(&name)?;
    let dir = match dir {
        Some(dir) => std::path::absolute(cwd.join(dir))?,
        None => cwd.join(&name),
    };
    make(home, &name, &dir, &stack, None)
}

/// Make the folder `dir` the git repository of project `name` (its name already checked), write
/// the skeleton for `stack` and what a `planned` project adds, and commit it.
pub(super) fn make(
    home: &Home,
    name: &str,
    dir: &Path,
    stack: &str,
    planned: Option<&Planned>,
) -> Result<NewReport> {
    let (chosen, builtin) = chosen_stacks(stack)?;
    let stack = chosen.join(", ");
    let templates: &[Template] = if builtin { skeleton(&stack)? } else { &[] };
    check_target(dir)?;

    // Before anything is written: no programs to allow means no skeleton, and nothing to clean up.
    let mut toolchain = skeleton_toolchain(home, &chosen, builtin)?;

    crate::mestari::progress(&format!("init: making {} a git repository", dir.display()));
    // Again, right before writing: the toolchain's session took a while, and only a folder that
    // is still empty or missing is one Paja may empty again if making it fails.
    check_target(dir)?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let after = left_behind(dir, planned.is_some());
    git(dir, &["init", "-q", "-b", DEFAULT_BRANCH]).map_err(&after)?;
    if builtin {
        crate::mestari::progress(&format!("init: writing the {stack} skeleton"));
    }
    for (path, template) in templates {
        write_new(&dir.join(path), &render(template, name)).map_err(&after)?;
    }
    let (stacks, d) = if builtin {
        builtin_detected(dir, &stack)
    } else {
        let brief = planned.map(|p| p.brief);
        let prompt = generate::skeleton_prompt(name, &chosen, &toolchain.programs, brief);
        generated(home, dir, &chosen, &toolchain, &prompt, DEFAULT_BRANCH).map_err(&after)?
    };
    let labels = Labels::default();

    let setup = toolchain.setup.as_deref();
    let written = write_paja_files(dir, &stacks, &d, &labels, planned, setup).map_err(&after)?;
    git(dir, &["add", "-A"]).map_err(&after)?;

    // The commit takes what is staged now, so what the checks write is never committed.
    if !builtin {
        check_generated(home, dir, &chosen, &d, &mut toolchain).map_err(&after)?;
    }
    let mut names: Vec<String> = if builtin {
        let templates = templates.iter().map(|(p, _)| p.to_string());
        templates.chain(written).collect()
    } else {
        let listed = git(dir, &["ls-files"]).map_err(&after)?;
        listed.lines().map(str::to_string).collect()
    };
    names.sort();

    crate::mestari::progress(&format!(
        "init: committing the skeleton on {DEFAULT_BRANCH}"
    ));
    commit(dir).map_err(&after)?;

    Ok(NewReport {
        directory: dir.display().to_string(),
        stack,
        stacks: chosen,
        skeleton: if builtin { "built-in" } else { "generated" }.to_string(),
        default_branch: DEFAULT_BRANCH.to_string(),
        files: names,
        checks: d.checks.into_iter().map(|c| c.command).collect(),
        next_steps: next_steps(dir, name, &labels),
    })
}

#[cfg(test)]
mod tests {
    use super::{labels_file, render, Labels};

    #[test]
    fn a_new_project_names_the_default_labels() {
        let text = labels_file(&Labels::default());
        assert_eq!(Labels::parse(&text).unwrap(), Labels::default(), "{text}");
        assert!(text.contains("work factory\n"), "{text}");
    }

    #[test]
    fn render_gives_lf_endings_even_from_a_crlf_template() {
        let out = render("{\r\n  \"name\": \"{{name}}\"\r\n}\r\n", "My_App");
        assert_eq!(out, "{\n  \"name\": \"my-app\"\n}\n");
        assert!(!out.contains('\r'));
    }
}
