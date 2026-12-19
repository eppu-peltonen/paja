// Tests for view.js: `node --test desk/ui/view.test.js` (the desk CI job runs it).
"use strict";
const test = require("node:test");
const assert = require("node:assert/strict");
const v = require("./view.js");

test("durations read as 7m 13s", () => {
  assert.equal(v.duration(433000), "7m 13s");
  assert.equal(v.duration(42000), "42s");
  assert.equal(v.duration(3900000), "1h 5m");
  assert.equal(v.duration(-5), "0s");
});

test("token counts are short", () => {
  assert.equal(v.tokens(842), "842");
  assert.equal(v.tokens(12345), "12.3k");
  assert.equal(v.tokens(2600000), "2.6M");
  assert.equal(v.usd(1.234), "$1.23");
});

test("a file list shows the first few and how many more", () => {
  assert.equal(v.files(["a", "b"]).text, "a, b");
  const many = v.files(["a", "b", "c", "d", "e"]);
  assert.deepEqual(many.shown, ["a", "b", "c"]);
  assert.equal(many.more, 2);
  assert.equal(many.text, "a, b, c +2 more");
  assert.equal(v.files([]).text, "");
  assert.equal(v.files(undefined).more, 0);
});

test("an item's colour follows its number and differs between neighbours", () => {
  assert.equal(v.colourTag(484), v.colourTag(484));
  assert.notEqual(v.colourTag(484), v.colourTag(485));
});

test("a reviewer's verdict is a state of the one status vocabulary", () => {
  assert.deepEqual(v.status("pass"), { key: "passed", word: "passed", icon: "✓", tone: "success" });
  assert.deepEqual(v.status("block"), { key: "refused", word: "refused", icon: "✕", tone: "error" });
  assert.deepEqual(v.status("pending"), { key: "waiting", word: "waiting", icon: "○", tone: "gray" });
  assert.equal(v.verdictMark, undefined);
});

test("rounds and first lines", () => {
  assert.deepEqual([1, 2, 3].map(v.roundLabel), ["first", "rework 1", "rework 2"]);
  assert.equal(v.firstLine("\n  Which one?\nmore"), "Which one?");
  assert.equal(v.firstLine(null), "");
});

test("adding and removing a worker stays within 0 to 32", () => {
  assert.equal(v.workersAfter(1, 1), 2);
  assert.equal(v.workersAfter(1, -1), 0);
  assert.equal(v.workersAfter(0, -1), null);
  assert.equal(v.workersAfter(32, 1), null);
  assert.equal(v.workersAfter(31, 1), 32);
});

const worker = (n, number) => ({ worker: n, number, title: `t${number}`, stage: "build", paths: [] });

test("a stopped pool shows idle cards, one per worker kept", () => {
  const cards = v.workerCards({ state: "stopped", target: 2, workers: [], merging: [], landing: null });
  assert.deepEqual(cards.map((c) => c.kind), ["idle", "idle"]);
  const none = v.workerCards({ state: "stopped", target: 0, workers: [] });
  assert.equal(none.length, 0);
});

test("a running pool shows busy workers, idle slots, merging and closing", () => {
  const status = {
    state: "running",
    target: 3,
    workers: [worker(2, 11), worker(1, 10)],
    landing: 10,
    merging: [11],
  };
  const cards = v.workerCards(status);
  assert.deepEqual(cards.map((c) => c.kind), ["busy", "busy", "idle"]);
  assert.deepEqual(cards.slice(0, 2).map((c) => c.worker.number), [10, 11]);
  assert.deepEqual(cards.slice(0, 2).map((c) => c.merging), [true, true]);
  assert.equal(v.shrinkBy(status), 0);
});

test("busy workers beyond the target are counted, not pinned to a card", () => {
  const status = {
    state: "running",
    target: 1,
    workers: [worker(1, 10), worker(2, 11)],
    landing: null,
    merging: [],
  };
  const cards = v.workerCards(status);
  assert.equal(cards.length, 2);
  assert.equal(cards.every((c) => !c.merging && c.closing === undefined), true);
  assert.equal(v.shrinkBy(status), 1);
  assert.equal(v.shrinkBy({ ...status, state: "stopped" }), 0);
});

test("waiting items split into ready and the rest", () => {
  const { ready, other } = v.splitWaiting([
    { number: 1, why: "no free worker", ready: true },
    { number: 2, why: "waits on #12" },
  ]);
  assert.deepEqual(ready.map((w) => w.number), [1]);
  assert.deepEqual(other.map((w) => w.number), [2]);
});

test("held items split by whether their issue is open", () => {
  const { open, closed } = v.heldItems([
    { number: 1, status: "escalated", open: true },
    { number: 2, status: "escalated", open: false },
    { number: 3, status: "queued", open: true },
  ]);
  assert.deepEqual(open.map((i) => i.number), [1]);
  assert.deepEqual(closed.map((i) => i.number), [2]);
});

test("items set waiting sit with the waiting items and never need you", () => {
  const { ready, other } = v.splitWaiting([{ number: 1, why: "waits for a real usage-limit hit" }]);
  assert.deepEqual([ready.length, other.map((w) => w.why)], [0, ["waits for a real usage-limit hit"]]);
  assert.deepEqual(v.heldItems([{ number: 1, status: "waiting", open: true }]).open, []);
});

test("activity lines say what happened, oldest first", () => {
  const events = [
    { kind: "run.landed", ts_ms: 3, data: { number: 7, merge_commit: "abcdef1234", checks_passed: 3 } },
    { kind: "run.step", ts_ms: 2, data: { number: 7, role: "builder", model: "opus" } },
    { kind: "pool.admitted", ts_ms: 1, data: { number: 7, worker: 1, paths: ["a.rs", "b.rs"] } },
    { kind: "run.tampered", ts_ms: 0, data: {} },
  ];
  const lines = v.activityLines(events);
  assert.deepEqual(lines.map((l) => l.what), ["admitted", "step", "landed"]);
  assert.equal(lines[0].detail, "worker 1: a.rs, b.rs");
  assert.equal(lines[1].detail, "builder on opus");
  assert.equal(lines[2].detail, "abcdef1, 3 checks");
  assert.equal(lines[2].number, 7);
  assert.equal(v.activityLine({ kind: "pool.workers", ts_ms: 1, data: { workers: 4 } }).detail, "4 workers");
  // A failed plan and a failed run say why, not just that no files were named.
  const admitted = v.activityLine({ kind: "pool.admitted", ts_ms: 1, data: { number: 35, worker: 1, paths: [], source: "failed", error: "no claude on PATH" } });
  assert.equal(admitted.detail, "worker 1: its files are unknown, so it runs alone (planning failed: no claude on PATH)");
  const failed = v.activityLine({ kind: "pool.worker", ts_ms: 1, data: { number: 35, worker: 1, stage: "done", outcome: "error", error: "no claude on PATH" } });
  assert.deepEqual([failed.what, failed.detail, failed.number], ["failed", "worker 1: no claude on PATH", 35]);
  const old = v.activityLine({ kind: "pool.worker", ts_ms: 1, data: { number: 35, worker: 1, stage: "done", outcome: "error" } });
  assert.equal(old.detail, "worker 1: the run failed; the factory's output says why");
  assert.equal(v.activityLine({ kind: "pool.worker", ts_ms: 1, data: { number: 35, worker: 1, stage: "build" } }), null);
  assert.equal(v.activityLine({ kind: "pool.worker", ts_ms: 1, data: { number: 35, worker: 1, stage: "done", outcome: "landed" } }), null);
  assert.equal(v.activityLine({ kind: "run.escalated", ts_ms: 1, data: { number: 5 } }).what, "needs you");
  // A line that reports a state shows it through the status vocabulary; the others show none.
  assert.equal(v.activityLine({ kind: "run.escalated", ts_ms: 1, data: { number: 5 } }).state, "needs-you");
  assert.deepEqual([failed.state, lines[2].state, lines[0].state, lines[1].state], ["failed", "landed", null, null]);
  assert.equal(v.activityLine({ kind: "run.round", ts_ms: 1, data: { round: 2, verdict: "changes" } }).detail, "round 2 changes");
});

test("every state has its word, its icon and its support colour", () => {
  const shown = (state) => {
    const s = v.status(state);
    return [s.key, s.word, s.icon, s.tone];
  };
  assert.deepEqual(shown("running"), ["running", "running", "◐", "info"]);
  assert.deepEqual(shown("waiting"), ["waiting", "waiting", "○", "gray"]);
  assert.deepEqual(shown("needs-you"), ["needs-you", "needs you", "!", "warning"]);
  assert.deepEqual(shown("landed"), ["landed", "landed", "✓", "success"]);
  assert.deepEqual(shown("failed"), ["failed", "failed", "✕", "error"]);
  assert.deepEqual(shown("stopped"), ["stopped", "stopped", "■", "gray"]);
  assert.deepEqual(shown("paused"), ["paused", "paused", "‖", "warning"]);
  // No two states look alike: each differs in its icon and its word.
  const states = ["running", "waiting", "needs-you", "landed", "failed", "stopped", "paused"].map(v.status);
  assert.equal(new Set(states.map((s) => s.icon)).size, states.length);
  assert.equal(new Set(states.map((s) => s.word)).size, states.length);
  for (const s of states) assert.ok(s.word && s.icon, "never colour alone");
});

test("the core's names for a state read as the state they are", () => {
  const key = (name) => v.status(name).key;
  assert.deepEqual(["active", "now"].map(key), ["running", "running"]);
  assert.deepEqual(["queued", "backlog", "ready", "blocked", "idle", "todo"].map(key), Array(6).fill("waiting"));
  assert.deepEqual(["escalated", "held", "needs_you"].map(key), ["needs-you", "needs-you", "needs-you"]);
  assert.equal(key("done"), "landed");
  assert.equal(key("error"), "failed");
  assert.deepEqual(["down", "closed"].map(key), ["stopped", "stopped"]);
  // A state this Desk doesn't know shows its own word, grey.
  assert.deepEqual(v.status("retired"), { key: "unknown", word: "retired", icon: "?", tone: "gray" });
  assert.equal(v.status(undefined).word, "unknown");
});

