//! Paja's rules for the code its agents write: the design rules (how code is shaped, in words
//! that fit any project) and the rules for agents (what a change may never do). Paja gives them
//! to its own agents in their prompts, so a project Paja works in never has to carry them in its
//! `CLAUDE.md`; a project's own rules there add to them.
//!
//! Used by: `builder`, `review` (both sets); `spec`, `survey` (the design rules).

/// The ten design rules, numbered, and how code already breaking one is judged.
pub(super) const DESIGN_RULES: &str = "\
1. **One owner per decision.** A file format, a wire shape, a tool's output or a policy number is known to one module.
2. **An interface is narrower than what it hides.** Keep things private unless a caller needs them.
3. **Decisions don't depend on mechanisms.** Code that decides takes and returns data; processes, files, network, clock and environment stay at the edge. No module cycles.
4. **Outside data is parsed once, at the edge.** It becomes typed values where it enters; a closed set is an enum, not a string.
5. **State is named.** Stages are named states and transitions, not flags and mutable locals in one long function.
6. **Units stay small enough to hold in the head.** Functions, parameter lists and files keep their budgets; split by responsibility, and values that travel together become one type.
7. **An abstraction pays for itself.** An interface needs a second implementation, a volatile dependency or a decision to hide; no pass-through layers.
8. **Make room first.** Reshape with behaviour unchanged, then change; never add to a unit already over its budget.
9. **What a machine can check, a machine checks.** Mechanical rules live in the linter or the project's checks; never suppress a check to pass it.
10. **Tests go through the interface.** Test the public surface, decisions without the world, and the wiring end to end.

Code already there that breaks a rule is not a reason to break it again.";

/// What a change may never do, whatever its issue asks, as a Markdown list: the builder keeps
/// them and the reviewers hold each change to them.
pub(super) const AGENT_RULES: &str = "\
- Keep the change small: one concern per pull request, and only what the issue asks for.
- A change that fixes a failing test doesn't edit that test, and `.paja/` and `.github/` are never changed to make a change pass.
- Never commit secrets, private links or personal details.
- An error the change adds says what to do next.";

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
