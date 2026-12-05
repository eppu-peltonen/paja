//! `paja init --new`: a new GitHub repository with a walking skeleton for a stack.
//!
//! The skeleton is a minimal app with one passing test, a formatter and a linter, a workflow that
//! runs the checks on pull requests, and the `.paja/` files and `CLAUDE.md` that `paja init` writes
//! for the stack. For rust, node and python the templates are in the binary, so only GitHub needs
//! the network; any other stack gets a skeleton an agent writes (see `generate`), and the first
//! commit waits until its checks pass here. The first commit goes straight to the default branch:
//! the repository is empty and new, the one place Paja pushes there.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;

use super::*;

/// The stacks `--new` has a skeleton for.
pub const STACKS: [&str; 3] = ["rust", "node", "python"];

/// What `paja init --new` was asked for.
#[derive(Debug, Clone)]
pub struct NewOptions {
    pub name: String,
    pub stack: String,
    /// A private repository (the default) or a public one.
    pub private: bool,
    /// Where to clone it; `<name>` in the current directory when missing.
    pub dir: Option<PathBuf>,
}

/// What `paja init --new` did.
#[derive(Debug, Clone, Serialize)]
pub struct NewReport {
    /// `owner/name`.
    pub repo: String,
    pub url: String,
    pub private: bool,
    /// The clone, an absolute path.
    pub directory: String,
    pub stack: String,
    /// `built-in` (Paja's template for rust, node or python) or `generated` (an agent wrote it).
    pub skeleton: String,
    pub default_branch: String,
    /// The files of the first commit, relative to the directory.
    pub files: Vec<String>,
    pub checks: Vec<String>,
    pub labels_created: Vec<String>,
    pub next_steps: Vec<String>,
}

/// What `paja init --new` leaves behind when it fails after `gh repo create`: the repository and
/// where it was cloned. It is that error's context, so a caller finds it with
/// `err.downcast_ref::<PartlyCreated>()`; its text says how to finish or clean up.
#[derive(Debug, Clone, Serialize)]
pub struct PartlyCreated {
    /// `owner/name`.
    pub repo: String,
    pub url: String,
    /// The clone, an absolute path; it may not exist when the clone itself failed.
    pub directory: PathBuf,
}

impl std::fmt::Display for PartlyCreated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the repository {url} was created; finish by hand in {dir}, or delete the new \
             repository on GitHub (`gh repo delete {repo}`, which needs the `delete_repo` scope: \
             `gh auth refresh -s delete_repo`) and remove {dir} before running `paja init --new` \
             again with the same name",
            url = self.url,
            repo = self.repo,
            dir = self.directory.display()
        )
    }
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

/// The labels a new project names for its queue.
const LABELS: &str = "\
# The labels Paja's queue uses: `work` puts an issue in the queue, `follow-up` marks the
# non-blocking findings Paja files. Read from the default branch.
work paja
follow-up paja-follow-up
";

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

/// `gh` in `dir`, trimmed stdout, or an error carrying its stderr.
fn gh(dir: &Path, args: &[&str]) -> Result<String> {
    let gh = crate::gh::program();
    let output = crate::platform::own_process_group(
        crate::platform::command(&gh).env("GH_PROMPT_DISABLED", "1"),
    )
    .current_dir(dir)
    .args(args)
    .output()
    .with_context(|| format!("running `{gh}` (install the GitHub CLI and run `gh auth login`)"))?;
    if !output.status.success() {
        bail!(
            "`{gh} {} {}` failed: {}; check `gh auth status`",
            args[0],
            args[1],
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Write `text` to `target`, creating its folders first.
fn write_new(target: &Path, text: &str) -> Result<()> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    std::fs::write(target, text).with_context(|| format!("writing {}", target.display()))
}

/// Have the init agent write the skeleton in the fresh clone `dir`, then detect its stacks and
/// checks the way `paja init` does. The files are staged and a commit object made for the
/// detection to read; no branch points at it, so nothing is committed.
fn generated(
    home: &Home,
    dir: &Path,
    name: &str,
    stack: &str,
    programs: &[String],
    default_branch: &str,
) -> Result<(Vec<Stack>, Detected)> {
    crate::mestari::progress(&format!(
        "init: asking the init agent to write a {stack} skeleton"
    ));
    crate::mestari::skeleton_agent(
        home,
        dir,
        programs,
        &generate::skeleton_prompt(name, stack, programs),
    )?;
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
             pushed; write `.paja/checks` by hand in the clone, then commit and push"
        );
    }
    Ok((stacks, d))
}

