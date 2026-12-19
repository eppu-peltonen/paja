// Paja Desk's window, in the shell docs/design/desk.md lays out: a header (the repository, the
// factory's state and the actions on the whole factory), a navigation of the pages (the board of
// work items, the factory, runs and history, the events, Huolto, then Repositories and Settings), the
// open page under its notifications and title, a side panel (spend, workers, the activity feed)
// and a card's detail, all read from the core's commands (`work_list`, `repos`, `pool_status`,
// `pool_board`, `pool_events`, `work_run`) and the event log. It keeps nothing of its own beyond
// the picked repository, the open page, the open card, the answers being typed and whether the
// side panel is folded; every refresh reads the log again. What is computed from the core's JSON
// lives in view.js.
"use strict";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const V = window.View;

const REFRESH_EVERY_MS = 2000;
const ACTIVITY_SHOWN = 80;

function byId(id) {
  return document.getElementById(id);
}

function el(tag, props = {}, children = []) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (key === "className") node.className = value;
    else node.setAttribute(key, value);
  }
  for (const child of [].concat(children)) {
    node.append(typeof child === "string" ? document.createTextNode(child) : child);
  }
  return node;
}

// Whether the person has text selected in `box`, which a redraw would take away. A hidden box
// shows nothing to select.
function selectedIn(box) {
  if (box.closest("[hidden]")) return false;
  const selection = document.getSelection();
  return !!selection && !selection.isCollapsed && (box.contains(selection.anchorNode) || box.contains(selection.focusNode));
}

// Draw `box` again with `children` and keep what the person did to the old drawing: where `box`
// and each part marked `data-keep` were scrolled, and which control had the focus (found again
// by its `data-focus` or `data-opens`). A refresh every few seconds draws each page again, so
// without this a scrolled list went back to the top and a focused card lost the focus. While
// the person has text selected in `box`, it is left alone (false), so the selection stays.
function redraw(box, ...children) {
  if (selectedIn(box)) return false;
  const scrolled = [box, ...box.querySelectorAll("[data-keep]")].map((node) => [node.dataset.keep, node.scrollTop, node.scrollLeft]);
  const had = box.contains(document.activeElement) ? document.activeElement : null;
  const again = had && (had.dataset.focus ?? had.dataset.opens);
  box.replaceChildren(...children);
  for (const [keep, top, left] of scrolled) {
    const node = keep === undefined ? box : box.querySelector(`[data-keep="${CSS.escape(keep)}"]`);
    if (node) [node.scrollTop, node.scrollLeft] = [top, left];
  }
  if (again && !box.contains(had)) {
    const name = had.dataset.focus !== undefined ? "data-focus" : "data-opens";
    box.querySelector(`[${name}="${CSS.escape(again)}"]`)?.focus({ preventScroll: true });
  }
  return true;
}

// Let go of a selection when the page shows something else (another page or repository), so
// `redraw` draws it: a click on a control or a pick in a list doesn't clear a selection.
function forgetSelection() {
  document.getSelection()?.removeAllRanges();
}

// Which folded groups (`<details>`) the person opened or closed, by key, so a redraw draws each
// as they left it; a group not in it starts as `fold` was told. Kept while the window is open.
const folds = new Map();

function fold(key, summary, children, open = false) {
  const group = el("details", {}, [el("summary", { "data-focus": `fold-${key}` }, summary), ...children]);
  group.open = folds.get(key) ?? open;
  group.addEventListener("toggle", () => folds.set(key, group.open));
  return group;
}

// What Desk holds: the picked repository, whether the filter is on all of them (`all`: the board,
// the header, the tiles and the side panel add the repositories up; the views and buttons that
// belong to one repository wait until one is picked), the open view, the card whose detail is open (and its
// repository), and the last read of the core.
const ui = { repo: null, all: false, view: "board", card: null, cardRepo: null };
const ALL = "*";
// The views that show one repository's factory.
const POOL_VIEWS = ["factory", "runs", "events"];
// The views of one repository: its factory's, and Huolto's record of its codebase.
const ONE_REPO_VIEWS = [...POOL_VIEWS, "huolto"];
// Every page, as the navigation lists them, with the title it starts with.
const PAGE_TITLES = { board: "Board", factory: "Factory", runs: "Runs", events: "Events", huolto: "Huolto", repos: "Repositories", settings: "Settings" };
// The pages that show the figure tiles under their title.
const TILE_VIEWS = ["board", "factory"];
let data = { repos: [], unconnected: [], items: [], status: null, board: null, events: [] };

// ---- Busy buttons -----------------------------------------------------------------------------

// A button that calls the core is disabled and says what it is doing until the call comes back
// (`V.busy`). A refresh draws some buttons again while their call runs (workers, answers,
// repositories): those carry a key, and `working` holds the busy label each key's copies show.
const working = new Map();

// Mark a drawn `button` as the one for `key`; a copy drawn while its call runs shows it busy.
function busyKey(button, key) {
  button.dataset.busy = key;
  // Its copy in the next drawing is the one a redraw gives the focus back to.
  button.dataset.focus ??= key;
  button.dataset.idle = button.textContent;
  if (working.has(key)) {
    button.disabled = true;
    button.textContent = working.get(key);
  }
  return button;
}

// `V.busy` for a keyed button: a second click on any copy does nothing, and every copy drawn
// meanwhile gets its idle label back with the button that was clicked.
async function busyKeyed(button, label, call) {
  const key = button.dataset.busy;
  if (working.has(key)) return undefined;
  working.set(key, label);
  try {
    return await V.busy(button, label, call);
  } finally {
    working.delete(key);
    for (const b of document.querySelectorAll("button[data-busy]")) {
      if (b !== button && b.dataset.busy === key) {
        b.disabled = false;
        b.textContent = b.dataset.idle;
      }
    }
  }
}

// ---- Errors -----------------------------------------------------------------------------------

// The core's error, as the error notification above the page. A refresh's error goes with the
// next good refresh; an action's stays until the next action works or the person dismisses it.
let refreshError = null;
let actionError = null;

function messageOf(err) {
  return typeof err === "string" ? err : err?.message ?? String(err);
}

function showError(err) {
  const text = messageOf(err);
  actionError = text.startsWith("error:") ? text : `error: ${text}`;
  paintNotifications();
}

// ---- Toasts and inline errors (docs/design/desk.md, Notifications) ----------------------------

// A toast: something that finished (`success`) or a result that changed nothing (`info`), in
// the top right. It leaves on its own after TOAST_MS, but not while the pointer or the focus is
// on it; its × closes it at once. With a `url`, its text is a link that opens in the browser.
const TOAST_MS = 8000;
const TOASTS = 4;
function toast(kind, title, text, url) {
  const close = el("button", { type: "button", className: "ghost icon", "aria-label": "Close the notification", title: "Close the notification" }, "×");
  let shown = el("span", { className: "notification-text" }, text);
  if (url) {
    shown = el("a", { href: url, className: "notification-text" }, text);
    shown.addEventListener("click", (event) => {
      event.preventDefault();
      openUrl(url);
    });
  }
  const entry = el("li", { className: `toast notification notification-${kind}` }, [
    el("div", { className: "toast-content" }, [el("span", { className: "notification-title" }, title), shown]),
    close,
  ]);
  close.addEventListener("click", () => entry.remove());
  const list = placeToasts();
  list.append(entry);
  while (list.children.length > TOASTS) list.firstElementChild.remove();
  const leave = () => {
    if (entry.matches(":hover, :focus-within")) setTimeout(leave, 1000);
    else entry.remove();
  };
  setTimeout(leave, TOAST_MS);
}

// An open modal is drawn over everything else, so the toasts move into it while it is open and
// back to the body once it closes.
function placeToasts() {
  const list = byId("toasts");
  const host = document.querySelector("dialog[open]") ?? document.body;
  if (list.parentElement !== host) host.append(list);
  return list;
}

// An inline error notification in `box`, the modal or page the failure belongs to: it stays until
// its × dismisses it or the action works (`text` empty clears it). A screen reader announces it
// as it appears; one that a refresh draws again (`announce` false) is read where it stands, so
// it isn't announced on every refresh.
function inlineError(box, text, announce = true) {
  if (!text) {
    box.replaceChildren();
    return;
  }
  const shown = text.startsWith("error: ") ? text.slice("error: ".length) : text;
  const close = el("button", { type: "button", className: "ghost icon", "aria-label": "Dismiss the error", title: "Dismiss the error" }, "×");
  close.addEventListener("click", () => box.replaceChildren());
  box.replaceChildren(el("div", { className: "notification notification-error", ...(announce ? { role: "alert" } : {}) }, [
    el("span", { className: "notification-title" }, "Error"),
    el("span", { className: "notification-text" }, shown),
    close,
  ]));
}

// ---- Form fields (docs/design/desk.md, Form field) --------------------------------------------

// A field: its label above, tied to the control; the control; its helper text under it; and the
// line its error message goes in, which a screen reader announces.
function field(id, label, control, helper = "") {
  control.id = id;
  control.setAttribute("aria-describedby", [helper ? `${id}-helper` : "", `${id}-error`].filter(Boolean).join(" "));
  return el("div", { className: "field" }, [
    el("label", { className: "field-label", for: id }, label),
    control,
    helper ? el("p", { className: "field-helper", id: `${id}-helper` }, helper) : "",
    el("p", { className: "field-error", id: `${id}-error`, "aria-live": "polite" }),
  ]);
}

// Show `message` under `control`'s field, in the error colour with its icon, and mark the
// control invalid; "" clears it. The same message isn't written again, so it is read out once.
function setFieldError(control, message) {
  const out = byId(`${control.id}-error`);
  control.closest(".field")?.classList.toggle("invalid", !!message);
  if (message) control.setAttribute("aria-invalid", "true");
  else control.removeAttribute("aria-invalid");
  if (!out || out.dataset.message === message) return;
  out.dataset.message = message;
  out.replaceChildren(...(message ? [el("span", { className: "field-error-icon", "aria-hidden": "true" }, "!"), message] : []));
}

// On submit: each `[control, message]` shows its message ("" for none), and the first invalid
// control takes the focus. True when every one is valid.
function checkFields(checks) {
  for (const [control, message] of checks) setFieldError(control, message);
  const first = checks.find(([, message]) => message);
  if (first) first[0].focus();
  return !first;
}

// ---- Modals (docs/design/desk.md, Modal) ------------------------------------------------------

// What had the focus when each modal opened, given back when it closes.
const openedFrom = new Map();

// Open `dialog` as a modal, the focus on `focus` (else its first field or button that can be
// used, the close button last).
function openModal(dialog, focus) {
  if (dialog.open) return;
  openedFrom.set(dialog, document.activeElement);
  dialog.showModal();
  placeToasts();
  (focus ?? firstFocusable(dialog))?.focus();
}

// Call `then` on a click on `dialog`'s overlay: pressed and released outside its box, so letting
// go of a text selection past the edge doesn't count.
function onOverlayClick(dialog, then) {
  let down = null;
  dialog.addEventListener("pointerdown", (event) => {
    down = { x: event.clientX, y: event.clientY };
  });
  dialog.addEventListener("click", (event) => {
    const pressed = down;
    down = null;
    if (event.target !== dialog) return;
    if (V.overlayClick(dialog.getBoundingClientRect(), pressed, { x: event.clientX, y: event.clientY })) then();
  });
}

const FOCUSABLE = "a[href], button, input, select, textarea, [tabindex]:not([tabindex='-1'])";

function focusables(dialog) {
  return [...dialog.querySelectorAll(FOCUSABLE)].filter((node) => !node.disabled && node.tabIndex >= 0 && node.getClientRects().length > 0);
}

function firstFocusable(dialog) {
  const all = focusables(dialog);
  return all.find((node) => !node.classList.contains("modal-close")) ?? all[0];
}

for (const dialog of document.querySelectorAll("dialog.modal")) {
  dialog.addEventListener("close", () => {
    placeToasts();
    let back = openedFrom.get(dialog);
    openedFrom.delete(dialog);
    // A refresh may have drawn the opener again meanwhile (a card, a row's tag): its copy, found
    // by the item it opens, takes the focus.
    if (back && !back.isConnected && back.dataset?.opens) back = document.querySelector(`[data-opens="${back.dataset.opens}"]`);
    if (back && back.isConnected && !dialogOpen()) back.focus();
  });
  // Tab and Shift+Tab go round the modal's own controls, never out of it.
  dialog.addEventListener("keydown", (event) => {
    if (event.key !== "Tab") return;
    const all = focusables(dialog);
    if (!all.length) return;
    const first = all[0];
    const last = all[all.length - 1];
    if (event.shiftKey && (document.activeElement === first || !dialog.contains(document.activeElement))) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  });
  // The close button in the corner does what Escape does: it cancels the modal, which the
  // modal's own `cancel` handler may refuse.
  dialog.querySelector(".modal-close")?.addEventListener("click", () => {
    const cancel = new Event("cancel", { cancelable: true });
    if (dialog.dispatchEvent(cancel)) dialog.close();
  });
}