test("a round's verdict reads as a state, its reviewers' verdicts as one", () => {
  const key = (verdict) => v.status(v.roundState(verdict)).key;
  assert.deepEqual(["land", "changes", "escalate", "question"].map(key), ["passed", "refused", "needs-you", "needs-you"]);
  const back = ["checks_failed", "structure", "ci_failed", "conflict", "no_change", "index_flags", "turn_limit", "error"];
  assert.deepEqual(back.map(key), Array(back.length).fill("failed"));
  assert.equal(key("usage_limit"), "paused");
  assert.equal(key("stopped"), "stopped");
  // Every reviewer `land` passed it; one `escalate` needs the person; else one `changes` sent it back.
  assert.equal(key("land,land"), "passed");
  assert.deepEqual(["land,changes", "changes,land", "changes,changes"].map(key), Array(3).fill("refused"));
  assert.equal(key("changes,escalate"), "needs-you");
  // A word a newer Paja wrote, alone or among reviewers' verdicts, shows as written.
  assert.deepEqual(v.status(v.roundState("a_newer_verdict")), { key: "unknown", word: "a_newer_verdict", icon: "?", tone: "gray" });
  assert.equal(v.status(v.roundState("land,maybe")).word, "land,maybe");
  assert.equal(v.status(v.roundState("land, land")).word, "land, land");
  assert.equal(v.status(v.roundState(undefined)).word, "unknown");
});

test("a run that left a worker ends in a state", () => {
  assert.equal(v.outcomeState("held"), "needs-you");
  assert.equal(v.outcomeState("landed"), "landed");
  assert.equal(v.outcomeState("error"), "failed");
  assert.equal(v.outcomeState("paused"), "paused");
  assert.equal(v.outcomeState("held", "waiting"), "waiting");
  assert.equal(v.outcomeState("held", "escalated"), "needs-you");
  assert.equal(v.outcomeState("unknown"), "unknown");
});

