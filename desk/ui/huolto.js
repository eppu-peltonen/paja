// Huolto (docs/design/desk.md, Where things go): the picked repository's record of its codebase,
// one axis at a time (`huolto_status`, `paja huolto status`). Each axis of `.paja/huolto` is a
// selectable tile with when it last ran, its latest measure, its trend and its counts; the picked
// axis's open problems are a data table, regressed first. Run now (`huolto_run`, `paja huolto
// --axis`) checks the picked axis, and a problem's Close asks once for why (`huolto_close`). It
// uses desk.js's helpers (`byId`, `el`, `invoke`, tables, fields, modals, toasts); what to show
// is view.js's.
"use strict";

// The record shown: its repository, the core's reply, when it was read, whether a read is on its
// way (and whether another was asked for meanwhile), and the axis the person picked.
const huoltoShown = { repo: null, value: null, at: 0, busy: false, again: false, picked: null };
// How often the open page reads the record again. Each read asks `gh` which repository the
// checkout is, and the record changes only when a run or a close does, both of which read it
// again at once.
const HUOLTO_EVERY_MS = 30000;
// The axis each repository's Run now is running, and each repository's error from Run now.
const huoltoRuns = new Map();
const huoltoErrors = new Map();
// The problem the close dialog is for: `{ repo, row }`.
let huoltoClosing = null;

// Read the picked repository's record, unless it was read in the last HUOLTO_EVERY_MS or `force`.
async function loadHuolto(force = false) {
  const repo = ui.repo;
  if (!repo || ui.all) return;
  if (huoltoShown.busy) {
    huoltoShown.again ||= force;
    return;
  }
  const fresh = huoltoShown.repo === repo && Date.now() - huoltoShown.at < HUOLTO_EVERY_MS;
  if (fresh && !force) return;
  huoltoShown.busy = true;
  huoltoShown.again = false;
  const value = await invoke("huolto_status", { repo }).catch((err) => ({ error: String(err) }));
  huoltoShown.busy = false;
  Object.assign(huoltoShown, { repo, value, at: Date.now() });
  if (huoltoShown.again) {
    await loadHuolto(true);
    return;
  }
  if (ui.view === "huolto") renderHuolto();
}

function renderHuolto() {
  loadHuolto().catch(showError);
  const record = huoltoShown.repo === ui.repo ? huoltoShown.value : null;
  const now = Date.now();
  const picked = V.pickedAxis(record, huoltoShown.picked);
  if (picked) huoltoShown.picked = picked;
  const tiles = byId("huolto-axis-tiles");
  if (!record || record.error) {
    redraw(tiles, emptyLine(record?.error ? `Huolto's record can't be read: ${record.error}` : "Reading Huolto's record…"));
  } else {
    redraw(tiles, ...V.huoltoAxes(record, now).map((axis) => huoltoTile(axis, picked)));
  }
  renderHuoltoRun(picked);
  renderHuoltoProblems(record, picked, now);
}

// An axis's selectable tile: its slug, when it last ran and its latest measure, its trend, and
// its counts, the regressed ones as a tag in the error colour.
function huoltoTile(axis, picked) {
  const radio = el("input", { type: "radio", name: "huolto-axis", value: axis.axis, "data-focus": `huolto-axis-${axis.axis}` });
  radio.checked = axis.axis === picked;
  radio.addEventListener("change", () => {
    huoltoShown.picked = axis.axis;
    renderHuolto();
  });
  const bars = axis.trend.bars.map((bar) => el("span", { className: `trend-bar ${bar.level === null ? "trend-none" : `trend-${bar.level}`}`, title: bar.title }));
  const counts = [el("span", {}, `${axis.counts.open} open`)];
  if (axis.counts.regressed) counts.push(labelTag(`${axis.counts.regressed} regressed`, "regressed"));
  if (axis.counts.proposed) counts.push(el("span", {}, `${axis.counts.proposed} proposed`));
  return el("label", { className: radio.checked ? "tile-select selected" : "tile-select" }, [
    radio,
    el("span", { className: "tile-body" }, [
      el("span", { className: "tile-title mono" }, axis.axis),
      el("span", { className: "tile-note" }, [`${axis.ran} · latest `, el("span", { className: "num" }, axis.measure)]),
      el("span", { className: "trend", role: "img", "aria-label": axis.trend.label, title: axis.trend.label }, bars),
      el("span", { className: "tile-note huolto-counts", title: axis.line }, counts),
    ]),
  ]);
}

// Run now: the page's one primary, for the picked axis; busy while the repository's run goes.
// Its error, in the core's words, stays above the table until dismissed or the next run works.
function renderHuoltoRun(picked) {
  const button = byId("huolto-run");
  const running = huoltoRuns.get(ui.repo);
  button.disabled = !!running || !picked;
  button.textContent = running ? `Running ${running}…` : "Run now";
  button.title = picked ? `Check the ${picked} axis now: an agent reads the default branch along it` : "";
  paintHuoltoError(false);
}

// The picked repository's Run now error over the table. Drawn again only when it changes, and
// announced only as it appears (`announce`), not on each refresh.
function paintHuoltoError(announce) {
  const box = byId("huolto-error");
  const repo = ui.repo;
  const text = huoltoErrors.get(repo) ?? "";
  if (!announce && box.dataset.shown === text) return;
  box.dataset.shown = text;
  inlineError(box, text, announce);
  box.querySelector("button")?.addEventListener("click", () => {
    huoltoErrors.delete(repo);
    box.dataset.shown = "";
  });
}

