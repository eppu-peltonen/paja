---
name: status
description: Summarise Paja's queue (active, queued, escalated and waiting items), its latest events and any question waiting for an answer. Use when the person asks what Paja is doing, what's queued, or whether Paja needs them.
---

# Paja status

Use only the `paja` MCP tools and don't run shell commands. Apart from the sync in step 1, which imports new issues, change nothing.

1. Call `work_sync` to import the latest issues with the work label. If it fails (for example `gh` isn't signed in), say so in one line and go on with the queue as it is.
2. Call `work_list`. Group the open items by status, starting with what waits on the person: **escalated** first, then **active**, then **queued** (oldest first, which is the order Paja takes them), then **waiting** (items that wait on something outside the factory and need nobody). Leave out landed and closed items, but give their count.
3. For each escalated item, show its number, title, link and its `note`, which is the question Paja asked, with `paja work answer <number> "<your answer>"`. End that part with: or answer with `/paja:answer`.
4. For each waiting item, show its number, title and its `note`, which says what it waits for, with `paja work set <number> queued` to queue it again.
5. Call `log` with `limit` 10 and describe the latest events in plain words (for example "round 2 of #31: the checks failed", "landed #12"), newest first.
6. Where an item has a `usage` total, give its estimated cost and turns in one short line.

7. Call `usage` with `since` set to today's UTC date (`YYYY-MM-DD`) and mention today's total in one line: steps, tokens in and out, and how many steps were unknown. If it fails or has no steps, say nothing about it.

Keep it short: a few lines per group, no raw JSON.
