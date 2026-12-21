---
name: fixing-checks
description: What to do when `leima check` fails or `leima hook` refuses a call - read the reason, fix the cause, run again, and stop after three tries on the same failure. Use when a check fails or the hook blocks something.
user-invocable: false
---

# When a check fails or the hook refuses

`leima check` prints what failed (the structure rule and its fix, or the check and its last lines). `leima hook`
says why it refused a call and what to do instead.

1. Read the whole reason. It names the file, rule or command, and usually the fix.
2. Fix the cause in the change itself: the code, the test it broke, the rule it went over.
3. Run `leima check` again (or retry the call the way the refusal says).
4. When the same failure is still there after three tries, stop. Tell the person what failed, what each try changed,
   and what you think the cause is.

What doesn't make a change pass, and the command that holds each:

- **Editing the standard or the harness settings.** `leima check` reads the standard from the default branch, never
  from this one, so the edit changes no verdict; the standard and `.claude/` are on the high-risk and boundary lists,
  so `leima land` merges such a change only with the owner's approval; and `leima hook` refuses writes to `.claude/`
  and the other protected names.
- **Another way to run a refused command** (a script, another shell, another tool). `leima hook` judges every call
  by the same bounds, and a change made around it still meets `leima check` and the review that `leima land` needs.
- **Skipping or deleting a test, or weakening one so it passes.** The reviewer reads the diff against the issue and
  refuses it with `leima review --changes`, and `leima land` merges nothing without a review that counts. A test that
  fails for a reason outside the change is something to tell the person, with its output.
