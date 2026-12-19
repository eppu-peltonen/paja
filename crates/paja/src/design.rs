//! Paja's rules for the code its agents write: the design rules (how code is shaped, in words
//! that fit any project) and the rules for agents (what a change, or the agent making it, may
//! never do). Paja gives them to its own agents in their prompts, so a project Paja works in never
//! has to carry them in its `CLAUDE.md`; a project's own rules there add to them.
//!
//! Used by Mestari's `builder` and `review` (both sets), both arbiters (the rules for agents),
//! `spec` and `survey` (the design rules), and `init` and `survey` (the copy an older `paja init`
//! wrote; the old list of rules for agents is `init/claude.rs`'s alone, as nothing else reads it).

/// The ten design rules, numbered, and how code already breaking one is judged.
pub(crate) const DESIGN_RULES: &str = "\
1. **One owner per decision.** A file format, a wire shape, a tool's output or a policy number is known to one module, so a change to it changes one place.
2. **An interface is narrower than what it hides.** Keep things private unless a caller needs them, so the inside can change without its callers.
3. **Decisions don't depend on mechanisms.** Code that decides takes and returns data, so every branch is tested without the world; processes, files, network, clock and environment stay at the edge. No module cycles.
4. **Outside data is parsed once, at the edge.** It becomes typed values where it enters, so nothing inside reads a raw key; a closed set is an enum, not a string.
5. **State is named.** Stages are named states and transitions, not flags and mutable locals in one long function, so they can be listed, resumed and tested one at a time.
6. **Units stay small enough to hold in the head**, since a change is judged against what a reader can hold. Functions, parameter lists and files keep the budgets the project's checks and linter set; split by responsibility, and values that travel together become one type.
7. **An abstraction pays for itself.** An interface needs a second implementation, a volatile dependency or a decision to hide; no pass-through layers, since each is one more place to look.
8. **Make room first.** Reshape with behaviour unchanged, then change, so each step is checked on its own; never add to a unit already over its budget.
9. **What a machine can check, a machine checks**, so review is spent on judgement. Mechanical rules live in the linter or the project's checks; never suppress a check to pass it.
10. **Tests go through the interface**, so a rewrite of the inside keeps them: the public surface, decisions without the world, and the wiring end to end.

Code already there that breaks a rule is not a reason to break it again.";

/// What a change, or the agent making it, may never do, whatever its issue asks, as a Markdown
/// list: the builder keeps them, the reviewers hold each change to them and the arbiters' answers
/// keep them.
pub(crate) const AGENT_RULES: &str = "\
- Keep the change small, so it is reviewed cold and reverted alone: one concern per pull request, and only what the issue asks for and the room it needs.
- A change that fixes a failing test doesn't edit that test, and `.paja/` and `.github/` are never changed to make a change pass, since a check the change can loosen judges nothing.
- Never commit secrets, private links or personal details, since a commit can be public and is never fully taken back.
- An error the change adds says what to do next, since its reader often hasn't the code open.
- A test the change adds that runs for more than a few minutes doesn't join the everyday test run, which every change waits for: a quicker test of the same behaviour goes there, and the slow one runs only on demand, behind an opt-in the check commands already leave out (an environment variable the test reads, or a category or attribute they skip), with the change saying how to run it. Tests already in the everyday run stay there.
- Don't spend hours of machine time on one change, since that time is the person's: a measurement runs as often as its answer needs; when the results so far settle the question, report them rather than splitting the runs to fit a time limit. Where the issue itself asks for a run that long, the person is asked before it runs.";

/// The design rules an older `paja init` wrote under `### Design rules` in a project's
/// `CLAUDE.md`, word for word: `paja init --force` takes them out, and the survey doesn't take
/// them for the project's own.
pub(crate) const OLD_INIT_DESIGN_RULES: &str = "\
1. **One owner per decision.** A file format, a wire shape, a tool's output or a policy number is known to one module.
2. **An interface is narrower than what it hides.** Keep things private unless a caller needs them.
3. **Decisions don't depend on mechanisms.** Code that decides takes and returns data; processes, files, network, clock and environment stay at the edge. No module cycles.
4. **Outside data is parsed once, at the edge.** It becomes typed values where it enters; a closed set is an enum, not a string.
5. **State is named.** Stages are named states and transitions, not flags and mutable locals in one long function.
6. **Units stay small enough to hold in the head.** Functions, parameter lists and files keep their budgets (`.paja/structure` and the linter's limits); split by responsibility, and values that travel together become one type.
7. **An abstraction pays for itself.** An interface needs a second implementation, a volatile dependency or a decision to hide; no pass-through layers.
8. **Make room first.** Reshape with behaviour unchanged, then change; never add to a unit already over its budget.
9. **What a machine can check, a machine checks.** Mechanical rules live in `.paja/structure` or the linter; never suppress a check to pass it.
10. **Tests go through the interface.** Test the public surface, decisions without the world, and the wiring end to end.

Code already here that breaks a rule is not a reason to break it again.
";

#[cfg(test)]
mod tests {
    use super::DESIGN_RULES;

    #[test]
    fn there_are_ten_numbered_rules() {
        for n in 1..=10 {
            assert!(
                DESIGN_RULES.contains(&format!("{n}. **")),
                "rule {n} missing"
            );
        }
        assert!(!DESIGN_RULES.contains("\n11. "));
    }
}
