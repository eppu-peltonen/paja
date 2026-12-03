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

// `first`, `rework 1`, `rework 2`: the review round (1 up) as the person reads it.
function roundLabel(round) {
  return !round || round <= 1 ? "first" : `rework ${round - 1}`;
}

// One mark per reviewer: pending, pass or block.
const MARKS = { pending: "…", pass: "✓", block: "✗" };
function verdictMark(verdict) {
  return MARKS[verdict] ?? "?";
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

// How many busy workers are beyond the worker count the pool keeps. The core lets every busy worker
// finish and closes whichever frees first, so no card is the one that closes.
function shrinkBy(status) {
  if (status.state !== "running") return 0;
  return Math.max(0, (status.workers || []).length - (status.target ?? 1));
}

// The cards of the workers region, from `pool_status`: one per worker the pool keeps (at least the
// busy ones), busy ones first in worker order. While the pool is stopped every card is idle.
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
// Each station is `{ part, does, count, label, rows: [{ number, text }], note, hot }`.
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
      part: "Jono", does: "work queue · GitHub issues", count: queued.length, label: "queued",
      rows: queued.map((w) => ({ number: w.number, text: w.ready ? "ready, waits for a worker" : w.why })),
      note: parked.length ? parked.map((w) => `#${w.number} ${w.why}`).join("; ") : "",
    },
    {
      part: "Ahjo", does: "environments · worktree and ports", count: envs.length, label: "open",
      rows: envs.map((e) => ({
        number: e.number,
        text: `${e.kind === "work" ? "" : `${e.kind} · `}ports ${e.port_base}-${e.port_base + e.port_count - 1}`,
      })),
      note: at("Ahjo").length ? `setting up ${at("Ahjo").length}` : "",
    },
    {
      part: "Mestari", does: "builds, fixes and lands", count: at("Mestari").length, label: "working",
      rows: at("Mestari").map(worker), note: "",
    },
    {
      part: "Vasara", does: "checks, CI and reviewers", count: at("Vasara").length, label: "verifying",
      rows: at("Vasara").map(worker), note: "",
    },
    {
      part: "Posti", does: "asks you · notices", count: held.length, label: "need you",
      rows: held.map((i) => ({ number: i.number, text: short(firstLine(i.brief?.decision || i.note)) || "waits for your answer" })),
      note: "", hot: held.length > 0,
    },
    {
      part: "Main", does: "landed in the last 24 hours", count: status?.landed_last_day ?? 0, label: "landed",
      rows: [], note: last ? `last: #${last.number}` : "",
    },
  ];
}

