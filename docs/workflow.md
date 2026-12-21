# Workflow: from an idea to a landed change with Leima

Taito, Leima's skill library (the plugin `leima`, in `plugin-leima/`), is the way from an idea to a change that
`leima land` merged, written once so it goes the same way each time. The skills are instructions; the rules are held
by the `leima` binary underneath. A step done without a skill lands the same way if it meets the standard.

## The steps

```text
 setup (once per repository)
   |
   v
 plan  --you file-->  issues #1, #2, ...
   |
   v  new session, one issue
 build  --opens-->  pull request
   ^                    |
   |  new session       v  new session
   +--- changes ---  review  --leima review-->  verdict
                        |
                        v  approved
                      land  --leima land-->  merged, with its record
                        |
                        +--> the person runs `leima approve` in a terminal, when it asks for that
                        |
                        v
                 build, the next issue (new session)
```

| Skill | The person starts it with | What it does |
| --- | --- | --- |
| `setup` | nothing | Runs `leima init`, explains each file, fits the checks to the stack with you, and, once the set-up is merged, explains what `leima doctor` finds when you run it |
| `plan` | an idea, a document or a milestone | Proposes the issues in order, with their dependencies; once you approve the list, hands you a `gh issue create` command per issue, in order, and fills each `Depends on` line with the number the one before was given |
| `build` | an issue number (or a pull request with review findings) | Builds that issue on its own branch, runs `leima check` until it passes, and opens the pull request |
| `review` | a pull request number | Reads the issue, the diff and the standard, reports findings, and gives its verdict with `leima review` |
| `land` | a pull request number | Says what `leima status` still misses, and runs `leima land` once nothing is |

Two more load by themselves when a step needs them: `writing-specs` (the issue format `plan` files) and
`fixing-checks` (what to do when `leima check` or the hook refuses). Each started skill ends by naming the next one.

## Which steps need a new session, and why

A review counts only from a session that wrote nothing and committed nothing on the branch: the hook notes each
session's writes, and `leima status` lists a verdict from a session that wrote as not counting, so `leima land`
won't merge on it. So:

- `build` and `review` run in different sessions. `review` started in the session that built the change stops at
  once, without a verdict.
- Each `build` starts in a new session, so it works from the issue and the code alone.
- `plan`, `land` and `setup` may run in any session, since they give no verdict.

A high-risk change (a path on the standard's high-risk list) needs a second review, from another maker's harness or
the owner's: one more `review`, in another new session.

## What the person does

- Starts each step, and approves what the skills only propose: the issue list `plan` proposes, and the commit of the
  set-up in `setup`.
- Runs what the hook refuses a session, in their own terminal, when a skill hands it over: `gh issue create` for
  each issue `plan` proposed, and `leima doctor` after the set-up is merged. In a session the hook allows only
  `leima land`, `check`, `status` and `review`, and only the `gh` commands a pull request needs.
- Moves between branches before each session, since the hook refuses a checkout, switch, fetch or pull in a session
  (a session commits and pushes the branch it started on). Before `build`: `git fetch origin` and
  `git switch -c <branch> origin/<default branch>`; before a fix round, `review` or `land`: `git fetch origin`,
  `git switch <pull request's branch>` and `git pull --ff-only`. A skill started on the wrong branch stops and prints
  these commands.
- Answers what only they can decide: scope, intent an issue leaves open, their preference.
- Approves a change themselves when `leima status` asks for the owner's approval, or for a change at the safety
  boundary: `land` prints the `leima approve` command, and they run it in their own terminal. The hook refuses it in
  every session, and `leima approve` refuses itself when a harness started it.

## Installing the skills

The plugin is installed per person, not per repository; `leima init` doesn't install it.

- **Claude Code**: `claude plugin install leima --marketplace eppu-peltonen/paja`, or `/plugin install leima
  --marketplace eppu-peltonen/paja` inside Claude Code. The skills then show as `/leima:setup`, `/leima:plan` and
  so on.
- **Codex**: copy or link the folders in `plugin-leima/skills/` into the skills folder Codex reads. Each is a plain
  `SKILL.md` folder and its instructions name no harness; that Codex loads them as they are is not yet checked.
