---
name: setup
description: Set this repository up for Leima once, with the person - write the standard, the hooks and the CI job with `leima init`, fit the checks to the stack, and explain what `leima doctor` finds when the person runs it. Use when the person starts it in a repository that has no standard yet.
disable-model-invocation: true
---

# Set the repository up for Leima

This takes no argument. It needs `leima` on the `PATH`.

1. In a checkout of the default branch, run `leima init`. That checkout is only for this step, which runs before any
   hook is registered: once one is, `leima hook` refuses every call of a session on the default branch. It makes
   the branch `leima/init` and writes only what is missing, so running it again is safe.
   If it reports an error, show it to the person with the fix it names.
2. Explain each file it wrote in a sentence or two, from its first line, which says what reads it:
   - the standard folder (`.leima/`, or `.paja/` when that holds one): the checks, the quick checks, the
     structure rules, the protected names, the programs a session may run, and the high-risk and boundary lists;
   - the harness settings, which run `leima hook` before each tool call and when a session stops;
   - the CI workflow, which runs `leima check` on every pull request;
   - the section in the instructions file, which says how a change lands.
3. Fit the checks to the stack with the person. Read the build files and the CI the repository already has, and
   propose the commands for `checks` (everything a change must pass) and `quick` (the fast ones the stop hook runs).
   When `leima init` didn't recognise the stack it left them for the person to fill in, and said so. Make the edits
   the person agrees to; run each command once to show it works here.
4. Show the person the whole diff and ask whether to commit it. Committing, pushing and opening the pull request are
   theirs to approve, one step at a time.
5. Once the pull request has merged, hand the person the check, since `leima hook` refuses `leima doctor` in a
   session: print `git fetch origin` and then `leima doctor` for them to run in their own terminal, from whichever
   branch is checked out (it reads the default branch itself), and ask them to paste its output. For each part that
   fails, say in plain words what it means and the fix it names. A note (such as an unprotected default branch) is
   not a failure; say what it means anyway.

The plugin is installed per person, not per repository: a teammate installs it themselves (see the workflow page
in Leima's docs).

Next: `plan`, in this session or a new one.
