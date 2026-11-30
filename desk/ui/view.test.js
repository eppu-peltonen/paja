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

test("rounds, marks and first lines", () => {
  assert.deepEqual([1, 2, 3].map(v.roundLabel), ["first", "rework 1", "rework 2"]);
  assert.deepEqual(["pending", "pass", "block"].map(v.verdictMark), ["…", "✓", "✗"]);
  assert.equal(v.firstLine("\n  Which one?\nmore"), "Which one?");
  assert.equal(v.firstLine(null), "");
});

test("adding and removing a lane stays within 0 to 32", () => {
  assert.equal(v.lanesAfter(1, 1), 2);
  assert.equal(v.lanesAfter(1, -1), 0);
  assert.equal(v.lanesAfter(0, -1), null);
  assert.equal(v.lanesAfter(32, 1), null);
  assert.equal(v.lanesAfter(31, 1), 32);
});

const lane = (n, number) => ({ lane: n, number, title: `t${number}`, stage: "build", paths: [] });

test("a stopped pool shows idle cards, one per lane kept", () => {
  const cards = v.laneCards({ state: "stopped", target: 2, lanes: [], merging: [], landing: null });
  assert.deepEqual(cards.map((c) => c.kind), ["idle", "idle"]);
  const none = v.laneCards({ state: "stopped", target: 0, lanes: [] });
  assert.equal(none.length, 0);
});

test("a running pool shows busy lanes, idle slots, merging and closing", () => {
  const status = {
    state: "running",
    target: 3,
    lanes: [lane(2, 11), lane(1, 10)],
    landing: 10,
    merging: [11],
  };
  const cards = v.laneCards(status);
  assert.deepEqual(cards.map((c) => c.kind), ["busy", "busy", "idle"]);
  assert.deepEqual(cards.slice(0, 2).map((c) => c.lane.number), [10, 11]);
  assert.deepEqual(cards.slice(0, 2).map((c) => c.merging), [true, true]);
  assert.equal(v.shrinkBy(status), 0);
});

test("busy lanes beyond the target are counted, not pinned to a card", () => {
  const status = {
    state: "running",
    target: 1,
    lanes: [lane(1, 10), lane(2, 11)],
    landing: null,
    merging: [],
  };
  const cards = v.laneCards(status);
  assert.equal(cards.length, 2);
  assert.equal(cards.every((c) => !c.merging && c.closing === undefined), true);
  assert.equal(v.shrinkBy(status), 1);
  assert.equal(v.shrinkBy({ ...status, state: "stopped" }), 0);
});

