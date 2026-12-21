---
name: build
description: Build one issue on its own branch, pass `leima check`, and open its pull request; or, given a pull request with review findings, fix those. Use when the person starts it with an issue or pull request number.
disable-model-invocation: true
argument-hint: "<issue number, or pull request number for a fix round>"
---

# Build one issue

The argument is an issue number, or the number of a pull request whose review asked for changes. When it is
missing, ask for it.

1. Read the issue (for a pull request, its linked issue, then every finding on it and in `leima status`).
2. Read its `Depends on` line. When an issue it names is still open, stop and say which: building on work that hasn't
   landed means building on code that may still change. The person decides whether to go on.
3. Run `git status -b` to see the branch. The session must start on the issue's own branch (for a fix round, the
   pull request's branch), since `leima hook` refuses a checkout, switch, fetch or pull in a session, and a push from
   the default branch or to it. When it is the default branch or not one made for this issue, stop and print the
   commands for the person to run in their own terminal, then to start `build` again in a new session:
   `git fetch origin` and `git switch -c <branch> origin/<default branch>`; for a fix round, `git fetch origin`,
   `git switch <pull request's branch>` and `git pull --ff-only`.
4. Build only what the issue asks, and the room it needs, following the repository's standard and its instructions
   file. Something the issue leaves open that only the person can decide is a question for them, with options and a
   recommendation, not a guess.
5. Commit, then run `leima check` until it passes. When it, or the hook, refuses something, load `fixing-checks`.
   Commit each fix on top of what is there; `leima hook` refuses a forced push, so nothing already pushed is
   rewritten.
6. Push with `git push origin <branch>` and open the pull request with `gh pr create`, its body (given with
   `--body`) linking the issue so merging closes it. For a fix round, push the new commits to the same branch,
   without forcing, and say in their commit message what each finding became.

Don't review this change in this session: a verdict from a session that wrote on the branch doesn't count, as
`leima status` shows, and `leima land` merges nothing without verdicts that count.

Next: `review` with the pull request's number, in a new session, after the person has the pull request's branch
checked out at its head (`git fetch origin`, `git switch <branch>`, `git pull --ff-only`).