// ---- Links and tags ---------------------------------------------------------------------------

function openUrl(url) {
  window.__TAURI__.opener.openUrl(url).catch(showError);
}

// A middle click on a link would make the webview try to open it itself: send it to the opener.
document.addEventListener("auxclick", (event) => {
  const link = event.target.closest?.("a[href]");
  if (!link) return;
  event.preventDefault();
  if (event.button === 1) openUrl(link.href);
});

function issueUrl(number) {
  const item = data.items.find((i) => i.repo === ui.repo && i.number === number);
  return item ? item.url : `https://github.com/${ui.repo}/issues/${number}`;
}

// The item's tag: its glyph and number on its colour, so one item looks the same everywhere.
function tagLabel(number) {
  return `${V.glyph(number)} ${number}`;
}

// The item's tag, linking to its issue.
function tagLink(number, url = issueUrl(number)) {
  const link = el("a", { href: url, className: `tag ${V.colourTag(number)}`, title: `#${number}` }, tagLabel(number));
  link.addEventListener("click", (event) => {
    event.preventDefault();
    openUrl(url);
  });
  return link;
}

function tagText(number) {
  return el("span", { className: `tag ${V.colourTag(number)}` }, tagLabel(number));
}

// The item's tag, opening its detail: the first cell of a table row that opens the item.
function tagOpen(number, repo) {
  const link = el("a", { href: "#", className: `tag ${V.colourTag(number)}`, "aria-label": `Open #${number}`, title: `Open #${number}`, "data-opens": `${repo ?? ui.repo}#${number}` }, tagLabel(number));
  link.addEventListener("click", (event) => {
    event.preventDefault();
    openCard(number, repo);
  });
  return link;
}

// ---- Status, tags and empty lines -------------------------------------------------------------

// A status indicator (docs/design/desk.md, Status): the state's icon in its colour, then its word.
function statusEl(state) {
  const s = V.status(state);
  return el("span", { className: `status tone-${s.tone}` }, [el("span", { className: "status-icon", "aria-hidden": "true" }, s.icon), s.word]);
}

// A neutral tag, or one of the risk and label tags (`V.labelTags`) by its key.
function labelTag(text, key) {
  return el("span", { className: key ? `label-tag label-tag-${key}` : "label-tag" }, text);
}

// What a column, table or panel with nothing in it would show, in one line.
function emptyLine(text) {
  return el("p", { className: "empty" }, text);
}

// ---- Data tables ------------------------------------------------------------------------------

// A compact data table (docs/design/desk.md, Data table): `columns` are `[head, kind]`, `kind`
// `num` for a right-aligned mono column, `title` for the one whose text is cut with an ellipsis,
// `hidden` for a head only a screen reader reads.
function dataTable(label, columns, rows) {
  const head = columns.map(([text, kind]) =>
    el("th", { scope: "col", className: kind === "num" ? "cell-num" : "" }, kind === "hidden" ? el("span", { className: "visually-hidden" }, text) : text));
  return el("table", { className: "data-table", "aria-label": label }, [el("thead", {}, el("tr", {}, head)), el("tbody", {}, rows)]);
}

function numCell(content, title) {
  return el("td", title ? { className: "cell-num", title } : { className: "cell-num" }, content);
}

// A cell whose text is cut with an ellipsis, whole in its tooltip and while its row has focus;
// `under` is a second, helper line, in sans; `code`, an optional code-like part at its start (an id,
// a file list), in mono.
function titleCell(text, under, code) {
  const tip = [code, under].filter(Boolean).join(" · ");
  const parts = code ? [el("span", { className: "mono" }, code), under ? ` · ${under}` : ""] : under;
  return el("td", { className: "cell-title" }, [
    el("span", { className: "clip", title: text }, text),
    tip ? el("span", { className: "clip cell-under", title: tip }, parts) : "",
  ]);
}

// A row that opens item `number`: its first cell is the link, and a click anywhere else on it
// that isn't a link or button opens it too.
function openRow(number, repo, cells, className = "") {
  const row = el("tr", { className: `opens ${className}`.trim() }, [el("td", {}, tagOpen(number, repo)), ...cells]);
  row.addEventListener("click", (event) => {
    if (event.target.closest("a, button")) return;
    openCard(number, repo);
  });
  return row;
}

// ---- Refresh ----------------------------------------------------------------------------------

// Each refresh has a number; an older one that finishes late doesn't draw over a newer one.
let latest = 0;

function failed(result) {
  return result && !Array.isArray(result) && result.error;
}

async function refresh() {
  const mine = ++latest;
  const [items, repos, unconnected] = await Promise.all([invoke("work_list"), invoke("repos"), invoke("projects_unconnected")]);
  if (mine !== latest) return;
  const bad = failed(items) || failed(repos) || failed(unconnected);
  if (bad) {
    refreshError = `error: ${bad}`;
    paintNotifications();
    return;
  }
  const names = [...new Set([...repos.map((r) => r.repo), ...items.map((i) => i.repo)])].filter(Boolean).sort();
  // A repository that went, or a filter on all of them with one left, shows something else.
  if (!names.includes(ui.repo) || (ui.all && names.length < 2)) forgetSelection();
  if (!names.includes(ui.repo)) ui.repo = names[0] ?? null;
  if (names.length < 2) ui.all = false;
  let status = null;
  let board = null;
  let events = [];
  if (ui.all) {
    const asked = ui.repo;
    const boards = await Promise.all(names.map((repo) => invoke("pool_board", { repo })));
    if (mine !== latest || !ui.all || asked !== ui.repo) return;
    const bad = boards.map(failed).find(Boolean);
    if (bad) {
      refreshError = `error: ${bad}`;
      paintNotifications();
      return;
    }
    board = V.mergeBoards(Object.fromEntries(names.map((repo, i) => [repo, boards[i]])));
  } else if (ui.repo) {
    const repo = ui.repo;
    [status, board, events] = await Promise.all([
      invoke("pool_status", { repo }),
      invoke("pool_board", { repo }),
      invoke("pool_events", { repo, limit: ACTIVITY_SHOWN }),
    ]);
    if (mine !== latest || repo !== ui.repo) return;
    const bad = failed(status) || failed(board);
    if (bad) {
      refreshError = `error: ${bad}`;
      paintNotifications();
      return;
    }
    if (!Array.isArray(events)) events = [];
  }
  refreshError = null;
  data = { repos, unconnected, items, status, board, events, names };
  paintNotifications();
  render();
}

function render() {
  renderBar();
  renderViews();
  renderSide();
  renderDetail(false);
}

// Only the open page is drawn; the others are drawn when opened. Settings is drawn when it opens,
// not on every refresh, so a refresh never undoes what the person is typing in it.
function renderViews() {
  // With every repository picked, the views of one repository's factory wait for a repository.
  if (ui.all && ONE_REPO_VIEWS.includes(ui.view)) ui.view = "board";
  for (const entry of document.querySelectorAll(".nav-item[data-view]")) {
    const open = entry.dataset.view === ui.view;
    entry.classList.toggle("active", open);
    if (open) entry.setAttribute("aria-current", "page");
    else entry.removeAttribute("aria-current");
    // The entry's own hint (its name and key) is kept while it says why it is disabled.
    if (entry.dataset.hint === undefined) entry.dataset.hint = entry.title;
    entry.disabled = ui.all && ONE_REPO_VIEWS.includes(entry.dataset.view);
    entry.title = entry.disabled ? (POOL_VIEWS.includes(entry.dataset.view) ? "Pick one repository to see its factory" : "Pick one repository to see its record") : entry.dataset.hint;
  }
  for (const view of Object.keys(PAGE_TITLES)) byId(`view-${view}`).hidden = view !== ui.view;
  byId("page-title").textContent = PAGE_TITLES[ui.view];
  renderTiles();
  paintNotifications();
  if (ui.view === "board") renderBoard();
  else if (ui.view === "factory") {
    renderFactory();
    renderWorkers();
    renderNext();
  } else if (ui.view === "runs") renderRuns();
  else if (ui.view === "events") renderActivity();
  else if (ui.view === "huolto") renderHuolto();
  else if (ui.view === "repos") renderRepoList();
}

function showView(view) {
  if (ui.all && ONE_REPO_VIEWS.includes(view)) return;
  const opening = view !== ui.view;
  if (opening) forgetSelection();
  ui.view = view;
  renderViews();
  if (opening && view === "settings") openSettings().catch(showError);
}

for (const entry of document.querySelectorAll(".nav-item[data-view]")) {
  entry.addEventListener("click", () => showView(entry.dataset.view));
}

// ---- Tiles and notifications ------------------------------------------------------------------

// The figure tiles under the title of Board and Factory.
function renderTiles() {
  const box = byId("tiles");
  box.hidden = !TILE_VIEWS.includes(ui.view);
  if (box.hidden) return;
  box.replaceChildren(...V.figureTiles(data.board, Date.now()).map((t) => el("div", { className: "tile", title: t.title }, [
    el("div", { className: "tile-label" }, t.label),
    el("div", { className: "tile-value num" }, t.value),
    t.note ? el("div", { className: "tile-note" }, t.note) : "",
  ])));
}

// The version warning `showAbout` found, "" when Desk and its paja agree.
let versionsText = "";
// What the notifications were last built from: each one's key, kind, title and action, and the
// item Open opens, but not the text, which can change on every refresh (a pause counts down).
// While that is the same, only the texts are updated, so the focus stays on their buttons.
let notificationsDrawn = null;

// The inline notifications above the page, on every page: the core's error, the items that need
// the person, a version warning, a usage pause and a pending stop, stacked, pushing the page down.
function paintNotifications() {
  const status = data.status;
  const stopping = ui.all ? null : repoEntry()?.runs?.stopping ?? null;
  const paused = status?.state === "running" && status?.paused ? status.paused : null;
  const needs = V.needsNotice(data.board, data.items, ui.repo);
  const list = V.notifications({
    error: refreshError ?? actionError,
    dismiss: !refreshError && !!actionError,
    needs,
    versions: versionsText,
    paused: V.pauseLine(paused, Date.now(), paused ? new Date(paused.until_ms).toLocaleString() : ""),
    stopping: V.stopLine(stopping),
  });
  const drawn = JSON.stringify([list.map((n) => [n.key, n.kind, n.title, n.action]), needs?.number, needs?.repo]);
  if (drawn === notificationsDrawn) {
    [...byId("notifications").children].forEach((entry, i) => {
      const text = entry.querySelector(".notification-text");
      text.textContent = list[i].text;
      text.title = list[i].text;
    });
    return;
  }
  notificationsDrawn = drawn;
  byId("notifications").replaceChildren(...list.map((n) => {
    const action = notificationAction(n, needs);
    return el("li", { className: `notification notification-${n.kind}`, role: n.kind === "error" ? "alert" : "status" }, [
      el("span", { className: "notification-title" }, n.title),
      el("span", { className: "notification-text", title: n.text }, n.text),
      ...(action ? [action] : []),
    ]);
  }));
}

// A notification's button, or null: Open opens the first item that needs the person, Check usage
// now asks Claude Code about the usage window, the close button dismisses an action's error.
function notificationAction(n, needs) {
  if (n.action === "open") {
    const open = el("button", { type: "button", className: "ghost", title: "Open the item (y)" }, "Open");
    open.addEventListener("click", () => openCard(needs.number, needs.repo));
    return open;
  }
  if (n.action === "check-usage") {
    const check = busyKey(el("button", { type: "button", className: "ghost", title: "Ask Claude Code how much of the usage window is used now" }, "Check usage now"), "check-usage");
    check.addEventListener("click", async () => {
      const result = await busyKeyed(check, "Checking…", () =>
        invoke("pool_check_usage", { repo: ui.repo }).catch((err) => ({ error: String(err) })));
      if (result !== undefined) settle(result);
    });
    return check;
  }
  if (n.action === "dismiss") {
    const close = el("button", { type: "button", className: "ghost icon", "aria-label": "Dismiss the error", title: "Dismiss the error" }, "×");
    close.addEventListener("click", () => {
      actionError = null;
      paintNotifications();
    });
    return close;
  }
  return null;
}

