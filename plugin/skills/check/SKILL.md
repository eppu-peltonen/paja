---
name: check
description: Check that a Paja run of this repository can start, part by part, and explain each failure with its fix. Use when the person asks whether Paja is set up, why `paja run` fails, or after an error that mentions git, gh, claude, labels or the sandbox.
---

# Paja check

Use only the `paja` MCP tools and don't run shell commands. Change nothing.

1. Call `run_check`. It checks the checkout Claude Code runs in, the same as `paja run --check`.
2. If `ok` is true, say so in one line and mention any warnings with their `fix`.
3. Otherwise go through each check whose status is `failed`, then each `warning`: name its `part` (Jono, Ahjo, Mestari, Vasara or Paja), say in plain words what it checks, what `detail` says is wrong, and the exact `fix`. Give failures first, and don't list passing checks one by one.
4. Offer to call `run_check` again once the person has applied the fixes, and say how many failures are left.

Keep it short, no raw JSON. If `run_check` itself returns an error (for example the folder isn't a git repository), show the error and its fix.
