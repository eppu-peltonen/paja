---
name: plan
description: Turn an idea, a document or a milestone into an ordered list of issues, each small enough for one session, and, once the person approves it, hand them the commands that file the issues. Use when the person starts it with what they want built.
disable-model-invocation: true
argument-hint: "<idea, document path or milestone>"
---

# Plan the work as issues

The argument is what to plan: an idea in words, the path of a document, or a milestone's name. When it is missing,
ask for it.

1. Read what the argument points to, then the code it bears on and the repository's standard: the instructions file
   and the files of the standard folder as they are on the default branch (`git show origin/HEAD:.leima/<file>`, or
   `.paja/` when the repository keeps its standard there). Find what exists already and where each change belongs.
2. Split the work into issues. Load `writing-specs` for their format. Each issue is one concern a single session can
   build and a reviewer can read cold; when one would need a reshaping of code first, the reshaping is an issue of its
   own that comes before it.
3. Order them so each depends only on issues before it, and say which one each depends on.
4. Show the person the whole list (titles in order, the dependencies, then each body as it will be filed) and ask them
   to approve or edit it. When they edit one issue, show it again. Whether the list is right is their decision, and
   no `leima` command holds it, so the filing waits for their approval.
5. Filing is the person's step: `leima hook` refuses `gh issue create` in a session. Once they approve, go through the
   issues in order. For each, write its body to a file in the worktree that git doesn't track, and print
   `gh issue create --title "<title>" --body-file <file>` for them to run in their own terminal. When they say it ran,
   read its number back with `gh issue list`, and put that number in the `Depends on` line of each later issue that
   depends on it before printing that one. Then delete the body files, and report each number with its title.

When something only the person can decide comes up (what is in or out of scope, a preference), ask it with options
and a recommendation rather than guessing.

Next: `build` with the first issue's number, in a new session, after the person makes its branch
(`git fetch origin`, `git switch -c <branch> origin/<default branch>`).
