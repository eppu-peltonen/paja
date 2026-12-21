---
name: land
description: Land one reviewed pull request with `leima land` - say in plain words what it still needs, hand the person the approval command when one is theirs, and merge once nothing is missing. Use when the person starts it with a pull request number.
disable-model-invocation: true
argument-hint: "<pull request number>"
---

# Land one pull request

The argument is the pull request's number. When it is missing, ask for it.

1. Confirm with `git status -b` that the session is on the pull request's branch, and that `git log -1` is the head
   `gh pr view <number> --json headRefOid` names. `leima hook` refuses a checkout, switch, fetch or pull in a session,
   so when it isn't, stop and print for the person to run in their own terminal, then to start `land` again in a new
   session: `git fetch origin`, `git switch <branch>` and `git pull --ff-only`. `leima land` fetches the default
   branch on its own. Then run `leima status`.
2. Say in plain words what it still needs, each with who supplies it:
   - `leima check`'s pass: `leima land` runs it when the stamp is missing; a failure goes back to `build`.
   - a review that counts, or a second one for a high-risk change: `review` in a new session.
   - changes a review asked for: `build` with this number, in a new session.
   - the owner's approval, or the boundary approval for a change at the safety boundary: the person's alone.
3. For an approval the person owes, print the command for them to run in their own terminal, in this checkout, with
   the head commit `leima status` names: `leima approve --commit <head>`, with `--boundary` for the boundary
   approval. Don't run it yourself: the hook refuses it in every session, and `leima approve` refuses itself when a
   harness started it. Wait for the person to say they ran it, then run `leima status` again.
4. When nothing is missing, run `leima land --pr <number>`. It merges only when everything is there; when it refuses
   it changes nothing and lists what is missing, so go back to step 2 with that list.
5. Report the outcome: the merge and its method, and the record `leima land` wrote on the pull request. When it says
   the record wasn't written, say so and show its reason.

Next: `build` with the next issue's number, in a new session, after the person makes its branch
(`git fetch origin`, `git switch -c <branch> origin/<default branch>`).
