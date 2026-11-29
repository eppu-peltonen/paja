// What Paja Desk's screen shows, as plain functions of the core's JSON: no document, no Tauri.
// desk.js draws with them; `node --test desk/ui/view.test.js` (the desk CI job) tests them.
"use strict";

const MAX_LANES = 32;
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

// The first few files and how many more there are: `{ shown, more, text }`.
function files(paths, shown = FILES_SHOWN) {
  const all = paths || [];
  const head = all.slice(0, shown);
  const more = all.length - head.length;
  const text = head.join(", ") + (more > 0 ? (head.length ? ` +${more} more` : `+${more} more`) : "");
  return { shown: head, more, text };
}

// A hue from an item's number, so one item has one colour on every part of the screen.
// Consecutive numbers land far apart (the golden angle).
function colourTag(number) {
  const hue = Math.round((Number(number) * 137.508) % 360);
  return `hsl(${hue} 70% 28%)`;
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

// The lane count after adding or removing one, within 0 to MAX_LANES; null when it can't move.
function lanesAfter(target, delta) {
  const next = Number(target) + delta;
  return next < 0 || next > MAX_LANES ? null : next;
}

// How many busy lanes are beyond the lane count the pool keeps. The core lets every busy lane
// finish and closes whichever frees first, so no card is the one that closes.
function shrinkBy(status) {
  if (status.state !== "running") return 0;
  return Math.max(0, (status.lanes || []).length - (status.target ?? 1));
}

// The cards of the lanes region, from `pool_status`: one per lane the pool keeps (at least the
// busy ones), busy ones first in lane order. While the pool is stopped every card is idle.
function laneCards(status) {
  const running = status.state === "running";
  const busy = running ? [...status.lanes].sort((a, b) => a.lane - b.lane) : [];
  const keep = Math.max(status.target ?? 1, busy.length);
  const merging = new Set(status.merging || []);
  const cards = busy.map((lane) => ({
    kind: "busy",
    lane,
    merging: status.landing === lane.number || merging.has(lane.number),
  }));
  for (let i = busy.length; i < keep; i++) cards.push({ kind: "idle" });
  return cards;
}

// The waiting items that wait only for a free lane, and the others with their reason.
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

// The factory part that holds a lane's item at its stage: Ahjo sets up the environment,
// Mestari's agents build and land, Vasara checks, reviews and waits for CI.
const STAGE_PART = { starting: "Ahjo", build: "Mestari", checks: "Vasara", review: "Vasara", land: "Mestari" };
function partOf(lane) {
  if (lane.stage === "land" && lane.step === "ci") return "Vasara";
  return STAGE_PART[lane.stage] ?? "Mestari";
}

// What a lane's item is going through, in plain words.
function doing(lane) {
  switch (lane.stage) {
    case "starting":
      return "sets up the worktree and ports";
    case "build":
      if (lane.step === "fix") return "fixer works on the review's findings";
      if (lane.step === "arbiter") return "arbiter thinks the escalation through";
      return "builder writes the change";
    case "checks":
      return "runs the checks";
    case "review": {
      const n = (lane.reviews || []).length;
      // Mestari runs a round's reviewers one after another (mestari/mod.rs), so the first pending
      // verdict is the one at work; this wording depends on that.
      const at = (lane.reviews || []).indexOf("pending");
      if (n > 1) return at >= 0 ? `reviewer ${at + 1} of ${n} reads the diff` : `${n} reviewers have read the diff`;
      return "a reviewer reads the diff";
    }
    case "land":
      return lane.step === "ci" ? "waits for CI" : "lands the change";
    default:
      return lane.stage || "";
  }
}

// The factory strip: one station per part, in the order work flows, each with what it holds
// now. `status` is `pool_status`, `items` the repository's work items.
// Each station is `{ part, does, count, label, rows: [{ number, text }], note, hot }`.
function stations(status, items) {
  const lanes = status?.lanes || [];
  const waiting = status?.waiting || [];
  // Items set waiting (here, or from another machine) wait outside the factory, not in the queue.
  const queued = waiting.filter((w) => !w.outside);
  const parked = waiting.filter((w) => w.outside);
  const at = (part) => lanes.filter((l) => partOf(l) === part);
  const lane = (l) => ({ number: l.number, text: doing(l) });
  const held = heldItems(items).open;
  const envs = status?.envs || [];
  const last = (status?.landed || [])[0];
  return [
    {
      part: "Jono", does: "work queue · GitHub issues", count: queued.length, label: "queued",
      rows: queued.map((w) => ({ number: w.number, text: w.ready ? "ready, waits for a lane" : w.why })),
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
      rows: at("Mestari").map(lane), note: "",
    },
    {
      part: "Vasara", does: "checks, CI and reviewers", count: at("Vasara").length, label: "verifying",
      rows: at("Vasara").map(lane), note: "",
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
  const roles = (kaava.roles || []).map((r) => `${r.role} ${r.model}`);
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
    case "pool.admitted":
      return line("admitted", `lane ${d.lane ?? "?"}: ${files(d.paths).text || "no files named"}`);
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
    case "pool.lanes":
      return line("lanes", `${d.lanes} lanes`);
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

const exported = {
  MAX_LANES, duration, tokens, usd, files, colourTag, glyph, roundLabel, verdictMark, firstLine, short,
  lanesAfter, laneCards, shrinkBy, splitWaiting, heldItems, partOf, doing, stations, kaavaLine, eventPart, outcomeLabel, activityLine, activityLines,
  briefSections, heldPreview, talkLines,
};
if (typeof module !== "undefined" && module.exports) module.exports = exported;
else window.View = exported;
