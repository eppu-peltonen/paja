// What Paja Desk's screen shows, as plain functions of the core's JSON: no document, no Tauri.
// desk.js draws with them; `node --test desk/ui/view.test.js` (the desk CI job) tests them.
"use strict";

const MAX_WORKERS = 32;
const FILES_SHOWN = 3;

// `7m 13s`, `1h 5m`, `42s`.
function duration(ms) {
  const secs = Math.max(0, Math.round((ms || 0) / 1000));
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  const s = secs % 60;
  return h ? `${h}h ${m}m` : m ? `${m}m ${s}s` : `${s}s`;
}

// `842`, `12.3k`, `2.6M`.
function tokens(n) {
  const v = Math.max(0, Number(n) || 0);
  if (v >= 1e9) return `${(v / 1e9).toFixed(1)}G`;
  if (v >= 1e6) return `${(v / 1e6).toFixed(1)}M`;
  if (v >= 1e3) return `${(v / 1e3).toFixed(1)}k`;
  return String(Math.round(v));
}

function usd(n) {
  return `$${(Number(n) || 0).toFixed(2)}`;
}

// A cost that is still growing: with a `+` while some tokens' cost isn't known yet (an agent
// still running, whose cost Claude Code says only when it ends).
function spend(n, uncosted) {
  return `${usd(n)}${Number(uncosted) > 0 ? "+" : ""}`;
}

// The tooltip of a cost shown with a `+`, empty for one that is complete.
const SPEND_OPEN = "A running agent's cost is added when it finishes; its tokens count already.";
function spendTitle(uncosted) {
  return Number(uncosted) > 0 ? SPEND_OPEN : "";
}

// The first few files and how many more there are: `{ shown, more, text }`.
function files(paths, shown = FILES_SHOWN) {
  const all = paths || [];
  const head = all.slice(0, shown);
  const more = all.length - head.length;
  const text = head.join(", ") + (more > 0 ? (head.length ? ` +${more} more` : `+${more} more`) : "");
  return { shown: head, more, text };
}

// The class of an item's colour, `tag-c0` to `tag-c15` (the item-tag palette in tokens.css), from
// its number, so one item has one colour on every part of the screen. Consecutive numbers land far
// apart (the golden angle around the palette's sixteen hues).
const TAG_COLOURS = 16;
function colourTag(number) {
  const hue = (Number(number) * 137.508) % 360;
  return `tag-c${((Math.round(hue / (360 / TAG_COLOURS)) % TAG_COLOURS) + TAG_COLOURS) % TAG_COLOURS}`;
}

// A shape for an item's number, shown with its colour, so neighbours differ in two ways.
const GLYPHS = ["▷", "▲", "◆", "▼", "□", "◇", "▽", "△"];
function glyph(number) {
  const n = Math.abs(Math.trunc(Number(number) || 0));
  return GLYPHS[n % GLYPHS.length];
}

// ---- Status -----------------------------------------------------------------------------------

// The one status vocabulary (docs/design/desk.md, Status): every state Desk shows, on a card, a
// worker, a run, an event or the factory, is one of these, with its word, its icon and its tone (the
// support colour: `info`, `success`, `warning`, `error` or `gray`). The word is always shown, so
// no state is told by colour alone.
const STATUSES = {
  running: { word: "running", icon: "◐", tone: "info" },
  waiting: { word: "waiting", icon: "○", tone: "gray" },
  "needs-you": { word: "needs you", icon: "!", tone: "warning" },
  landed: { word: "landed", icon: "✓", tone: "success" },
  failed: { word: "failed", icon: "✕", tone: "error" },
  stopped: { word: "stopped", icon: "■", tone: "gray" },
  paused: { word: "paused", icon: "‖", tone: "warning" },
  stopping: { word: "stopping", icon: "◧", tone: "warning" },
  passed: { word: "passed", icon: "✓", tone: "success" },
  refused: { word: "refused", icon: "✕", tone: "error" },
  problem: { word: "problem", icon: "⚠", tone: "warning" },
};
// The core's names for those states: an item's status, a board column, a worker's outcome, a
// stage's state, a reviewer's verdict, a round's verdict (`run.round`, run/verdict.rs).
const STATUS_OF = {
  pass: "passed", block: "refused", pending: "waiting",
  land: "passed", changes: "refused",
  active: "running", now: "running",
  queued: "waiting", backlog: "waiting", ready: "waiting", blocked: "waiting", idle: "waiting", todo: "waiting",
  escalated: "needs-you", held: "needs-you", needs_you: "needs-you", escalate: "needs-you", question: "needs-you",
  done: "landed",
  error: "failed",
  checks_failed: "failed", structure: "failed", ci_failed: "failed", conflict: "failed",
  no_change: "failed", index_flags: "failed", turn_limit: "failed",
  usage_limit: "paused",
  down: "stopped", closed: "stopped",
};
// `{ key, word, icon, tone }` for `state`, one of the keys above or a core name for one. A state
// this Desk doesn't know shows its own word, grey.
function status(state) {
  const key = STATUSES[state] ? state : STATUS_OF[state];
  if (!key) return { key: "unknown", word: String(state ?? "unknown"), icon: "?", tone: "gray" };
  return { key, ...STATUSES[key] };
}

// A round's verdict as one state for `status`. A round its reviewers ended writes each one's
// verdict joined by commas (`land,changes`): every one `land` passed it, one `escalate` needs the
// person, else one `changes` sent it back. Any other word, or a list with a word no reviewer
// gives, is kept as written.
const REVIEW_VERDICTS = ["land", "changes", "escalate"];
function roundState(verdict) {
  const reviews = String(verdict ?? "").split(",");
  if (reviews.length < 2 || !reviews.every((v) => REVIEW_VERDICTS.includes(v))) return verdict;
  if (reviews.every((v) => v === "land")) return "land";
  return ["escalate", "changes"].find((v) => reviews.includes(v)) ?? verdict;
}

// How a stage's state reads, for its segment's tooltip; its colour is the status it maps to.
const STAGE_STATES = { done: "done", now: "in progress", failed: "failed", todo: "not started" };
function stageName(stage) {
  return stage.round != null && stage.name !== "plan" ? `${stage.name}, round ${stage.round}` : stage.name;
}
function stageTitle(stage) {
  return `${stageName(stage)}: ${STAGE_STATES[stage.state] ?? stage.state}`;
}

// A card's stage bar: one segment per stage, each `{ tone, title }` (`todo` for one not started,
// drawn as the empty track), and `label`, the bar's text alternative: the stage in progress, or
// the one the run stopped on (`review, round 2`).
function stageBar(stages) {
  const all = stages || [];
  const segments = all.map((s) => ({ tone: s.state === "todo" ? "todo" : status(s.state).tone, title: stageTitle(s) }));
  const at = all.find((s) => s.state === "now") ?? all.filter((s) => s.state === "failed").at(-1);
  const label = at ? stageName(at) : all.length && all.every((s) => s.state === "done") ? "every stage done" : "not started";
  return { segments, label };
}

// The tags that mark an item's risk and labels, each `{ key, text }`, in a fixed order: high risk
// (the card's `high_risk`), follow-up (the item's priority) and blocked (the card's `blocked`).
// Their colours are desk.css's, one per key.
function labelTags(card, item) {
  const tags = [];
  if (card?.high_risk) tags.push({ key: "high-risk", text: "high risk" });
  if (item?.priority === "follow-up") tags.push({ key: "follow-up", text: "follow-up" });
  if (card?.blocked) tags.push({ key: "blocked", text: "blocked" });
  return tags;
}

// `first`, `rework 1`, `rework 2`: the review round (1 up) as the person reads it.
function roundLabel(round) {
  return !round || round <= 1 ? "first" : `rework ${round - 1}`;
}

// The first line of a question, for one-line lists.
function firstLine(text) {
  const line = String(text || "").split(/\r?\n/).find((l) => l.trim());
  return line ? line.trim() : "";
}

// `text` cut to `max` characters at a word, with an ellipsis when it was longer.
function short(text, max = 80) {
  const t = String(text || "");
  if (t.length <= max) return t;
  const cut = t.slice(0, max);
  const at = cut.lastIndexOf(" ");
  return `${(at > max / 2 ? cut.slice(0, at) : cut).trimEnd()}…`;
}

// The worker count after adding or removing one, within 0 to MAX_WORKERS; null when it can't move.
function workersAfter(target, delta) {
  const next = Number(target) + delta;
  return next < 0 || next > MAX_WORKERS ? null : next;
}

// How many busy workers are beyond the worker count the factory keeps. The core lets every busy worker
// finish and closes whichever frees first, so no card is the one that closes.
function shrinkBy(status) {
  if (status.state !== "running") return 0;
  return Math.max(0, (status.workers || []).length - (status.target ?? 1));
}

