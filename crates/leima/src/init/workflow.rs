//! The CI workflow that runs `leima check` on every pull request: the text `leima init` writes,
//! and what `leima doctor` reads back from any workflow (which jobs run the check, under what
//! condition). This module alone knows the workflow's shape.

/// Where `leima init` writes the workflow, from the top of the tree.
pub const PATH: &str = ".github/workflows/leima.yml";

/// Where workflows are, from the top of the tree.
pub const FOLDER: &str = ".github/workflows";

/// Where the released `leima` comes from: the release of this version, for Linux.
const RELEASES: &str = "https://github.com/eppu-peltonen/paja/releases/download";
const TARGET: &str = "x86_64-unknown-linux-gnu";

/// The workflow's text: one job, with no condition, that installs the released `leima` of
/// `version`, prepares the stacks' tools (`setup`, GitHub Actions steps indented for a step
/// list) and runs `leima check` against the pull request's base.
pub fn text(version: &str, setup: &str) -> String {
    let archive = format!("paja-{version}-{TARGET}");
    format!(
        "# Leima's gate, which `leima doctor` checks and `leima land` waits for: `leima check` on\n\
         # every pull request, by the standard on its base. The job has no condition, so it\n\
         # always reports; `leima {version}` is the released binary, pinned.\n\
         name: Leima\n\
         \n\
         on:\n  pull_request:\n\
         \n\
         jobs:\n  leima:\n    name: leima check\n    runs-on: ubuntu-latest\n    steps:\n\
         \x20     - uses: actions/checkout@v4\n        with:\n\
         \x20         # The pull request's merge commit and its first parent, the base.\n\
         \x20         fetch-depth: 2\n\
         \x20     - name: Install leima {version}\n        shell: bash\n        run: |\n\
         \x20         curl -fsSL \"{RELEASES}/v{version}/{archive}.tar.gz\" | tar -xz -C \"$RUNNER_TEMP\"\n\
         \x20         echo \"$RUNNER_TEMP/{archive}\" >> \"$GITHUB_PATH\"\n\
         {setup}\
         \x20     - name: leima check\n        shell: bash\n        run: leima check --base \"$(git rev-parse HEAD^1)\"\n"
    )
}

/// One job of a workflow that runs `leima check`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub name: String,
    /// The job's `if:`, when it has one.
    pub condition: Option<String>,
}

/// What a workflow says about the gate.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Read {
    /// It runs on pull requests.
    pub on_pull_request: bool,
    /// Its jobs that run `leima check`.
    pub jobs: Vec<Job>,
}

/// The indent of `line`, None for a blank line or a comment.
fn indent(line: &str) -> Option<usize> {
    let content = line.trim_start();
    (!content.is_empty() && !content.starts_with('#')).then(|| line.len() - content.len())
}

/// A workflow's text read for the gate, line by line: the top-level `on:` and the jobs under
/// `jobs:` (keys at the first indent below it), each with its own `if:`.
pub fn read(text: &str) -> Read {
    let mut read = Read::default();
    let mut top = "";
    let mut job_indent = None;
    let mut job: Option<(Job, bool)> = None;
    let finish = |job: Option<(Job, bool)>, read: &mut Read| {
        if let Some((job, true)) = job {
            read.jobs.push(job);
        }
    };
    for line in text.lines() {
        let Some(at) = indent(line) else { continue };
        let content = line.trim();
        if at == 0 {
            finish(job.take(), &mut read);
            top = content
                .split(':')
                .next()
                .unwrap_or_default()
                .trim_matches(['"', '\'']);
            if top == "on" && content.contains("pull_request") {
                read.on_pull_request = true;
            }
            continue;
        }
        match top {
            "on" | "true" if content.trim_start_matches("- ").starts_with("pull_request") => {
                read.on_pull_request = true;
            }
            "jobs" if job_indent.is_none_or(|i| at <= i) => {
                finish(job.take(), &mut read);
                job_indent = Some(at);
                let name = content.trim_end_matches(':').to_string();
                job = Some((
                    Job {
                        name,
                        condition: None,
                    },
                    false,
                ));
            }
            "jobs" => {
                if let Some((each, runs)) = job.as_mut() {
                    let key = content.trim_start_matches("- ");
                    if at == job_indent.unwrap_or_default() + 2 && key.starts_with("if:") {
                        each.condition = Some(key["if:".len()..].trim().to_string());
                    }
                    *runs |= content.contains("leima check");
                }
            }
            _ => {}
        }
    }
    finish(job, &mut read);
    read
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_written_workflow_runs_the_check_on_pull_requests_with_no_condition() {
        let text = text("1.2.3", "      - uses: actions/setup-go@v5\n");
        let read = read(&text);
        assert!(read.on_pull_request, "{text}");
        assert_eq!(
            read.jobs,
            [Job {
                name: "leima".into(),
                condition: None
            }]
        );
        assert!(text.contains("/v1.2.3/paja-1.2.3-x86_64-unknown-linux-gnu.tar.gz"));
        assert!(text.starts_with("# Leima's gate"));
    }

    #[test]
    fn a_jobs_condition_is_read_and_a_steps_is_not() {
        let text = "on: [push, pull_request]\njobs:\n  gate:\n    if: github.actor != 'bot'\n    \
                    steps:\n      - if: always()\n        run: leima check\n  other:\n    \
                    steps:\n      - run: make\n";
        let read = read(text);
        assert!(read.on_pull_request);
        assert_eq!(read.jobs.len(), 1);
        assert_eq!(
            read.jobs[0].condition.as_deref(),
            Some("github.actor != 'bot'")
        );
        let push_only = "on:\n  push:\njobs:\n  a:\n    steps:\n      - run: leima check\n";
        assert!(!super::read(push_only).on_pull_request);
    }
}