// ---- Header -----------------------------------------------------------------------------------

function repoEntry() {
  return data.repos.find((r) => r.repo === ui.repo);
}

// The repository switcher, shown with one repository too so the person always sees where they
// are; `all repositories` is offered once there are two.
function renderRepoPick() {
  const pick = byId("repo-pick");
  const names = data.names ?? [];
  pick.disabled = names.length === 0;
  // The options are rebuilt only when the list changes, so an open dropdown isn't reset.
  const listed = names.join("\n");
  if (pick.dataset.names !== listed) {
    pick.dataset.names = listed;
    const options = names.map((n) => el("option", { value: n }, n));
    if (names.length > 1) options.unshift(el("option", { value: ALL }, "all repositories"));
    if (!names.length) options.push(el("option", { value: "" }, "no repository yet"));
    pick.replaceChildren(...options);
  }
  const shown = ui.all ? ALL : ui.repo;
  if (shown && pick.value !== shown) pick.value = shown;
}

function renderBar() {
  const status = data.status;
  renderRepoPick();
  const entry = repoEntry();
  const runs = (entry && entry.runs) || {};
  // The stop Desk sent its run, which the launcher keeps until the run ends, so a reload still
  // shows it: the header says stopping, a notification says what that does.
  const stopping = ui.all ? null : runs.stopping ?? null;
  // A usage window that is used up holds the factory back until it resets: said here and in a
  // notification above the page, so a factory that starts nothing doesn't look stuck.
  const paused = status?.state === "running" && status?.paused ? status.paused : null;
  byId("state-status").replaceChildren(statusEl(V.barState(status?.state, paused, stopping)));
  // How long the running factory has run, ticking with the other clocks.
  const since = V.upSince(status);
  byId("state-up").replaceChildren(...(since != null ? ["for ", clock(since), " ·"] : []));
  byId("state-workers").textContent = V.workersWorking(data.board);

  // Stop is there for any run Desk started, a single item's included.
  const shown = V.barButtons({
    all: ui.all,
    state: status?.state ?? null,
    checkout: !!(entry && entry.checkout),
    desk: !!runs.desk,
    terminal: runs.terminal ?? null,
    stopping: !!stopping,
  });
  byId("start").hidden = !shown.start;
  byId("stop").hidden = !shown.stop;
  byId("stop-now").hidden = !shown.stopNow;
}

// Ask Desk's run of `repo` to stop: after this step, or now once the person confirmed what that
// loses. The reply, or undefined when nothing was sent.
async function stopRun(button, repo, now, call = V.busy) {
  if (now && !(await askDanger(V.stopNowAsk(repo)))) return undefined;
  return call(button, "Stopping…", () =>
    invoke("run_stop", { repo, now }).catch((err) => ({ error: String(err) })));
}

byId("repo-pick").addEventListener("change", () => {
  const picked = byId("repo-pick").value;
  ui.all = picked === ALL;
  if (!ui.all) ui.repo = picked;
  forgetSelection();
  if (byId("card").open) byId("card").close();
  ui.card = null;
  refresh().catch(showError);
  // The Settings page shows the picked repository's models.
  if (ui.view === "settings") loadModels().catch(showError);
});

byId("start").addEventListener("click", async () => {
  const workers = data.status?.target ?? 1;
  if (workers < 1) {
    showError("The factory has 0 workers: add a worker with Add a worker (or the + key), then Start.");
    return;
  }
  const repo = ui.repo;
  const result = await V.busy(byId("start"), "Starting…", () =>
    invoke("run_start", { repo, every: true, workers: workers }).catch((err) => ({ error: String(err) })));
  if (result !== undefined) settle(result, repo);
});

for (const [id, now] of [["stop", false], ["stop-now", true]]) {
  byId(id).addEventListener("click", async () => {
    const result = await stopRun(byId(id), ui.repo, now);
    if (result !== undefined) settle(result);
  });
}

// An action's reply: its error in the error notification, else the error goes; then read again.
// A run started on `repo` that sets the repository up first says so in a toast.
function settle(result, repo) {
  if (result && result.error) showError(`error: ${result.error}`);
  else actionError = null;
  const setting = V.settingUpNotice(repo, result);
  if (setting) toast("info", setting.title, setting.text);
  paintNotifications();
  refresh().catch(showError);
}

// The board, with the first item that needs the person open.
function showHeld() {
  showView("board");
  const first = data.board?.needs_you?.[0];
  if (first) openCard(first.number, first.repo);
}

// ---- Factory ----------------------------------------------------------------------------------

// Kaava, read from the default branch, asks git and gh: read again when the repository changes,
// after a landing, and at most every five minutes otherwise.
const KAAVA_EVERY_MS = 5 * 60 * 1000;
const KAAVA_RETRY_MS = 30 * 1000;
// `staleAt`: when something Desk changed (a model chosen in Settings) made the last read stale; a
// read asked before it doesn't count as fresh.
const kaava = { repo: null, landed: null, at: 0, value: null, busy: false, staleAt: 0 };

async function refreshKaava() {
  const repo = ui.repo;
  // Every repository at once has no one Kaava.
  if (ui.all) return;
  const landed = data.status?.landed?.[0]?.ts_ms ?? null;
  const fresh = kaava.repo === repo && kaava.landed === landed && Date.now() - kaava.at < KAAVA_EVERY_MS;
  if (!repo || fresh || kaava.busy) return;
  kaava.busy = true;
  const asked = Date.now();
  const value = await invoke("kaava", { repo }).catch((err) => ({ error: String(err) }));
  kaava.busy = false;
  // An error is kept for half a minute, not the full five, so it is asked again soon but not on
  // every two-second refresh. A read asked before Desk made it stale is shown but read again.
  let at = value?.error ? Date.now() - KAAVA_EVERY_MS + KAAVA_RETRY_MS : Date.now();
  if (asked < kaava.staleAt) at = 0;
  Object.assign(kaava, { repo, landed, at, value });
  if (repo === ui.repo) {
    renderKaava();
    // The spend box names the limits Kaava reads.
    renderSide();
  }
}

// Kaava at the bottom of the factory view: why it is there, the commit it is read from beside its
// title, its files grouped by what they do for a run, each role's model, and what Paja's
// defaults set.
function renderKaava() {
  const mine = kaava.repo === ui.repo;
  const view = mine ? V.kaavaView(kaava.value) : null;
  byId("kaava-title").replaceChildren("Kaava", view ? el("span", { className: "region-count num" }, view.at) : "");
  if (!view) {
    const fallback = mine && kaava.value?.error ? `Kaava can't be read: ${kaava.value.error}` : "Reading the default branch…";
    byId("kaava").replaceChildren(emptyLine(fallback));
    return;
  }
  const line = (count, text, file) => el("div", { className: "kaava-line" }, [
    el("span", { className: "num" }, String(count)),
    el("span", {}, [text, el("span", { className: "kaava-file mono" }, file)]),
  ]);
  const groups = view.groups.map((g) => el("div", {}, [el("h3", {}, g.title), ...g.rows.map((r) => line(r.count, r.text, r.file))]));
  const roles = view.roles.map((r) => el("div", { className: "kaava-line" }, [
    el("span", { className: "kaava-role" }, r.role),
    el("span", { className: "mono", title: r.settings ? "Chosen in Settings" : "From .paja/models" }, r.settings ? `${r.model} (settings)` : r.model),
  ]));
  groups.push(el("div", { className: "kaava-model-group" }, [
    el("h3", {}, "Which model each agent runs on"),
    roles.length ? el("div", { className: "kaava-models" }, roles) : emptyLine("No role names a model: each agent runs on the default model."),
  ]));
  const named = (list) => list.map((d) => `${d.about} (${d.file})`).join(", ");
  const defaults = named(view.defaults);
  const none = named(view.none);
  redraw(
    byId("kaava"),
    el("p", { className: "kaava-why" }, "Every agent works by these rules, so each change is built and judged the same way. They are read from the default branch, never from the branch under review."),
    el("div", { className: "kaava-groups" }, groups),
    defaults ? el("p", { className: "kaava-defaults" }, `Paja's defaults set ${defaults}.`) : "",
    none ? el("p", { className: "kaava-defaults" }, `Not on the default branch, so there is none: ${none}.`) : "",
  );
}

// A station: a tile with the part's name, the count of what it holds as its number, and those
// items under it.
function station(s) {
  const empty = !s.rows.length && !s.note && s.empty;
  return el("div", { className: "tile station", "data-keep": `station-${s.part}` }, [
    el("div", { className: "tile-label" }, s.part),
    el("div", { className: "tile-value num" }, String(s.count)),
    el("div", { className: "tile-note" }, `${s.label} · ${s.does}`),
    s.state ? el("div", { className: "station-status" }, statusEl(s.state)) : "",
    ...s.rows.map((r) => el("div", { className: "station-row" }, [r.number != null ? tagLink(r.number) : "", r.text])),
    s.note ? el("div", { className: "station-row tile-note" }, s.note) : "",
    empty ? emptyLine(s.empty) : "",
  ]);
}

function renderFactory() {
  const mine = data.items.filter((i) => i.repo === ui.repo);
  const all = V.stations(data.status, mine);
  const parts = [];
  all.forEach((s, i) => {
    if (i) parts.push(el("div", { className: "flow" }, "→"));
    parts.push(station(s));
  });
  redraw(byId("stations"), ...parts);
  renderKaava();
  refreshKaava();
}

// ---- Workers ------------------------------------------------------------------------------------

function clock(since) {
  return el("span", { className: "clock num", "data-since": String(since) }, V.duration(Date.now() - since));
}

// The workers table's columns, in order.
const WORKER_COLUMNS = [
  ["Item"], ["Title", "title"], ["Status"], ["Part"], ["Doing"], ["Round"], ["Review"],
  ["Step", "num"], ["Active", "num"], ["Tokens", "num"], ["Cost", "num"], ["Actions", "hidden"],
];

// A worker's title, and under it the files it works on in mono, or in sans why it runs alone.
function workerTitleCell(worker) {
  const files = V.files(worker.paths).text;
  return files ? titleCell(worker.title, "", files) : titleCell(worker.title, "files unknown, runs alone");
}

function workerRow(card) {
  const minus = busyKey(el("button", { type: "button", className: "ghost icon minus", title: "Remove a worker", "aria-label": "Remove a worker" }, "−"), "workers-remove");
  minus.disabled = working.has("workers-add") || working.has("workers-remove");
  minus.addEventListener("click", (event) => {
    event.stopPropagation();
    changeWorkers(-1, minus);
  });
  if (card.kind === "idle") {
    return el("tr", { className: "idle" }, [
      el("td", {}, "-"),
      titleCell("No item"),
      el("td", {}, statusEl("waiting")),
      el("td", { colspan: String(WORKER_COLUMNS.length - 4) }, ""),
      el("td", {}, minus),
    ]);
  }
  const worker = card.worker;
  const reviews = worker.stage === "review" && (worker.reviews || []).length
    ? worker.reviews.flatMap((v, i) => (i ? [" ", statusEl(v)] : [statusEl(v)]))
    : "-";
  return openRow(worker.number, ui.repo, [
    workerTitleCell(worker),
    el("td", {}, statusEl("running")),
    el("td", { className: "part" }, V.partOf(worker)),
    el("td", {}, V.doing(worker)),
    el("td", {}, card.merging ? `merging · ${V.roundLabel(worker.round)}` : V.roundLabel(worker.round)),
    el("td", {}, reviews),
    numCell(clock(worker.since_ms)),
    numCell(clock(worker.admitted_ms)),
    numCell(V.tokens(worker.tokens)),
    numCell(V.spend(worker.spent_usd, worker.uncosted_tokens), V.spendTitle(worker.uncosted_tokens)),
    el("td", {}, minus),
  ]);
}

function renderWorkers() {
  const box = byId("workers");
  const title = byId("workers-title");
  if (!data.status) {
    title.textContent = "Workers";
    box.replaceChildren(emptyLine("No repositories yet. Use Repositories to add a checkout."));
    return;
  }
  const cards = V.workerCards(data.status);
  const busy = cards.filter((c) => c.kind === "busy");
  title.replaceChildren("Workers", el("span", { className: "region-count" },
    `${busy.length} of ${cards.length} busy, ${busy.filter((c) => c.merging).length} merging`));
  const add = busyKey(el("button", { type: "button", className: "ghost add-worker", title: "Add a worker (+)" }, "Add a worker"), "workers-add");
  add.disabled = working.has("workers-add") || working.has("workers-remove");
  add.addEventListener("click", () => changeWorkers(1, add));
  // The core lets every busy worker finish and closes whichever frees first, so the note is the
  // factory's, not a row's.
  const shrink = V.shrinkBy(data.status);
  const note = shrink > 0
    ? [el("p", { className: "shrink-note" }, `Removing ${shrink} worker${shrink === 1 ? "" : "s"}: busy workers finish their item, then ${shrink === 1 ? "one closes" : `${shrink} close`}.`)]
    : [];
  const table = cards.length
    ? dataTable("Workers", WORKER_COLUMNS, cards.map(workerRow))
    : emptyLine("No workers: the items a worker runs appear here. Add a worker to run them.");
  redraw(box, ...note, table, add);
}