// The cards of the workers region, from `pool_status`: one per worker the factory keeps (at least
// the busy ones), busy ones first in worker order. While the factory is stopped every card is idle.
function workerCards(status) {
  const running = status.state === "running";
  const busy = running ? [...status.workers].sort((a, b) => a.worker - b.worker) : [];
  const keep = Math.max(status.target ?? 1, busy.length);
  const merging = new Set(status.merging || []);
  const cards = busy.map((worker) => ({
    kind: "busy",
    worker,
    merging: status.landing === worker.number || merging.has(worker.number),
  }));
  for (let i = busy.length; i < keep; i++) cards.push({ kind: "idle" });
  return cards;
}

// The waiting items that wait only for a free worker, and the others with their reason.
function splitWaiting(waiting) {
  const ready = (waiting || []).filter((w) => w.ready);
  return { ready, other: (waiting || []).filter((w) => !w.ready) };
}

// The items that need the person (escalated: Paja stopped on them until the person answers),
// the open ones, and those whose issue closed.
function heldItems(items) {
  const held = (items || []).filter((i) => i.status === "escalated");
  return { open: held.filter((i) => i.open), closed: held.filter((i) => !i.open) };
}

// The factory part that holds a worker's item at its stage: Ahjo sets up the environment,
// Mestari's agents build and land, Vasara checks, reviews and waits for CI.
const STAGE_PART = { starting: "Ahjo", build: "Mestari", checks: "Vasara", review: "Vasara", land: "Mestari" };
function partOf(worker) {
  if (worker.stage === "land" && worker.step === "ci") return "Vasara";
  return STAGE_PART[worker.stage] ?? "Mestari";
}

// What a worker's item is going through, in plain words.
function doing(worker) {
  switch (worker.stage) {
    case "starting":
      return "sets up the worktree and ports";
    case "build":
      if (worker.step === "fix") return "fixer works on the review's findings";
      if (worker.step === "arbiter") return "arbiter thinks the escalation through";
      return "builder writes the change";
    case "checks":
      return "runs the checks";
    case "review": {
      const n = (worker.reviews || []).length;
      // Mestari runs a round's reviewers one after another (mestari/mod.rs), so the first pending
      // verdict is the one at work; this wording depends on that.
      const at = (worker.reviews || []).indexOf("pending");
      if (n > 1) return at >= 0 ? `reviewer ${at + 1} of ${n} reads the diff` : `${n} reviewers have read the diff`;
      return "a reviewer reads the diff";
    }
    case "land":
      return worker.step === "ci" ? "waits for CI" : "lands the change";
    default:
      return worker.stage || "";
  }
}

// The factory strip: one station per part, in the order work flows, each with what it holds
// now. `status` is `pool_status`, `items` the repository's work items.
// Each station is `{ part, does, count, label, rows: [{ number, text }], note, empty, state }`,
// `empty` what its tile says with nothing in it and `state` the status it shows (Posti's needs
// you while it holds an item), else null.
function stations(status, items) {
  const workers = status?.workers || [];
  const waiting = status?.waiting || [];
  // Items set waiting (here, or from another machine) wait outside the factory, not in the queue.
  const queued = waiting.filter((w) => !w.outside);
  const parked = waiting.filter((w) => w.outside);
  const at = (part) => workers.filter((l) => partOf(l) === part);
  const worker = (l) => ({ number: l.number, text: doing(l) });
  const held = heldItems(items).open;
  const envs = status?.envs || [];
  const last = (status?.landed || [])[0];
  return [
    {
      part: "Jono", does: "Work queue, GitHub issues", count: queued.length, label: "queued",
      rows: queued.map((w) => ({ number: w.number, text: w.ready ? "ready, waits for a worker" : w.why })),
      note: parked.length ? parked.map((w) => `#${w.number} ${w.why}`).join("; ") : "",
      empty: "Queued items appear here.", state: null,
    },
    {
      part: "Ahjo", does: "Environments: worktree and ports", count: envs.length, label: "open",
      rows: envs.map((e) => ({
        number: e.number,
        text: `${e.kind === "work" ? "" : `${e.kind} · `}ports ${e.port_base}-${e.port_base + e.port_count - 1}`,
      })),
      note: at("Ahjo").length ? `setting up ${at("Ahjo").length}` : "",
      empty: "Open environments appear here.", state: null,
    },
    {
      part: "Mestari", does: "Builds, fixes and lands", count: at("Mestari").length, label: "working",
      rows: at("Mestari").map(worker), note: "", empty: "Items being built or landed appear here.", state: null,
    },
    {
      part: "Vasara", does: "Checks, CI and reviewers", count: at("Vasara").length, label: "verifying",
      rows: at("Vasara").map(worker), note: "", empty: "Items being checked or reviewed appear here.", state: null,
    },
    {
      part: "Posti", does: "Asks you, sends notices", count: held.length, label: "need you",
      rows: held.map((i) => ({ number: i.number, text: short(firstLine(i.brief?.decision || i.note)) || "waits for your answer" })),
      note: "", empty: "Items that wait for your answer appear here.", state: held.length > 0 ? "needs-you" : null,
    },
    {
      part: "Main", does: "Landed in the last 24 hours", count: status?.landed_last_day ?? 0, label: "landed",
      rows: [], note: last ? `last: #${last.number}` : "", empty: "", state: null,
    },
  ];
}

// Kaava's groups, in the order the factory view shows them, and what each file of Kaava (`paja
// kaava`'s `files`) says in its group: `text` follows the file's count of entries, `about` names
// what the file sets, for when it isn't on the default branch, and `fallback` says whether Paja
// then has a default for it (true) or there is none of it (false: no checks, no paths that wait
// for the person).
const KAAVA_GROUPS = ["What agents are told", "What a change must pass", "How work comes in and goes out"];
const KAAVA_FILES = {
  "CLAUDE.md": { group: 0, text: "lines of project guide", about: "a project guide", fallback: false },
  ".paja/commands": { group: 0, text: "lines naming programs agents may run, besides git", about: "what agents may run", fallback: true },
  ".paja/protected": { group: 0, text: "files agents may never edit", about: "files agents may never edit", fallback: true },
  ".paja/setup": { group: 0, text: "lines of sandbox setup", about: "sandbox setup", fallback: true },
  ".paja/checks": { group: 1, text: "check commands", about: "check commands", fallback: false },
  ".paja/structure": { group: 1, text: "structure rules", about: "structure rules", fallback: false },
  ".paja/high-risk": { group: 1, text: "high-risk paths: two reviewers", about: "high-risk paths", fallback: false },
  ".paja/boundary": { group: 1, text: "paths that wait for you", about: "paths that wait for you", fallback: false },
  ".paja/ci": { group: 1, text: "lines of CI settings", about: "CI", fallback: true },
  ".paja/labels": { group: 2, text: "issue labels", about: "issue labels", fallback: true },
  ".paja/queue": { group: 2, text: "rules for whose issues are work", about: "whose issues are work", fallback: true },
  ".paja/notify": { group: 2, text: "push URL for notices", about: "the push URL for notices", fallback: true },
};

