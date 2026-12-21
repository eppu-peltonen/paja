---
name: writing-specs
description: The issue format for work that lands with Leima - title, Goal, What to do, Out of scope, a Done when checklist, Assumptions, Depends on and Touches - and how to shape one issue. Use when writing or filing an issue, as `plan` does.
user-invocable: false
---

# Writing an issue

An issue is what one session builds and a reviewer reads cold to judge the change. The format, with an example, is
in [format.md](format.md) beside this file; follow it section by section.

Guidance for shaping one:

- **One concern per issue.** A change that is reviewed alone can be reverted alone. When the work holds several
  concerns, write one issue each and order them.
- **Small enough for one session.** When the code the change lands in is already over its budget, or the seam it
  needs is missing, the issue is the reshaping, with behaviour unchanged, and the change itself is named under
  `Out of scope` as the next issue.
- **Say the design, not only the behaviour.** Which module owns the change; what its interface gains or loses, in
  the caller's terms; what stays hidden; any new dependency between modules and the way it points; and what the
  code that decides must not touch directly (processes, files, network, the clock, raw outside data). Ground it in
  the repository's instructions file, its standard and the code as it is. For a change with no design in it (a doc
  fix, a version bump), one line saying why is enough.
- **Every line of `Done when` can be checked by a reader of the diff**, tests included: name the test that should
  exist, not "well tested".
- **Write down what you assumed**, so the person can correct it before the work starts instead of after.
- **Leave out secrets, private links, hostnames and personal details**; the repository may be public.
