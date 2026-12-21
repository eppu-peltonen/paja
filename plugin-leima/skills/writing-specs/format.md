# The issue format

Sections in this order, each present; write "None." under one that has nothing.

| Part | What it holds |
| --- | --- |
| Title | Verb first, says what changes, under about 70 characters. |
| `## Goal` | The behaviour wanted and why, in plain sentences, from the user's side. |
| `## What to do` | What to build, as a list. Where it goes (module, files) and the design: what the interface gains, what stays hidden, the direction of any new dependency. |
| `## Out of scope` | What a builder might reasonably do but must not here, and where it goes instead (a later issue). |
| `## Done when` | A checklist (`- [ ]`) a reviewer verifies from the diff and its tests, one checkable fact per line. |
| `## Assumptions` | What the writer took as given and didn't check, each with what to do if it is wrong. |
| `Depends on #N` | One line naming each issue that must land first, or `Depends on nothing`. |
| `Touches:` | One line listing the paths the change is expected to change. |

## Example

```markdown
Add a /health endpoint

## Goal
The hosting platform checks the app is up by calling GET /health, and restarts it when the call fails.

## What to do
- GET /health answers 200 with {"status": "ok"}, from the router module, beside the other routes.
- It reads nothing: no database, no outside service.

## Out of scope
Checking the database or other dependencies; that is a readiness check, a later issue.

## Done when
- [ ] GET /health returns 200 and {"status": "ok"}
- [ ] A test in the router's tests calls it through the app and checks both

## Assumptions
- The platform accepts any 200 answer. If it wants a set body, the body changes, not the route.

Depends on nothing

Touches: src/routes.rs, src/routes/tests.rs
```