// The Kaava region: what every agent works from, from `kaava`'s JSON. `at`, the default branch's
// commit; `groups`, each a title and its rows `{ count, text, file }`, one per file on the branch
// (a group with none left out; `.paja/models` is `roles`, and a file this list doesn't know yet
// joins the first group by its name); of the files that aren't, `defaults` are those Paja's
// defaults set and `none` those there is none of, each `{ about, file }`; `roles`, each agent
// role's model, `settings` when the person chose it in Settings. Null when Kaava couldn't be read.
function kaavaView(kaava) {
  if (!kaava || kaava.error) return null;
  const at = kaava.branch && kaava.commit ? `${kaava.branch} ${kaava.commit.slice(0, 7)}` : "no default branch";
  const rows = KAAVA_GROUPS.map(() => []);
  const defaults = [];
  const none = [];
  for (const f of kaava.files || []) {
    if (f.path === ".paja/models") continue;
    const file = f.path.replace(/^\.paja\//, "");
    const known = KAAVA_FILES[f.path] || { group: 0, text: "entries", about: file, fallback: false };
    if (f.present) rows[known.group].push({ count: f.entries, text: known.text, file });
    else (known.fallback ? defaults : none).push({ about: known.about, file });
  }
  const groups = KAAVA_GROUPS.map((title, i) => ({ title, rows: rows[i] })).filter((g) => g.rows.length);
  const roles = (kaava.roles || []).map((r) => ({ role: r.role, model: r.model, settings: r.set_in === "settings" }));
  return { at, groups, defaults, none, roles };
}

// The part an activity line belongs to.
function eventPart(event) {
  const d = event.data || {};
  switch (event.kind) {
    case "pool.admitted":
      return "Jono";
    case "run.step":
      return ["checks", "ci"].includes(d.role) || /^(re-)?review/.test(String(d.role || "")) ? "Vasara" : "Mestari";
    case "run.round":
      return "Vasara";
    case "run.escalated":
      return "Posti";
    default:
      return "Mestari";
  }
}

// One activity line from a `pool.*` or `run.*` event, or null for the events the strip skips:
// `{ ts_ms, what, state, number, detail, part }`, `state` the status a line that reports one
// shows (its `what` is that status's word), else null.
function activityLine(event) {
  const d = event.data || {};
  const line = (what, detail) => {
    const state = ["failed", "landed", "needs-you"].includes(what) ? what : null;
    return { ts_ms: event.ts_ms, what: state ? status(state).word : what, state, number: d.number ?? null, detail, part: eventPart(event) };
  };
  switch (event.kind) {
    case "pool.admitted": {
      // A plan that failed names no files: the item runs alone, and the line says why.
      const named = files(d.paths).text;
      if (named) return line("admitted", `worker ${d.worker ?? "?"}: ${named}`);
      const why = d.source === "failed" ? `its files are unknown, so it runs alone${d.error ? ` (planning failed: ${d.error})` : ""}` : "no files named";
      return line("admitted", `worker ${d.worker ?? "?"}: ${why}`);
    }
    case "pool.worker":
      // Only a worker whose run failed: its error, which the queue's line repeats with what to do.
      if (d.stage !== "done" || d.outcome !== "error") return null;
      return line("failed", `worker ${d.worker ?? "?"}: ${d.error || "the run failed; the factory's output says why"}`);
    case "run.step":
      return line("step", [d.role, d.model].filter(Boolean).join(" on "));
    case "run.round":
      return line("round", `${d.round != null ? `round ${d.round} ` : ""}${d.verdict ?? ""}`.trim());
    case "run.landed": {
      const bits = [];
      if (d.merge_commit) bits.push(String(d.merge_commit).slice(0, 7));
      if (d.checks_passed != null) bits.push(`${d.checks_passed} checks`);
      return line("landed", bits.join(", "));
    }
    case "run.escalated":
      return line("needs-you", "waiting for your answer");
    case "pool.workers":
      return line("workers", `${d.workers} workers`);
    default:
      return null;
  }
}

// The activity strip's lines, oldest first (`pool_events` returns the newest first).
function activityLines(events) {
  return [...(events || [])].reverse().map(activityLine).filter(Boolean);
}

// An escalated item's brief as Desk shows it: the four sections, each option with whether
// Mestari recommends it. Null when the item has none (older logs, or not escalated), so the raw
// question shows instead.
function briefSections(item) {
  const b = item?.brief;
  if (!b) return null;
  return {
    sections: [
      { head: "What this item is", text: b.about || "" },
      { head: "What happened", text: b.happened || "" },
      { head: "The decision", text: b.decision || "" },
    ].filter((s) => s.text.trim()),
    options: (b.options || []).map((text, i) => ({ text, recommended: b.recommended === i })),
    why: b.why || "",
  };
}

// The line a needs-you row previews: the brief's decision, else the question.
function heldPreview(item) {
  return item?.brief?.decision || item?.note || "Paja is waiting for your answer.";
}

// An escalated item's talk with Mestari as Desk shows it, oldest first: what the person said,
// the reply, the answer Mestari offers (null when none) and what the reply cost (null when
// unknown).
function talkLines(item) {
  return (item?.talk || []).map((t) => ({
    said: t.said || "",
    reply: t.reply || "",
    answer: t.answer && t.answer.trim() ? t.answer : null,
    cost: typeof t.cost_usd === "number" ? usd(t.cost_usd) : null,
  }));
}

// How the Settings page names each of Paja's settings, the group it sits in and its unit.
const SETTING_LOOK = {
  "session-limit": { group: "Usage limits", label: "Session limit", unit: "% of the five-hour window", unset: "the repository's .paja/models, else" },
  "weekly-limit": { group: "Usage limits", label: "Weekly limit", unit: "% of the seven-day window", unset: "the repository's .paja/models, else" },
  "check-every": { group: "Pace", label: "Check for work every", unit: "minutes" },
  notifications: { group: "Notifications", label: "Desktop notifications", unit: "" },
  "push-url": { group: "Notifications", label: "Push URL", unit: "" },
  "unattended-host": { group: "Running", label: "Unattended runs without a sandbox", unit: "" },
};

function settingText(value) {
  return value == null ? "" : String(value);
}

// The Settings page's fields, from `paja --json settings`: one per setting, in its order, each
// `{ key, group, label, unit, kind, min, max, options, value, fallback, placeholder, unset,
// about }`. `kind` is `number`, `choice` or `text`; `value` is what is set ("" at the default),
// `fallback` the default as text, `placeholder` how an empty field shows it (the default, or
// `none`) and `unset` what decides while it is empty (`(default 90)`, or for the limits the
// repository's own line first). A setting this Desk has no look for still shows, under its key.
function settingFields(report) {
  return (report?.settings || []).map((s) => {
    const look = SETTING_LOOK[s.key] || { group: "Other", label: s.key, unit: "", unset: "" };
    const takes = s.takes;
    const kind = Array.isArray(takes) ? "choice" : takes && typeof takes === "object" ? "number" : "text";
    return {
      key: s.key,
      group: look.group,
      label: look.label,
      unit: look.unit,
      kind,
      min: kind === "number" ? takes.min : null,
      max: kind === "number" ? takes.max : null,
      options: kind === "choice" ? takes : [],
      value: settingText(s.value),
      fallback: settingText(s.default),
      placeholder: s.default == null ? "none" : String(s.default),
      unset: s.default == null ? "" : look.unset ? `(empty: ${look.unset} ${s.default})` : `(default ${s.default})`,
      about: s.about || "",
    };
  });
}

// The fields whose entered text a number setting can't take (not a whole number in its range),
// so Save refuses rather than send something the person didn't mean. Empty is fine: the default.
function badNumbers(report, entered) {
  return (report?.settings || [])
    .filter((s) => s.key in entered && s.takes && typeof s.takes === "object" && !Array.isArray(s.takes))
    .filter((s) => {
      const typed = String(entered[s.key] ?? "").trim().replace(/%$/, "").trim();
      if (typed === "") return false;
      const n = Number(typed);
      return !/^\d+$/.test(typed) || n < s.takes.min || n > s.takes.max;
    })
    .map((s) => s.key);
}

// The Settings page's fields under their headings: `[{ group, fields }]`, each group once, in
// the order its first field comes, so a heading never repeats.
function settingGroups(report) {
  const groups = [];
  for (const field of settingFields(report)) {
    const group = groups.find((g) => g.group === field.group);
    if (group) group.fields.push(field);
    else groups.push({ group: field.group, fields: [field] });
  }
  return groups;
}

// The message under each Settings field whose entered text Paja can't take, by key: a number
// out of its range or not a whole number. A field left out of `entered`, or fine, has none.
function settingErrors(report, entered) {
  const bad = badNumbers(report, entered);
  const errors = {};
  for (const field of settingFields(report)) {
    if (bad.includes(field.key)) {
      errors[field.key] = `Takes a whole number from ${field.min} to ${field.max}. Leave it empty for its default.`;
    }
  }
  return errors;
}

// The message under each model row's effort that names an effort with no model, by role.
function modelErrors(models, entered) {
  const errors = {};
  for (const role of effortsWithoutModel(models, entered)) {
    errors[role] = "An effort needs a model: choose the model too, or set the effort back to default.";
  }
  return errors;
}

// The messages under New work's fields, by field (`repo`, `title`), for `step`: `review` needs a
// repository and a title; `draft` (Write spec) a repository and some words, in the title or the
// body. `form` is `{ repo, title, body }` as typed. Empty when the step can go on.
function newWorkErrors(form, step) {
  const errors = {};
  if (!String(form?.repo ?? "").trim()) errors.repo = "Pick the repository to file the issue in.";
  const title = String(form?.title ?? "").trim();
  const body = String(form?.body ?? "").trim();
  if (step === "review" && !title) errors.title = "Give the issue a title: one line that says what you want.";
  if (step === "draft" && !title && !body) errors.title = "Say what you want, in the title or the body.";
  return errors;
}

// How Repositories shows a project New project made that isn't one of its repositories yet
// (`projects_unconnected`'s `{name, dir, connected}`): its tag, its button, and the line under its
// folder that says what to do. One connected to GitHub that wasn't added only needs Add.
function unconnectedProject(made) {
  if (made.connected) {
    return {
      tag: "Not added",
      action: "Add to Repositories",
      line: `Connected to ${made.connected}, with the plan's first milestone filed, but not added here. Add to Repositories, then Add.`,
    };
  }
  return {
    tag: "Not on GitHub",
    action: "Connect to GitHub",
    line: `Create an empty repository for ${made.name} on GitHub (no README, licence or .gitignore), then Connect to GitHub: Add files the plan's first milestone.`,
  };
}

// The toast a repository added from Repositories leaves: `{ title, text }`, naming the folder and
// how many items it brought.
function addedNotice(path, result) {
  const count = (result?.imported || []).length;
  return { title: "Repository added", text: `${path}: ${count} new ${count === 1 ? "item" : "items"}` };
}

// ---- New project ------------------------------------------------------------------------------

// New project is Mestari's planning interview (docs/setup.md, Planning it with Mestari), in four
// steps: Start, Plan (a round of questions at a time), Review plan, Create. `interview` below is
// the core's interview as `paja --json project show` prints it.

// The messages under New project's Start fields, by field (`name`, `folder`, `about`, `spec`):
// Start planning needs a name, a folder, and what is being built or a spec. `form` is `{ name,
// folder, about, spec }` as typed; `checked` is `new_project_check`'s reply, whose `errors` are
// the words for a value refused. Empty when the step can go on.
function projectErrors(form, checked) {
  const errors = { ...(checked?.errors || {}) };
  const blank = (key) => !String(form?.[key] ?? "").trim();
  if (blank("name")) errors.name = "Give the project a name: it names its folder, and the GitHub repository you create for it.";
  if (blank("folder")) errors.folder = "Give the folder the project goes in, as a full path.";
  if (blank("about") && blank("spec")) errors.about = "Say what you are building, or give your spec below.";
  if (blank("spec")) delete errors.spec;
  return errors;
}

// The folder field's helper text: where the project goes, from `new_project_check`'s `target`.
function projectTarget(checked) {
  return checked?.target ? `The project goes in ${checked.target}.` : "The project goes in this folder, under its name.";
}

// The step New project opens at for the interview the log holds (`new_project_open`'s): Plan
// while a round is open or a step stopped, Review plan once the plan is written, else Start
// (none yet, or the last one's project made: a new project starts empty).
function projectStepOf(interview) {
  if (interview?.state === "asking" || interview?.state === "stopped") return "plan";
  if (interview?.state === "planned") return "review";
  return "start";
}

// The interview to show after a step of interview `name` failed, from `new_project_open`'s reply
// (`opened`): the one the log holds when it is that one (the core recorded the step, which
// stopped), else null, so a refusal that recorded nothing never jumps to an older interview. One
// still at the step and round `shown` (the interview on screen) is not redrawn either, so what
// the person typed stays.
function projectAfterFailure(opened, name, shown) {
  const now = opened?.interview;
  if (now?.name !== name) return null;
  const same = shown?.name === now.name && shown?.state === now.state && shown?.round?.number === now.round?.number;
  return same ? null : now;
}

// What New project shows while a call to the core runs, by the call (`busy`): the label its
// button carries, disabled, and the info notification's title and text above the step.
const PROJECT_BUSY = {
  start: { button: "start", label: "Starting…", title: "Mestari is working", text: "Reading what you gave and preparing the first round" },
  send: { button: "send", label: "Sending…", title: "Mestari is working", text: "Reading your answers and preparing the next round or the plan" },
  rest: { button: "rest", label: "Sending…", title: "Mestari is working", text: "Taking its recommendations for the rest and preparing the plan" },
  goOn: { button: "send", label: "Going on…", title: "Mestari is working", text: "Running the step that stopped again" },
  sendBack: { button: "sendBack", label: "Sending back…", title: "Mestari is working", text: "Writing the plan again from your note" },
  make: { button: "make", label: "Making…", title: "Making the project", text: "Its steps appear below as they finish" },
};

// Which buttons New project shows, at most one primary. `state` is `{ step, running, busy,
// interview, report, failure }`: `running` while a call to the core runs, `busy` which call
// (`PROJECT_BUSY`'s keys); then Cancel reads Close, `busyButton` names the pressed button, in
// whose place Desk shows the inline loading saying `busyLabel`, and `working` is the
// notification that says what Mestari is doing. `report` is what Make project made, `failure` its error. On Plan,
// after a step that stopped there is no round to answer, so the primary goes on (`sendLabel`).
function projectView(state) {
  const step = state?.step ?? "start";
  const shown = { step, cancel: true, start: false, rest: false, send: false, sendLabel: "Send answers", sendBack: false, make: false, back: false, done: false, busyButton: null, busyLabel: "", working: null };
  const stopped = step === "plan" && state?.interview?.state === "stopped";
  if (stopped) shown.sendLabel = "Go on";
  if (state?.running) {
    const busy = PROJECT_BUSY[state.busy];
    if (busy) Object.assign(shown, { [busy.button]: true, busyButton: busy.button, busyLabel: busy.label, working: { title: busy.title, text: busy.text } });
    return shown;
  }
  if (step === "start") shown.start = true;
  else if (stopped) shown.send = true;
  else if (step === "plan") Object.assign(shown, { rest: true, send: true });
  else if (step === "review") Object.assign(shown, { sendBack: true, make: true });
  else if (state?.report) Object.assign(shown, { cancel: false, done: true });
  else if (state?.failure) shown.back = true;
  return shown;
}

// The progress indicator's state of each of New project's steps for the one shown: `current`,
// `complete` or `` (ahead).
function projectSteps(step) {
  const order = ["start", "plan", "review", "create"];
  const at = order.indexOf(step);
  return Object.fromEntries(order.map((s, i) => [s, i === at ? "current" : i < at ? "complete" : ""]));
}

// The answers the spec gave, for Plan's folded "Answered from your spec (N)": each `{ id, title,
// answer, quote, changed }`, the answer as it stands (the person's, once they changed it) and
// the spec's line it came from.
function specAnswers(interview) {
  const decided = new Map((interview?.decisions || []).filter((d) => d.id).map((d) => [d.id, d]));
  return (interview?.spec_answers || []).map((s) => {
    const mine = decided.get(s.id)?.by === "person";
    return { id: s.id, title: s.title, answer: mine ? decided.get(s.id).answer : s.answer, quote: s.quote, changed: mine };
  });
}

// A question's options as selectable tiles, each `{ key, text, recommended }` (`key` the
// option's number, from 0), then the person's own answer (`key` `own`). Mestari's recommended
// option is the one picked until the person picks another.
function questionTiles(question) {
  const options = (question?.options || []).map((text, i) => ({ key: String(i), text, recommended: i === question.recommended }));
  return [...options, { key: "own", text: "Your own answer", recommended: false }];
}

// What Send answers (or, with `rest`, Use your recommendations for the rest) sends for the open
// round, as `paja project answer` takes it, and the messages that stop it, by question id (an own
// answer picked but empty). `form` is `{ picks, own, changed }`: the tile picked per question id
// (the recommended one when missing), the own answer typed per question id, and the spec's
// answers changed, by id (an empty one is left as the spec said). After a step that stopped,
// `{}` goes on. `{ answers, errors }`.
function roundAnswers(interview, form, rest) {
  if (interview?.state === "stopped") return { answers: {}, errors: {} };
  const answers = {};
  const errors = {};
  for (const q of interview?.round?.questions || []) {
    const key = form?.picks?.[q.id] ?? String(q.recommended);
    const own = String(form?.own?.[q.id] ?? "").trim();
    if (key === "own" && own) answers[q.id] = { text: own };
    else if (key === "own") errors[q.id] = "Write your own answer, or pick one of the options.";
    else if (key === String(q.recommended)) answers[q.id] = { accept: true };
    else answers[q.id] = { pick: Number(key) };
  }
  const changed = Object.fromEntries(Object.entries(form?.changed || {})
    .map(([id, text]) => [id, String(text ?? "").trim()])
    .filter(([, text]) => text));
  if (Object.keys(changed).length) answers.changed = changed;
  if (rest) answers.rest = "recommend";
  return { answers, errors };
}

// Who made a decision of the plan, in the person's words.
const DECIDED_BY = { person: "You", spec: "Your spec", mestari: "Mestari" };

// The plan as Review plan lists it, in sections `{ title, items: [{ text, note }] }`: what it is
// and who uses it, the parts of the person's spec it still gives no place (Not covered, when
// there are any), the first version's stories, what is out of scope, each decision with who
// made it and why, the technologies, and then each milestone, its goal and its items in build
// order with what each waits for (`<milestone>.<item>`). Only the first milestone is filed when the
// project is connected; Paja files each next one when the one before it is done.
function planSections(plan) {
  if (!plan) return [];
  const lines = (list) => (list || []).map((text) => ({ text, note: "" }));
  return [
    { title: "What it is", items: [{ text: plan.summary, note: plan.users ? `For ${plan.users}` : "" }] },
    {
      title: "Not covered",
      items: (plan.not_covered || []).map((text) => ({ text, note: "Part of your spec in no item and not out of scope: send the plan back to place it" })),
    },
    { title: "First version", items: lines(plan.stories) },
    { title: "Out of scope", items: lines(plan.out_of_scope) },
    {
      title: "Decisions",
      items: (plan.decisions || []).map((d) => {
        const by = DECIDED_BY[d.by] ?? d.by;
        return { text: `${d.title}: ${d.answer}`, note: d.why ? `${by}: ${d.why}` : by };
      }),
    },
    {
      title: "Technologies",
      items: [{ text: (plan.technologies || []).join(", "), note: "" }],
    },
    ...(plan.milestones || []).map((milestone, m) => ({
      title: `Milestone ${m + 1}: ${milestone.title}`,
      items: [
        { text: milestone.goal, note: m === 0 ? "Filed when the project is connected" : "Filed when the one before it is done" },
        ...(milestone.items || []).map((item, i) => ({
          text: `${m + 1}.${i + 1}. ${item.title}`,
          note: item.depends_on?.length ? `After ${item.depends_on.join(", ")}` : "",
        })),
      ],
    })),
  ].filter((section) => section.items.some((item) => item.text));
}

// What Create lists of what Make project made (`paja init --new`'s report), and once connected,
// of `repo_connect`'s `connected` (`paja init --connect`'s): `[label, text, url?]` rows, the
// plan's issues it filed last, each with its link.
function projectResult(report, connected) {
  if (!report) return [];
  const rows = [
    ["Folder", report.directory],
    ["Skeleton", `${report.stack} (${report.skeleton})`],
    connected
      ? ["Repository", connected.repo, connected.url]
      : ["Repository", "None yet: create an empty one on GitHub, then connect it below."],
  ];
  for (const issue of connected?.issues || []) rows.push([`#${issue.number}`, issue.title, issue.url]);
  return rows;
}

// The message under a GitHub repository field (New project's Connect, Repositories' Add when
// given): empty when it can go on.
function remoteError(value) {
  return String(value ?? "").trim() ? "" : "Give the GitHub repository you created, as owner/name or its URL.";
}

// The toast for a project `repo_connect` connected and added from `path`: whether it pushed,
// and the step newer commits it left need.
function connectedNotice(path, result) {
  const c = result?.connected ?? {};
  const how = c.pushed ? "pushed and added" : "already on GitHub, added";
  const newer = c.unpushed ? ` Its newer commits were not pushed: ${c.next_steps?.[0] ?? "push them yourself or through a pull request."}` : "";
  return { title: "Repository connected", text: `${path} is now ${c.repo}, ${how}.${newer}` };
}

// The toast for a run `run_start` started on a repository Paja isn't set up for yet: the run
// sets it up first. Null when it is set up.
function settingUpNotice(repo, result) {
  if (!result?.setting_up) return null;
  return {
    title: "Setting Paja up first",
    text: `Paja isn't set up for ${repo} yet. The run opens Paja's setup pull request, merges it once its CI passes, then starts work; follow it in the run's output.`,
  };
}

// What Save sends: `{ key, value }` for each field whose entered text differs from what is set,
// `value: null` (back to the default) for one emptied, or for a choice set back to its default.
// `entered` maps keys to the text in each field.
function settingsChanges(report, entered) {
  const changes = [];
  for (const s of report?.settings || []) {
    if (!(s.key in entered)) continue;
    const now = settingText(s.value);
    let typed = String(entered[s.key] ?? "").trim();
    // A number may be typed as `85%`, which Paja takes as 85: compare it as Paja will store it.
    if (s.takes && typeof s.takes === "object" && !Array.isArray(s.takes)) typed = typed.replace(/%$/, "").trim();
    if (Array.isArray(s.takes) && s.value == null && typed === settingText(s.default)) typed = "";
    if (typed === now) continue;
    changes.push({ key: s.key, value: typed === "" ? null : typed });
  }
  return changes;
}

// The Settings page's model rows for one repository, from `paja --json settings models` and
// that repository's Kaava (`kaava`, for what `.paja/models` says; null when it couldn't be
// read): one per role, each `{ role, about, model, effort, file }`. `model` and `effort` are what
// is chosen ("" when the role follows the file); `file` says what the role runs on with nothing
// chosen: the file's model, or for an arbiter with no line the review's (as chosen here, else
// the file's), else the account's default.
function modelRows(models, kaava) {
  const fileModel = (role) => (kaava?.roles || []).find((r) => r.role === role)?.file_model || null;
  const chosen = (role) => (models?.roles || []).find((r) => r.role === role)?.model || null;
  return (models?.roles || []).map((r) => {
    let file = kaava ? fileModel(r.role) || "the account's default" : "unknown (Kaava couldn't be read)";
    const review = chosen("review") || fileModel("review");
    if (kaava && !fileModel(r.role) && r.role === "arbiter" && review) file = `${review} (as review)`;
    return {
      role: r.role,
      about: r.about || "",
      model: settingText(r.model),
      effort: settingText(r.effort),
      file,
    };
  });
}

// The choices of a model row's dropdown: first the repository's file (value "", labelled with
// what it gives the role), then the models Paja offers (`suggested`). A model chosen some other
// way (`paja settings model` takes any plain name) is kept as a choice too, so the dropdown
// shows it rather than losing it.
function modelOptions(models, row) {
  const offered = models?.suggested || [];
  const names = row.model && !offered.includes(row.model) ? [...offered, row.model] : offered;
  return [{ value: "", label: `.paja/models (${row.file})` }, ...names.map((m) => ({ value: m, label: m }))];
}

// The roles whose row adds an effort with no model, which Paja refuses: an effort needs a model.
// A row whose chosen model was cleared is a hand-back to the file (see `modelChanges`), whatever
// its effort still says.
function effortsWithoutModel(models, entered) {
  const chosen = (role) => (models?.roles || []).find((r) => r.role === role)?.model;
  return Object.entries(entered || {})
    .filter(([role, e]) => !String(e.model ?? "").trim() && String(e.effort ?? "").trim() && !chosen(role))
    .map(([role]) => role);
}

// What Save sends for the model rows: `{ role, model, effort }` for each row whose entered
// model or effort differs from what is chosen, with `model: null` (and `effort: null`) for a
// row emptied back to `.paja/models`. `entered` maps roles to `{ model, effort }`.
function modelChanges(models, entered) {
  const changes = [];
  for (const r of models?.roles || []) {
    if (!(r.role in entered)) continue;
    const model = String(entered[r.role].model ?? "").trim();
    const effort = model ? String(entered[r.role].effort ?? "").trim() : "";
    if (model === settingText(r.model) && effort === settingText(r.effort)) continue;
    changes.push({ role: r.role, model: model || null, effort: effort || null });
  }
  return changes;
}

// ---- Board ------------------------------------------------------------------------------------

// The board's columns, in the order work moves, from `pool_board`: each `{ key, title, count,
// hot, state, empty, cards, closed }`. Done counts every landed item, though it holds only the
// newest; needs you is hot while it holds any. `state` is its cards' status (`closed`, needs
// you's escalated items whose issue closed, are stopped, and not counted); `empty` the line it
// shows with no card.
const COLUMNS = [
  ["backlog", "Backlog", "Items that wait on another item or on planning appear here."],
  ["ready", "Ready", "Items that wait only for a free worker appear here."],
  ["needs_you", "Needs you", "Items Paja stopped on until you answer appear here."],
  ["running", "Running", "Items a run is working on appear here."],
  ["done", "Done", "Items that landed appear here."],
];
function boardColumns(board) {
  return COLUMNS.map(([key, title, empty]) => {
    const cards = board?.[key] || [];
    const count = key === "done" ? board?.done_total ?? cards.length : cards.length;
    const closed = key === "needs_you" ? board?.needs_you_closed || [] : [];
    return { key, title, count, hot: key === "needs_you" && count > 0, state: status(key).key, empty, cards, closed };
  });
}

// When the running factory started, for the uptime the header counts from; null while it is
// stopped or the core doesn't say.
function upSince(status) {
  return status?.state === "running" && status.started_ms != null ? status.started_ms : null;
}

// Whether a worker from `pool_board` is on an item.
function onItem(worker) {
  return worker.number != null;
}

// The header's workers, from `pool_board`: `working/all`, the workers on an item of all the factory
// has; `-` before the board is read.
function workersWorking(board) {
  if (!board) return "-";
  const workers = board.workers || [];
  return `${workers.filter(onItem).length}/${workers.length}`;
}

// The items that landed on `now`'s UTC day (the days the spend is counted in), from the done
// cards `pool_board` returns. It returns the newest only, so when every one it returned landed
// today and there are more, the count is at least that: `30+`.
const DAY_MS = 24 * 60 * 60 * 1000;
function landedToday(board, now) {
  const done = board?.done || [];
  const day = Math.floor(now / DAY_MS);
  const today = done.filter((c) => c.landed_ms != null && Math.floor(c.landed_ms / DAY_MS) === day).length;
  const more = today > 0 && today === done.length && (board?.done_total ?? done.length) > done.length;
  return `${today}${more ? "+" : ""}`;
}

// The figure tiles on Board and Factory, from `pool_board`, in order: each `{ key, label, value,
// note, title }`, `note` the line under the value ("" for none). Needs you is a figure like the
// others: what waits on the person is said by `needsNotice`.
function figureTiles(board, now) {
  const count = (key) => String((board?.[key] || []).length);
  return [
    { key: "needs", label: "Needs you", value: count("needs_you"), note: "", title: "Items Paja stopped on until you answer (y opens the first)" },
    { key: "running", label: "Running", value: count("running"), note: "", title: "Items a run is working on" },
    { key: "ready", label: "Ready", value: count("ready"), note: "", title: "Items that wait only for a free worker" },
    { key: "landed", label: "Landed today", value: landedToday(board, now), note: "", title: "Items landed since midnight UTC" },
    {
      key: "spend", label: "Spend today", value: usd(board?.spend?.today?.cost_usd),
      note: `yesterday ${usd(board?.spend?.yesterday?.cost_usd)}`, title: "What the agent steps spent (UTC days)",
    },
  ];
}

// The warning that items wait on the person, from `pool_board` and the work items (for the
// question): null when none waits, else `{ count, number, repo, text }`. `number` and `repo` are
// the first escalated item's (`repo` its card's, else the picked one), `text` one line naming it
// and its question, and with more than one how many. Then each issue outside the queue that holds
// work until the person closes it (the board's `waits_on_you`), once, with its title, link and
// the items it holds; with no escalated item, `number` is the first item such an issue holds.
function needsNotice(board, items, repo) {
  const held = board?.needs_you || [];
  const yours = board?.waits_on_you || [];
  if (!held.length && !yours.length) return null;
  const close = yours.map(personLine).join(" ");
  if (!held.length) {
    return { count: yours.length, number: yours[0].holds[0], repo: yours[0].repo ?? repo, text: close };
  }
  const first = held[0];
  const from = first.repo ?? repo;
  const item = (items || []).find((i) => i.repo === from && i.number === first.number);
  const about = `#${first.number} ${short(first.title, 60)}: ${short(firstLine(heldPreview(item)), 120)}`;
  const text = held.length === 1 ? about : `${held.length} items wait for you. The first is ${about}`;
  return { count: held.length + yours.length, number: first.number, repo: from, text: close ? `${text} ${close}` : text };
}

// One issue only the person can close, from the board's `waits_on_you`: `#16 Register the CI
// runner waits on you: close it when it's done to start #12, #14 (<url>).`
function personLine(wait) {
  const holds = wait.holds.map((n) => `#${n}`).join(", ");
  return `#${wait.number} ${short(wait.title, 60)} waits on you: close it when it's done to start ${holds} (${wait.url}).`;
}

// The inline notifications above the page, top first: each `{ key, kind, title, text, action }`,
// `kind` `error`, `warning` or `info` and `action` the button it offers (`dismiss`, `open`,
// `check-usage`) or null. `shown` is `{ error, dismiss, needs, versions, paused, stopping }`: the core's
// error and whether the person may dismiss it, `needsNotice`'s result, the version warning and
// `pauseLine`'s and `stopLine`'s texts, each empty or null when there is none.
function notifications(shown) {
  const list = [];
  if (shown.error) list.push({ key: "error", kind: "error", title: "Error", text: shown.error, action: shown.dismiss ? "dismiss" : null });
  if (shown.needs) list.push({ key: "needs", kind: "warning", title: "Needs you", text: shown.needs.text, action: "open" });
  if (shown.versions) list.push({ key: "versions", kind: "warning", title: "Versions", text: shown.versions, action: null });
  if (shown.paused) list.push({ key: "paused", kind: "info", title: "Paused", text: shown.paused, action: "check-usage" });
  if (shown.stopping) list.push({ key: "stopping", kind: "info", title: "Stopping", text: shown.stopping, action: null });
  return list;
}

// A card's facts line, under its title, in a fixed order of what applies: the stage and round
// with where it runs (running), what it waits on (backlog), what it spent, how long it took
// (done).
function cardFacts(card, column) {
  const facts = [];
  if (column === "running") {
    const where = card.worker != null ? `worker ${card.worker}` : "its own run";
    const now = (card.stages || []).find((s) => s.state === "now");
    const stage = now ? stageName(now) : card.stage;
    facts.push(stage ? `${stage} on ${where}` : `on ${where}`);
  }
  if (card.blocked) facts.push(card.blocked);
  facts.push(`${usd(card.cost_usd)} · ${tokens(card.tokens)} tokens`);
  if (column === "done" && card.took_ms != null) facts.push(`took ${duration(card.took_ms)}`);
  return facts.join(" · ");
}

// A day of spend: `$1.23 · 1.2M in · 34.0k out`.
function spendLine(day) {
  return `${usd(day?.cost_usd)} · ${tokens(day?.input_tokens)} in · ${tokens(day?.output_tokens)} out`;
}

// The usage windows against the limits Paja stops at: `limits` is `{ session, weekly }` in
// percent (null for one not known), each `{ label, used, limit, near, resets }` with `used` and
// `limit` whole percents. The limit is the one a run judges by (`kaava`'s `limits`: the setting,
// else the repository's `.paja/models` line, else the default), so `near` is where Paja stops,
// and `resets` says so in words as well as the meter's colour.
function windowRows(windows, limits, now) {
  return (windows || []).map((w) => {
    const lim = limits?.[w.kind] ?? null;
    const near = lim != null && w.used_percent >= lim;
    return {
      label: `${w.kind.charAt(0).toUpperCase()}${w.kind.slice(1)} (${w.name})`,
      used: Math.round(w.used_percent),
      limit: lim,
      near,
      resets: `${near ? "at the limit, " : ""}resets in ${duration(w.resets_at - now)}`,
    };
  });
}

// The limits Paja's settings set (`settings`'s report), `{ session, weekly }`, a limit left unset
// null: with several repositories a repository's own `.paja/models` line may differ, so only
// what is set applies to all of them.
function settingLimits(report) {
  const set = (key) => (report?.settings || []).find((x) => x.key === key)?.value ?? null;
  return { session: set("session-limit"), weekly: set("weekly-limit") };
}

// The boards of several repositories (`{ repo: board }`, from `pool_board`) as one board: every
// card carries its `repo`, the columns, the counts and the spend add up, done is the newest 30 of
// all, and workers and feed lines carry their repository. The usage windows are the account's,
// the same in every board.
const DONE_SHOWN = 30;
const FEED_SHOWN = 40;
function mergeBoards(boards) {
  const entries = Object.entries(boards || {}).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
  const tag = (repo, list) => (list || []).map((x) => ({ ...x, repo }));
  const all = (key) => entries.flatMap(([repo, b]) => tag(repo, b[key]));
  const day = (key) => {
    const sum = { date: "", cost_usd: 0, input_tokens: 0, output_tokens: 0, steps: 0 };
    for (const [, b] of entries) {
      const d = b.spend?.[key] || {};
      sum.date = sum.date || d.date || "";
      for (const f of ["cost_usd", "input_tokens", "output_tokens", "steps"]) sum[f] += d[f] || 0;
    }
    return sum;
  };
  const byNewest = (a, b) => (b.landed_ms ?? 0) - (a.landed_ms ?? 0) || b.number - a.number;
  return {
    backlog: all("backlog"),
    ready: all("ready"),
    needs_you: all("needs_you"),
    needs_you_closed: all("needs_you_closed"),
    waits_on_you: all("waits_on_you"),
    running: all("running"),
    done: all("done").sort(byNewest).slice(0, DONE_SHOWN),
    done_total: entries.reduce((n, [, b]) => n + (b.done_total ?? (b.done || []).length), 0),
    workers: all("workers"),
    spend: { today: day("today"), yesterday: day("yesterday") },
    windows: entries[0]?.[1].windows || [],
    feed: all("feed").sort((a, b) => b.ts_ms - a.ts_ms).slice(0, FEED_SHOWN),
  };
}

// What a feed line's item was before its change, as the person reads it: `new` for an imported
// item. Its state after is `status(line.to)`.
function feedFrom(line) {
  return line.from ? status(line.from).word : "new";
}

// A feed line as Desk draws it: `{ lead, state, text }`. A status change reads `<before> →` and
// its new state; a problem an agent reported (`to: "problem"`) reads `reported`, the `problem`
// warning state and what the agent said, cut to one line. A problem from an agent outside an item's
// run has no number, so it names the agent's role instead.
function feedLine(line) {
  if (line.to === "problem") {
    const by = line.number == null && line.role ? `the ${line.role} agent ` : "";
    return { lead: `${by}reported`, state: "problem", text: short(firstLine(line.problem), 120) };
  }
  return { lead: `${feedFrom(line)} →`, state: line.to, text: "" };
}

// The marks a card carries besides its own status: `problem` while an agent of its latest run
// reported a problem with its environment.
function cardMarks(card) {
  return card?.problem ? ["problem"] : [];
}

// A worker's state: running while it is on an item, waiting while it is up and idle, stopped
// while no factory keeps it.
function workerState(worker) {
  if (onItem(worker)) return "running";
  return worker.up ? "waiting" : "stopped";
}

// How a run that left a worker ended, as a state: `held` needs the person, unless the item was
// set waiting since; `error` failed.
function outcomeState(outcome, now) {
  if (outcome === "held" && now === "waiting") return "waiting";
  return status(outcome).key === "unknown" ? outcome : status(outcome).key;
}

// The person's words a drafted spec quotes after its "Asked for as:" line (`paja work draft`
// writes them as `> ` lines), as they stand in the form; null when the body holds no such line.
function askedFor(body) {
  const marker = "\nAsked for as:\n";
  const at = String(body ?? "").lastIndexOf(marker);
  if (at < 0) return null;
  const words = body
    .slice(at + marker.length)
    .split("\n")
    .map((line) => line.replace(/^>\s?/, ""))
    .join("\n")
    .trim();
  return words || null;
}

// The toast New work leaves once an issue is filed: "Filed <title>", linking to the issue's
// url. The title is the form's, on one line and cut short; the url stands in when it is empty.
function filedNotice(title, url) {
  const name = short(firstLine(title)) || url;
  return { text: `Filed ${name}`, url };
}

// What the item view's read-only Run record section shows, from `work_record`'s JSON: the
// Markdown as Paja publishes it on the pull request or issue (`published`), as plain text that
// desk.js sets with `textContent`, never parsed as HTML or Markdown. `kind` is `record`, or
// `error` or `muted` for a line that is not the record.
function recordText(shown) {
  if (shown && shown.error) return { text: `error: ${shown.error}`, kind: "error" };
  const text = String((shown && shown.published) ?? "").trimEnd();
  return text ? { text, kind: "record" } : { text: "No run record yet.", kind: "muted" };
}

// The tabs of an item's detail, in order, each `{ key, label }`: for an item that needs the
// person, its question (the brief, the options and the answer field) and the talk with Mestari
// first; then, for every item, its run and its run record.
function detailTabs(item) {
  const held = item?.status === "escalated"
    ? [{ key: "question", label: "Question" }, { key: "talk", label: "Talk with Mestari" }]
    : [];
  return [...held, { key: "run", label: "Run" }, { key: "record", label: "Run record" }];
}

// The line that says why the factory starts nothing, from `pool_status`'s `paused`; `at` is its
// reset time as the person's clock shows it. Empty while nothing holds the factory back.
function pauseLine(paused, now, at) {
  if (!paused) return "";
  const left = duration(Math.max(0, paused.until_ms - now));
  return `Paused until ${at} (in ${left}), nothing new starts: ${paused.why}. Paja checks the window again every 30 minutes, in case it resets early.`;
}

// The factory's state in the header: `stopping` while a stop Desk sent its run is pending (the
// launcher's `runs.stopping`, `after_step` or `now`), else `paused`, `running` or `stopped` from
// `pool_status`'s `state` and `paused`.
function barState(state, paused, stopping) {
  if (stopping) return "stopping";
  if (state !== "running") return "stopped";
  return paused ? "paused" : "running";
}

// The line under the header that says what a pending stop does, from the launcher's
// `runs.stopping`; empty while none is pending.
function stopLine(stopping) {
  if (stopping === "now") return "Stopping now: each worker's agent or check is being ended, then the run ends.";
  if (stopping) return "Stopping after this step: each worker finishes the step it is in, then the run ends and nothing new starts. Stop now cuts the step short.";
  return "";
}

// A repository's state in Repositories, from its `runs` (`Launcher::status`) and the last Check
// Desk ran there (`check`, `paja run --check`'s report; null when none since the page opened):
// `{ state, line }`, `state` one of the status vocabulary's and `line` what it means in a few
// words, empty when the status says it all. A run outranks a check: a run starts only once its
// check passes. `at` is when Desk's run started, as the person's clock shows it.
function repoState(runs, check, at) {
  if (runs?.desk) {
    const kind = runs.every ? "Keeps running" : "Runs one item";
    const stop = runs.stopping === "now" ? ", stopping now" : runs.stopping ? ", stopping after this step" : "";
    return { state: runs.stopping ? "stopping" : "running", line: `${kind}, started ${at}${stop}.` };
  }
  if (runs?.terminal) return { state: "running", line: `A run started from a terminal is working on #${runs.terminal}.` };
  if (check && !check.ok) return { state: "failed", line: "Check failing: runs won't start until it is fixed." };
  if (check) return { state: "stopped", line: "Check passed: ready to run." };
  return { state: "stopped", line: "" };
}

// Which of the header's run buttons show for the picked repository: `start` (Start, primary)
// while nothing runs it, `stop` (Stop after this step, primary) while Desk's own run goes and no
// stop was asked yet, and `stopNow` (Stop now, danger) while Desk's own run goes. So at most one
// primary shows in every state. `factory` is `{ all, state, checkout, desk, terminal, stopping }`:
// `all` while every repository is shown, `state` the factory's (`running` or `stopped`; null when
// unknown), `checkout` whether Desk knows the repository's checkout, `desk` whether Desk's own run
// goes, `terminal` the item a run from a terminal works on, `stopping` whether Stop after this
// step was asked of Desk's run. A paused factory is a running one.
function barButtons(factory) {
  const one = !factory.all;
  const desk = one && !!factory.desk;
  return {
    start: one && factory.state != null && factory.state !== "running" && !factory.desk && !factory.terminal && !!factory.checkout,
    stop: desk && !factory.stopping,
    stopNow: desk,
  };
}

// The confirmation Stop now asks for `repo`'s run, naming what is lost: `{ title, text, verb }`,
// `verb` the danger button's label.
function stopNowAsk(repo) {
  return {
    title: `Stop ${repo} now?`,
    text: `Stop now ends the agent or check each of Paja's runs in ${repo} is in, partway through, with everything it started. That step's unfinished work is cut off; the next run picks the item up from that step. Stop after this step loses nothing.`,
    verb: "Stop now",
  };
}

// The buttons whose call is running, so a second click (or a key) while it runs does nothing.
const busyButtons = new WeakSet();

// Run `call` with `button` disabled and saying `label` (`Filing…`), then give the button its
// idle label back and enable it, whether the call resolved or rejected (a rejection is passed
// on). A button already busy is left alone: the call isn't made and the result is undefined.
async function busy(button, label, call) {
  if (busyButtons.has(button)) return undefined;
  const idle = button.textContent;
  busyButtons.add(button);
  button.disabled = true;
  button.textContent = label;
  try {
    return await call();
  } finally {
    busyButtons.delete(button);
    button.disabled = false;
    button.textContent = idle;
  }
}

// The fewest pixels any of the factory view's stacked boxes (factory, workers, next) keeps when
// the person drags the handles between them: its title and about two lines. Their default
// layout, the factory box capped at 40% of the view, is desk.css's. The pixels of
// `calc(2 * var(--cds-spacing-07))`, the minimum row desk.js's applyFactoryBoxes writes: change
// the two together.
const BOX_MIN = 64;

// `sizes` made to fill `total` with every box at least `min`: scaled to the total, then any
// box under the minimum raised to it, taken from the largest. A view too short for every
// minimum is shared equally.
function fitBoxes(total, sizes, min = BOX_MIN) {
  const count = sizes.length;
  if (total <= min * count) return sizes.map(() => total / count);
  const sum = sizes.reduce((a, b) => a + Math.max(0, b), 0);
  const fitted = sizes.map((s) => (sum > 0 ? (Math.max(0, s) * total) / sum : total / count));
  for (let i = 0; i < count; i += 1) {
    if (fitted[i] >= min) continue;
    const largest = fitted.indexOf(Math.max(...fitted));
    fitted[largest] -= min - fitted[i];
    fitted[i] = min;
  }
  return fitted;
}

// The boxes' heights after handle `handle` (0: between the first box and the second, 1:
// between the second and the third) moved `delta` pixels (down is positive) in a view `total`
// pixels high. Only the two boxes beside the handle change, and neither goes below `min`.
function dragBoxes(total, sizes, handle, delta, min = BOX_MIN) {
  const next = fitBoxes(total, sizes, min);
  const pair = next[handle] + next[handle + 1];
  if (pair < min * 2) return next;
  const above = Math.max(min, Math.min(pair - min, next[handle] + delta));
  next[handle] = above;
  next[handle + 1] = pair - above;
  return next;
}

// ---- Huolto (docs/design/desk.md, Where things go) ---------------------------------------------

// How many heights a trend's bars come in (`trend-1` to `trend-5` in desk.css); a measure of
// zero is `trend-0`, a run with no measure `trend-none`.
const TREND_LEVELS = 5;

// The trend of an axis's last measures, oldest first (`paja huolto status`'s `measures`): one
// bar per run, each `{ level, title }` with `level` 0 to TREND_LEVELS in proportion to the
// largest (null for a run with no measure), and `label`, its text alternative.
function trend(measures) {
  const runs = measures ?? [];
  const values = runs.map((m) => (typeof m.measure === "number" ? m.measure : null));
  const top = Math.max(0, ...values.filter((n) => n !== null));
  const shown = (n) => (n === null ? "none" : String(Number(n.toFixed(2))));
  const bars = runs.map((m, i) => {
    const n = values[i];
    const level = n === null ? null : n <= 0 || top <= 0 ? 0 : Math.max(1, Math.ceil((n / top) * TREND_LEVELS));
    return { level, title: `${shown(n)} at ${(m.base ?? "").slice(0, 7)}` };
  });
  const label = runs.length
    ? `Measure over the last ${runs.length === 1 ? "run" : `${runs.length} runs`}, oldest first: ${values.map(shown).join(", ")}`
    : "No run yet";
  return { bars, label };
}

// An axis's open problems as its counts: `{ open, regressed, proposed }`, `proposed` those a
// `Huolto:` issue the person hasn't answered cites.
function huoltoCounts(open) {
  const all = open ?? [];
  return { open: all.length, regressed: all.filter((p) => p.regressed).length, proposed: all.filter((p) => p.issue != null).length };
}

// `3h 12m ago`, or `never` before `ms`.
function ago(ms, now) {
  return ms ? `${duration(now - ms)} ago` : "never";
}

// Each axis of `paja huolto status` as the page's tile: `{ axis, ran, measure, trend, counts,
// line }`, `ran` when its last run was, `measure` its latest (`-` without one) and `line` its
// counts in words.
function huoltoAxes(status, now) {
  return (status?.axes ?? []).map((a) => {
    const measures = a.measures ?? [];
    const last = measures[measures.length - 1];
    const counts = huoltoCounts(a.open);
    const parts = [`${counts.open} open`];
    if (counts.regressed) parts.push(`${counts.regressed} regressed`);
    if (counts.proposed) parts.push(`${counts.proposed} proposed`);
    return {
      axis: a.axis,
      ran: last ? `ran ${ago(last.ts_ms, now)}` : "not run yet",
      measure: typeof last?.measure === "number" ? String(Number(last.measure.toFixed(2))) : "-",
      trend: trend(measures),
      counts,
      line: parts.join(" · "),
    };
  });
}

// The axis the page shows: `picked` while the record still has it, else the first.
function pickedAxis(status, picked) {
  const axes = (status?.axes ?? []).map((a) => a.axis);
  return axes.includes(picked) ? picked : axes[0] ?? null;
}

// The open problems of `axis` as the table's rows, regressed ones first, else in the order
// found: `{ id, locus, kind, summary, rule, since, sinceTitle, introduced, landedBy, issue, regressed }`,
// `introduced` the commit that brought its locus in (empty when unknown) and `landedBy` the item
// whose Paja run landed that commit (null when none did, or it is unknown).
function problemRows(status, axis, now) {
  const record = (status?.axes ?? []).find((a) => a.axis === axis);
  const open = [...(record?.open ?? [])];
  open.sort((a, b) => Number(!!b.regressed) - Number(!!a.regressed));
  return open.map((p) => ({
    id: p.id,
    locus: p.locus,
    kind: p.class,
    summary: p.summary,
    rule: p.rule,
    since: ago(p.found_ms, now),
    sinceTitle: p.found_ms ? new Date(p.found_ms).toISOString() : "",
    introduced: (p.introduced?.commit ?? "").slice(0, 7),
    landedBy: p.introduced?.run?.number ?? null,
    issue: p.issue ?? null,
    regressed: !!p.regressed,
  }));
}

// What the problems table says when `axis` has no open problem: that it hasn't run yet, or that
// its runs left none open.
function problemsEmpty(status, axis) {
  if (!axis) return "Each axis's open problems appear here once it has run.";
  const record = (status?.axes ?? []).find((a) => a.axis === axis);
  return record?.measures?.length ? `No open problem along ${axis}.` : `${axis} hasn't run yet: Run now checks it.`;
}

// What a run of an axis finished with, as its toast's text, from `paja huolto --axis`'s JSON.
function huoltoRanNotice(axis, survey) {
  if (survey?.too_big) return `The ${axis} axis was too big to cover: ${survey.too_big}`;
  const tally = `${survey?.new ?? 0} new, ${survey?.seen ?? 0} seen again, ${survey?.gone ?? 0} gone`;
  const filed = (survey?.proposals ?? []).filter((p) => p.issue?.state === "filed").length;
  const proposals = filed ? `; ${filed === 1 ? "1 proposal" : `${filed} proposals`} filed` : "";
  return `Huolto checked ${axis}: ${tally}${proposals}.`;
}

// Closing a problem asks once, with why: `{ title, problem, text, verb }`, `problem` the row's
// place and summary.
function closeAsk(row) {
  return {
    title: `Close ${row.id}?`,
    problem: `${row.locus}: ${row.summary}`,
    text: "Closing it records that it isn't worth fixing, with your note. A later Huolto run that finds it again opens it again.",
    verb: "Close problem",
  };
}

// What the note of a close takes: some words on why.
function closeNoteError(note) {
  return (note ?? "").trim() ? "" : "Say why you close it.";
}

// Whether a click closes a modal as a click on its overlay: the press and the release both fell
// outside the modal's box (`{ left, right, top, bottom }`). A press inside, as when selecting
// text and letting go past the edge, keeps it open.
function overlayClick(box, down, up) {
  const outside = (point) => point != null && (point.x < box.left || point.x > box.right || point.y < box.top || point.y > box.bottom);
  return outside(down) && outside(up);
}

const exported = {
  MAX_WORKERS, busy, duration, tokens, usd, spend, spendTitle, files, colourTag, glyph, roundLabel, firstLine, short,
  status, stageTitle, stageBar, labelTags,
  workersAfter, workerCards, shrinkBy, splitWaiting, heldItems, partOf, doing, stations, kaavaView, eventPart, outcomeState, activityLine, activityLines,
  briefSections, heldPreview, talkLines, pauseLine, settingFields, settingGroups, settingErrors, settingsChanges, badNumbers, modelRows, modelOptions, modelChanges,
  projectErrors, projectTarget, projectStepOf, projectAfterFailure, projectView, projectSteps, specAnswers, questionTiles, roundAnswers, planSections, projectResult, remoteError, connectedNotice, settingUpNotice, unconnectedProject,
  effortsWithoutModel, modelErrors, newWorkErrors, askedFor, filedNotice, addedNotice, recordText, detailTabs, barButtons, barState, stopLine, repoState, stopNowAsk, BOX_MIN, fitBoxes, dragBoxes,
  boardColumns, upSince, workersWorking, landedToday, figureTiles, needsNotice, notifications, cardFacts, spendLine, windowRows, settingLimits, mergeBoards, feedFrom, feedLine, cardMarks, workerState, roundState,
  TREND_LEVELS, trend, huoltoCounts, huoltoAxes, pickedAxis, problemRows, problemsEmpty, huoltoRanNotice, closeAsk, closeNoteError, overlayClick,
};
if (typeof module !== "undefined" && module.exports) module.exports = exported;
else window.View = exported;
