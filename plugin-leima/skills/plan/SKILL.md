---
name: plan
description: Turn an idea, a document or a milestone into an ordered list of issues, each small enough for one session, and file them once the person approves. Use when the person starts it with what they want built.
disable-model-invocation: true
argument-hint: "<idea, document path or milestone>"
---

# Plan the work as issues

The argument is what to plan: an idea in words, the path of a document, or a milestone's name. When it is missing,
ask for it.

1. Read what the argument points to, then the code it bears on and the repository's standard (the instructions file
   and the standard folder `leima kaava` shows). Find what exists already and where each change belongs.
2. Split the work into issues. Load `writing-specs` for their format. Each issue is one concern a single session can
   build and a reviewer can read cold; when one would need a reshaping of code first, the reshaping is an issue of its
   own that comes before it.
3. Order them so each depends only on issues before it, and say which one each depends on.
4. Show the person the whole list (titles in order, the dependencies, then each body as it will be filed) and ask them
   to approve or edit it. File nothing until they approve; when they edit one issue, show it again.
5. On approval, file the issues in order with `gh`, each `Depends on` line naming the number its dependency was given.
   Report each number with its title.

When something only the person can decide comes up (what is in or out of scope, a preference), ask it with options
and a recommendation rather than guessing.

Next: `build` with the first issue's number, in a new session.