test("waiting items split into ready and the rest", () => {
  const { ready, other } = v.splitWaiting([
    { number: 1, why: "no free lane", ready: true },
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
    { kind: "pool.admitted", ts_ms: 1, data: { number: 7, lane: 1, paths: ["a.rs", "b.rs"] } },
    { kind: "run.tampered", ts_ms: 0, data: {} },
  ];
  const lines = v.activityLines(events);
  assert.deepEqual(lines.map((l) => l.what), ["admitted", "step", "landed"]);
  assert.equal(lines[0].detail, "lane 1: a.rs, b.rs");
  assert.equal(lines[1].detail, "builder on opus");
  assert.equal(lines[2].detail, "abcdef1, 3 checks");
  assert.equal(lines[2].number, 7);
  assert.equal(v.activityLine({ kind: "pool.lanes", ts_ms: 1, data: { lanes: 4 } }).detail, "4 lanes");
  // A failed plan and a failed run say why, not just that no files were named.
  const admitted = v.activityLine({ kind: "pool.admitted", ts_ms: 1, data: { number: 35, lane: 1, paths: [], source: "failed", error: "no claude on PATH" } });
  assert.equal(admitted.detail, "lane 1: its files are unknown, so it runs alone (planning failed: no claude on PATH)");
  const failed = v.activityLine({ kind: "pool.lane", ts_ms: 1, data: { number: 35, lane: 1, stage: "done", outcome: "error", error: "no claude on PATH" } });
  assert.deepEqual([failed.what, failed.detail, failed.number], ["failed", "lane 1: no claude on PATH", 35]);
  const old = v.activityLine({ kind: "pool.lane", ts_ms: 1, data: { number: 35, lane: 1, stage: "done", outcome: "error" } });
  assert.equal(old.detail, "lane 1: the run failed; the pool's output says why");
  assert.equal(v.activityLine({ kind: "pool.lane", ts_ms: 1, data: { number: 35, lane: 1, stage: "build" } }), null);
  assert.equal(v.activityLine({ kind: "pool.lane", ts_ms: 1, data: { number: 35, lane: 1, stage: "done", outcome: "landed" } }), null);
  assert.equal(v.activityLine({ kind: "run.escalated", ts_ms: 1, data: { number: 5 } }).what, "needs you");
  assert.equal(v.activityLine({ kind: "run.round", ts_ms: 1, data: { round: 2, verdict: "changes" } }).detail, "round 2 changes");
});

test("an escalated outcome reads as needing the person's answer", () => {
  assert.equal(v.outcomeLabel("held"), "needs your answer");
  assert.equal(v.outcomeLabel("landed"), "landed");
  assert.equal(v.outcomeLabel("held", "waiting"), "held, now waiting");
  assert.equal(v.outcomeLabel("held", "escalated"), "needs your answer");
});

test("an item's glyph follows its number and differs between neighbours", () => {
  assert.equal(v.glyph(516), v.glyph(516));
  assert.notEqual(v.glyph(516), v.glyph(517));
  assert.equal(typeof v.glyph(undefined), "string");
});

test("each lane's stage names the part that holds it and what it does", () => {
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
    lanes: [
      { number: 618, stage: "build", step: "build" },
      { number: 620, stage: "review", reviews: ["pass", "pending"] },
    ],
    waiting: [
      { number: 624, why: "no free lane", ready: true },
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
  assert.deepEqual([by.Posti.count, by.Posti.hot, by.Posti.rows.map((r) => r.text)], [2, true, ["Which API?", "Keep v1?"]]);
  // The count is the core's, which sees every landing of the day, not only the latest five.
  assert.deepEqual([by.Main.count, by.Main.note], [7, "last: #617"]);
});

test("the Kaava line names the commit and what each file holds", () => {
  const kaava = {
    branch: "origin/main", commit: "4516e2fcd2fd",
    files: [
      { path: "CLAUDE.md", present: true, entries: 105 },
      { path: ".paja/checks", present: true, entries: 3 },
      { path: ".paja/labels", present: false, entries: 0 },
    ],
  };
  assert.equal(v.kaavaLine(kaava), "every agent works from origin/main 4516e2f: CLAUDE.md · checks 3 · labels (default)");
  kaava.roles = [{ role: "build", model: "opus" }, { role: "review", model: "sonnet" }];
  assert.equal(
    v.kaavaLine(kaava),
    "every agent works from origin/main 4516e2f: CLAUDE.md · checks 3 · labels (default) · roles: build opus, review sonnet",
  );
  kaava.roles[1].set_in = "settings";
  assert.ok(v.kaavaLine(kaava).endsWith("roles: build opus, review sonnet (settings)"));
  assert.equal(v.kaavaLine({ error: "x" }), "");
});

test("activity lines name the part that did it", () => {
  const part = (kind, data = {}) => v.activityLine({ kind, ts_ms: 1, data }).part;
  assert.equal(part("pool.admitted", { number: 1, lane: 1 }), "Jono");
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

test("a cost still growing shows a plus and says why", () => {
  assert.equal(v.spend(0.5, 1200), "$0.50+");
  assert.equal(v.spend(0.5, 0), "$0.50");
  assert.equal(v.spend(undefined, undefined), "$0.00");
  assert.match(v.spendTitle(1200), /running agent/);
  assert.equal(v.spendTitle(0), "");
});