// The Kaava line: what every agent works from, from `kaava`'s JSON.
function kaavaLine(kaava) {
  if (!kaava || kaava.error) return "";
  const at = kaava.branch && kaava.commit ? `${kaava.branch} ${kaava.commit.slice(0, 7)}` : "no default branch";
  const files = (kaava.files || []).map((f) => {
    const name = f.path.replace(/^\.paja\//, "");
    if (!f.present) return `${name} (default)`;
    return f.path === "CLAUDE.md" ? name : `${name} ${f.entries}`;
  });
  const roles = (kaava.roles || []).map((r) => `${r.role} ${r.model}${r.set_in === "settings" ? " (settings)" : ""}`);
  const line = `every agent works from ${at}: ${files.join(" · ")}`;
  return roles.length ? `${line} · roles: ${roles.join(", ")}` : line;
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
// `{ ts_ms, what, number, detail }`.
function activityLine(event) {
  const d = event.data || {};
  const line = (what, detail) => ({ ts_ms: event.ts_ms, what, number: d.number ?? null, detail, part: eventPart(event) });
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
      return line("failed", `worker ${d.worker ?? "?"}: ${d.error || "the run failed; the pool's output says why"}`);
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
      return line("needs you", "waiting for your answer");
    case "pool.workers":
      return line("workers", `${d.workers} workers`);
    default:
      return null;
  }
}

// How an item's outcome reads in Desk: the core's `held` (escalated) is an item that needs the
// person's answer.
function outcomeLabel(outcome, now) {
  // An item held then set waiting needs nobody any more.
  if (outcome === "held" && now === "waiting") return "held, now waiting";
  return outcome === "held" ? "needs your answer" : outcome;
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
  "check-every": { group: "Running", label: "Check for work every", unit: "minutes" },
  notifications: { group: "Notifications", label: "Desktop notifications", unit: "" },
  "push-url": { group: "Notifications", label: "Push URL", unit: "" },
  "unattended-host": { group: "Running", label: "Runs nobody confirms, without a sandbox", unit: "" },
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
// hot, cards }`. Done counts every landed item, though it holds only the newest; needs you is hot
// while it holds any. `closed` is needs you's escalated items whose issue closed: not counted.
const COLUMNS = [
  ["backlog", "backlog"],
  ["ready", "ready"],
  ["needs_you", "needs you"],
  ["running", "running"],
  ["done", "done"],
];
function boardColumns(board) {
  return COLUMNS.map(([key, title]) => {
    const cards = board?.[key] || [];
    const count = key === "done" ? board?.done_total ?? cards.length : cards.length;
    const closed = key === "needs_you" ? board?.needs_you_closed || [] : [];
    return { key, title, count, hot: key === "needs_you" && count > 0, cards, closed };
  });
}

// The header's workers, from `pool_board`: `up/all`, the workers a running pool keeps of all it
// has; `-` before the board is read.
function workersUp(board) {
  if (!board) return "-";
  const workers = board.workers || [];
  return `${workers.filter((r) => r.up).length}/${workers.length}`;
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
// question): null when none waits, else `{ count, number, repo, text }`, `number` and `repo` the
// first item's (`repo` its card's, else the picked one), `text` one line naming it and its
// question, and with more than one how many.
function needsNotice(board, items, repo) {
  const held = board?.needs_you || [];
  if (!held.length) return null;
  const first = held[0];
  const from = first.repo ?? repo;
  const item = (items || []).find((i) => i.repo === from && i.number === first.number);
  const about = `#${first.number} ${short(first.title, 60)}: ${short(firstLine(heldPreview(item)), 120)}`;
  const text = held.length === 1 ? about : `${held.length} items wait for you. The first is ${about}`;
  return { count: held.length, number: first.number, repo: from, text };
}

// The inline notifications above the page, top first: each `{ key, kind, title, text, action }`,
// `kind` `error`, `warning` or `info` and `action` the button it offers (`dismiss`, `open`,
// `check-usage`) or null. `shown` is `{ error, dismiss, needs, versions, paused }`: the core's
// error and whether the person may dismiss it, `needsNotice`'s result, the version warning and
// `pauseLine`'s text, each empty or null when there is none.
function notifications(shown) {
  const list = [];
  if (shown.error) list.push({ key: "error", kind: "error", title: "Error", text: shown.error, action: shown.dismiss ? "dismiss" : null });
  if (shown.needs) list.push({ key: "needs", kind: "warning", title: "Needs you", text: shown.needs.text, action: "open" });
  if (shown.versions) list.push({ key: "versions", kind: "warning", title: "Versions", text: shown.versions, action: null });
  if (shown.paused) list.push({ key: "paused", kind: "info", title: "Paused", text: shown.paused, action: "check-usage" });
  return list;
}

// How a stage's state reads, for its segment's tooltip.
const STAGE_STATES = { done: "done", now: "in progress", failed: "failed", todo: "not started" };
function stageTitle(stage) {
  const round = stage.round != null && stage.name !== "plan" ? `, round ${stage.round}` : "";
  return `${stage.name}${round}: ${STAGE_STATES[stage.state] ?? stage.state}`;
}

// The line under a card's title: for running, its stage and where it runs; for done, how long it
// took; then what it spent.
function cardFacts(card, column) {
  const facts = [];
  if (column === "running") {
    const where = card.worker != null ? `worker ${card.worker}` : "its own run";
    facts.push(card.stage ? `${card.stage} on ${where}` : `on ${where}`);
  }
  if (column === "done" && card.took_ms != null) facts.push(`took ${duration(card.took_ms)}`);
  facts.push(`${usd(card.cost_usd)} · ${tokens(card.tokens)} tokens`);
  return facts.join(" · ");
}

// A day of spend: `$1.23 · 1.2M in · 34.0k out`.
function spendLine(day) {
  return `${usd(day?.cost_usd)} · ${tokens(day?.input_tokens)} in · ${tokens(day?.output_tokens)} out`;
}

// The usage windows against the limits Paja stops at: `limits` is `{ session, weekly }` in
// percent (null for one not known), each `{ label, used, limit, near, resets }` with `used` and
// `limit` whole percents. The limit is the one a run judges by (`kaava`'s `limits`: the setting,
// else the repository's `.paja/models` line, else the default), so `near` is where Paja stops.
function windowRows(windows, limits, now) {
  return (windows || []).map((w) => {
    const lim = limits?.[w.kind] ?? null;
    return {
      label: `${w.kind} (${w.name})`,
      used: Math.round(w.used_percent),
      limit: lim,
      near: lim != null && w.used_percent >= lim,
      resets: `resets in ${duration(w.resets_at - now)}`,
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
    running: all("running"),
    done: all("done").sort(byNewest).slice(0, DONE_SHOWN),
    done_total: entries.reduce((n, [, b]) => n + (b.done_total ?? (b.done || []).length), 0),
    workers: all("workers"),
    spend: { today: day("today"), yesterday: day("yesterday") },
    windows: entries[0]?.[1].windows || [],
    feed: all("feed").sort((a, b) => b.ts_ms - a.ts_ms).slice(0, FEED_SHOWN),
  };
}

// A status as the person reads it: the core's `escalated` needs them, `active` is running.
const STATUS_WORDS = { escalated: "needs you", active: "running" };
function statusWord(status) {
  return STATUS_WORDS[status] ?? status;
}

// A feed line's change: `queued → running`, or `new → queued` for an imported item.
function feedChange(line) {
  return `${line.from ? statusWord(line.from) : "new"} → ${statusWord(line.to)}`;
}

// What a worker is doing: `#12 review`, `idle`, or `down` while no pool keeps it.
function workerText(worker) {
  if (worker.number != null) return `#${worker.number} ${worker.stage ?? ""}`.trim();
  return worker.up ? "idle" : "down";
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

// The notice New work leaves once an issue is filed: "Filed <title>", linking to the issue's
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

// The line that says why the pool starts nothing, from `pool_status`'s `paused`; `at` is its
// reset time as the person's clock shows it. Empty while nothing holds the pool back.
function pauseLine(paused, now, at) {
  if (!paused) return "";
  const left = duration(Math.max(0, paused.until_ms - now));
  return `Paused until ${at} (in ${left}), nothing new starts: ${paused.why}. Paja checks the window again every 30 minutes, in case it resets early.`;
}

// Which of the header's run buttons show for the picked repository: `start` (Start, primary)
// while nothing runs it, `stop` (Stop after this step, primary) while Desk's own run goes and no
// stop was asked yet, and `stopNow` (Stop now, danger) while Desk's own run goes. So at most one
// primary shows in every state. `pool` is `{ all, state, checkout, desk, terminal, stopping }`:
// `all` while every repository is shown, `state` the pool's (`running` or `stopped`; null when
// unknown), `checkout` whether Desk knows the repository's checkout, `desk` whether Desk's own run
// goes, `terminal` the item a run from a terminal works on, `stopping` whether Stop after this
// step was asked of Desk's run. A paused pool is a running one.
function barButtons(pool) {
  const one = !pool.all;
  const desk = one && !!pool.desk;
  return {
    start: one && pool.state != null && pool.state !== "running" && !pool.desk && !pool.terminal && !!pool.checkout,
    stop: desk && !pool.stopping,
    stopNow: desk,
  };
}

// The confirmation Stop now asks for `repo`'s run, naming what is lost: `{ title, text, verb }`,
// `verb` the danger button's label.
function stopNowAsk(repo) {
  return {
    title: `Stop ${repo} now?`,
    text: `Stop now ends the agent or check each of Paja Desk's runs in ${repo} is in, partway through, with everything it started. That step's unfinished work is cut off; the next run picks the item up from that step. Stop after this step loses nothing.`,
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
// layout, the factory box capped at 40% of the view, is desk.css's.
const BOX_MIN = 60;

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

const exported = {
  MAX_WORKERS, busy, duration, tokens, usd, spend, spendTitle, files, colourTag, glyph, roundLabel, verdictMark, firstLine, short,
  workersAfter, workerCards, shrinkBy, splitWaiting, heldItems, partOf, doing, stations, kaavaLine, eventPart, outcomeLabel, activityLine, activityLines,
  briefSections, heldPreview, talkLines, pauseLine, settingFields, settingsChanges, badNumbers, modelRows, modelOptions, modelChanges, effortsWithoutModel,
  askedFor, filedNotice, recordText, barButtons, stopNowAsk, BOX_MIN, fitBoxes, dragBoxes,
  boardColumns, workersUp, landedToday, figureTiles, needsNotice, notifications, stageTitle, cardFacts, spendLine, windowRows, settingLimits, mergeBoards, statusWord, feedChange, workerText,
};
if (typeof module !== "undefined" && module.exports) module.exports = exported;
else window.View = exported;