/// The stack `--new` scaffolds, as it will be named: a built-in one in lower case, any other as
/// the person typed it, trimmed, or the fix when it can't be used.
fn chosen_stack(stack: &str) -> Result<(String, bool)> {
    if recommend::skeleton_of(stack) == "built-in" {
        Ok((stack.trim().to_ascii_lowercase(), true))
    } else {
        Ok((generate::check_stack(stack)?, false))
    }
}

/// Refuse a clone folder that exists and holds anything: `gh repo clone` would fail there after
/// the repository was created.
pub fn check_target(dir: &Path) -> Result<()> {
    if dir.exists() && std::fs::read_dir(dir).is_ok_and(|mut e| e.next().is_some()) {
        bail!(
            "{} exists and is not empty; pick another folder (--dir) or name, or remove it first",
            dir.display()
        );
    }
    Ok(())
}

/// Ask the init agent which programs a generated `stack` skeleton needs; none for a built-in one.
fn skeleton_programs(home: &Home, stack: &str, builtin: bool) -> Result<Vec<String>> {
    if builtin {
        return Ok(Vec::new());
    }
    crate::mestari::progress(&format!(
        "init: asking the init agent which programs a {stack} skeleton needs"
    ));
    let answer = crate::mestari::recommend_agent(
        home,
        &generate::programs_prompt(stack),
        &generate::programs_schema(),
    )?;
    generate::parse_programs(answer, stack)
}

/// `gh repo create`: the new repository's URL and its `owner/name`.
fn create_repo(cwd: &Path, name: &str, private: bool) -> Result<(String, String)> {
    let visibility = if private { "--private" } else { "--public" };
    let created = gh(cwd, &["repo", "create", name, visibility])?;
    let url = created
        .lines()
        .rev()
        .find(|l| l.trim().starts_with("http"))
        .unwrap_or_default()
        .trim()
        .to_string();
    if url.is_empty() {
        bail!("`gh repo create {name}` printed no repository URL: {created:?}; check `gh auth status`");
    }
    let repo = {
        let mut parts = url.trim_end_matches('/').rsplit('/');
        let name = parts.next().unwrap_or_default();
        format!("{}/{name}", parts.next().unwrap_or_default())
    };
    Ok((url, repo))
}