// Add or remove a worker: the worker count the factory keeps, one more or less. A running
// factory picks it up on its next tick, a stopped one starts with it. The core's refusal is shown as it comes.
// The worker buttons are busy meanwhile, and a second click or `+` does nothing.
async function changeWorkers(delta, button) {
  if (!data.status || !button || working.has("workers-add") || working.has("workers-remove")) return;
  const target = data.status.target ?? 1;
  const next = V.workersAfter(target, delta) ?? target + delta;
  if (next < 0) {
    showError(`error: a factory runs 0 to ${V.MAX_WORKERS} workers; there is no worker left to remove`);
    return;
  }
  const result = await busyKeyed(button, delta > 0 ? "Adding…" : "Removing…", () =>
    invoke("pool_workers", { repo: ui.repo, workers: next }).catch((err) => ({ error: String(err) })));
  if (result === undefined) return;
  if (result && !result.error && data.status) data.status.target = result.workers;
  settle(result);
  // Drawn after the call is over, so no worker button is left busy.
  if (data.status) renderWorkers();
}

// ---- Board ------------------------------------------------------------------------------------

// A stage bar: one segment per stage, coloured by the status its state maps to, with its text
// alternative ("review, round 2") for a screen reader and in its tooltip.
function stageBar(stages) {
  const bar = V.stageBar(stages);
  return el("div", { className: "stages", role: "img", "aria-label": `Stage: ${bar.label}`, title: bar.label },
    bar.segments.map((s) => el("span", { className: `seg seg-${s.tone}`, title: s.title })));
}

// A card: the system's clickable tile, in a fixed order: the item's tag, its risk and label tags
// and its status; its title; its facts; for a running item, its stage bar. A click or Enter
// opens its detail.
function boardCard(card, column, state) {
  const repo = card.repo ?? ui.repo;
  const item = data.items.find((i) => i.repo === repo && i.number === card.number);
  const tags = V.labelTags(card, item).map((t) => labelTag(t.text, t.key));
  const facts = V.cardFacts(card, column);
  const tile = el("div", { className: "card", tabindex: "0", "data-opens": `${repo}#${card.number}` }, [
    el("div", { className: "card-head" }, [tagLink(card.number, card.url), ...tags, el("span", { className: "grow" }), ...V.cardMarks(card).map((mark) => statusEl(mark)), statusEl(state)]),
    el("h3", { className: "card-title", title: card.title }, card.title),
    el("div", { className: "card-facts" }, ui.all && card.repo ? `${card.repo} · ${facts}` : facts),
    column === "running" ? stageBar(card.stages) : "",
  ]);
  tile.addEventListener("click", (event) => {
    if (event.target.closest("a")) return;
    openCard(card.number, card.repo);
  });
  tile.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" || event.target !== tile) return;
    event.preventDefault();
    openCard(card.number, card.repo);
  });
  return tile;
}

// A column: its heading with its count, then its cards. Needs you is marked with the warning
// colour, and its status icon, while it holds something.
function boardColumn(col) {
  const cards = col.cards.map((c) => boardCard(c, col.key, col.state));
  let body = cards.length ? cards : [emptyLine(col.empty)];
  if (col.key === "done" && col.count) {
    const more = col.count > col.cards.length ? `Newest ${col.cards.length} of ${col.count}` : `${col.count} landed`;
    body = [fold("done", more, cards, true)];
  }
  if (col.closed.length) {
    const closed = col.closed.map((c) => boardCard(c, col.key, "closed"));
    body = [...body, fold(`closed-${col.key}`, `Closed issues (${col.closed.length})`, closed)];
  }
  const icon = V.status(col.state);
  const head = el("h2", { className: "column-head" }, [
    col.hot ? el("span", { className: `status tone-${icon.tone}`, "aria-hidden": "true" }, el("span", { className: "status-icon" }, icon.icon)) : "",
    col.title,
    el("span", { className: "column-count num" }, String(col.count)),
  ]);
  return el("section", { className: col.hot ? "column hot" : "column", "aria-label": `${col.title}, ${col.count}` }, [
    head,
    el("div", { className: "column-list", "data-keep": `column-${col.key}` }, body),
  ]);
}

function renderBoard() {
  const board = byId("board");
  if (!data.board) {
    board.replaceChildren(emptyLine("No repositories yet. Use Repositories to add a checkout."));
    return;
  }
  redraw(board, ...V.boardColumns(data.board).map(boardColumn));
}

// ---- Side panel: spend, workers and the activity feed -------------------------------------

// Paja's settings, for the usage limits the spend box shows the windows against when every
// repository is shown; read at the start, after Settings saves, and every minute. One repository's
// limits are the ones its Kaava names: the setting, else its `.paja/models` line, else the default.
let limits = null;
async function readLimits() {
  const report = await invoke("settings").catch(() => null);
  limits = report && !report.error ? report : null;
  renderSide();
}
setInterval(() => readLimits(), 60 * 1000);

function renderSide() {
  const board = data.board;
  const spend = byId("spend-body");
  const workers = byId("activity-body");
  const feed = byId("feed-body");
  if (!board) {
    for (const box of [spend, workers, feed]) box.replaceChildren();
    return;
  }
  const now = Date.now();
  const day = (label, d) => el("div", { className: "line" }, [
    el("span", { className: "label" }, label),
    el("span", { className: "grow num" }, V.spendLine(d)),
  ]);
  // The limit a run stops at. With every repository shown, a repository's own `.paja/models` line
  // may differ, so only the limits set in Settings are shown.
  const stops = ui.all ? V.settingLimits(limits) : kaava.repo === ui.repo ? kaava.value?.limits ?? null : null;
  refreshKaava();
  const windows = V.windowRows(board.windows, stops, now).map((w) => {
    const used = Math.min(100, Math.max(0, w.used));
    return el("div", { className: w.near ? "window near" : "window" }, [
      el("div", { className: "line" }, [
        el("span", { className: "grow" }, w.label),
        el("span", { className: "num", title: "Paja starts no new build once the window is used up to this limit (Settings, else the repository's .paja/models, else the default)" },
          `${w.used}%${w.limit != null ? ` of ${w.limit}%` : ""}`),
      ]),
      el("progress", { className: "meter", max: 100, value: used }, `${used}%`),
      el("div", { className: "sub" }, w.resets),
    ]);
  });
  redraw(
    spend,
    day("Today", board.spend.today),
    day("Yesterday", board.spend.yesterday),
    el("h3", {}, "Usage windows"),
    ...(windows.length ? windows : [emptyLine("The usage windows a step reports appear here.")]),
  );

  const up = board.workers.filter((r) => r.up).length;
  byId("activity-title").replaceChildren("Workers", el("span", { className: "region-count" }, `${up} of ${board.workers.length} up`));
  redraw(workers, ...(board.workers.length ? board.workers.map((r) => el("div", { className: r.up ? "worker" : "worker down" }, [
    el("span", { className: "worker-name" }, ui.all ? `${r.repo} worker ${r.worker}` : `worker ${r.worker}`),
    statusEl(V.workerState(r)),
    el("span", { className: "grow" }, r.number != null ? [tagText(r.number), ` ${r.stage ?? ""}`] : ""),
    el("span", { className: "activity", title: "The last hour, five minutes a mark: a tall mark was busy" },
      r.activity.map((busy) => el("span", { className: busy ? "tick busy" : "tick" }))),
  ])) : [emptyLine("The factory's workers appear here once it runs.")]));

  redraw(feed, ...(board.feed.length ? board.feed.map((line) => {
    const shown = V.feedLine(line);
    // Two rows: what happened, and under it, at the line's full width, the report if there is one.
    return el("div", { className: "feed" }, [
      el("div", { className: "feed-head" }, [
        el("span", { className: "when num" }, new Date(line.ts_ms).toLocaleTimeString()),
        line.number == null ? "" : tagText(line.number),
        el("span", {}, shown.lead),
        statusEl(shown.state),
        ui.all ? el("span", { className: "feed-repo" }, line.repo) : "",
      ]),
      shown.text ? el("div", { className: "feed-text", title: line.problem }, shown.text) : "",
    ]);
  }) : [emptyLine("Items' status changes appear here.")]));
}

// ---- Factory view: what runs next -------------------------------------------------------------

// What the person has typed, by item, so a refresh or an error never loses it.
const drafts = new Map();
// The items (`repo#number`) whose answer is being sent, so a redrawn button can't send another.
const answering = new Set();
// What the person is typing to Mestari, by item, and the items whose reply is on its way.
const talkDrafts = new Map();
const talking = new Set();

// What runs next: the ready items, then those waiting for another reason.
function renderNext() {
  const status = data.status;
  const { ready } = V.splitWaiting(status?.waiting);
  const title = byId("next-title");
  if (status) title.replaceChildren("Next", el("span", { className: "region-count" }, `${ready.length} ready`));
  else title.textContent = "Next";
  redraw(byId("next-body"), ...(status ? nextPanel(status) : [emptyLine("No repositories yet. Use Repositories to add a checkout.")]));
}

// A ready item's files in mono, or in sans that they aren't planned yet.
function readyFiles(paths) {
  const files = V.files(paths).text;
  return files ? el("div", { className: "sub mono" }, files) : el("div", { className: "sub" }, "files not planned yet");
}

function nextPanel(status) {
  const { ready, other } = V.splitWaiting(status.waiting);
  const parts = [el("h3", {}, `Ready (${ready.length})`)];
  parts.push(ready.length
    ? el("ul", {}, ready.map((w) => el("li", {}, [
        el("div", { className: "line" }, [tagLink(w.number), el("span", { className: "grow", title: w.title }, w.title), statusEl("waiting")]),
        readyFiles(w.paths),
      ])))
    : emptyLine("Items that wait only for a free worker appear here."));
  if (other.length) {
    parts.push(el("h3", {}, `Waiting (${other.length})`));
    parts.push(
      el("ul", {}, other.map((w) => el("li", { className: "dim" }, [
        el("div", { className: "line" }, [tagLink(w.number), el("span", { className: "grow", title: w.title }, w.title), statusEl("waiting")]),
        el("div", { className: "sub" }, w.why),
      ]))),
    );
  }
  return parts;
}

// ---- Factory view: the handles between its boxes ----------------------------------------------

// The heights the person gave the factory view's three boxes by dragging a handle, used as the
// rows' shares of the view (so they keep their shares when the window is resized); null while
// the view has its default layout. Kept only while the window is open: Desk remembers nothing.
let factoryBoxes = null;
const HANDLE_STEP = 16;
const FACTORY_BOXES = ["factory", "workers-region", "next"];

// The dragged rows are one rule added at the end of desk.css's own sheet, which overrides the
// default rows there; no element carries a style of its own (docs/design/desk.md). The rule's
// index while there is one, else null.
let factoryRule = null;

function applyFactoryBoxes() {
  const sheet = [...document.styleSheets].find((s) => s.href && s.href.endsWith("/desk.css"));
  if (!sheet) return;
  if (factoryRule !== null) sheet.deleteRule(factoryRule);
  factoryRule = null;
  if (!factoryBoxes) return;
  // The minimum track is view.js's BOX_MIN, its 64 pixels taken from the spacing scale.
  const rows = factoryBoxes.map((h) => `minmax(calc(2 * var(--cds-spacing-07)), ${h}fr)`).join(" var(--cds-spacing-05) ");
  factoryRule = sheet.insertRule(`#factory-boxes { grid-template-rows: ${rows}; }`, sheet.cssRules.length);
}

// Move `handle` by `delta` pixels from the boxes' heights `from` (as drawn, when not given).
function moveFactoryHandle(handle, delta, from) {
  const sizes = from || FACTORY_BOXES.map((id) => byId(id).getBoundingClientRect().height);
  const total = sizes.reduce((a, b) => a + b, 0);
  factoryBoxes = V.dragBoxes(total, sizes, handle, delta);
  applyFactoryBoxes();
}

