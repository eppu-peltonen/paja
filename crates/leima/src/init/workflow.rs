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
         # always reports; `leima {version}` is the released binary, pinned, and installed only\n\
         # when it matches the release's SHA256SUMS.\n\
         name: Leima\n\
         \n\
         on:\n  pull_request:\n\
         \n\
         jobs:\n  leima:\n    name: leima check\n    runs-on: ubuntu-latest\n    steps:\n\
         \x20     - uses: actions/checkout@v4\n        with:\n\
         \x20         # The pull request's merge commit and its first parent, the base.\n\
         \x20         fetch-depth: 2\n\
         \x20     - name: Install leima {version}\n        shell: bash\n        run: |\n\
         \x20         cd \"$RUNNER_TEMP\"\n\
         \x20         curl -fsSLO \"{RELEASES}/v{version}/{archive}.tar.gz\"\n\
         \x20         curl -fsSLO \"{RELEASES}/v{version}/SHA256SUMS\"\n\
         \x20         grep \" {archive}.tar.gz$\" SHA256SUMS | sha256sum -c -\n\
         \x20         tar -xzf \"{archive}.tar.gz\"\n\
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

/// One job while its lines are read.
struct Open {
    job: Job,
    /// The indent of the job's own keys: that of the first line under its header.
    keys: Option<usize>,
    /// A line of it runs `leima check`.
    runs: bool,
}

impl Open {
    /// One line of the job's body, at indent `at`. Only a key at the job's own indent that is
    /// not a list item is the job's: a step's `if:` (at any indent, or in a list at the indent
    /// of `steps:`) is not.
    fn line(&mut self, at: usize, content: &str) {
        let keys = *self.keys.get_or_insert(at);
        if at == keys && !content.starts_with('-') {
            if let Some(condition) = content.strip_prefix("if:") {
                self.job.condition = Some(condition.trim().to_string());
            }
        }
        self.runs |= content.contains("leima check");
    }
}

/// A workflow being read: the top-level key the lines are under, and the job open in `jobs:`.
#[derive(Default)]
struct Reading<'a> {
    read: Read,
    top: &'a str,
    /// The indent of the job headers, from the first line under `jobs:`.
    jobs_at: Option<usize>,
    job: Option<Open>,
}

impl<'a> Reading<'a> {
    fn finish_job(&mut self) {
        if let Some(open) = self.job.take().filter(|open| open.runs) {
            self.read.jobs.push(open.job);
        }
    }

    /// A line at the top level: a key such as `on:` or `jobs:`.
    fn top_line(&mut self, content: &'a str) {
        self.finish_job();
        self.top = content
            .split(':')
            .next()
            .unwrap_or_default()
            .trim_matches(['"', '\'']);
        if self.top == "on" && content.contains("pull_request") {
            self.read.on_pull_request = true;
        }
    }

    /// A line under `jobs:`: a job's header at the first indent there, else its body.
    fn jobs_line(&mut self, at: usize, content: &str) {
        let headers = *self.jobs_at.get_or_insert(at);
        if at <= headers {
            self.finish_job();
            self.job = Some(Open {
                job: Job {
                    name: content.trim_end_matches(':').to_string(),
                    condition: None,
                },
                keys: None,
                runs: false,
            });
        } else if let Some(open) = self.job.as_mut() {
            open.line(at, content);
        }
    }

    fn line(&mut self, at: usize, content: &'a str) {
        if at == 0 {
            return self.top_line(content);
        }
        match self.top {
            "on" | "true" if content.trim_start_matches("- ").starts_with("pull_request") => {
                self.read.on_pull_request = true;
            }
            "jobs" => self.jobs_line(at, content),
            _ => {}
        }
    }
}

/// A workflow's text read for the gate, line by line: the top-level `on:` and the jobs under
/// `jobs:`, each with its own `if:`, whatever the indent the workflow uses.
pub fn read(text: &str) -> Read {
    let mut reading = Reading::default();
    for line in text.lines() {
        if let Some(at) = indent(line) {
            reading.line(at, line.trim());
        }
    }
    reading.finish_job();
    reading.read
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
        // The archive is checked against the release's SHA256SUMS before it is unpacked.
        let fetched = text.find("/SHA256SUMS\"").expect("fetches SHA256SUMS");
        let checked = text.find("sha256sum -c").expect("checks the archive");
        let unpacked = text.find("tar -xzf").expect("unpacks the archive");
        assert!(fetched < checked && checked < unpacked, "{text}");
    }

    #[test]
    fn a_four_space_jobs_condition_is_read() {
        let text = "on:\n    pull_request:\njobs:\n    gate:\n        if: false\n        \
                    steps:\n            - run: leima check\n";
        let read = read(text);
        assert_eq!(read.jobs.len(), 1, "{read:?}");
        assert_eq!(read.jobs[0].condition.as_deref(), Some("false"));
        let workflows = [("w.yml".to_string(), text.to_string())];
        assert_eq!(
            crate::doctor::judge::ci(&workflows).status,
            crate::doctor::Status::Failed
        );
    }

    #[test]
    fn a_steps_condition_in_a_compact_list_is_not_the_jobs() {
        let text = "on:\n  pull_request:\njobs:\n  gate:\n    steps:\n    - if: always()\n      \
                    run: leima check\n";
        let read = read(text);
        assert_eq!(read.jobs.len(), 1, "{read:?}");
        assert_eq!(read.jobs[0].condition, None);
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