test("only the status function maps a state to a colour or a word", () => {
  const read = (name) => require("node:fs").readFileSync(require("node:path").join(__dirname, name), "utf8");
  const desk = read("desk.js");
  // desk.js draws a state only through V.status: no tone of its own, no dot, no word table.
  assert.ok(!/tone-(info|success|warning|error|gray)/.test(desk));
  assert.ok(!/support-|className: "dot|STATUS_WORDS/.test(desk));
  // desk.css colours a state only by the tone classes the status function names.
  const css = read("desk.css");
  assert.ok(!/\.dot(?![\w-])|\.box(?![\w-])|\.box-title(?![\w-])/.test(css), "the dot and the framed box are gone");
});

test("a stage bar colours each stage by its status and says where the run is", () => {
  const stages = [
    { name: "plan", round: null, state: "done" },
    { name: "build", round: 1, state: "done" },
    { name: "review", round: 1, state: "failed" },
    { name: "fix", round: 2, state: "done" },
    { name: "review", round: 2, state: "now" },
    { name: "land", round: 2, state: "todo" },
  ];
  const bar = v.stageBar(stages);
  assert.deepEqual(bar.segments.map((s) => s.tone), ["success", "success", "error", "success", "info", "todo"]);
  assert.equal(bar.segments[4].title, "review, round 2: in progress");
  assert.equal(bar.label, "review, round 2");
  // A run stopped on a stage names that stage; one with every stage done says so.
  assert.equal(v.stageBar(stages.slice(0, 3)).label, "review, round 1");
  assert.equal(v.stageBar(stages.slice(0, 2)).label, "every stage done");
  assert.equal(v.stageBar([]).label, "not started");
  assert.equal(v.stageBar([{ name: "plan", round: null, state: "now" }]).label, "plan");
});

test("a reported problem is a warning line in the feed and a mark on its card", () => {
  assert.deepEqual(v.status("problem"), { key: "problem", word: "problem", icon: "⚠", tone: "warning" });
  const line = v.feedLine({ ts_ms: 1, number: 5, from: null, to: "problem", problem: "`jq` is missing; tried `jq --version`\nmore" });
  assert.deepEqual(line, { lead: "reported", state: "problem", text: "`jq` is missing; tried `jq --version`" });
  assert.deepEqual(v.feedLine({ ts_ms: 1, number: 5, from: "queued", to: "active" }), { lead: "waiting →", state: "active", text: "" });
  assert.deepEqual(v.feedLine({ ts_ms: 1, number: 5, from: null, to: "queued" }).lead, "new →");
  // A problem from an agent outside an item's run has no number: it names the agent's role.
  assert.deepEqual(v.feedLine({ ts_ms: 1, number: null, role: "triage", from: null, to: "problem", problem: "gh is signed out" }), { lead: "the triage agent reported", state: "problem", text: "gh is signed out" });
  assert.deepEqual(v.cardMarks({ problem: true }), ["problem"]);
  assert.deepEqual(v.cardMarks({ problem: false }), []);
  assert.deepEqual(v.cardMarks(undefined), []);
});

test("risk and labels are tags in a fixed order", () => {
  assert.deepEqual(v.labelTags({ high_risk: true, blocked: "waits on #12" }, { priority: "follow-up" }), [
    { key: "high-risk", text: "high risk" },
    { key: "follow-up", text: "follow-up" },
    { key: "blocked", text: "blocked" },
  ]);
  assert.deepEqual(v.labelTags({ blocked: null }, { priority: "work" }), []);
  assert.deepEqual(v.labelTags(null, undefined), []);
});

test("an item's glyph follows its number and differs between neighbours", () => {
  assert.equal(v.glyph(516), v.glyph(516));
  assert.notEqual(v.glyph(516), v.glyph(517));
  assert.equal(typeof v.glyph(undefined), "string");
});

test("each worker's stage names the part that holds it and what it does", () => {
  assert.deepEqual(
    ["starting", "build", "checks", "review", "land"].map((stage) => v.partOf({ stage })),
    ["Ahjo", "Mestari", "Vasara", "Vasara", "Mestari"],
  );
  assert.equal(v.doing({ stage: "build", step: "fix" }), "fixer works on the review's findings");
  assert.equal(v.doing({ stage: "review", reviews: ["pass", "pending"] }), "reviewer 2 of 2 reads the diff");
  assert.equal(v.doing({ stage: "review", reviews: ["pass", "block"] }), "2 reviewers have read the diff");
  assert.equal(v.doing({ stage: "land", step: "ci" }), "waits for CI");
  assert.equal(v.partOf({ stage: "land", step: "ci" }), "Vasara");
  // A re-review after a fix is Vasara's too (the core puts its step in the review stage).
  assert.equal(v.partOf({ stage: "review", step: "re-review" }), "Vasara");
  assert.equal(v.doing({ stage: "build", step: "arbiter" }), "arbiter thinks the escalation through");
});

test("the factory strip puts each item at the part holding it", () => {
  const now = new Date(2026, 10, 29, 14, 0).getTime();
  const status = {
    landed_last_day: 7,
    workers: [
      { number: 618, stage: "build", step: "build" },
      { number: 620, stage: "review", reviews: ["pass", "pending"] },
    ],
    waiting: [
      { number: 624, why: "no free worker", ready: true },
      { number: 463, why: "waits for a real usage-limit hit", outside: true },
      { number: 470, why: "set waiting from another machine (its issue has the waiting label)", outside: true },
    ],
    envs: [{ number: 618, kind: "work", port_base: 41100, port_count: 100 }],
    landed: [{ number: 617, ts_ms: now - 60000 }, { number: 610, ts_ms: now - 86400000 }],
  };
  const items = [
    { number: 621, status: "escalated", open: true, note: "Which API?\nmore" },
    { number: 622, status: "escalated", open: true, note: "Paja's arbiter looked at this first.\n\nRaw", brief: { decision: "Keep v1?" } },
  ];
  const by = Object.fromEntries(v.stations(status, items).map((s) => [s.part, s]));
  assert.deepEqual(Object.keys(by), ["Jono", "Ahjo", "Mestari", "Vasara", "Posti", "Main"]);
  assert.deepEqual(
    [by.Jono.count, by.Jono.note],
    [1, "#463 waits for a real usage-limit hit; #470 set waiting from another machine (its issue has the waiting label)"],
  );
  assert.equal(by.Ahjo.rows[0].text, "ports 41100-41199");
  assert.deepEqual(by.Mestari.rows, [{ number: 618, text: "builder writes the change" }]);
  assert.deepEqual(by.Vasara.rows, [{ number: 620, text: "reviewer 2 of 2 reads the diff" }]);
  // A brief's decision reads better than the raw question's first line.
  assert.deepEqual([by.Posti.count, by.Posti.state, by.Posti.rows.map((r) => r.text)], [2, "needs-you", ["Which API?", "Keep v1?"]]);
  assert.equal(by.Mestari.state, null);
  // A station with nothing in it says what would appear there.
  const empty = Object.fromEntries(v.stations({}, []).map((s) => [s.part, s]));
  assert.deepEqual([empty.Posti.count, empty.Posti.state, empty.Posti.empty], [0, null, "Items that wait for your answer appear here."]);
  assert.ok(["Jono", "Ahjo", "Mestari", "Vasara"].every((p) => empty[p].empty));
  // The count is the core's, which sees every landing of the day, not only the latest five.
  assert.deepEqual([by.Main.count, by.Main.note], [7, "last: #617"]);
});

test("Kaava's view groups its files by what they do, names the defaults in use and each role's model", () => {
  const kaava = {
    branch: "origin/main", commit: "4516e2fcd2fd",
    files: [
      { path: "CLAUDE.md", present: true, entries: 105 },
      { path: ".paja/checks", present: true, entries: 3 },
      { path: ".paja/models", present: true, entries: 2 },
      { path: ".paja/labels", present: false, entries: 0 },
      { path: ".paja/boundary", present: false, entries: 0 },
      { path: ".paja/later", present: true, entries: 4 },
    ],
  };
  const view = v.kaavaView(kaava);
  assert.equal(view.at, "origin/main 4516e2f");
  assert.deepEqual(view.groups, [
    { title: "What agents are told", rows: [{ count: 105, text: "lines of project guide", file: "CLAUDE.md" }, { count: 4, text: "entries", file: "later" }] },
    { title: "What a change must pass", rows: [{ count: 3, text: "check commands", file: "checks" }] },
  ]);
  assert.deepEqual(view.defaults, [{ about: "issue labels", file: "labels" }]);
  // A missing boundary means no path waits for the person, never a default that does.
  assert.deepEqual(view.none, [{ about: "paths that wait for you", file: "boundary" }]);
  assert.deepEqual(view.roles, []);
  kaava.roles = [{ role: "build", model: "opus", set_in: "models" }, { role: "review", model: "sonnet", set_in: "settings" }];
  assert.deepEqual(v.kaavaView(kaava).roles, [{ role: "build", model: "opus", settings: false }, { role: "review", model: "sonnet", settings: true }]);
  assert.equal(v.kaavaView({ files: [] }).at, "no default branch");
  assert.equal(v.kaavaView({ error: "x" }), null);
  assert.equal(v.kaavaView(null), null);
});

test("activity lines name the part that did it", () => {
  const part = (kind, data = {}) => v.activityLine({ kind, ts_ms: 1, data }).part;
  assert.equal(part("pool.admitted", { number: 1, worker: 1 }), "Jono");
  assert.equal(part("run.step", { role: "review-2" }), "Vasara");
  assert.equal(part("run.step", { role: "build" }), "Mestari");
  assert.equal(part("run.step", { role: "ci" }), "Vasara");
  assert.equal(part("run.step", { role: "re-review" }), "Vasara");
  assert.equal(part("run.escalated"), "Posti");
});

test("an escalated item's brief shows its four sections and marks the recommended option", () => {
  const item = {
    note: "raw",
    brief: { about: "Adds export.", happened: "", decision: "Which API?", options: ["v1", "v2"], recommended: 1, why: "the issue says v2" },
  };
  const b = v.briefSections(item);
  assert.deepEqual(b.sections.map((s) => s.head), ["What this item is", "The decision"]);
  assert.deepEqual(b.options, [{ text: "v1", recommended: false }, { text: "v2", recommended: true }]);
  assert.equal(b.why, "the issue says v2");
  assert.equal(v.briefSections({ note: "raw" }), null);
  assert.equal(v.heldPreview(item), "Which API?");
  assert.equal(v.heldPreview({ note: "raw" }), "raw");
  assert.equal(v.heldPreview({}), "Paja is waiting for your answer.");
});

test("talkLines shows each exchange with its offered answer and cost", () => {
  const item = {
    talk: [
      { said: "Why?", reply: "Because.", cost_usd: 0.031 },
      { said: "Use v2", reply: "Then v2.", answer: "Use the v2 API." },
      { said: "Hm", reply: "Ok.", answer: "  " },
    ],
  };
  assert.deepEqual(v.talkLines(item), [
    { said: "Why?", reply: "Because.", answer: null, cost: "$0.03" },
    { said: "Use v2", reply: "Then v2.", answer: "Use the v2 API.", cost: null },
    { said: "Hm", reply: "Ok.", answer: null, cost: null },
  ]);
  assert.deepEqual(v.talkLines({}), []);
});

test("short cuts long text at a word", () => {
  assert.equal(v.short("short"), "short");
  assert.equal(v.short("one two three four", 10), "one two…");
  assert.equal(v.short("x".repeat(12), 10), "xxxxxxxxxx…");
});

const SETTINGS = {
  settings: [
    { key: "session-limit", value: null, default: 90, takes: { min: 1, max: 100 }, about: "session" },
    { key: "weekly-limit", value: 80, default: 95, takes: { min: 1, max: 100 }, about: "weekly" },
    { key: "notifications", value: null, default: "auto", takes: ["auto", "desktop", "off"], about: "" },
    { key: "push-url", value: null, default: null, takes: "url", about: "" },
    { key: "from-a-newer-paja", value: null, default: 1, takes: { min: 0, max: 9 }, about: "" },
  ],
};

test("settings show what is set, their defaults and what they take", () => {
  const fields = v.settingFields(SETTINGS);
  assert.deepEqual(fields.map((f) => f.key), ["session-limit", "weekly-limit", "notifications", "push-url", "from-a-newer-paja"]);
  const [session, weekly, notifications, push, other] = fields;
  assert.equal(session.label, "Session limit");
  assert.equal(session.group, "Usage limits");
  assert.equal(session.kind, "number");
  assert.equal(session.value, "");
  assert.equal(session.placeholder, "90");
  assert.equal(session.unset, "(empty: the repository's .paja/models, else 90)");
  assert.equal(push.unset, "");
  assert.deepEqual([session.min, session.max], [1, 100]);
  assert.equal(weekly.value, "80");
  assert.equal(notifications.kind, "choice");
  assert.deepEqual(notifications.options, ["auto", "desktop", "off"]);
  assert.equal(notifications.fallback, "auto");
  assert.equal(push.kind, "text");
  assert.equal(push.placeholder, "none");
  assert.equal(other.label, "from-a-newer-paja");
  assert.equal(other.group, "Other");
  assert.deepEqual(v.settingFields(null), []);
});

test("saving settings sends only what changed, and an emptied field goes back to its default", () => {
  const unchanged = { "session-limit": "", "weekly-limit": "80", notifications: "auto", "push-url": " " };
  assert.deepEqual(v.settingsChanges(SETTINGS, unchanged), []);
  assert.deepEqual(v.settingsChanges(SETTINGS, { "weekly-limit": "80%" }), []);
  const changed = { "session-limit": "85", "weekly-limit": "", notifications: "desktop", "push-url": "https://ntfy.sh/t" };
  assert.deepEqual(v.settingsChanges(SETTINGS, changed), [
    { key: "session-limit", value: "85" },
    { key: "weekly-limit", value: null },
    { key: "notifications", value: "desktop" },
    { key: "push-url", value: "https://ntfy.sh/t" },
  ]);
});

test("a number field with text it can't take is refused, not saved as empty", () => {
  const entered = { "session-limit": "8o", "weekly-limit": "85%", notifications: "desktop", "push-url": "x" };
  assert.deepEqual(v.badNumbers(SETTINGS, entered), ["session-limit"]);
  assert.deepEqual(v.badNumbers(SETTINGS, { "session-limit": "101", "weekly-limit": "" }), ["session-limit"]);
  assert.deepEqual(v.badNumbers(SETTINGS, { "session-limit": " 90 ", "weekly-limit": "1" }), []);
});

test("a number out of range or not whole gets its message under the field, an empty one none", () => {
  const errors = v.settingErrors(SETTINGS, { "session-limit": "101", "weekly-limit": "8o" });
  assert.deepEqual(Object.keys(errors), ["session-limit", "weekly-limit"]);
  assert.equal(errors["session-limit"], "Takes a whole number from 1 to 100. Leave it empty for its default.");
  assert.deepEqual(v.settingErrors(SETTINGS, { "session-limit": "0" }), {
    "session-limit": "Takes a whole number from 1 to 100. Leave it empty for its default.",
  });
  // A field is checked alone when the person leaves it: the others aren't judged.
  assert.deepEqual(v.settingErrors(SETTINGS, { "weekly-limit": "85%" }), {});
  assert.deepEqual(v.settingErrors(SETTINGS, { "session-limit": "", "weekly-limit": " 100 " }), {});
  assert.deepEqual(v.settingErrors(null, { "session-limit": "x" }), {});
});

test("the settings sit under one heading per group, each heading once", () => {
  const groups = v.settingGroups({
    settings: [
      { key: "session-limit", takes: { min: 1, max: 100 } },
      { key: "check-every", takes: { min: 1, max: 1440 } },
      { key: "notifications", takes: ["auto", "desktop", "off"] },
      { key: "weekly-limit", takes: { min: 1, max: 100 } },
    ],
  });
  assert.deepEqual(groups.map((g) => [g.group, g.fields.map((f) => f.key)]), [
    ["Usage limits", ["session-limit", "weekly-limit"]],
    ["Pace", ["check-every"]],
    ["Notifications", ["notifications"]],
  ]);
  assert.deepEqual(v.settingGroups(null), []);
});

test("New work refuses an empty title or no repository, with the message under that field", () => {
  const form = { repo: "acme/app", title: "Add a button", body: "" };
  assert.deepEqual(v.newWorkErrors(form, "review"), {});
  assert.deepEqual(v.newWorkErrors({ ...form, title: "   " }, "review"), {
    title: "Give the issue a title: one line that says what you want.",
  });
  assert.deepEqual(Object.keys(v.newWorkErrors({ repo: "", title: "", body: "" }, "review")), ["repo", "title"]);
  // Write spec takes the words from the title or the body.
  assert.deepEqual(v.newWorkErrors({ repo: "acme/app", title: "", body: "make it blue" }, "draft"), {});
  assert.deepEqual(v.newWorkErrors({ repo: "acme/app", title: " ", body: "\n" }, "draft"), {
    title: "Say what you want, in the title or the body.",
  });
  assert.equal(v.newWorkErrors({ repo: "", title: "x", body: "" }, "draft").repo, "Pick the repository to file the issue in.");
});

test("a repository added names its folder and the items it brought", () => {
  assert.deepEqual(v.addedNotice("/src/app", { imported: [1, 2] }), { title: "Repository added", text: "/src/app: 2 new items" });
  assert.equal(v.addedNotice("/src/app", { imported: [1] }).text, "/src/app: 1 new item");
  assert.equal(v.addedNotice("/src/app", {}).text, "/src/app: 0 new items");
});

// An interview as `paja project show` prints it: round 2 open, one answer taken from the spec.
const INTERVIEW = {
  name: "books",
  dir: "/src/books",
  state: "asking",
  spec_answers: [{ id: "s1", title: "Who uses it", answer: "Readers", quote: "for readers" }],
  decisions: [{ id: "s1", title: "Who uses it", answer: "Readers", by: "spec", why: "" }],
  round: {
    number: 2,
    questions: [
      { id: "q1", title: "Sign in?", body: "Who sees a list.", options: ["No accounts", "Accounts"], recommended: 1, kind: "product", requires: [] },
      { id: "q2", title: "Share lists?", body: "", options: ["Private", "Shared", "Public"], recommended: 0, kind: "intent", requires: [] },
    ],
  },
  plan: null,
  cost_usd: 0.2,
};

test("Start needs a name, a folder, and what is built or a spec, and takes the core's refusals", () => {
  const form = { name: "app", folder: "/src", about: "a reading list", spec: "" };
  assert.deepEqual(v.projectErrors(form, { errors: {} }), {});
  assert.deepEqual(Object.keys(v.projectErrors({}, null)), ["name", "folder", "about"]);
  // What is built is optional when a spec is picked.
  assert.deepEqual(v.projectErrors({ ...form, about: " ", spec: "/src/spec.md" }, { errors: {} }), {});
  assert.match(v.projectErrors({ ...form, about: " " }, { errors: {} }).about, /or give your spec/);
  // The core's words for what it refuses stand; an empty field gets the window's.
  const checked = { errors: { name: "\"my app\" is not a usable project name", folder: "/src/app exists and is not empty", spec: "spec.txt is not a Markdown file" } };
  const errors = v.projectErrors({ ...form, name: "my app", spec: "spec.txt" }, checked);
  assert.equal(errors.name, checked.errors.name);
  assert.equal(errors.folder, checked.errors.folder);
  assert.equal(errors.spec, checked.errors.spec);
  assert.equal(v.projectErrors(form, checked).spec, undefined);
  assert.equal(v.projectTarget({ target: "/src/app" }), "The project goes in /src/app.");
  assert.match(v.projectTarget(null), /under its name/);
});

test("New project reopens at the step and round the log records", () => {
  assert.equal(v.projectStepOf(null), "start");
  assert.equal(v.projectStepOf(INTERVIEW), "plan");
  assert.equal(v.projectStepOf({ ...INTERVIEW, state: "stopped", round: null }), "plan");
  assert.equal(v.projectStepOf({ ...INTERVIEW, state: "planned", round: null }), "review");
  // A made project is done with: the next one starts empty.
  assert.equal(v.projectStepOf({ ...INTERVIEW, state: "made", round: null }), "start");
});

test("after a failed step the core recorded, New project shows that interview with Go on", () => {
  const stopped = { ...INTERVIEW, name: "books", state: "stopped", round: null };
  const now = v.projectAfterFailure({ interview: stopped }, "books");
  assert.equal(now, stopped);
  assert.equal(v.projectStepOf(now), "plan");
  const shown = v.projectView({ step: v.projectStepOf(now), interview: now });
  assert.equal(shown.send && !shown.rest, true);
  assert.equal(shown.sendLabel, "Go on");
  // A refusal that recorded nothing never shows another interview.
  assert.equal(v.projectAfterFailure({ interview: stopped }, "films"), null);
  assert.equal(v.projectAfterFailure({ interview: null }, "books"), null);
  assert.equal(v.projectAfterFailure({ error: "x" }, "books"), null);
  // Still at the step and round on screen: not redrawn, so what the person typed stays.
  const planned = { ...INTERVIEW, state: "planned", round: null };
  assert.equal(v.projectAfterFailure({ interview: planned }, "books", planned), null);
  assert.equal(v.projectAfterFailure({ interview: { ...planned, cost_usd: 0.9 } }, "books", planned), null);
  assert.equal(v.projectAfterFailure({ interview: { ...INTERVIEW } }, "books", INTERVIEW), null);
  // Moved on: shown as it now is.
  assert.equal(v.projectAfterFailure({ interview: stopped }, "books", INTERVIEW), stopped);
  assert.equal(v.projectAfterFailure({ interview: stopped }, "books", null), stopped);
});

test("New project shows one step at a time with at most one primary", () => {
  const view = (state) => v.projectView(state);
  assert.deepEqual(view({ step: "start" }), { step: "start", cancel: true, start: true, rest: false, send: false, sendLabel: "Send answers", sendBack: false, make: false, back: false, done: false, busyButton: null, busyLabel: "", working: null });
  const plan = view({ step: "plan", interview: INTERVIEW });
  assert.equal(plan.cancel && plan.rest && plan.send && !plan.start, true);
  assert.equal(plan.sendLabel, "Send answers");
  // After a step that stopped there is no round: the primary goes on, and nothing else is offered.
  const stopped = view({ step: "plan", interview: { ...INTERVIEW, state: "stopped", round: null } });
  assert.equal(stopped.send && !stopped.rest, true);
  assert.equal(stopped.sendLabel, "Go on");
  const review = view({ step: "review", interview: { ...INTERVIEW, state: "planned" } });
  assert.equal(review.cancel && review.sendBack && review.make, true);
  // While a call runs, Close and the pressed button, which says it is working, with a
  // notification of what Mestari does: a round, a revision, the project being made.
  const pressed = [
    ["start", "start", "start", "Starting…"], ["plan", "send", "send", "Sending…"], ["plan", "rest", "rest", "Sending…"],
    ["plan", "goOn", "send", "Going on…"], ["review", "sendBack", "sendBack", "Sending back…"], ["create", "make", "make", "Making…"],
  ];
  const buttons = ["start", "rest", "send", "sendBack", "make", "back", "done"];
  for (const [step, busy, button, label] of pressed) {
    const running = view({ step, running: true, busy, interview: INTERVIEW });
    assert.equal(running.cancel, true, busy);
    assert.deepEqual(buttons.filter((b) => running[b]), [button], busy);
    assert.equal(running.busyButton, button, busy);
    assert.equal(running.busyLabel, label, busy);
    assert.ok(running.working.title && running.working.text, busy);
  }
  assert.equal(view({ step: "plan", running: true, busy: "send", interview: INTERVIEW }).working.text, "Reading your answers and preparing the next round or the plan");
  // A call this view doesn't know shows only Close, with nothing said about it.
  const unknown = view({ step: "plan", running: true, interview: INTERVIEW });
  assert.deepEqual([unknown.cancel, ...buttons.map((b) => unknown[b]), unknown.working], [true, false, false, false, false, false, false, false, null]);
  const done = view({ step: "create", report: { directory: "/src/books" } });
  assert.equal(done.done && !done.cancel, true);
  // A failure goes back to the plan to try again.
  assert.equal(view({ step: "create", failure: { error: "x" } }).back, true);
  const states = [{ step: "start" }, { step: "plan", interview: INTERVIEW }, { step: "review" }, { step: "create", report: {} }, { step: "create", failure: { error: "x" } }];
  for (const state of states) {
    const shown = view(state);
    assert.ok([shown.start, shown.send, shown.make, shown.done].filter(Boolean).length <= 1, JSON.stringify(state));
  }
  assert.deepEqual(v.projectSteps("review"), { start: "complete", plan: "complete", review: "current", create: "" });
});

test("the spec's answers are listed with their lines, as the person changed them", () => {
  assert.deepEqual(v.specAnswers(INTERVIEW), [{ id: "s1", title: "Who uses it", answer: "Readers", quote: "for readers", changed: false }]);
  const changed = { ...INTERVIEW, decisions: [{ id: "s1", title: "Who uses it", answer: "Teachers", by: "person", why: "" }] };
  assert.deepEqual(v.specAnswers(changed)[0], { id: "s1", title: "Who uses it", answer: "Teachers", quote: "for readers", changed: true });
  assert.deepEqual(v.specAnswers(null), []);
});

test("a question's options are tiles with Mestari's recommendation picked, then an own answer", () => {
  const tiles = v.questionTiles(INTERVIEW.round.questions[0]);
  assert.deepEqual(tiles, [
    { key: "0", text: "No accounts", recommended: false },
    { key: "1", text: "Accounts", recommended: true },
    { key: "own", text: "Your own answer", recommended: false },
  ]);
});

test("a round's answers accept the recommendation, pick another, or say it in the person's words", () => {
  // Nothing touched: every question takes the recommendation picked for it.
  assert.deepEqual(v.roundAnswers(INTERVIEW, {}, false), { answers: { q1: { accept: true }, q2: { accept: true } }, errors: {} });
  const form = { picks: { q1: "0", q2: "own" }, own: { q2: " Shared with a class " }, changed: { s1: " Teachers ", s2: " " } };
  assert.deepEqual(v.roundAnswers(INTERVIEW, form, false).answers, {
    q1: { pick: 0 },
    q2: { text: "Shared with a class" },
    changed: { s1: "Teachers" },
  });
  // Use your recommendations for the rest sends the round and leaves the rest to Mestari.
  assert.equal(v.roundAnswers(INTERVIEW, {}, true).answers.rest, "recommend");
  // An own answer picked but not written stops the round.
  const empty = v.roundAnswers(INTERVIEW, { picks: { q2: "own" }, own: { q2: " " } }, false);
  assert.deepEqual(Object.keys(empty.errors), ["q2"]);
  assert.equal(empty.answers.q2, undefined);
  // After a step that stopped, `{}` goes on.
  assert.deepEqual(v.roundAnswers({ ...INTERVIEW, state: "stopped", round: null }, form, false), { answers: {}, errors: {} });
});

test("the plan is reviewed with who made each decision and why, then its milestones", () => {
  const plan = {
    summary: "A reading list.",
    users: "Readers",
    stories: ["Add a book"],
    out_of_scope: [],
    decisions: [
      { title: "Users", answer: "Readers", by: "spec", why: "Your spec says so." },
      { title: "Sign in", answer: "Accounts", by: "person", why: "" },
      { title: "Language", answer: "Rust", by: "mestari", why: "Preferred and fits." },
    ],
    stacks: ["rust"],
    technologies: ["Rust", "SQLite"],
    milestones: [
      {
        title: "One list",
        goal: "Books can be added.",
        items: [
          { title: "Skeleton", body: "B", depends_on: [] },
          { title: "Add a book", body: "B", depends_on: ["1.1"] },
        ],
      },
      { title: "Sharing", goal: "Lists are shared.", items: [{ title: "Share", body: "B", depends_on: ["1.2"] }] },
    ],
  };
  const sections = v.planSections(plan);
  // A section with nothing in it is left out.
  assert.deepEqual(sections.map((s) => s.title), ["What it is", "First version", "Decisions", "Technologies", "Milestone 1: One list", "Milestone 2: Sharing"]);
  assert.deepEqual(sections[0].items, [{ text: "A reading list.", note: "For Readers" }]);
  assert.deepEqual(sections[2].items.map((i) => i.note), ["Your spec: Your spec says so.", "You", "Mestari: Preferred and fits."]);
  assert.equal(sections[2].items[2].text, "Language: Rust");
  assert.deepEqual(sections[3].items, [{ text: "Rust, SQLite", note: "" }]);
  assert.deepEqual(sections[4].items, [
    { text: "Books can be added.", note: "Filed when the project is connected" },
    { text: "1.1. Skeleton", note: "" },
    { text: "1.2. Add a book", note: "After 1.1" },
  ]);
  assert.deepEqual(sections[5].items[1], { text: "2.1. Share", note: "After 1.2" });
  assert.equal(sections[5].items[0].note, "Filed when the one before it is done");
  assert.deepEqual(v.planSections(null), []);
  // The parts of the spec the plan still gives no place come right after what it is.
  const gaps = v.planSections({ ...plan, not_covered: ["Weather shell"] });
  assert.equal(gaps[1].title, "Not covered");
  assert.equal(gaps[1].items[0].text, "Weather shell");
  assert.match(gaps[1].items[0].note, /send the plan back/);
});

test("a made project lists its folder and skeleton, then its repository and the issues it filed", () => {
  const report = { directory: "/src/app", stack: "rust", skeleton: "built-in", next_steps: ["create it on GitHub"] };
  const local = v.projectResult(report);
  assert.deepEqual(local.slice(0, 2), [
    ["Folder", "/src/app"],
    ["Skeleton", "rust (built-in)"],
  ]);
  assert.equal(local[2][0], "Repository");
  assert.match(local[2][1], /create an empty one on GitHub/);
  const connected = {
    repo: "acme/app",
    url: "https://github.com/acme/app",
    issues: [{ number: 9, title: "Skeleton", url: "https://github.com/acme/app/issues/9" }],
  };
  const rows = v.projectResult(report, connected);
  assert.deepEqual(rows[2], ["Repository", "acme/app", "https://github.com/acme/app"]);
  assert.deepEqual(rows[3], ["#9", "Skeleton", "https://github.com/acme/app/issues/9"]);
  assert.deepEqual(v.projectResult(null), []);
});

test("connecting needs the GitHub repository, and says where the project went", () => {
  assert.equal(v.remoteError(" acme/app "), "");
  assert.match(v.remoteError("  "), /owner\/name or its URL/);
  assert.deepEqual(v.connectedNotice("/src/app", { connected: { repo: "acme/app", pushed: true } }), {
    title: "Repository connected",
    text: "/src/app is now acme/app, pushed and added.",
  });
  // Nothing pushed: it was there already, or newer commits are left for the person to push.
  assert.equal(v.connectedNotice("/src/app", { connected: { repo: "acme/app", pushed: false } }).text, "/src/app is now acme/app, already on GitHub, added.");
  const left = v.connectedNotice("/src/app", { connected: { repo: "acme/app", pushed: false, unpushed: true, next_steps: ["main has commits newer than GitHub's; push them yourself"] } });
  assert.match(left.text, /not pushed: main has commits newer than GitHub's; push them yourself/);
  assert.doesNotMatch(left.text, /pushed and added/);
});

const MODELS = {
  repo: "acme/app",
  roles: [
    { role: "build", model: null, effort: null, about: "Builds the change." },
    { role: "review", model: "fable", effort: "high", about: "Reviews." },
    { role: "arbiter", model: null, effort: null, about: "Settles." },
    { role: "plan", model: null, effort: null, about: "Plans." },
  ],
};
const KAAVA = { roles: [{ role: "build", model: "opus", set_in: "models", file_model: "opus" }, { role: "review", model: "fable", set_in: "settings", file_model: "opus" }] };

test("model rows show the choice and what the repository's file gives each role", () => {
  const rows = v.modelRows(MODELS, KAAVA);
  assert.deepEqual(rows.map((r) => [r.role, r.model, r.effort, r.file]), [
    ["build", "", "", "opus"],
    ["review", "fable", "high", "opus"],
    // The arbiter with no line of its own runs on review's model, as chosen here.
    ["arbiter", "", "", "fable (as review)"],
    ["plan", "", "", "the account's default"],
  ]);
  assert.deepEqual(v.modelRows(null, null), []);
  // Without Kaava, Desk doesn't guess what the file says.
  assert.equal(v.modelRows(MODELS, null)[0].file, "unknown (Kaava couldn't be read)");
  const noReviewChoice = { ...MODELS, roles: MODELS.roles.map((r) => (r.role === "review" ? { ...r, model: null } : r)) };
  assert.equal(v.modelRows(noReviewChoice, KAAVA)[2].file, "opus (as review)");
});

test("Save sends only the model rows that changed, and an emptied one goes back to the file", () => {
  const same = { build: { model: "", effort: "" }, review: { model: "fable", effort: "high" } };
  assert.deepEqual(v.modelChanges(MODELS, same), []);
  const changed = { build: { model: " opus ", effort: "" }, review: { model: "", effort: "high" }, plan: { model: "sonnet", effort: "max" } };
  assert.deepEqual(v.modelChanges(MODELS, changed), [
    { role: "build", model: "opus", effort: null },
    { role: "review", model: null, effort: null },
    { role: "plan", model: "sonnet", effort: "max" },
  ]);
  assert.deepEqual(
    v.effortsWithoutModel(MODELS, { build: { model: "", effort: "high" }, plan: { model: "opus", effort: "high" } }),
    ["build"],
  );
  // Clearing a chosen model hands the role back to the file, even with its effort still set.
  const cleared = { review: { model: "", effort: "high" } };
  assert.deepEqual(v.effortsWithoutModel(MODELS, cleared), []);
  assert.deepEqual(v.modelChanges(MODELS, cleared), [{ role: "review", model: null, effort: null }]);
  // The refusal is said under that row's effort.
  assert.deepEqual(v.modelErrors(MODELS, { build: { model: "", effort: "high" } }), {
    build: "An effort needs a model: choose the model too, or set the effort back to default.",
  });
  assert.deepEqual(v.modelErrors(MODELS, cleared), {});
});

test("a model row's dropdown offers the file, then Paja's models, and keeps a model chosen elsewhere", () => {
  const models = { suggested: ["fable", "opus", "sonnet", "haiku"] };
  assert.deepEqual(
    v.modelOptions(models, { model: "", file: "opus" }).map((o) => [o.value, o.label]),
    [["", ".paja/models (opus)"], ["fable", "fable"], ["opus", "opus"], ["sonnet", "sonnet"], ["haiku", "haiku"]],
  );
  const full = v.modelOptions(models, { model: "claude-opus-5-5", file: "sonnet" });
  assert.equal(full.at(-1).value, "claude-opus-5-5");
  assert.equal(v.modelOptions(models, { model: "opus", file: "sonnet" }).length, 5);
});

const BOARD = {
  backlog: [{ number: 2 }],
  ready: [{ number: 3 }, { number: 4 }],
  needs_you: [{ number: 5 }],
  needs_you_closed: [{ number: 8 }],
  running: [{ number: 6 }],
  done: [{ number: 7 }],
  done_total: 40,
  workers: [{ worker: 1, up: true }, { worker: 2, up: true }, { worker: 3, up: false }],
  spend: { today: { cost_usd: 1.5, input_tokens: 1200000, output_tokens: 34000 }, yesterday: { cost_usd: 0.25 } },
};

test("the board has five columns in the order work moves, needs you hot while it holds any", () => {
  const cols = v.boardColumns(BOARD);
  assert.deepEqual(cols.map((c) => c.title), ["Backlog", "Ready", "Needs you", "Running", "Done"]);
  assert.deepEqual(cols.map((c) => c.count), [1, 2, 1, 1, 40]);
  assert.deepEqual(cols.map((c) => c.hot), [false, false, true, false, false]);
  assert.deepEqual(cols.map((c) => c.state), ["waiting", "waiting", "needs-you", "running", "landed"]);
  // Every column says, in one line, what would appear in it.
  assert.ok(cols.every((c) => c.empty && !c.empty.includes("\n")));
  assert.deepEqual(cols[2].closed.map((c) => c.number), [8]);
  assert.deepEqual(cols[0].closed, []);
  assert.equal(v.boardColumns({ needs_you: [] })[2].hot, false);
  assert.deepEqual(v.boardColumns(null).map((c) => c.count), [0, 0, 0, 0, 0]);
});

const DAY = 24 * 60 * 60 * 1000;
const tileValues = (tiles) => tiles.map((t) => [t.label, t.value, t.note]);

test("the header shows how long the pool has run and the workers on an item of all, and the tiles count the columns, today's landings and the spend", () => {
  // Idle workers count as not working, even while the pool keeps them up.
  assert.equal(v.workersWorking(BOARD), "0/3");
  assert.equal(
    v.workersWorking({ workers: [{ worker: 1, up: true, number: 5 }, { worker: 2, up: true }, { worker: 3, up: false }] }),
    "1/3",
  );
  assert.equal(v.workersWorking({ workers: [] }), "0/0");
  assert.equal(v.workersWorking(null), "-");
  assert.equal(v.upSince({ state: "running", started_ms: 2000 }), 2000);
  assert.equal(v.upSince({ state: "running", started_ms: null }), null);
  assert.equal(v.upSince({ state: "stopped", started_ms: null }), null);
  assert.equal(v.upSince(null), null);
  const now = 10 * DAY + 5000;
  const board = { ...BOARD, done: [{ number: 7, landed_ms: 10 * DAY + 10 }, { number: 9, landed_ms: 9 * DAY + 10 }] };
  assert.deepEqual(tileValues(v.figureTiles(board, now)), [
    ["Needs you", "1", ""],
    ["Running", "1", ""],
    ["Ready", "2", ""],
    ["Landed today", "1", ""],
    ["Spend today", "$1.50", "yesterday $0.25"],
  ]);
  assert.deepEqual(tileValues(v.figureTiles(null, now)).map((t) => t[1]), ["0", "0", "0", "0", "$0.00"]);
  assert.equal(v.spendLine(BOARD.spend.today), "$1.50 · 1.2M in · 34.0k out");
});

test("landed today counts the UTC day's landings, and says when there may be more than the board returned", () => {
  const now = 3 * DAY + 100;
  const today = (n) => ({ number: n, landed_ms: 3 * DAY + n });
  assert.equal(v.landedToday({ done: [today(1), today(2)], done_total: 2 }, now), "2");
  assert.equal(v.landedToday({ done: [today(1), today(2)], done_total: 40 }, now), "2+");
  assert.equal(v.landedToday({ done: [today(1), { number: 2, landed_ms: 2 * DAY }], done_total: 40 }, now), "1");
  assert.equal(v.landedToday({ done: [{ number: 2, landed_ms: null }], done_total: 1 }, now), "0");
  assert.equal(v.landedToday(null, now), "0");
});

test("the needs-you warning names the first item and its question, and how many wait", () => {
  const items = [
    { repo: "o/r", number: 5, status: "escalated", brief: { decision: "Which store?\nMore." } },
    { repo: "o/b", number: 6, status: "escalated", note: "Pick a name" },
  ];
  // None: no warning.
  assert.equal(v.needsNotice({ needs_you: [] }, items, "o/r"), null);
  assert.equal(v.needsNotice(null, items, "o/r"), null);
  // One: the item and its question, in one line.
  assert.deepEqual(v.needsNotice({ needs_you: [{ number: 5, title: "Add a store" }] }, items, "o/r"), {
    count: 1, number: 5, repo: "o/r", text: "#5 Add a store: Which store?",
  });
  // Several: how many, then the first, from its own repository when every repository is shown.
  const several = v.needsNotice({ needs_you: [{ number: 6, title: "Name it", repo: "o/b" }, { number: 5, title: "Add a store", repo: "o/r" }] }, items, "o/r");
  assert.deepEqual(several, { count: 2, number: 6, repo: "o/b", text: "2 items wait for you. The first is #6 Name it: Pick a name" });
  // An item the list doesn't have yet still reads.
  assert.equal(v.needsNotice({ needs_you: [{ number: 8, title: "T" }] }, [], "o/r").text, "#8 T: Paja is waiting for your answer.");
});

test("the needs-you warning names each issue only the person can close, once, with what it holds", () => {
  const runner = { repo: "o/r", number: 16, title: "Register the CI runner", url: "https://example.com/16", holds: [12, 14] };
  const licence = { repo: "o/r", number: 18, title: "Pick a licence", url: "https://example.com/18", holds: [14] };
  // Only person items: the notice opens the first item one holds.
  assert.deepEqual(v.needsNotice({ needs_you: [], waits_on_you: [runner] }, [], "o/r"), {
    count: 1, number: 12, repo: "o/r",
    text: "#16 Register the CI runner waits on you: close it when it's done to start #12, #14 (https://example.com/16).",
  });
  const both = v.needsNotice({ needs_you: [{ number: 5, title: "Add a store" }], waits_on_you: [runner, licence] }, [], "o/r");
  assert.equal(both.count, 3);
  assert.equal(both.number, 5);
  assert.equal(both.text, "#5 Add a store: Paja is waiting for your answer. "
    + "#16 Register the CI runner waits on you: close it when it's done to start #12, #14 (https://example.com/16). "
    + "#18 Pick a licence waits on you: close it when it's done to start #14 (https://example.com/18).");
  // Merged boards keep every repository's person items.
  const merged = v.mergeBoards({ "o/r": { waits_on_you: [runner] }, "o/b": { waits_on_you: [] } });
  assert.deepEqual(merged.waits_on_you, [runner]);
});

test("the notifications stack the error, the needs-you and version warnings and the pause, each with its action", () => {
  assert.deepEqual(v.notifications({}), []);
  const needs = { count: 1, number: 5, repo: "o/r", text: "#5 T: Q" };
  const all = v.notifications({ error: "error: boom", dismiss: true, needs, versions: "Desk is 1 but paja is 2.", paused: "Paused until x" });
  assert.deepEqual(all.map((n) => [n.key, n.kind, n.action]), [
    ["error", "error", "dismiss"],
    ["needs", "warning", "open"],
    ["versions", "warning", null],
    ["paused", "info", "check-usage"],
  ]);
  assert.equal(all[1].text, "#5 T: Q");
  // A refresh's error goes with the next good refresh, so it offers no dismiss.
  assert.equal(v.notifications({ error: "error: x", dismiss: false })[0].action, null);
  assert.deepEqual(v.notifications({ needs: null, paused: "" }), []);
});

test("a card's facts say its stage and round, what it waits on, what it spent and how long it took", () => {
  const card = { stage: "review", worker: 2, cost_usd: 0.5, tokens: 12345, took_ms: 433000 };
  assert.equal(v.cardFacts(card, "running"), "review on worker 2 · $0.50 · 12.3k tokens");
  const reviewing = { ...card, stages: [{ name: "build", round: 2, state: "done" }, { name: "review", round: 2, state: "now" }] };
  assert.equal(v.cardFacts(reviewing, "running"), "review, round 2 on worker 2 · $0.50 · 12.3k tokens");
  assert.equal(v.cardFacts({ ...card, worker: null, stage: null }, "running"), "on its own run · $0.50 · 12.3k tokens");
  assert.equal(v.cardFacts(card, "done"), "$0.50 · 12.3k tokens · took 7m 13s");
  assert.equal(v.cardFacts(card, "ready"), "$0.50 · 12.3k tokens");
  assert.equal(v.cardFacts({ ...card, blocked: "waits on #12" }, "backlog"), "waits on #12 · $0.50 · 12.3k tokens");
  assert.equal(v.stageTitle({ name: "review", round: 2, state: "failed" }), "review, round 2: failed");
  assert.equal(v.stageTitle({ name: "plan", round: null, state: "now" }), "plan: in progress");
});

test("usage windows read against the limit Paja stops at", () => {
  const windows = [
    { name: "five_hour", kind: "session", used_percent: 40.4, resets_at: 3600000 },
    { name: "seven_day", kind: "weekly", used_percent: 85, resets_at: 7200000 },
  ];
  // The limits a run judges by (a `.paja/models` line may set the weekly one to 80).
  assert.deepEqual(v.windowRows(windows, { session: 90, weekly: 80 }, 0), [
    { label: "Session (five_hour)", used: 40, limit: 90, near: false, resets: "resets in 1h 0m" },
    { label: "Weekly (seven_day)", used: 85, limit: 80, near: true, resets: "at the limit, resets in 2h 0m" },
  ]);
  // No limit known: none is shown and nothing is marked near.
  const unknown = v.windowRows(windows, null, 0);
  assert.deepEqual(unknown.map((w) => [w.limit, w.near]), [[null, false], [null, false]]);
  // Across repositories only what Settings sets applies to all.
  const report = { settings: [
    { key: "session-limit", value: null, default: 90 },
    { key: "weekly-limit", value: 80, default: 95 },
  ] };
  assert.deepEqual(v.settingLimits(report), { session: null, weekly: 80 });
  assert.deepEqual(v.settingLimits(null), { session: null, weekly: null });
});

test("the boards of several repositories merge into one with every card keeping its repository", () => {
  const a = {
    backlog: [], ready: [{ number: 1 }], needs_you: [{ number: 2 }], needs_you_closed: [], running: [],
    done: [{ number: 3, landed_ms: 10 }], done_total: 5,
    workers: [{ worker: 1, up: true, number: 1 }],
    spend: { today: { date: "d", cost_usd: 1, input_tokens: 10, output_tokens: 1, steps: 1 }, yesterday: {} },
    windows: [{ name: "five_hour" }], feed: [{ ts_ms: 5, number: 3 }],
  };
  const b = {
    backlog: [{ number: 1 }], ready: [], needs_you: [], needs_you_closed: [{ number: 9 }], running: [{ number: 4 }],
    done: [{ number: 3, landed_ms: 20 }], done_total: 2,
    workers: [{ worker: 1, up: false }],
    spend: { today: { date: "d", cost_usd: 0.5, input_tokens: 5, output_tokens: 2, steps: 2 }, yesterday: {} },
    windows: [{ name: "five_hour" }], feed: [{ ts_ms: 9, number: 4 }],
  };
  const m = v.mergeBoards({ "z/b": b, "a/a": a });
  assert.deepEqual(m.ready, [{ number: 1, repo: "a/a" }]);
  assert.deepEqual(m.backlog, [{ number: 1, repo: "z/b" }]);
  assert.deepEqual(m.needs_you_closed, [{ number: 9, repo: "z/b" }]);
  // The same number in two repositories stays two cards, newest landing first.
  assert.deepEqual(m.done.map((c) => [c.repo, c.landed_ms]), [["z/b", 20], ["a/a", 10]]);
  assert.equal(m.done_total, 7);
  assert.deepEqual(m.spend.today, { date: "d", cost_usd: 1.5, input_tokens: 15, output_tokens: 3, steps: 3 });
  assert.deepEqual(m.workers.map((r) => [r.repo, r.up]), [["a/a", true], ["z/b", false]]);
  assert.deepEqual(m.feed.map((l) => [l.repo, l.ts_ms]), [["z/b", 9], ["a/a", 5]]);
  assert.equal(m.windows.length, 1);
  // The header, the tiles and the columns read the merged board like any other.
  assert.equal(v.workersWorking(m), "1/2");
  assert.deepEqual(v.figureTiles(m, 5 * DAY).map((t) => t.value), ["1", "1", "1", "0", "$1.50"]);
  assert.equal(v.needsNotice(m, [], "z/b").repo, "a/a");
  assert.deepEqual(v.boardColumns(m).map((c) => c.count), [1, 1, 1, 1, 7]);
  assert.deepEqual(v.mergeBoards({}).ready, []);
});

test("the feed and the workers name things by what they mean to the person", () => {
  assert.equal(v.feedFrom({ from: "active", to: "escalated" }), "running");
  assert.equal(v.feedFrom({ from: null, to: "queued" }), "new");
  assert.equal(v.status("escalated").word, "needs you");
  assert.equal(v.workerState({ up: true, number: 12, stage: "review" }), "running");
  assert.equal(v.workerState({ up: true }), "waiting");
  assert.equal(v.workerState({ up: false }), "stopped");
});

test("a drafted spec is written again from the words it quotes, as edited", () => {
  const body = "## Goal\n\nX.\n\n---\n\nAsked for as:\n\n> make buttons\n>\n> change when clicked, and blue\n";
  assert.equal(v.askedFor(body), "make buttons\n\nchange when clicked, and blue");
  assert.equal(v.askedFor("just words"), null);
  assert.equal(v.askedFor("X\nAsked for as:\n\n>  \n"), null);
});

test("a filed issue's notice names it and links to it", () => {
  const url = "https://github.com/o/r/issues/7";
  assert.deepEqual(v.filedNotice("  Close New work after filing ", url), { text: "Filed Close New work after filing", url });
  assert.equal(v.filedNotice("\nfirst\nsecond", url).text, "Filed first");
  assert.equal(v.filedNotice("word ".repeat(40), url).text.length <= "Filed ".length + 81, true);
  assert.equal(v.filedNotice("   ", url).text, `Filed ${url}`);
});

test("the run record section shows the published Markdown as plain text", () => {
  const published = "# Run record: #5 Add <b>it</b>\n\n## Rounds\n\n> <script>x()</script>\n\n";
  assert.deepEqual(v.recordText({ number: 5, markdown: "raw", published }), {
    text: "# Run record: #5 Add <b>it</b>\n\n## Rounds\n\n> <script>x()</script>",
    kind: "record",
  });
  assert.deepEqual(v.recordText({ error: "no work item #5" }), { text: "error: no work item #5", kind: "error" });
  assert.equal(v.recordText(null).kind, "muted");
  assert.equal(v.recordText({ published: "  \n" }).text, "No run record yet.");
  // desk.js puts it in with textContent, read-only: no innerHTML, no editing controls.
  const desk = require("node:fs").readFileSync(require("node:path").join(__dirname, "desk.js"), "utf8").replace(/\r\n/g, "\n");
  const panel = desk.slice(desk.indexOf("function recordPanel("), desk.indexOf("\n}\n", desk.indexOf("function recordPanel(")));
  assert.ok(panel.includes("box.textContent = text"), panel);
  assert.ok(panel.includes("V.recordText(shown)"), panel);
  for (const bad of ["innerHTML", "contenteditable", "textarea", "input", "button"]) {
    assert.ok(!panel.includes(bad), bad);
  }
  assert.ok(desk.includes('if (tab === "record") return [recordPanel(number, repo)];'));
});

test("an item's detail has a tab per section, its question and talk first while it needs you", () => {
  const keys = (item) => v.detailTabs(item).map((t) => t.key);
  assert.deepEqual(keys({ status: "escalated" }), ["question", "talk", "run", "record"]);
  assert.deepEqual(keys({ status: "active" }), ["run", "record"]);
  assert.deepEqual(keys(undefined), ["run", "record"]);
  assert.deepEqual(v.detailTabs({ status: "queued" }).map((t) => t.label), ["Run", "Run record"]);
});

test("a paused pool says until when and why", () => {
  assert.equal(v.pauseLine(null, 0, "x"), "");
  const paused = { until_ms: 3900000, why: "the weekly usage window is 97% used (Paja stops at 95%)" };
  assert.equal(
    v.pauseLine(paused, 0, "Wed 23:00"),
    "Paused until Wed 23:00 (in 1h 5m), nothing new starts: the weekly usage window is 97% used (Paja stops at 95%). " +
      "Paja checks the window again every 30 minutes, in case it resets early.",
  );
});

test("a busy button is disabled and says so until its call comes back, then is as it was", async () => {
  const button = { textContent: "File issue", disabled: false };
  let finish;
  const pending = v.busy(button, "Filing…", () => new Promise((resolve) => { finish = resolve; }));
  assert.equal(button.disabled, true);
  assert.equal(button.textContent, "Filing…");
  let again = 0;
  assert.equal(await v.busy(button, "Filing…", async () => { again += 1; }), undefined);
  assert.equal(again, 0, "a second click while the call runs does nothing");
  assert.equal(button.textContent, "Filing…");
  finish({ url: "u" });
  assert.deepEqual(await pending, { url: "u" });
  assert.equal(button.disabled, false);
  assert.equal(button.textContent, "File issue");

  await assert.rejects(v.busy(button, "Filing…", async () => { throw new Error("gh failed"); }), /gh failed/);
  assert.equal(button.disabled, false);
  assert.equal(button.textContent, "File issue");
  assert.equal(await v.busy(button, "Filing…", async () => 7), 7, "a failed call leaves the button usable");
});

test("the header shows one primary run button for each state of the pool", () => {
  const primaries = (b) => [b.start, b.stop].filter(Boolean).length;
  const stopped = v.barButtons({ state: "stopped", checkout: true, desk: false, terminal: null });
  assert.deepEqual(stopped, { start: true, stop: false, stopNow: false });
  const running = v.barButtons({ state: "running", checkout: true, desk: true, terminal: null });
  assert.deepEqual(running, { start: false, stop: true, stopNow: true }, "Stop after this step, with Stop now beside it");
  const stopping = v.barButtons({ state: "running", checkout: true, desk: true, stopping: true });
  assert.deepEqual(stopping, { start: false, stop: false, stopNow: true }, "a stop asked leaves only Stop now");
  const paused = v.barButtons({ state: "running", checkout: true, desk: true, paused: { until_ms: 1 } });
  assert.deepEqual(paused, running, "a paused pool is a running one");
  for (const b of [stopped, running, stopping, paused]) assert.ok(primaries(b) <= 1);
});

test("the header offers nothing it can't do", () => {
  const none = { start: false, stop: false, stopNow: false };
  assert.deepEqual(v.barButtons({ state: "running", checkout: true, desk: false }), none, "a pool Desk didn't start");
  assert.deepEqual(v.barButtons({ state: "stopped", checkout: true, terminal: 4 }), none, "a run from a terminal");
  assert.deepEqual(v.barButtons({ state: "stopped", checkout: false }), none, "no checkout to run in");
  assert.deepEqual(v.barButtons({ state: null, checkout: true }), none, "no pool read yet");
  assert.deepEqual(v.barButtons({ all: true, state: "stopped", checkout: true, desk: true }), none, "every repository");
  assert.deepEqual(v.barButtons({ state: "stopped", checkout: true, desk: true }), { start: false, stop: true, stopNow: true }, "Desk's run of one item");
});

test("the header says stopping while a stop Desk sent is pending, and stopped once the run ended", () => {
  assert.equal(v.barState("running", null, null), "running");
  assert.equal(v.barState("running", { until_ms: 1 }, null), "paused");
  assert.equal(v.barState("stopped", null, null), "stopped");
  assert.equal(v.barState(null, null, null), "stopped", "no pool read yet");
  assert.equal(v.barState("running", null, "after_step"), "stopping");
  assert.equal(v.barState("running", { until_ms: 1 }, "now"), "stopping", "a stop outranks a pause");
  assert.equal(v.barState("stopped", null, "after_step"), "stopping", "Desk's run of one item");
  assert.deepEqual(v.status("stopping"), { key: "stopping", word: "stopping", icon: "◧", tone: "warning" });
});

test("a pending stop says what it does, in a notification", () => {
  assert.equal(v.stopLine(null), "");
  assert.match(v.stopLine("after_step"), /^Stopping after this step: each worker finishes the step it is in.*Stop now cuts the step short\.$/);
  assert.match(v.stopLine("now"), /^Stopping now/);
  const list = v.notifications({ paused: "Paused until x", stopping: v.stopLine("after_step") });
  assert.deepEqual(list.map((n) => [n.key, n.kind, n.title, n.action]), [
    ["paused", "info", "Paused", "check-usage"],
    ["stopping", "info", "Stopping", null],
  ]);
});

test("a repository's state is a status and a short line, a run before a check", () => {
  const runs = { desk: true, every: true, started_ms: 1 };
  assert.deepEqual(v.repoState(runs, null, "10:00"), { state: "running", line: "Keeps running, started 10:00." });
  assert.deepEqual(v.repoState({ ...runs, stopping: "after_step" }, null, "10:00"), { state: "stopping", line: "Keeps running, started 10:00, stopping after this step." });
  assert.deepEqual(v.repoState({ ...runs, every: false, stopping: "now" }, { ok: false }, "10:00"), { state: "stopping", line: "Runs one item, started 10:00, stopping now." });
  assert.deepEqual(v.repoState({ desk: false, terminal: 4 }, null, ""), { state: "running", line: "A run started from a terminal is working on #4." });
  assert.deepEqual(v.repoState({}, { ok: false }, ""), { state: "failed", line: "Check failing: runs won't start until it is fixed." });
  assert.deepEqual(v.repoState({}, { ok: true }, ""), { state: "stopped", line: "Check passed: ready to run." });
  assert.deepEqual(v.repoState({}, null, ""), { state: "stopped", line: "" });
  assert.deepEqual(v.repoState(undefined, null, ""), { state: "stopped", line: "" });
  for (const { state } of [v.repoState(runs, null, ""), v.repoState({}, { ok: false }, ""), v.repoState({}, null, "")]) {
    assert.notEqual(v.status(state).key, "unknown", state);
  }
});

test("Stop now's confirmation names what is lost, with the button's verb", () => {
  const ask = v.stopNowAsk("acme/app");
  assert.equal(ask.verb, "Stop now");
  assert.match(ask.text, /acme\/app/);
  assert.match(ask.text, /unfinished work is cut off/);
});

test("a cost still growing shows a plus and says why", () => {
  assert.equal(v.spend(0.5, 1200), "$0.50+");
  assert.equal(v.spend(0.5, 0), "$0.50");
  assert.equal(v.spend(undefined, undefined), "$0.00");
  assert.match(v.spendTitle(1200), /running agent/);
  assert.equal(v.spendTitle(0), "");
});

test("dragging a handle moves height between the two boxes beside it", () => {
  assert.deepEqual(v.dragBoxes(1000, [400, 300, 300], 0, 50), [450, 250, 300]);
  assert.deepEqual(v.dragBoxes(1000, [400, 300, 300], 1, -100), [400, 200, 400]);
  assert.deepEqual(v.dragBoxes(1000, [400, 300, 300], 0, -500), [64, 636, 300], "stops at the box above's minimum");
  assert.deepEqual(v.dragBoxes(1000, [400, 300, 300], 1, 500), [400, 536, 64], "stops at the box below's minimum");
  assert.deepEqual(v.dragBoxes(1000, [400, 300, 300], 0, 5000), [636, 64, 300], "never past the view");
});

test("the boxes keep their shares when the view's height changes, and their minimums", () => {
  assert.deepEqual(v.fitBoxes(500, [400, 300, 300]), [200, 150, 150]);
  assert.deepEqual(v.fitBoxes(400, [10, 10, 980]), [64, 64, 272]);
  assert.deepEqual(v.fitBoxes(120, [100, 10, 10]), [40, 40, 40], "a view too short shares equally");
  const dragged = v.dragBoxes(500, [400, 300, 300], 0, 10);
  assert.equal(dragged.reduce((a, b) => a + b, 0), 500);
});

test("a run that sets the repository up first says so", () => {
  const notice = v.settingUpNotice("acme/app", { started: true, setting_up: true });
  assert.equal(notice.title, "Setting Paja up first");
  assert.ok(notice.text.includes("Paja isn't set up for acme/app yet"), notice.text);
  assert.ok(notice.text.includes("merges it once its CI passes"), notice.text);
  assert.equal(v.settingUpNotice("acme/app", { started: true, setting_up: false }), null);
  assert.equal(v.settingUpNotice("acme/app", { error: "no" }), null);
});

// `paja --json huolto status` of a repository whose design axis ran three times and whose desk
// axis is declared but never ran.
const HOUR = 60 * 60 * 1000;
const NOW = 100 * HOUR;
const huoltoStatus = {
  repo: "acme/app",
  axes: [
    {
      axis: "design",
      open: [
        { id: "design-1", class: "long-function", locus: "a.rs:1", summary: "too long", rule: "6", found: "b1aaaaaaaa", seen: "b3", regressed: false, found_ms: NOW - 3 * HOUR, issue: null, introduced: { commit: "c0ffee1234", run: { number: 12, pr: "u", rounds: 2 } } },
        { id: "design-2", class: "io-in-domain", locus: "b.rs:2", summary: "reads a file", rule: "3", found: "b1aaaaaaaa", seen: "b3", regressed: true, found_ms: NOW - 2 * HOUR, issue: 40, introduced: null },
        { id: "design-3", class: "long-function", locus: "c.rs:3", summary: "too long", rule: "6", found: "b2", seen: "b3", regressed: false, found_ms: NOW - HOUR, issue: 41 },
      ],
      measures: [
        { base: "b1aaaaaaaa", ts_ms: NOW - 3 * HOUR, measure: 8, new: 8, seen: 0, gone: 0 },
        { base: "b2", ts_ms: NOW - 2 * HOUR, measure: null, new: 0, seen: 0, gone: 0 },
        { base: "b3", ts_ms: NOW - HOUR, measure: 3, new: 1, seen: 2, gone: 6 },
      ],
    },
    { axis: "desk", open: [], measures: [] },
  ],
};

test("each Huolto axis is a tile with when it ran, its latest measure, its trend and its counts", () => {
  const [design, desk] = v.huoltoAxes(huoltoStatus, NOW);
  assert.equal(design.axis, "design");
  assert.equal(design.ran, "ran 1h 0m ago");
  assert.equal(design.measure, "3");
  assert.deepEqual(design.counts, { open: 3, regressed: 1, proposed: 2 });
  assert.equal(design.line, "3 open · 1 regressed · 2 proposed");
  assert.deepEqual(design.trend.bars.map((b) => b.level), [5, null, 2]);
  assert.equal(design.trend.bars[0].title, "8 at b1aaaaa");
  assert.equal(design.trend.label, "Measure over the last 3 runs, oldest first: 8, none, 3");
  assert.deepEqual(desk, {
    axis: "desk", ran: "not run yet", measure: "-", trend: { bars: [], label: "No run yet" },
    counts: { open: 0, regressed: 0, proposed: 0 }, line: "0 open",
  });
  assert.deepEqual(v.huoltoAxes({ error: "no" }, NOW), []);
});

test("a trend's bars grow with the measure, a zero is the lowest and a missing one shows none", () => {
  const bars = v.trend([{ measure: 0 }, { measure: 1 }, { measure: 10 }, { measure: 0.5 }]).bars.map((b) => b.level);
  assert.deepEqual(bars, [0, 1, v.TREND_LEVELS, 1]);
  assert.deepEqual(v.trend([{ measure: 0 }, { measure: 0 }]).bars.map((b) => b.level), [0, 0]);
  assert.equal(v.trend([{ measure: 2.125, base: "abc" }]).label, "Measure over the last run, oldest first: 2.13");
  assert.deepEqual(v.trend(undefined), { bars: [], label: "No run yet" });
});

test("the picked axis stays picked while the record has it", () => {
  assert.equal(v.pickedAxis(huoltoStatus, "desk"), "desk");
  assert.equal(v.pickedAxis(huoltoStatus, "docs"), "design");
  assert.equal(v.pickedAxis(huoltoStatus, null), "design");
  assert.equal(v.pickedAxis({ axes: [] }, "design"), null);
  assert.equal(v.pickedAxis(null, "design"), null);
});

test("an axis's open problems are rows, regressed first, with since, introduced by and their issue", () => {
  const rows = v.problemRows(huoltoStatus, "design", NOW);
  assert.deepEqual(rows.map((r) => r.id), ["design-2", "design-1", "design-3"]);
  assert.deepEqual(rows[0], {
    id: "design-2", locus: "b.rs:2", kind: "io-in-domain", summary: "reads a file", rule: "3",
    since: "2h 0m ago", sinceTitle: new Date(NOW - 2 * HOUR).toISOString(), introduced: "", landedBy: null, issue: 40, regressed: true,
  });
  assert.equal(rows[1].introduced, "c0ffee1");
  assert.equal(rows[1].landedBy, 12);
  assert.equal(rows[2].introduced, "");
  assert.equal(rows[2].landedBy, null);
  assert.equal(rows[1].issue, null);
  assert.deepEqual(v.problemRows(huoltoStatus, "desk", NOW), []);
  assert.deepEqual(v.problemRows(huoltoStatus, "docs", NOW), []);
  assert.equal(v.problemsEmpty(huoltoStatus, "desk"), "desk hasn't run yet: Run now checks it.");
  const cleared = { axes: [{ axis: "design", open: [], measures: huoltoStatus.axes[0].measures }] };
  assert.equal(v.problemsEmpty(cleared, "design"), "No open problem along design.");
  assert.equal(v.problemsEmpty(null, null), "Each axis's open problems appear here once it has run.");
});

test("a finished Huolto run says what it found, and closing asks once for why", () => {
  const survey = { repo: "acme/app", base: "b4", new: 2, seen: 1, gone: 0, proposals: [{ issue: { state: "filed", url: "u" } }, { issue: { state: "failed" } }] };
  assert.equal(v.huoltoRanNotice("design", survey), "Huolto checked design: 2 new, 1 seen again, 0 gone; 1 proposal filed.");
  assert.equal(v.huoltoRanNotice("desk", { new: 0, seen: 0, gone: 3, proposals: [] }), "Huolto checked desk: 0 new, 0 seen again, 3 gone.");
  assert.equal(v.huoltoRanNotice("design", { too_big: "4,000 files" }), "The design axis was too big to cover: 4,000 files");
  const ask = v.closeAsk(v.problemRows(huoltoStatus, "design", NOW)[1]);
  assert.equal(ask.title, "Close design-1?");
  assert.equal(ask.problem, "a.rs:1: too long");
  assert.equal(ask.verb, "Close problem");
  assert.ok(ask.text.includes("opens it again"), ask.text);
  assert.equal(v.closeNoteError("  "), "Say why you close it.");
  assert.equal(v.closeNoteError(undefined), "Say why you close it.");
  assert.equal(v.closeNoteError("kept on purpose"), "");
});

// The page's scripts share one global scope: a `const` in one and a `function` of the same name in
// another, or any other syntax error, stops the later script before it runs, so none of its
// buttons do anything. Running each in one context, in the page's order, finds that; the
// ReferenceErrors they throw for want of a DOM come after their names are declared and don't
// matter here.
test("the page's scripts load without a syntax or redeclaration error", () => {
  const fs = require("node:fs");
  const path = require("node:path");
  const vm = require("node:vm");
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const scripts = [...html.matchAll(/<script\b[^>]*\bsrc="([^"]+)"/g)].map((m) => m[1]);
  assert.deepEqual(scripts, ["view.js", "desk.js", "project.js", "huolto.js"]);
  const context = vm.createContext({});
  for (const name of scripts) {
    const code = fs.readFileSync(path.join(__dirname, name), "utf8");
    try {
      new vm.Script(code, { filename: name }).runInContext(context);
    } catch (err) {
      assert.equal(err && err.name, "ReferenceError", `${name}: ${err && err.message}`);
    }
  }
});

test("a modal closes on its overlay only when pressed and released outside it", () => {
  const box = { left: 100, right: 500, top: 50, bottom: 400 };
  assert.equal(v.overlayClick(box, { x: 20, y: 20 }, { x: 30, y: 600 }), true);
  // A text selection started inside and let go outside keeps it open.
  assert.equal(v.overlayClick(box, { x: 200, y: 200 }, { x: 20, y: 20 }), false);
  assert.equal(v.overlayClick(box, { x: 20, y: 20 }, { x: 200, y: 200 }), false);
  assert.equal(v.overlayClick(box, null, { x: 20, y: 20 }), false);
  assert.equal(v.overlayClick(box, { x: 100, y: 50 }, { x: 500, y: 400 }), false);
});

test("a made project not on GitHub says how to connect it", () => {
  const shown = v.unconnectedProject({ name: "books", dir: "/src/books" });
  assert.equal(shown.tag, "Not on GitHub");
  assert.equal(shown.action, "Connect to GitHub");
  assert.match(shown.line, /empty repository for books/);
  assert.match(shown.line, /files the plan's first milestone/);
  // Connected, its issues filed, but not added: only Add is left.
  const added = v.unconnectedProject({ name: "books", dir: "/src/books", connected: "acme/books" });
  assert.deepEqual([added.tag, added.action], ["Not added", "Add to Repositories"]);
  assert.match(added.line, /Connected to acme\/books/);
});