for (const handle of document.querySelectorAll("#factory-boxes .box-handle")) {
  const which = Number(handle.dataset.handle);
  let start = null;
  handle.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    event.preventDefault();
    handle.focus();
    handle.setPointerCapture(event.pointerId);
    handle.classList.add("dragging");
    start = { y: event.clientY, sizes: FACTORY_BOXES.map((id) => byId(id).getBoundingClientRect().height) };
  });
  handle.addEventListener("pointermove", (event) => {
    if (start) moveFactoryHandle(which, event.clientY - start.y, start.sizes);
  });
  const stop = () => {
    start = null;
    handle.classList.remove("dragging");
  };
  handle.addEventListener("pointerup", stop);
  handle.addEventListener("pointercancel", stop);
  handle.addEventListener("keydown", (event) => {
    if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
    event.preventDefault();
    moveFactoryHandle(which, event.key === "ArrowUp" ? -HANDLE_STEP : HANDLE_STEP);
  });
  handle.addEventListener("dblclick", () => {
    factoryBoxes = null;
    applyFactoryBoxes();
  });
}

// ---- Runs / history view ----------------------------------------------------------------------

// The items that landed, with how long each took and what it spent, then the latest items that
// left a worker and how.
function renderRuns() {
  const body = byId("runs-body");
  const board = data.board;
  const status = data.status;
  if (!board || !status) {
    body.replaceChildren(emptyLine("No repositories yet. Use Repositories to add a checkout."));
    return;
  }
  const now = Date.now();
  const ago = (ms) => (ms != null ? `${V.duration(now - ms)} ago` : "-");
  const out = status.out.map((exit) => {
    const item = data.items.find((i) => i.repo === ui.repo && i.number === exit.number);
    return openRow(exit.number, ui.repo, [
      titleCell(exit.title),
      el("td", {}, statusEl(V.outcomeState(exit.outcome, item?.status))),
      numCell(ago(exit.ts_ms)),
    ]);
  });
  const landed = board.done.map((card) => openRow(card.number, ui.repo, [
    titleCell(card.title),
    numCell(card.took_ms != null ? V.duration(card.took_ms) : "-"),
    numCell(V.usd(card.cost_usd)),
    numCell(V.tokens(card.tokens)),
    numCell(ago(card.landed_ms)),
  ]));
  const landedHead = board.done_total > board.done.length ? `Landed (newest ${board.done.length} of ${board.done_total})` : `Landed (${board.done_total})`;
  redraw(
    body,
    el("h3", {}, "Left a worker"),
    out.length
      ? dataTable("Left a worker", [["Item"], ["Title", "title"], ["Outcome"], ["Ended", "num"]], out)
      : emptyLine("Items whose run left a worker, and how it ended, appear here."),
    el("h3", {}, landedHead),
    landed.length
      ? dataTable("Landed", [["Item"], ["Title", "title"], ["Took", "num"], ["Cost", "num"], ["Tokens", "num"], ["Landed", "num"]], landed)
      : emptyLine("Items that landed appear here, with how long each took and what it spent."),
  );
}

// ---- A card's detail ------------------------------------------------------------------------

function itemKey(item) {
  return `${item.repo}#${item.number}`;
}

// Check a field when the person leaves it, once they have typed in it (or it already shows an
// error): `check` returns its message, "" when the value is fine.
function checkOnLeave(control, check) {
  control.addEventListener("input", () => {
    control.dataset.touched = "true";
  });
  control.addEventListener("blur", () => {
    if (control.dataset.touched || control.getAttribute("aria-invalid")) setFieldError(control, check());
  });
}

const ANSWER_EMPTY = "Pick an option or write an answer: it is what Paja does next with the item.";

// The Question tab of an item that needs the person: the question first (Mestari's brief, else
// the raw question), then its options with the recommended one marked, then the answer field.
// The modal's Send answer and requeue sends what the field holds.
function questionPanel(item) {
  const parts = [
    el("p", { className: "explain" }, "Paja needs your decision before it goes on with this item. Mestari looked at it first: read what it found, pick an option or write your own answer, then Send answer and requeue."),
  ];
  if (!item.open) parts.push(el("p", { className: "muted" }, "Its issue is closed."));
  const last = (item.answers || []).at(-1);
  if (last && last.by === "arbiter") parts.push(el("p", { className: "sub" }, `answered by arbiter: ${last.answer}`));
  const brief = V.briefSections(item);
  if (brief) {
    for (const s of brief.sections) parts.push(el("h3", {}, s.head), el("div", { className: "question" }, s.text));
    if (item.note) {
      parts.push(fold(`raw-${itemKey(item)}`, "Show the raw question", [el("div", { className: "question" }, item.note)]));
    }
    if (brief.options.length) parts.push(optionsField(item, brief));
  } else if (item.note) {
    parts.push(el("div", { className: "question" }, item.note));
  }
  parts.push(answerField(item));
  return parts;
}

// The brief's options as a radio group: picking one puts its words in the answer field, where
// the person can still edit them. The recommended one is marked, with Mestari's reason.
function optionsField(item, brief) {
  const key = itemKey(item);
  const answer = drafts.get(key) ?? "";
  const rows = brief.options.map((o, i) => {
    const radio = el("input", { type: "radio", name: `options-${key}`, id: `option-${i}`, "data-focus": `option-${i}` });
    radio.checked = answer === o.text;
    radio.disabled = answering.has(key);
    radio.addEventListener("change", () => {
      drafts.set(key, o.text);
      const text = byId("answer-text");
      text.value = o.text;
      setFieldError(text, "");
    });
    const words = [el("span", {}, o.text)];
    if (o.recommended) {
      words.push(el("span", { className: "recommended" }, "recommended"));
      if (brief.why) words.push(el("span", { className: "field-helper" }, brief.why));
    }
    return el("div", { className: o.recommended ? "option recommended-row" : "option" }, [radio, el("label", { for: `option-${i}` }, words)]);
  });
  return el("fieldset", { className: "options" }, [el("legend", { className: "field-label" }, "Options"), ...rows]);
}

function answerField(item) {
  const key = itemKey(item);
  const text = el("textarea", { rows: "5", placeholder: "Your own answer", "data-focus": "answer" });
  text.value = drafts.get(key) ?? "";
  text.disabled = answering.has(key);
  text.addEventListener("input", () => {
    drafts.set(key, text.value);
    for (const radio of byId("card-body").querySelectorAll("input[type=radio]")) {
      radio.checked = radio.nextElementSibling.firstChild.textContent === text.value;
    }
  });
  checkOnLeave(text, () => (text.value.trim() ? "" : ANSWER_EMPTY));
  return field("answer-text", "Answer", text, `Send answer and requeue records it and puts #${item.number} back in the queue. From a terminal: paja work answer ${item.number} "<your answer>"`);
}

// The modal's Send answer and requeue: the answer field is checked first.
byId("card-send").addEventListener("click", () => {
  const item = cardItem();
  const text = byId("answer-text");
  if (!item || !text || !checkFields([[text, text.value.trim() ? "" : ANSWER_EMPTY]])) return;
  V.busy(byId("card-send"), "Sending…", () => sendAnswer(item, text.value));
});

// The Talk tab: the talk with Mestari about the item, each exchange with a "Use this answer"
// button on the answer Mestari offers, which puts it in the answer field, and a field to ask or
// give a direction. Each message is one short, read-only agent call, so its cost is shown.
function talkPanel(item) {
  const key = itemKey(item);
  const parts = [
    el("p", { className: "explain" }, "Ask about the item, or say what Paja should do and Mestari writes the answer for you to confirm."),
  ];
  const lines = V.talkLines(item);
  if (lines.length) {
    parts.push(el("ul", { className: "talk" }, lines.map((t, i) => {
      const row = [
        el("div", { className: "said" }, ["You: ", t.said]),
        el("div", { className: "reply" }, [`Mestari: ${t.reply}`, t.cost ? el("span", { className: "muted" }, ` (${t.cost})`) : ""]),
      ];
      if (t.answer) {
        const use = el("button", { type: "button", className: "ghost", "data-focus": `use-${i}` }, "Use this answer");
        use.disabled = answering.has(key);
        use.addEventListener("click", () => {
          drafts.set(key, t.answer);
          showCardTab("question");
          byId("answer-text")?.focus();
        });
        row.push(el("div", { className: "line offered" }, [el("span", { className: "grow" }, ["Answer: ", t.answer]), use]));
      }
      return el("li", {}, row);
    })));
  } else {
    parts.push(emptyLine("What you and Mestari say about the item appears here."));
  }
  const text = el("textarea", { rows: "3", placeholder: "Ask Mestari, or say what Paja should do", "data-focus": "talk" });
  text.value = talkDrafts.get(key) ?? "";
  // Kept as sent while Mestari replies, so the reply answers what the field shows.
  text.disabled = talking.has(key);
  text.addEventListener("input", () => talkDrafts.set(key, text.value));
  const ask = el("button", { type: "button", className: "secondary", "data-focus": "ask" }, talking.has(key) ? "Mestari is thinking…" : "Ask Mestari");
  ask.disabled = talking.has(key);
  ask.addEventListener("click", () => {
    if (checkFields([[text, text.value.trim() ? "" : "Write a question or a direction for Mestari first."]])) sendTalk(item, text.value);
  });
  parts.push(
    field("talk-text", "To Mestari", text, `From a terminal: paja work discuss ${item.number} "<question or direction>"`),
    el("div", { className: "actions" }, [ask]),
  );
  return parts;
}

// Send `text` to Mestari about the item; the reply arrives with the next refresh of the item.
async function sendTalk(item, text) {
  const key = itemKey(item);
  if (talking.has(key)) return;
  talking.add(key);
  renderDetail(true);
  const result = await invoke("work_discuss", { repo: item.repo, number: item.number, text }).catch((err) => ({ error: String(err) }));
  talking.delete(key);
  if (result && result.error) {
    cardError(item, `Mestari didn't reply about #${item.number}: ${result.error}`);
    renderDetail(true);
    return;
  }
  cardError(item, "");
  if (talkDrafts.get(key) === text) talkDrafts.delete(key);
  // Forced: a refresh skips redrawing while a field has focus, and the reply should show now.
  refresh().then(() => renderDetail(true)).catch(showError);
}

// A failure about `item` as the inline error of its open modal; "" clears it. An item whose
// modal is no longer open has nowhere to show it, so the page's error notification says it.
function cardError(item, text) {
  const open = byId("card").open && ui.card === item.number && (ui.cardRepo ?? ui.repo) === item.repo;
  if (open) inlineError(byId("card-error"), text);
  else if (text) showError(text);
}

// Send `text` as the item's answer, the answer's controls disabled meanwhile, so a second press
// can't answer an item that is no longer waiting; true when it was recorded.
async function sendAnswer(item, text) {
  const key = itemKey(item);
  // A refresh can redraw the controls while the answer is on its way; the set outlives it.
  if (answering.has(key)) return false;
  answering.add(key);
  renderDetail(true);
  const result = await invoke("work_answer", { repo: item.repo, number: item.number, text }).catch((err) => ({ error: String(err) }));
  answering.delete(key);
  if (result && result.error) {
    cardError(item, `The answer to #${item.number} wasn't sent: ${result.error}`);
    renderDetail(true);
    return false;
  }
  cardError(item, "");
  drafts.delete(key);
  toast("success", "Answer sent", `#${item.number} goes back to the queue.`);
  // The card stays open: the next refresh shows the item back in the queue.
  refresh().then(() => renderDetail(true)).catch(showError);
  return true;
}

// ---- The card dialog: an item's whole title, what it asks of the person and its run ----------

// What the open card's run view last read, so a refresh shows it until the new read arrives.
let lastRun = null;

// The repository a card belongs to: the one the card was opened from (every repository's cards
// are on the board when the filter is on all of them), else the picked one.
// The tab shown first: an item that needs the person opens on its question.
function openCard(number, repo) {
  const changed = ui.card !== number || ui.cardRepo !== (repo ?? ui.repo);
  ui.card = number;
  ui.cardRepo = repo ?? ui.repo;
  if (changed) {
    lastRun = null;
    ui.cardTab = null;
    inlineError(byId("card-error"), "");
  }
  renderDetail(true);
  openModal(byId("card"), byId("card-tabs").querySelector("[aria-selected=true]"));
}

byId("card").addEventListener("close", () => {
  ui.card = null;
  ui.cardRepo = null;
  inlineError(byId("card-error"), "");
});
byId("card-close").addEventListener("click", () => byId("card").close());

