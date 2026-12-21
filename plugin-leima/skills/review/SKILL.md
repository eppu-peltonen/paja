---
name: review
description: Review one pull request cold, from a session that wrote nothing on its branch - read the issue, the diff and the standard, report findings by severity and give the verdict with `leima review`. Use when the person starts it with a pull request number.
disable-model-invocation: true
argument-hint: "<pull request number>"
---

# Review one pull request

The argument is the pull request's number. When it is missing, ask for it.

1. If this session wrote a file or made a commit on this pull request's branch, stop now, give no verdict, and say
   why: a review counts only from a session that wrote nothing. `leima review` would keep the verdict, but
   `leima status` would list it as not counting and `leima land` would merge nothing on it.
2. Confirm with `git status -b` that the session is on the pull request's branch, and that `git log -1` is the head
   `gh pr view <number> --json headRefOid` names. `leima hook` refuses a checkout, switch, fetch or pull in a session,
   so when it isn't, stop without a verdict and print for the person to run in their own terminal, then to start
   `review` again in a new session: `git fetch origin`, `git switch <branch>` and `git pull --ff-only`.
3. Run `leima status`. It lists each verdict with its session and, for one that doesn't count, why; when a verdict
   from this session is there and doesn't count, stop as in step 1.
4. Read the linked issue, then the whole diff against the default branch (`git diff origin/HEAD...HEAD`), then the
   standard: the instructions file and the files of the standard folder as they are on the default branch
   (`git show origin/HEAD:.leima/<file>`, or `.paja/` when the repository keeps its standard there), not as the
   branch has them. Read the code around the diff where the diff alone doesn't settle a question.
5. Judge the change against its issue: does it do what `Done when` lists, and only that; does it follow the standard;
   are its tests real; does it break anything around it. Write nothing while reviewing: no edits, no commits, no fixes.
   Any write would make this session's verdict not count (step 1).
6. Report the findings by severity, each with its file and line and what to change:
   - **Blocker**: wrong, unsafe, or not what the issue asks; the change must not land with it.
   - **Should fix**: a real problem that is not a blocker.
   - **Note**: worth knowing; needs no change.
7. Give the verdict on the commit checked out, as a command of its own (the hook ties it to this session only then):
   `leima review --approve` when nothing is a blocker or should fix, else `leima review --changes "<the findings in
   one line>"`. Then run `leima status` and report what it says the change still needs.

Next: `land` with this number when the verdict approved, in any session on this branch; otherwise `build` with this
number for a fix round, in a new session, after the person brings the branch up to date (`git fetch origin`,
`git switch <branch>`, `git pull --ff-only`).