/// Create the repository's `work` and `follow-up` labels; the ones created (one it already had
/// is not listed).
fn create_labels(ok: &ahjo::Untampered, labels: &Labels) -> Result<Vec<String>> {
    let mut created = Vec::new();
    for (label, description) in [
        (&labels.work, "Work for Paja"),
        (&labels.follow_up, "A non-blocking finding Paja filed"),
    ] {
        match crate::forge::gh(
            ok,
            &["label", "create", label, "--description", description],
        ) {
            Ok(_) => created.push(label.clone()),
            Err(err) if err.to_string().contains("already exists") => {}
            Err(err) => return Err(err.context(format!("creating the label `{label}`"))),
        }
    }
    Ok(created)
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

/// Write the `.paja/` files, `CLAUDE.md` and the workflow in `dir`; the paths written.
fn write_paja_files(
    dir: &Path,
    stacks: &[Stack],
    d: &Detected,
    labels: &Labels,
) -> Result<Vec<String>> {
    let files: Vec<(String, String)> = vec![
        (CHECKS_FILE.into(), checks_file(d)),
        (COMMANDS_FILE.into(), commands_file(d)),
        (MODELS_FILE.into(), MODELS.into()),
        (HIGH_RISK_FILE.into(), high_risk_file(stacks)),
        (crate::hook::PROTECTED_FILE.into(), protected_file(stacks)),
        (LABELS_FILE.into(), LABELS.into()),
        (STRUCTURE_FILE.into(), structure_file(stacks)),
        (CLAUDE_FILE.into(), new_claude_file(dir, d, labels)),
        (WORKFLOW_FILE.into(), workflow_file(stacks, d)),
    ];
    for (path, text) in &files {
        write_new(&dir.join(path), text)?;
    }
    Ok(files.into_iter().map(|(path, _)| path).collect())
}

/// Run a generated skeleton's checks in `dir`; an error names the one that failed.
fn check_generated(home: &Home, dir: &Path, stack: &str, d: &Detected) -> Result<()> {
    let commands: Vec<String> = d.checks.iter().map(|c| c.command.clone()).collect();
    crate::mestari::progress("init: running the checks on the generated skeleton");
    if let Some(failure) = crate::mestari::skeleton_checks(home, dir, &commands)? {
        bail!(
            "the generated {stack} skeleton fails its own check: {failure}\n\nNothing was \
             committed or pushed; fix it in the clone, then commit and push by hand"
        );
    }
    Ok(())
}

/// Commit what is staged in `dir` and push it to the default branch of the new repository.
fn commit_and_push(dir: &Path, default_branch: &str) -> Result<()> {
    git(
        dir,
        &["commit", "-q", "-m", "Start the project from a walking skeleton"],
    )
    .map_err(|err| {
        err.context(
            "committing the skeleton; set `user.name` and `user.email` in git, then commit and push by hand",
        )
    })?;
    git(dir, &["push", "-q", "-u", "origin", default_branch])?;
    Ok(())
}

/// Create the repository on GitHub, clone it, write the skeleton, and push the first commit.
pub fn run_new(home: &Home, cwd: &Path, options: NewOptions) -> Result<NewReport> {
    let NewOptions {
        name,
        stack,
        private,
        dir,
    } = options;
    check_name(&name)?;
    let (stack, builtin) = chosen_stack(&stack)?;
    let templates: &[Template] = if builtin { skeleton(&stack)? } else { &[] };
    let dir = match dir {
        Some(dir) => std::path::absolute(cwd.join(dir))?,
        None => cwd.join(&name),
    };
    check_target(&dir)?;
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }

    // Before anything is created: no programs to allow means no skeleton, and nothing to clean up.
    let programs = skeleton_programs(home, &stack, builtin)?;

    crate::mestari::progress(&format!("init: creating the repository {name} on GitHub"));
    let (url, repo) = create_repo(cwd, &name, private)?;
    let left = PartlyCreated {
        repo: repo.clone(),
        url: url.clone(),
        directory: dir.clone(),
    };
    let after_create = |err: anyhow::Error| err.context(left.clone());
    crate::mestari::progress(&format!("init: cloning {url} into {}", dir.display()));
    gh(cwd, &["repo", "clone", &url, &dir.display().to_string()]).map_err(after_create)?;

    let ok = ahjo::untampered(home, &dir).map_err(after_create)?;
    let default_branch = git(&dir, &["symbolic-ref", "--short", "HEAD"]).map_err(after_create)?;
    if builtin {
        crate::mestari::progress(&format!("init: writing the {stack} skeleton"));
    }
    for (path, template) in templates {
        write_new(&dir.join(path), &render(template, &name)).map_err(after_create)?;
    }
    let (stacks, d) = if builtin {
        builtin_detected(&dir, &stack)
    } else {
        generated(home, &dir, &name, &stack, &programs, &default_branch).map_err(after_create)?
    };
    let labels = Labels::parse(LABELS)?;

    let written = write_paja_files(&dir, &stacks, &d, &labels).map_err(after_create)?;
    git(&dir, &["add", "-A"]).map_err(after_create)?;
    let mut names: Vec<String> = if builtin {
        let templates = templates.iter().map(|(p, _)| p.to_string());
        templates.chain(written).collect()
    } else {
        let listed = git(&dir, &["ls-files"]).map_err(after_create)?;
        listed.lines().map(str::to_string).collect()
    };
    names.sort();

    // The commit takes what is staged now, so what the checks write is never committed.
    if !builtin {
        check_generated(home, &dir, &stack, &d).map_err(after_create)?;
    }

    crate::mestari::progress("init: creating the work labels");
    let labels_created = create_labels(&ok, &labels).map_err(after_create)?;
    crate::mestari::progress(&format!(
        "init: pushing the first commit to {default_branch}"
    ));
    commit_and_push(&dir, &default_branch).map_err(after_create)?;

    Ok(NewReport {
        repo,
        url,
        private,
        directory: dir.display().to_string(),
        stack,
        skeleton: if builtin { "built-in" } else { "generated" }.to_string(),
        default_branch,
        files: names,
        checks: d.checks.into_iter().map(|c| c.command).collect(),
        labels_created,
        next_steps: vec![
            format!(
                "cd {} and file an issue with /paja:spec (it gets the `{}` label)",
                dir.display(),
                labels.work
            ),
            "run `paja run --once`".into(),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::render;

    #[test]
    fn render_gives_lf_endings_even_from_a_crlf_template() {
        let out = render("{\r\n  \"name\": \"{{name}}\"\r\n}\r\n", "My_App");
        assert_eq!(out, "{\n  \"name\": \"my-app\"\n}\n");
        assert!(!out.contains('\r'));
    }
}