function cardItem() {
  const repo = ui.cardRepo ?? ui.repo;
  return data.items.find((i) => i.repo === repo && i.number === ui.card);
}

function showCardTab(tab) {
  ui.cardTab = tab;
  renderDetail(true);
  byId("card-body").scrollTop = 0;
}

// The tabs (Carbon's tabs): one tab stop, the open tab; Left and Right move between them, Home
// and End to the first and last, and the tab moved to opens.
function renderCardTabs(tabs) {
  const box = byId("card-tabs");
  box.replaceChildren(...tabs.map((t) => {
    const open = t.key === ui.cardTab;
    const tab = el("button", {
      type: "button", className: open ? "ghost tab active" : "ghost tab", role: "tab", id: `tab-${t.key}`,
      "aria-selected": String(open), "aria-controls": "card-body", tabindex: open ? "0" : "-1", "data-focus": `tab-${t.key}`,
    }, t.label);
    tab.addEventListener("click", () => showCardTab(t.key));
    return tab;
  }));
  box.onkeydown = (event) => {
    const at = tabs.findIndex((t) => t.key === ui.cardTab);
    const to = { ArrowLeft: at - 1, ArrowRight: at + 1, Home: 0, End: tabs.length - 1 }[event.key];
    if (to === undefined) return;
    event.preventDefault();
    showCardTab(tabs[(to + tabs.length) % tabs.length].key);
    byId(`tab-${ui.cardTab}`).focus();
  };
}

// A card's detail as the system's large modal: the item's tag and whole title as its title, its
// sections as tabs (`V.detailTabs`), and Close, with Send answer and requeue on the Question
// tab, in its button row. A refresh draws it again, keeping where it was scrolled and giving the
// focus back to the control that had it; it leaves it alone while a field in it has the focus or
// the person has text selected in it.
function renderDetail(force) {
  const dialog = byId("card");
  const body = byId("card-body");
  if (ui.card == null || (!dialog.open && !force)) return;
  const focused = dialog.contains(document.activeElement) ? document.activeElement : null;
  if (!force && (focused?.matches("input, textarea, select") || selectedIn(dialog))) return;
  const number = ui.card;
  const repo = ui.cardRepo ?? ui.repo;
  const item = cardItem();
  const tag = tagLink(number, item?.url ?? `https://github.com/${repo}/issues/${number}`);
  tag.dataset.focus = "card-tag";
  byId("card-title").replaceChildren(
    tag,
    el("span", { className: "modal-title-text" }, item ? item.title : ""),
  );
  const tabs = V.detailTabs(item);
  if (!tabs.some((t) => t.key === ui.cardTab)) ui.cardTab = tabs[0].key;
  renderCardTabs(tabs);
  body.setAttribute("role", "tabpanel");
  body.setAttribute("aria-labelledby", `tab-${ui.cardTab}`);
  const panel = cardPanel(ui.cardTab, item, number, repo);
  if (force) body.replaceChildren(...panel);
  else redraw(body, ...panel);
  const send = byId("card-send");
  send.hidden = ui.cardTab !== "question";
  send.disabled = !!item && answering.has(itemKey(item));
  const again = focused?.dataset.focus;
  if (again && !dialog.contains(focused)) dialog.querySelector(`[data-focus="${CSS.escape(again)}"]`)?.focus();
  // A control that went (Send answer and requeue once the item is back in the queue) leaves the
  // focus on the open tab, never outside the modal.
  if (dialog.open && !dialog.contains(document.activeElement)) byId(`tab-${ui.cardTab}`)?.focus();
}

function cardPanel(tab, item, number, repo) {
  if (tab === "question") return questionPanel(item);
  if (tab === "talk") return talkPanel(item);
  if (tab === "record") return [recordPanel(number, repo)];
  const card = V.boardColumns(data.board)
    .flatMap((c) => [...c.cards, ...c.closed])
    .find((c) => c.number === number && (c.repo ?? repo) === repo);
  return [...(card ? [stageBar(card.stages)] : []), ...runPanel(number, repo)];
}

// The item's run record as Paja publishes it, read-only: plain text, set with `textContent`, so
// nothing in it is read as HTML. Shown even when `.paja/open` turns publishing off. The open
// card keeps one box, which a refresh reads into again, so the record doesn't blink back to
// "Reading" or lose where it was scrolled; its text is set only when it changed.
let recordBox = null;

function recordPanel(number, repo) {
  const key = `${repo}#${number}`;
  if (recordBox?.dataset.item !== key) {
    recordBox = el("pre", { className: "record muted", "data-item": key, "data-keep": "record" });
    recordBox.textContent = "Reading the run record...";
  }
  const box = recordBox;
  const show = (shown) => {
    if (ui.card !== number || (ui.cardRepo ?? ui.repo) !== repo) return;
    const { text, kind } = V.recordText(shown);
    // A failed read is the Error text component, not the record's own box.
    box.className = kind === "error" ? "error" : `record ${kind}`;
    if (box.textContent !== text && !selectedIn(box)) box.textContent = text;
  };
  invoke("work_record", { repo, number })
    .then(show)
    .catch((err) => show({ error: messageOf(err) }));
  return box;
}

function stepName(step) {
  const who = step.reviewer ? `${step.role} (reviewer ${step.reviewer})` : step.role;
  return step.model ? `${who} on ${step.model}` : who;
}

function spent(step) {
  const parts = [];
  if (step.input_tokens != null) {
    const read = (step.input_tokens ?? 0) + (step.cache_read_input_tokens ?? 0) + (step.cache_creation_input_tokens ?? 0);
    parts.push(`${V.tokens(read)} tokens in, ${V.tokens(step.output_tokens ?? 0)} out`);
  }
  if (step.cost_usd != null) parts.push(V.usd(step.cost_usd));
  if (step.num_turns != null) parts.push(`${step.num_turns} turns`);
  if (step.duration_ms != null) parts.push(V.duration(step.duration_ms));
  return parts.length ? parts.join(", ") : "spend unknown";
}

function runPanel(number, repo) {
  const box = el("div", { className: "run" });
  if (lastRun) box.replaceChildren(...runParts(lastRun));
  else box.append(el("p", { className: "muted" }, "Reading the run..."));
  invoke("work_run", { repo, number })
    .then((run) => {
      if (run && run.error) throw new Error(run.error);
      if (ui.card !== number || (ui.cardRepo ?? ui.repo) !== repo) return;
      lastRun = run;
      box.replaceChildren(...runParts(run));
    })
    .catch((err) => box.replaceChildren(el("p", { className: "error" }, `error: ${messageOf(err)}`)));
  return [box];
}

function runParts(run) {
  if (!run) return [el("p", { className: "muted" }, "No run has started this item yet.")];
  const parts = [];
  if (run.state === "interrupted") {
    parts.push(el("p", {}, [statusEl("stopped"), " Interrupted: no paja run is working on it now. Start paja run in its checkout to go on from here."]));
  }
  if (run.state === "claimed") {
    parts.push(el("p", { className: "muted" }, "Claimed by hand since its last run, so paja run leaves it alone. Set it back to queued for a run to take it."));
    return parts;
  }
  // An interrupted run's step isn't running, so it gets no clock.
  const now = !run.step ? []
    : run.state !== "running" ? [`, stopped in ${stepName(run.step)}`]
    : [`, ${stepName(run.step)} for `, clock(run.step.started_ms)];
  parts.push(el("p", {}, [el("strong", {}, `Round ${run.round} of ${run.max_rounds}`), ...now]));
  if (run.env) parts.push(el("p", { className: "muted" }, `Environment ${run.env.name}: ${run.env.path} (${run.env.branch})`));
  if (run.pr) {
    const link = el("a", { href: run.pr }, run.pr);
    link.addEventListener("click", (event) => {
      event.preventDefault();
      openUrl(run.pr);
    });
    parts.push(el("p", {}, ["Pull request ", link]));
  }
  for (const round of run.rounds) {
    const steps = round.steps.map((s) => el("li", {}, `${stepName({ ...s, role: s.role ?? s.step })}: ${spent(s)}`));
    parts.push(el("div", { className: "round" }, [
      el("div", {}, [el("strong", {}, `Round ${round.round}`), " ", statusEl(V.roundState(round.verdict)), round.detail ? ` - ${round.detail}` : ""]),
      el("ul", {}, steps),
    ]));
  }
  return parts;
}

// ---- Activity ---------------------------------------------------------------------------------

// The events, newest last, kept scrolled to the end unless the person scrolled up.
const EVENT_COLUMNS = [["Time", "num"], ["Part"], ["What"], ["Item"], ["Detail", "title"]];

function renderActivity() {
  const box = byId("activity-lines");
  const stuck = box.scrollTop + box.clientHeight >= box.scrollHeight - 8;
  // A row takes the focus, which shows its whole detail; a redraw gives it back to the same event.
  const rows = V.activityLines(data.events).map((line) =>
    el("tr", { tabindex: "0", "data-focus": JSON.stringify([line.ts_ms, line.part, line.number, line.detail]) }, [
      numCell(new Date(line.ts_ms).toLocaleTimeString()),
      el("td", { className: "part" }, line.part),
      el("td", {}, line.state ? statusEl(line.state) : line.what),
      el("td", {}, line.number != null ? tagText(line.number) : ""),
      titleCell(line.detail),
    ]),
  );
  const drawn = redraw(box, rows.length
    ? dataTable("Events", EVENT_COLUMNS, rows)
    : emptyLine("What the factory and its runs do appears here as it happens: admissions, steps, rounds, landings."));
  if (drawn && stuck) box.scrollTop = box.scrollHeight;
}

// ---- Clocks -----------------------------------------------------------------------------------

setInterval(() => {
  for (const node of document.querySelectorAll(".clock")) {
    node.textContent = V.duration(Date.now() - Number(node.dataset.since));
  }
}, 1000);

// ---- Dialogs ----------------------------------------------------------------------------------

function dialogOpen() {
  return !!document.querySelector("dialog[open]");
}

// Set while Claude writes a spec: New work stays open until the spec comes back.
let drafting = false;

byId("filing").addEventListener("cancel", (event) => {
  if (drafting) event.preventDefault();
});

// A danger action asks once: `ask` is `{ title, text, verb }`, the text naming what is lost and
// `verb` the danger button's label, the action's own. True when the person confirmed; Cancel,
// Escape or a click outside is false. Cancel has the focus, so Enter alone confirms nothing.
function askDanger(ask) {
  const dialog = byId("ask");
  if (dialog.open) return Promise.resolve(false);
  byId("ask-title").textContent = ask.title;
  byId("ask-text").textContent = ask.text;
  byId("ask-go").textContent = ask.verb;
  dialog.returnValue = "";
  return new Promise((resolve) => {
    dialog.addEventListener("close", () => resolve(dialog.returnValue === "go"), { once: true });
    openModal(dialog, byId("ask-cancel"));
  });
}

byId("ask-cancel").addEventListener("click", () => byId("ask").close());
byId("ask-go").addEventListener("click", () => byId("ask").close("go"));

// Enter activates a dialog's primary button, the one showing, unless the key is for a button,
// link, list or text area that has the focus (a text area takes it as a new line). Escape is the
// dialog's own: it closes it, as Cancel does.
for (const dialog of document.querySelectorAll("dialog")) {
  dialog.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey || event.isComposing) return;
    if (event.target.closest?.("button, a, select, textarea, input[type=radio]")) return;
    const primary = [...dialog.querySelectorAll("button.primary")].find((b) => b.getClientRects().length > 0);
    if (!primary) return;
    event.preventDefault();
    if (!primary.disabled) primary.click();
  });
}

// Escape (the dialog's own) or a click outside closes a dialog; the close prompt only closes on
// Escape or its Cancel.
for (const id of ["filing", "card", "ask"]) {
  const dialog = byId(id);
  onOverlayClick(dialog, () => {
    if (id === "filing" && drafting) return;
    dialog.close();
  });
}

// New work, in two steps shown as the progress indicator: write (the fields, Write spec and
// Review), then confirm (the issue as it will be filed, Back to edit and File issue). Closing
// loses nothing: the fields keep what was typed until the issue is filed.
const FILING_STEPS = { edit: { box: "file-edit", step: "step-write", buttons: ["file-draft", "file-review"] }, confirm: { box: "file-confirm", step: "step-confirm", buttons: ["file-back", "file-send"] } };