byId("huolto-run").addEventListener("click", async () => {
  const repo = ui.repo;
  const axis = huoltoShown.picked;
  if (!repo || ui.all || !axis || huoltoRuns.has(repo)) return;
  huoltoRuns.set(repo, axis);
  renderHuoltoRun(axis);
  const ran = await invoke("huolto_run", { repo, axis }).catch((err) => ({ error: String(err) }));
  huoltoRuns.delete(repo);
  if (ran?.error) {
    huoltoErrors.set(repo, `error: ${ran.error}`);
    if (ui.repo === repo && ui.view === "huolto") paintHuoltoError(true);
  } else {
    huoltoErrors.delete(repo);
    toast("success", `Huolto ran in ${repo}`, V.huoltoRanNotice(axis, ran));
  }
  if (ui.repo === repo) await loadHuolto(true);
  if (ui.view === "huolto") renderHuolto();
});

// The picked axis's open problems: a data table, regressed first, each row's Close at its end.
function renderHuoltoProblems(record, picked, now) {
  const rows = record && !record.error ? V.problemRows(record, picked, now) : [];
  const title = picked ? `Open problems along ${picked}` : "Open problems";
  byId("huolto-problems-title").replaceChildren(title, el("span", { className: "region-count num" }, String(rows.length)));
  const table = rows.length
    ? dataTable(`Open problems along ${picked}`, [["Locus"], ["Kind"], ["Summary", "title"], ["Since", "num"], ["Introduced by"], ["Issue"], ["Actions", "hidden"]], rows.map(huoltoRow))
    : emptyLine(V.problemsEmpty(record, picked));
  redraw(byId("huolto-table"), table);
}

function huoltoRow(row) {
  const close = el("button", { type: "button", className: "ghost", title: `Close ${row.id} with why`, "data-focus": `huolto-close-${row.id}` }, "Close");
  close.addEventListener("click", () => askClose(row));
  const kind = row.regressed ? [labelTag("regressed", "regressed"), " ", row.kind] : row.kind;
  return el("tr", {}, [
    el("td", { className: "mono" }, row.locus),
    el("td", {}, kind),
    titleCell(row.summary, `${row.id} · rule ${row.rule}`),
    numCell(row.since, row.sinceTitle),
    introducedCell(row),
    el("td", {}, row.issue == null ? "-" : huoltoIssueLink(row.issue)),
    el("td", {}, close),
  ]);
}

// What brought a problem in: the commit, in mono, and the item whose Paja run landed it, as its
// tag; `-` when unknown.
function introducedCell(row) {
  if (!row.introduced) return el("td", {}, "-");
  const commit = el("span", { className: "mono", title: "The commit that brought its locus in" }, row.introduced);
  return el("td", {}, row.landedBy == null ? commit : [commit, " ", tagLink(row.landedBy)]);
}

// The `Huolto:` issue citing a problem, opening in the browser.
function huoltoIssueLink(number) {
  const url = issueUrl(number);
  const link = el("a", { href: url, title: `The Huolto: issue that proposes a fix, #${number}` }, `#${number}`);
  link.addEventListener("click", (event) => {
    event.preventDefault();
    openUrl(url);
  });
  return link;
}

// ---- Close (docs/design/desk.md, Modal) --------------------------------------------------------

// Open the close dialog for `row`, the focus on its note. Closing the dialog loses nothing: the
// note typed for a problem is still there when its Close is pressed again.
function askClose(row) {
  const dialog = byId("huolto-close");
  if (dialog.open) return;
  const ask = V.closeAsk(row);
  const note = byId("huolto-close-note");
  const same = huoltoClosing?.repo === ui.repo && huoltoClosing?.row.id === row.id;
  if (!same) {
    note.value = "";
    setFieldError(note, "");
    inlineError(byId("huolto-close-error"), "");
  }
  huoltoClosing = { repo: ui.repo, row };
  byId("huolto-close-title").textContent = ask.title;
  byId("huolto-close-problem").textContent = ask.problem;
  byId("huolto-close-text").textContent = ask.text;
  byId("huolto-close-go").textContent = ask.verb;
  openModal(dialog, note);
}

async function sendClose(button) {
  const closing = huoltoClosing;
  const note = byId("huolto-close-note");
  if (!closing || !checkFields([[note, V.closeNoteError(note.value)]])) return;
  const call = () => invoke("huolto_close", { repo: closing.repo, id: closing.row.id, note: note.value }).catch((err) => ({ error: String(err) }));
  const closed = await V.busy(button, "Closing…", call);
  if (closed === undefined) return;
  if (closed?.error) {
    inlineError(byId("huolto-close-error"), closed.error);
    return;
  }
  huoltoClosing = null;
  byId("huolto-close").close();
  toast("success", `Closed ${closed.id}`, `Why: ${closed.note}`);
  if (ui.repo === closing.repo) await loadHuolto(true);
}

byId("huolto-close-go").addEventListener("click", (event) => sendClose(event.currentTarget).catch(showError));
byId("huolto-close-cancel").addEventListener("click", () => byId("huolto-close").close());
// The note is checked when the person leaves it having typed.
byId("huolto-close-note").addEventListener("blur", (event) => {
  if (event.target.value) setFieldError(event.target, V.closeNoteError(event.target.value));
});
// A click on the overlay closes it, as Cancel does.
byId("huolto-close").addEventListener("click", (event) => {
  const dialog = event.currentTarget;
  if (event.target !== dialog) return;
  const box = dialog.getBoundingClientRect();
  const inside = event.clientX >= box.left && event.clientX <= box.right && event.clientY >= box.top && event.clientY <= box.bottom;
  if (!inside) dialog.close();
});
