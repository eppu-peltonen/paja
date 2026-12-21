---
name: build
description: Build one issue as one commit on its own branch, pass `leima check`, and open its pull request; or, given a pull request with review findings, fix those. Use when the person starts it with an issue or pull request number.
disable-model-invocation: true
argument-hint: "<issue number, or pull request number for a fix round>"
---

# Build one issue

The argument is an issue number, or the number of a pull request whose review asked for changes. When it is
missing, ask for it.

1. Read the issue (for a pull request, its linked issue, then every finding on it and in `leima status`).
2. Read its `Depends on` line. When an issue it names is still open, stop and say which: building on work that hasn't
   landed means building on code that may still change. The person decides whether to go on.
3. Work on a branch of its own made from the default branch (for a fix round, the pull request's branch). `leima hook`
   refuses writes while the default branch is checked out.
4. Build only what the issue asks, and the room it needs, following the repository's standard and its instructions
   file. Something the issue leaves open that only the person can decide is a question for them, with options and a
   recommendation, not a guess.
5. Commit, then run `leima check` until it passes. When it, or the hook, refuses something, load `fixing-checks`.
   A change lands as one commit (`leima land` refuses more), so fold fixes into it.
6. Push the branch and open the pull request with `gh`, its body linking the issue so merging closes it. For a fix
   round, push to the same pull request and say in a comment what each finding became.

Don't review this change in this session: a verdict from a session that wrote on the branch doesn't count, as
`leima status` shows, and `leima land` merges nothing without verdicts that count.

Next: `review` with the pull request's number, in a new session.