function showFiling(shown) {
  for (const [name, s] of Object.entries(FILING_STEPS)) {
    const open = name === shown;
    byId(s.box).hidden = !open;
    for (const id of s.buttons) byId(id).hidden = !open;
    const step = byId(s.step);
    step.classList.toggle("current", open);
    step.classList.toggle("complete", shown === "confirm" && name === "edit");
    if (open) step.setAttribute("aria-current", "step");
    else step.removeAttribute("aria-current");
  }
}

function filingForm() {
  return { repo: byId("file-repo").value, title: byId("file-title").value, body: byId("file-body").value };
}

// Check New work's fields for `step` (`review` or `draft`); the first refused takes the focus.
function checkFiling(step) {
  const errors = V.newWorkErrors(filingForm(), step);
  return checkFields([[byId("file-repo"), errors.repo ?? ""], [byId("file-title"), errors.title ?? ""]]);
}

function openNewWork() {
  const select = byId("file-repo");
  const chosen = select.value || ui.repo;
  select.replaceChildren(...(data.names ?? []).map((r) => el("option", { value: r }, r)));
  if ((data.names ?? []).includes(chosen)) select.value = chosen;
  inlineError(byId("file-error"), "");
  showFiling("edit");
  openModal(byId("filing"), byId("file-title"));
}

byId("new-work").addEventListener("click", openNewWork);
byId("file-cancel").addEventListener("click", () => byId("filing").close());
checkOnLeave(byId("file-title"), () => V.newWorkErrors(filingForm(), "review").title ?? "");
byId("file-repo").addEventListener("change", () => setFieldError(byId("file-repo"), ""));

byId("file-review").addEventListener("click", () => {
  if (!checkFiling("review")) return;
  byId("confirm-repo").textContent = byId("file-repo").value;
  byId("confirm-title").textContent = byId("file-title").value;
  byId("confirm-body").textContent = byId("file-body").value || "(no body)";
  showFiling("confirm");
  byId("file-send").focus();
});

byId("file-back").addEventListener("click", () => {
  showFiling("edit");
  byId("file-title").focus();
});

// "Write spec": Claude turns the words in the form into a spec issue, which replaces them for
// the person to edit. Nothing is filed until they review it and press "File issue".
byId("file-draft").addEventListener("click", async () => {
  if (drafting || !checkFiling("draft")) return;
  // A spec still in the form is written again from the person's words quoted at its end, as
  // they stand now, so an edit to those words counts and the spec isn't quoted inside itself.
  const asked = V.askedFor(byId("file-body").value);
  const again = asked !== null;
  const text = again ? asked : [byId("file-title").value.trim(), byId("file-body").value.trim()].filter(Boolean).join("\n\n");
  // The form is locked while Claude writes, so the draft never overwrites words typed meanwhile.
  const locked = ["file-review", "file-cancel", "file-x", "file-repo", "file-title", "file-body"];
  for (const id of locked) byId(id).disabled = true;
  drafting = true;
  const repo = byId("file-repo").value;
  const status = byId("file-drafting");
  status.textContent = again
    ? "Writing the spec again from your words under \"Asked for as\"; edits to the spec above them are replaced. This takes a minute or two."
    : "Writing the spec: Claude is reading the repository, which takes a minute or two.";
  status.hidden = false;
  inlineError(byId("file-error"), "");
  const drafted = await V.busy(byId("file-draft"), "Writing…", () =>
    invoke("work_draft", { repo, text }).catch((err) => ({ error: String(err) })));
  for (const id of locked) byId(id).disabled = false;
  drafting = false;
  status.hidden = true;
  if (drafted && !drafted.error && byId("file-repo").value !== repo) {
    drafted.error = `the spec was written for ${repo}, and the form now names ${byId("file-repo").value}; pick ${repo} and press Write spec again`;
  }
  if (drafted && drafted.error) {
    // The person's words stay in the form.
    inlineError(byId("file-error"), `The spec wasn't written: ${drafted.error}`);
    byId("file-draft").focus();
    return;
  }
  byId("file-title").value = drafted.title;
  byId("file-body").value = drafted.body;
  setFieldError(byId("file-title"), "");
  byId("file-title").focus();
  toast("success", "Spec written", "Check it, edit what is off, then Review.");
});

byId("file-send").addEventListener("click", async () => {
  const filed = await V.busy(byId("file-send"), "Filing…", () =>
    invoke("work_file", filingForm()).catch((err) => ({ error: String(err) })));
  if (filed === undefined) return;
  if (filed && filed.error) {
    // The text stays in the form, to fix and send again; the error stays where it happened.
    inlineError(byId("file-error"), `The issue wasn't filed: ${filed.error}`);
    return;
  }
  // Filed: the modal closes on an empty form, and a toast names the issue and links to it.
  const filedAs = V.filedNotice(byId("file-title").value, filed.url);
  inlineError(byId("file-error"), "");
  byId("file-title").value = "";
  byId("file-body").value = "";
  delete byId("file-title").dataset.touched;
  showFiling("edit");
  byId("filing").close();
  toast("success", "Issue filed", filedAs.text, filedAs.url);
});

// Repositories and the runs Desk starts in them: one row each, its name, checkout and state on
// top with its actions, then what the person may want to read, folded: the last check's lines and
// the end of the run's output.

// What a repository's last action left, by repository: `{ error }` when it failed, `{ check }`
// (`paja run --check`'s report) after Check. Gone when another action works.
const repoNotes = new Map();

function repoActions(repo) {
  const buttons = [];
  // Each button is drawn again by every refresh while the page is open; its key keeps a copy busy.
  // `run(button)` makes the call through `busyKeyed` and returns its reply, undefined when it
  // made none.
  const act = (label, kind, run) => {
    const button = busyKey(el("button", { type: "button", className: kind }, label), `repo ${repo.repo} ${label}`);
    button.addEventListener("click", async () => {
      const result = await run(button);
      if (result === undefined) return;
      if (result && result.error) repoNotes.set(repo.repo, { error: result.error });
      else if (result && result.checks) repoNotes.set(repo.repo, { check: result });
      else repoNotes.delete(repo.repo);
      const setting = V.settingUpNotice(repo.repo, result);
      if (setting) toast("info", setting.title, setting.text);
      refresh().catch(showError);
    });
    buttons.push(button);
  };
  const calling = (doing, call) => (button) => busyKeyed(button, doing, () => call().catch((err) => ({ error: String(err) })));
  const runs = repo.runs || {};
  if (runs.desk) {
    if (!runs.stopping) act("Stop after this step", "ghost", (button) => stopRun(button, repo.repo, false, busyKeyed));
    act("Stop now", "danger", (button) => stopRun(button, repo.repo, true, busyKeyed));
  } else if (!runs.terminal && repo.checkout) {
    act("Run one item", "ghost", calling("Starting…", () => invoke("run_start", { repo: repo.repo, every: false })));
    act("Keep running", "ghost", calling("Starting…", () => invoke("run_start", { repo: repo.repo, every: true })));
  }
  if (repo.checkout) act("Check", "ghost", calling("Checking…", () => invoke("repo_check", { repo: repo.repo })));
  // Remove takes a stale repository (deleted, or left behind by a rename Paja couldn't see) off
  // the list and the board. It asks once, and isn't offered while a run goes there.
  if (!runs.desk && !runs.terminal) {
    act("Remove", "danger", async (button) => {
      const asked = { title: `Remove ${repo.repo}?`, text: "It leaves the repository list and the board. Nothing on GitHub or on disk changes and its history stays; add its folder again to bring it back.", verb: "Remove" };
      if (!(await askDanger(asked))) return undefined;
      const removed = await calling("Removing…", () => invoke("repo_remove", { repo: repo.repo }))(button);
      if (removed && !removed.error) toast("success", "Repository removed", `${repo.repo} is off the list.`);
      return removed;
    });
  }
  return buttons;
}

function repoRow(repo) {
  const runs = repo.runs || {};
  const note = repoNotes.get(repo.repo) ?? {};
  const shown = V.repoState(runs, note.check ?? null, runs.desk ? new Date(runs.started_ms).toLocaleTimeString() : "");
  const children = [
    el("div", { className: "repo-head" }, [
      el("div", { className: "repo-name" }, [el("strong", {}, repo.repo), statusEl(shown.state)]),
      el("div", { className: "actions" }, repoActions(repo)),
    ]),
    repo.checkout
      ? el("div", { className: "repo-path mono" }, repo.checkout)
      : el("div", { className: "repo-path" }, "Checkout unknown: add its folder under Add a repository."),
    ...(repo.checkout_error ? [el("div", { className: "repo-line" }, "Not confirmed with gh: " + repo.checkout_error)] : []),
    ...(shown.line ? [el("div", { className: "repo-line" }, shown.line)] : []),
  ];
  if (note.error) {
    const box = el("div", { className: "inline-errors" });
    inlineError(box, `error: ${note.error}`, false);
    box.querySelector("button").addEventListener("click", () => repoNotes.delete(repo.repo));
    children.push(box);
  }
  // Keyed by the outcome too, so a failed check opens it even after a passing one was closed.
  if (note.check) {
    children.push(fold(`repo-check ${repo.repo} ${note.check.ok ? "ok" : "failed"}`, "Check details", [el("pre", { className: "output" }, checkText(note.check))], !note.check.ok));
  }
  if (runs.output) {
    children.push(fold(`repo-log ${repo.repo}`, "Show log", [el("pre", { className: "output", "data-keep": `repo-log ${repo.repo}` }, runs.output)]));
  }
  return el("li", {}, children);
}

// One line per check: its outcome, part, name and detail, with its fix.
function checkText(report) {
  return report.checks
    .map((c) => `${c.status === "ok" ? "ok  " : c.status === "warning" ? "warn" : "fail"} ${(c.part ?? "").padEnd(7)} ${c.name}: ${c.detail}${c.fix ? ` (${c.fix})` : ""}`)
    .join("\n");
}

// A project New project made that isn't one of the repositories yet. Not on GitHub: Connect to
// GitHub puts its folder in Add a repository's field and moves to the GitHub repository's, so Add
// connects it and adds it. Connected but not added: its button puts the folder there and moves to
// Add.
function unconnectedRow(made) {
  const shown = V.unconnectedProject(made);
  const connect = el("button", { type: "button", className: "ghost", "data-focus": `project ${made.dir}` }, shown.action);
  connect.addEventListener("click", () => {
    const path = byId("repo-path");
    path.value = made.dir;
    setFieldError(path, "");
    if (made.connected) byId("repo-remote").value = "";
    byId(made.connected ? "repo-add" : "repo-remote").focus();
  });
  return el("li", {}, [
    el("div", { className: "repo-head" }, [
      el("div", { className: "repo-name" }, [el("strong", {}, made.name), labelTag(shown.tag)]),
      el("div", { className: "actions" }, [connect]),
    ]),
    el("div", { className: "repo-path mono" }, made.dir),
    el("div", { className: "repo-line" }, shown.line),
  ]);
}

function renderRepoList() {
  redraw(byId("repo-list"), ...(data.unconnected || []).map(unconnectedRow), ...data.repos.map(repoRow));
}

// Enter in the path field is Add, the page's primary.
byId("repo-path").addEventListener("keydown", (event) => {
  if (event.key !== "Enter" || event.isComposing) return;
  event.preventDefault();
  if (!byId("repo-add").disabled) byId("repo-add").click();
});

const PATH_EMPTY = "Give the folder of a repository's checkout.";
checkOnLeave(byId("repo-path"), () => (byId("repo-path").value.trim() ? "" : PATH_EMPTY));

// Enter in the GitHub repository field is Add too.
byId("repo-remote").addEventListener("keydown", (event) => {
  if (event.key !== "Enter" || event.isComposing) return;
  event.preventDefault();
  if (!byId("repo-add").disabled) byId("repo-add").click();
});

// Add: a repository added is a toast; Paja's refusal is the page's inline error, over the field.
// With a GitHub repository given, the folder is connected to it first (`repo_connect`).
byId("repo-add").addEventListener("click", async () => {
  const input = byId("repo-path");
  const remote = byId("repo-remote");
  const path = input.value.trim();
  const repository = remote.value.trim();
  if (!checkFields([[input, path ? "" : PATH_EMPTY]])) return;
  const result = await V.busy(byId("repo-add"), repository ? "Connecting…" : "Adding…", () =>
    invoke(repository ? "repo_connect" : "repo_add", repository ? { path, repository } : { path }).catch((err) => ({ error: String(err) })));
  if (result === undefined) return;
  if (result && result.error) {
    inlineError(byId("repo-error"), `${path} wasn't ${repository ? "connected" : "added"}: ${result.error}`);
    return;
  }
  if (result.add_error) {
    inlineError(byId("repo-error"), `${path} was connected to ${result.connected.repo} but not added: ${result.add_error}. Add it again without the GitHub repository.`);
    remote.value = "";
    return;
  }
  inlineError(byId("repo-error"), "");
  for (const field of [input, remote]) {
    field.value = "";
    delete field.dataset.touched;
  }
  const added = repository ? V.connectedNotice(path, result) : V.addedNotice(path, result);
  toast("success", added.title, added.text);
  refresh().catch(showError);
});

// ---- Settings ---------------------------------------------------------------------------------

// Paja's settings (`settings`), one field each, grouped; Save sends what changed (`settings_set`).
let settingsShown = null;

function settingInput(setting) {
  if (setting.kind === "choice") {
    const select = el("select", { "data-key": setting.key }, setting.options.map((o) => el("option", { value: o }, o)));
    select.value = setting.value || setting.fallback;
    return select;
  }
  // Numbers are typed as text, so a typo reaches the check instead of reading as empty.
  const props = { "data-key": setting.key, type: "text", placeholder: setting.placeholder };
  if (setting.kind === "number") Object.assign(props, { inputmode: "numeric", className: "number" });
  const input = el("input", props);
  input.value = setting.value;
  return input;
}

// A setting as a field: its label, its control, and under it what decides while it is empty and
// what it does. A number is checked when the person leaves it.
function settingField(setting) {
  const control = settingInput(setting);
  const label = setting.unit ? `${setting.label} (${setting.unit})` : setting.label;
  const box = field(`setting-${setting.key}`, label, control, [setting.unset, setting.about].filter(Boolean).join(" "));
  if (setting.kind === "number") {
    checkOnLeave(control, () => V.settingErrors(settingsShown, { [setting.key]: control.value })[setting.key] ?? "");
  }
  return box;
}

// The settings under one heading per group (`V.settingGroups`).
function renderSettings(report) {
  settingsShown = report;
  byId("settings-fields").replaceChildren(...V.settingGroups(report).map((g) =>
    el("section", { className: "form-group" }, [el("h3", { className: "form-heading" }, g.group), ...g.fields.map(settingField)])));
}

function settingsError(text) {
  inlineError(byId("settings-error"), text);
}

// The chosen repository's models (`models`) and the Kaava they are shown against: what the
// page shows, and what Save compares the model rows with.
let modelsShown = null;
let modelsKaava = null;

// The models, under their heading, as a table with one row per role: the role, its model, its
// effort (each a select named for the role), and what the role does. An effort refused shows its
// message under that row's effort.
function renderModels(models) {
  modelsShown = models;
  const box = byId("settings-models");
  if (!models || models.error) {
    const shown = [];
    if (models?.error) {
      const error = el("div", { className: "inline-errors" });
      inlineError(error, `The models can't be read: ${models.error}`);
      shown.push(el("h3", { className: "form-heading" }, "Models"), error);
    }
    box.replaceChildren(...shown);
    return;
  }
  const efforts = ["", ...(models.efforts || [])];
  const rows = V.modelRows(models, modelsKaava).map((row) => {
    const model = el("select", { id: `model-${row.role}`, "data-role": row.role, "data-part": "model", "aria-label": `Model for ${row.role}` },
      V.modelOptions(models, row).map((o) => el("option", { value: o.value }, o.label)));
    model.value = row.model;
    const effort = el("select", {
      id: `effort-${row.role}`, "data-role": row.role, "data-part": "effort", "aria-label": `Effort for ${row.role}`,
      "aria-describedby": `effort-${row.role}-error`,
    }, efforts.map((e) => el("option", { value: e }, e || "default effort")));
    effort.value = row.effort;
    for (const select of [model, effort]) select.addEventListener("change", () => setFieldError(effort, modelErrors()[row.role] ?? ""));
    return el("tr", {}, [
      el("th", { scope: "row" }, row.role),
      el("td", {}, model),
      el("td", {}, el("div", { className: "field" }, [effort, el("p", { className: "field-error", id: `effort-${row.role}-error`, "aria-live": "polite" })])),
      titleCell(row.about),
    ]);
  });
  box.replaceChildren(
    el("h3", { className: "form-heading" }, `Models for ${models.repo}`),
    dataTable(`Models for ${models.repo}`, [["Role"], ["Model"], ["Effort"], ["What it does", "title"]], rows),
  );
}

// What the model rows hold now, by role: `{ model, effort }`.
function pickedModels() {
  const picked = {};
  for (const input of byId("settings-models").querySelectorAll("[data-role]")) {
    picked[input.dataset.role] = { ...picked[input.dataset.role], [input.dataset.part]: input.value };
  }
  return picked;
}

function modelErrors() {
  return modelsShown && !modelsShown.error ? V.modelErrors(modelsShown, pickedModels()) : {};
}

async function loadModels() {
  const repo = ui.repo;
  if (!repo) {
    modelsKaava = null;
    renderModels(null);
    return;
  }
  const [models, read] = await Promise.all([
    invoke("models", { repo }).catch((err) => ({ error: String(err) })),
    invoke("kaava", { repo }).catch((err) => ({ error: String(err) })),
  ]);
  modelsKaava = read && !read.error ? read : null;
  renderModels(models);
}

async function openSettings() {
  settingsError("");
  const report = await invoke("settings").catch((err) => ({ error: String(err) }));
  if (report.error) {
    byId("settings-fields").replaceChildren();
    settingsError(`The settings can't be read: ${report.error}`);
  } else renderSettings(report);
  await loadModels();
}

// Save checks every field first: each refused one shows its message under it, and the first
// takes the focus. A model row's effort with no model is refused the same way.
function checkSettings(entered) {
  const errors = V.settingErrors(settingsShown, entered);
  const models = modelErrors();
  return checkFields([
    ...[...byId("settings-fields").querySelectorAll("[data-key]")].map((input) => [input, errors[input.dataset.key] ?? ""]),
    ...[...byId("settings-models").querySelectorAll("[data-part=effort]")].map((input) => [input, models[input.dataset.role] ?? ""]),
  ]);
}

byId("settings-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  // Enter in a field submits too: a save on its way is not sent twice.
  if (byId("settings-save").disabled) return;
  const entered = {};
  for (const input of byId("settings-fields").querySelectorAll("[data-key]")) entered[input.dataset.key] = input.value;
  if (!checkSettings(entered)) return;
  const changes = V.settingsChanges(settingsShown, entered);
  const modelChanges = modelsShown && !modelsShown.error ? V.modelChanges(modelsShown, pickedModels()) : [];
  if (!changes.length && !modelChanges.length) {
    toast("info", "Nothing to save", "Every field is as it was.");
    return;
  }
  // One at a time: a value Paja refuses stops there, with its reason, and the rest stay as typed.
  await V.busy(byId("settings-save"), "Saving…", async () => {
    for (const change of changes) {
      const report = await invoke("settings_set", change).catch((err) => ({ error: String(err) }));
      if (report.error) {
        settingsError(`Not saved: ${report.error}`);
        return;
      }
      settingsShown = report;
    }
    for (const change of modelChanges) {
      const report = await invoke("models_set", { repo: modelsShown.repo, ...change }).catch((err) => ({ error: String(err) }));
      if (report.error) {
        settingsError(`Not saved: ${report.error}`);
        return;
      }
      modelsShown = report;
    }
    settingsError("");
    renderSettings(settingsShown);
    // The spend box shows the usage windows against these limits.
    limits = settingsShown;
    kaava.at = 0;
    kaava.staleAt = Date.now();
    renderSide();
    if (modelChanges.length) {
      // Kaava names each role's model: read it again.
      kaava.at = 0;
      kaava.staleAt = Date.now();
      refreshKaava();
      await loadModels();
    }
    // Everything saved: the toast says when the change applies.
    toast(
      "success",
      "Settings saved",
      "A changed model applies from the next agent a run starts. A changed limit applies from the next build and releases a pause Paja made on a usage limit (not one Claude Code itself hit). Check for work every applies to the next run Paja starts.",
    );
  });
});

// Closing while Desk's runs are going asks what happens to them.
// Cancel has the focus, so Enter alone closes nothing and stops nothing.
listen("paja://close-asked", (event) => {
  byId("closing-repos").textContent = (event.payload || []).join(", ");
  inlineError(byId("closing-error"), "");
  openModal(byId("closing"), byId("close-cancel"));
});
byId("close-leave").addEventListener("click", () =>
  invoke("close_desk", { stop: false }).catch((err) => inlineError(byId("closing-error"), `Paja didn't close: ${messageOf(err)}`)));
// Desk waits for its runs to end (ending a stuck one after the grace period) before it closes.
const CLOSING_BUTTONS = ["close-leave", "close-stop", "close-cancel", "close-x"];
byId("close-stop").addEventListener("click", () => {
  for (const id of CLOSING_BUTTONS) byId(id).disabled = true;
  byId("close-stop").textContent = "Stopping the runs…";
  byId("closing-status").hidden = false;
  inlineError(byId("closing-error"), "");
  invoke("close_desk", { stop: true }).catch((err) => {
    for (const id of CLOSING_BUTTONS) byId(id).disabled = false;
    byId("close-stop").textContent = "Stop them now and close";
    byId("closing-status").hidden = true;
    inlineError(byId("closing-error"), `The runs weren't stopped: ${messageOf(err)}`);
    byId("close-stop").focus();
  });
});
byId("close-cancel").addEventListener("click", () => byId("closing").close());
// Escape is Cancel, so it does nothing while Cancel can't be used: the runs are being stopped.
byId("closing").addEventListener("cancel", (event) => {
  if (byId("close-cancel").disabled) event.preventDefault();
});

// ---- Keyboard ---------------------------------------------------------------------------------

// b, f, e, s: the board, factory, events and settings pages, n: new work, +: add a worker, y: the
// first item that needs you (Escape closes a card or a dialog itself). None of them does anything
// while a text box has focus or a dialog is open.
const VIEW_KEYS = { b: "board", f: "factory", e: "events", s: "settings" };
document.addEventListener("keydown", (event) => {
  if (event.ctrlKey || event.metaKey || event.altKey) return;
  const typing = event.target.matches?.("input, textarea, select, [contenteditable]");
  if (typing || dialogOpen()) return;
  if (VIEW_KEYS[event.key]) {
    event.preventDefault();
    showView(VIEW_KEYS[event.key]);
  } else if (event.key === "n") {
    event.preventDefault();
    openNewWork();
  } else if (event.key === "+") changeWorkers(1, document.querySelector(".add-worker"));
  else if (event.key === "y") showHeld();
});

// ---- About and start --------------------------------------------------------------------------

// Desk's version and the `paja` it found, with a warning when they differ.
async function showAbout() {
  const about = await invoke("about");
  if (about.error) throw new Error(about.error);
  const pajaText = about.paja ? `paja ${about.paja} (${about.paja_path})` : "no paja found next to this app or on PATH";
  byId("about").textContent = `Paja ${about.desk} · ${pajaText}`;
  if (!about.paja) {
    versionsText = "Paja found no paja program. Install paja, or reinstall the Paja app, whose installer includes it, so runs and the plugin work.";
  } else if (!about.matches) {
    versionsText = `This app is ${about.desk} but paja is ${about.paja}. Install the same release of both.`;
  }
  paintNotifications();
}

// ---- Side panel -------------------------------------------------------------------------------

// Whether the side panel is folded: the one choice Desk remembers across restarts, in the
// webview's local storage. It is how the window looks, not Paja's state, so it is never in the
// event log; storage that can't be read or written leaves the panel open.
const SIDE_KEY = "paja-desk.side-panel";

function foldSide(folded) {
  document.body.classList.toggle("side-folded", folded);
  const toggle = byId("side-toggle");
  const label = folded ? "Show the side panel" : "Hide the side panel";
  toggle.textContent = folded ? "«" : "»";
  toggle.setAttribute("aria-label", label);
  toggle.title = label;
  toggle.setAttribute("aria-expanded", String(!folded));
  byId("side-body").hidden = folded;
}

byId("side-toggle").addEventListener("click", () => {
  const folded = !document.body.classList.contains("side-folded");
  foldSide(folded);
  try {
    localStorage.setItem(SIDE_KEY, folded ? "folded" : "open");
  } catch {
    // Not remembered; the panel still folds for this window.
  }
});

try {
  foldSide(localStorage.getItem(SIDE_KEY) === "folded");
} catch {
  foldSide(false);
}

listen("paja://events-changed", () => refresh().catch(showError));
setInterval(() => refresh().catch(showError), REFRESH_EVERY_MS);
showAbout().catch(showError);
readLimits();
refresh().catch(showError);
