// New project (docs/design/desk.md, Modal): Mestari's planning interview from Repositories, in four
// steps shown as the progress indicator: Start (`paja project start`: name, folder, what is built,
// a spec, preferences), Plan (each round's questions, `paja project answer`), Review plan (`paja
// project make` with a note sends it back, without one makes it) and Create (the project being
// made, its progress lines, then Connect to GitHub, `paja init --connect`, which files the plan's
// issues and adds it under Repositories). The interview lives in the event log, so New project
// reopens at the step and round recorded there (`new_project_open`). It uses desk.js's helpers
// (`byId`, `el`, `invoke`, `listen`, `fold`, fields, modals, toasts); what to show is view.js's.
"use strict";

// New project as shown: the step, whether a call to the core runs, the interview (as `paja
// project show` prints it), the last `new_project_check` reply, what Make project made and its
// failure, the connected repository (`repo_connect`'s `connected`), and the interview the person
// left with Start another project (its name), which reopening then doesn't go back to.
const project = { step: "start", running: false, busy: null, since: 0, interview: null, checked: { errors: {} }, report: null, failure: null, connected: null, left: null };

// The Start step's fields, checked when left and on Start planning.
const PROJECT_FIELDS = ["name", "folder", "about", "spec"];

function projectForm() {
  return Object.fromEntries([...PROJECT_FIELDS, "prefer"].map((key) => [key, byId(`project-${key}`).value]));
}

// Ask the core what it would refuse in the Start step now; the helper text under the folder
// names where the project goes. The reply is kept for the fields' checks.
async function checkProject() {
  const form = projectForm();
  const checked = await invoke("new_project_check", { name: form.name, folder: form.folder, spec: form.spec }).catch((err) => ({ error: String(err) }));
  project.checked = checked && !checked.error ? checked : { errors: {} };
  byId("project-folder-helper").textContent = V.projectTarget(project.checked);
  return project.checked;
}

// The footer's buttons a call to the core runs from, by `projectView`'s keys.
const PROJECT_BUTTONS = { start: "project-go", rest: "project-rest", send: "project-send", sendBack: "project-send-back", make: "project-make" };

// While a call runs, an info notification with a spinner says what Mestari is doing and, every
// second, how long it has run; the time is left out of what a screen reader announces.
function drawWorking(working) {
  const box = byId("project-working");
  if (!working) {
    box.replaceChildren();
    return;
  }
  const elapsed = ` · ${V.duration(Date.now() - project.since)}`;
  const shown = box.querySelector(".notification-elapsed");
  if (shown && box.dataset.title === working.title) {
    shown.textContent = elapsed;
    return;
  }
  box.dataset.title = working.title;
  box.replaceChildren(el("div", { className: "notification notification-info" }, [
    el("span", { className: "inline-loading-spinner", "aria-hidden": "true" }),
    el("span", { className: "notification-title" }, working.title),
    el("span", { className: "notification-text" }, [working.text, el("span", { className: "notification-elapsed", "aria-hidden": "true" }, elapsed)]),
  ]));
}

// Show the step New project is at: its part of the body, the progress indicator, and its buttons.
function showProject() {
  const shown = V.projectView(project);
  for (const step of ["start", "plan", "review", "create"]) byId(`project-${step}`).hidden = shown.step !== step;
  for (const [step, state] of Object.entries(V.projectSteps(shown.step))) {
    const node = byId(`project-step-${step}`);
    node.classList.toggle("current", state === "current");
    node.classList.toggle("complete", state === "complete");
    if (state === "current") node.setAttribute("aria-current", "step");
    else node.removeAttribute("aria-current");
  }
  byId("project-another-part").hidden = project.running || !["plan", "review"].includes(shown.step);
  byId("project-cancel").hidden = !shown.cancel;
  byId("project-cancel").textContent = project.running ? "Close" : "Cancel";
  for (const [key, id] of Object.entries(PROJECT_BUTTONS)) {
    const button = byId(id);
    button.dataset.idle ??= button.textContent;
    // The pressed button gives its place to the inline loading, which says it works.
    button.hidden = !shown[key] || shown.busyButton === key;
    button.disabled = project.running;
    button.textContent = key === "send" ? shown.sendLabel : button.dataset.idle;
  }
  byId("project-loading").hidden = !shown.busyButton;
  byId("project-loading-label").textContent = shown.busyLabel;
  for (const part of ["project-start", "project-plan", "project-review"]) {
    for (const control of byId(part).querySelectorAll("input, textarea, select, button")) control.disabled = project.running;
  }
  drawWorking(shown.working);
  byId("project-back").hidden = !shown.back;
  byId("project-done").hidden = !shown.done;
  byId("project-result").hidden = !project.report;
  byId("project-connect-part").hidden = !!project.connected;
}

// Open New project at the step the log records, unless a call runs or a project was just made
// (then as it stands), with the folder offered from the newest checkout on Start.
async function openNewProject() {
  if (!project.running && !project.report) await reopenProject();
  showProject();
  openModal(byId("project"), project.step === "start" ? byId("project-name") : undefined);
  if (project.step !== "start") return;
  const checked = await checkProject();
  const folder = byId("project-folder");
  if (!folder.value.trim() && checked.suggested_folder) {
    folder.value = checked.suggested_folder;
    await checkProject();
  }
}

// The interview the log holds, and the step it is at; the one the person left for another
// stays left until another is started.
async function reopenProject() {
  const opened = await invoke("new_project_open").catch((err) => ({ error: String(err) }));
  inlineError(byId("project-error"), opened.error ? `New project couldn't read the interview: ${opened.error}` : "");
  if (opened.error) return;
  const interview = opened.interview?.name === project.left ? null : opened.interview;
  showInterview(interview);
}

// Show `interview` (null for none) at its step, drawn from it.
function showInterview(interview) {
  project.interview = interview;
  project.failure = null;
  project.step = V.projectStepOf(interview);
  if (project.step === "plan") drawPlan();
  if (project.step === "review") drawReview();
  showProject();
}

// Run `call`, a call to the core started by the button for `busy` (`projectView`'s
// `PROJECT_BUSY` keys), listing the progress lines it sends as they come: while it runs the
// button gives its place to the inline loading (`#project-loading`), the step's fields are
// locked, Close shows, and a notification says what Mestari is doing and for how long. Its reply, or `{error}`.
async function runStep(busy, call) {
  Object.assign(project, { running: true, busy, since: Date.now() });
  byId("project-lines").replaceChildren();
  const pressed = document.activeElement;
  showProject();
  // The pressed button is gone now; the focus waits on Close instead of the page.
  if (pressed?.disabled || pressed?.hidden) byId("project-cancel").focus();
  const tick = setInterval(() => drawWorking(V.projectView(project).working), 1000);
  let stop = null;
  try {
    stop = await listen("paja://init-progress", (event) =>
      byId("project-lines").append(el("li", {}, String(event.payload))));
    return await call().catch((err) => ({ error: String(err) }));
  } catch (err) {
    return { error: String(err) };
  } finally {
    clearInterval(tick);
    stop?.();
    Object.assign(project, { running: false, busy: null });
  }
}

// What a call for interview `name` answered: the next step drawn, or the core's error above it.
// A failed step the core recorded anyway (the interview stopped) shows the interview as the log
// now holds it, so Go on is there. Closed while it ran, a toast says it.
async function answered(result, failed, name) {
  const open = byId("project").open;
  if (result.error) {
    const opened = await invoke("new_project_open").catch((err) => ({ error: String(err) }));
    const now = V.projectAfterFailure(opened, name, project.interview);
    // On Start the interview left for this one is left for good: this one is the log's newest.
    if (now) {
      showInterview(now);
      project.left = null;
    }
    inlineError(byId("project-error"), `${failed}: ${result.error}`);
    if (!open) showError(`${failed}: ${result.error}`);
    showProject();
    return;
  }
  inlineError(byId("project-error"), "");
  byId("project-lines").replaceChildren();
  showInterview(result);
  if (!open) toast("success", "New project", `Mestari is done with this step of ${result.name}: open New project to go on.`);
  else focusStep();
}

// The focus on the step's first control.
function focusStep() {
  const first = { start: byId("project-name"), plan: document.querySelector("#project-questions input:checked"), review: byId("project-note") }[project.step];
  first?.focus();
}

// ---- Start ------------------------------------------------------------------------------------

// The core refuses a name, a folder or a spec as the person types; an empty field is said when
// they leave it.
let projectTyping = null;
for (const key of ["name", "folder", "spec"]) {
  byId(`project-${key}`).addEventListener("input", () => {
    clearTimeout(projectTyping);
    projectTyping = setTimeout(async () => {
      const checked = await checkProject();
      for (const k of ["name", "folder", "spec"]) {
        const control = byId(`project-${k}`);
        if (control.value.trim() || control.getAttribute("aria-invalid")) setFieldError(control, control.value.trim() ? checked.errors?.[k] ?? "" : "");
      }
    }, 250);
  });
}
for (const key of PROJECT_FIELDS) {
  checkOnLeave(byId(`project-${key}`), () => V.projectErrors(projectForm(), project.checked)[key] ?? "");
}

// Start planning: the interview starts and Mestari prepares its first round.
byId("project-go").addEventListener("click", async () => {
  if (project.running) return;
  const checked = await checkProject();
  const form = projectForm();
  const errors = V.projectErrors(form, checked);
  if (!checkFields(PROJECT_FIELDS.map((key) => [byId(`project-${key}`), errors[key] ?? ""]))) return;
  inlineError(byId("project-error"), "");
  const result = await runStep("start", () => invoke("new_project_start", { name: form.name, folder: form.folder, about: form.about, spec: form.spec, prefer: form.prefer }));
  if (!result.error) project.left = null;
  await answered(result, `Planning ${form.name.trim()} didn't start`, form.name.trim());
});

// ---- Plan -------------------------------------------------------------------------------------

// The round: what the spec answered, folded, each changeable; then each question, its options
// as selectable tiles with Mestari's recommendation picked, and a field for an own answer. After
// a step that stopped, what Go on does.
function drawPlan() {
  const interview = project.interview;
  const asking = interview?.state === "asking";
  const answers = V.specAnswers(interview);
  byId("project-spec-answers").replaceChildren(...(answers.length
    ? [fold(`project-spec ${interview.name}`, `Answered from your spec (${answers.length})`, answers.map((a, i) => specAnswerField(a, i, asking)))]
    : []));
  byId("project-round").textContent = asking ? `Round ${interview.round.number}` : "";
  byId("project-round").hidden = !asking;
  byId("project-questions").replaceChildren(...(asking
    ? interview.round.questions.map(questionGroup)
    : [el("div", { className: "notification notification-warning", role: "status" }, [
      el("span", { className: "notification-title" }, "Mestari stopped"),
      el("span", { className: "notification-text" }, "Mestari's last step of this interview didn't finish, so nothing waits for your answers. Go on runs it again."),
    ])]));
  markTiles();
}

// One answer the spec gave: its answer and the line it came from, and while a round is open a
// field to put it your way.
function specAnswerField(answer, i, changeable) {
  const id = `project-change-${i}`;
  const from = `From your spec: “${answer.quote}”${answer.changed ? " You changed it." : ""}`;
  if (!changeable) return el("div", { className: "field" }, [el("p", { className: "field-label" }, `${answer.title}: ${answer.answer}`), el("p", { className: "field-helper" }, from)]);
  return el("div", { className: "field" }, [
    el("label", { className: "field-label", for: id }, `${answer.title}: ${answer.answer}`),
    el("input", { id, type: "text", "data-spec": answer.id, placeholder: "Your answer instead", "aria-describedby": `${id}-helper` }),
    el("p", { id: `${id}-helper`, className: "field-helper" }, `${from} Leave it empty to keep it.`),
  ]);
}

// A question of the round: its options as selectable tiles, Mestari's recommendation picked and
// tagged, then Your own answer, whose field picks it as the person types.
function questionGroup(question, i) {
  const name = `project-q-${i}`;
  const tiles = V.questionTiles(question).map((tile) => {
    const radio = el("input", { type: "radio", name, value: tile.key });
    radio.checked = tile.recommended;
    radio.addEventListener("change", markTiles);
    const title = [tile.text, ...(tile.recommended ? [" ", el("span", { className: "label-tag" }, "Recommended")] : [])];
    const lines = [el("span", { className: "tile-title" }, title)];
    if (tile.key === "own") lines.push(el("span", { className: "tile-note" }, "Write it in the field below."));
    return el("label", { className: "tile-select" }, [radio, el("span", { className: "tile-body" }, lines)]);
  });
  const own = `project-own-${i}`;
  const input = el("input", { id: own, type: "text", "aria-describedby": `${own}-error` });
  input.addEventListener("input", () => {
    if (!input.value.trim()) return;
    document.querySelector(`input[name="${name}"][value="own"]`).checked = true;
    markTiles();
  });
  return el("div", {}, [
    el("fieldset", { className: "tile-group" }, [
      el("legend", { className: "field-label" }, question.title),
      ...(question.body ? [el("p", { className: "field-helper" }, question.body)] : []),
      ...tiles,
    ]),
    el("div", { className: "field" }, [
      el("label", { className: "field-label", for: own }, "Your own answer"),
      input,
      el("p", { id: `${own}-error`, className: "field-error", "aria-live": "polite" }),
    ]),
  ]);
}

// Mark the picked tile of each question.
function markTiles() {
  for (const tile of document.querySelectorAll("#project-questions .tile-select")) tile.classList.toggle("selected", tile.querySelector("input").checked);
}

// The round's form as picked and typed: `{ picks, own, changed }` by question and spec answer id.
function planForm() {
  const picks = {};
  const own = {};
  (project.interview?.round?.questions || []).forEach((q, i) => {
    const picked = document.querySelector(`input[name="project-q-${i}"]:checked`);
    if (picked) picks[q.id] = picked.value;
    own[q.id] = byId(`project-own-${i}`)?.value ?? "";
  });
  const changed = {};
  for (const input of document.querySelectorAll("#project-spec-answers input[data-spec]")) changed[input.dataset.spec] = input.value;
  return { picks, own, changed };
}

// Send answers (with `rest`, Use your recommendations for the rest): the round's answers, then
// Mestari's next round, or the plan.
async function sendAnswers(rest) {
  if (project.running) return;
  const interview = project.interview;
  const { answers, errors } = V.roundAnswers(interview, planForm(), rest);
  const questions = interview?.round?.questions || [];
  if (!checkFields(questions.map((q, i) => [byId(`project-own-${i}`), errors[q.id] ?? ""]))) return;
  inlineError(byId("project-error"), "");
  const busy = interview?.state === "stopped" ? "goOn" : rest ? "rest" : "send";
  const result = await runStep(busy, () => invoke("new_project_answer", { name: interview.name, answers }));
  await answered(result, "Mestari didn't take the answers", interview.name);
}

byId("project-send").addEventListener("click", () => sendAnswers(false));
byId("project-rest").addEventListener("click", () => sendAnswers(true));

// ---- Review plan ------------------------------------------------------------------------------

// The plan as Mestari wrote it, section by section.
function drawReview() {
  const rows = V.planSections(project.interview?.plan).flatMap((section) => [
    el("dt", {}, section.title),
    el("dd", {}, section.items.map((item) => el("div", {}, [item.text, ...(item.note ? [el("div", { className: "muted" }, item.note)] : [])]))),
  ]);
  byId("project-plan-sections").replaceChildren(el("dl", { className: "confirm-list" }, rows));
  byId("project-note").value = "";
  setFieldError(byId("project-note"), "");
}

// Send back: the note goes to Mestari, who writes the plan again; nothing is made.
byId("project-send-back").addEventListener("click", async () => {
  if (project.running) return;
  const note = byId("project-note");
  if (!checkFields([[note, note.value.trim() ? "" : "Say what to change in the plan, then send it back."]])) return;
  inlineError(byId("project-error"), "");
  const name = project.interview.name;
  const result = await runStep("sendBack", () => invoke("new_project_make", { name, note: note.value }));
  await answered(result.error ? result : result.interview, "Mestari didn't revise the plan", name);
});

// Start another project: New project goes back to an empty Start, and reopening doesn't return
// to this interview until another is started.
byId("project-another").addEventListener("click", () => {
  project.left = project.interview?.name ?? null;
  inlineError(byId("project-error"), "");
  showInterview(null);
  byId("project-name").focus();
});

// ---- Create -----------------------------------------------------------------------------------

// Make project: the planned project made in its folder, its progress lines listed as they come,
// then the result (or the failure, in the core's words).
byId("project-make").addEventListener("click", async () => {
  if (project.running) return;
  const name = project.interview.name;
  inlineError(byId("project-error"), "");
  Object.assign(project, { step: "create", report: null, failure: null, connected: null });
  const result = await runStep("make", () => invoke("new_project_make", { name, note: null }));
  const open = byId("project").open;
  if (result.error) {
    project.failure = result;
    inlineError(byId("project-error"), `${name} wasn't made: ${result.error}`);
    if (!open) showError(`New project ${name} wasn't made: ${result.error}`);
  } else {
    project.interview = result.interview;
    project.report = result.project;
    drawProjectReport();
    if (!open) toast("success", "Project made", `${name} is ready in ${result.project.directory}; connect it to GitHub from Repositories' Add`);
  }
  showProject();
  if (open) (project.report ? byId("project-remote") : byId("project-back")).focus();
});

function drawProjectReport() {
  const rows = V.projectResult(project.report, project.connected).flatMap(([label, text, url]) => {
    let value = text;
    if (url) {
      // The repository shows its URL; each of the plan's issues its title.
      const link = el("a", { href: url }, label === "Repository" ? url : text);
      link.addEventListener("click", (event) => {
        event.preventDefault();
        openUrl(url);
      });
      value = link;
    }
    return [el("dt", {}, label), el("dd", {}, value)];
  });
  byId("project-report").replaceChildren(...rows);
}

// Back after a failure: the plan again.
byId("project-back").addEventListener("click", () => {
  inlineError(byId("project-error"), "");
  byId("project-lines").replaceChildren();
  showInterview(project.interview);
});

// Pick `repo` in the header's switcher, as if the person had.
function selectRepo(repo) {
  ui.repo = repo;
  ui.all = false;
  refresh().catch(showError);
}

// Connect: the project to the GitHub repository the person created, which files the plan's
// issues, then added under Repositories and picked; the issues filed are listed with their links.
byId("project-connect").addEventListener("click", async () => {
  const directory = project.report?.directory;
  if (!directory) return;
  const input = byId("project-remote");
  if (!checkFields([[input, V.remoteError(input.value)]])) return;
  const result = await V.busy(byId("project-connect"), "Connecting…", () =>
    invoke("repo_connect", { path: directory, repository: input.value.trim() }).catch((err) => ({ error: String(err) })));
  if (result === undefined) return;
  // Closed (Done) while it connected: the modal was reset, so say how it went in a toast.
  if (!byId("project").open || project.report?.directory !== directory) {
    if (result.error) showError(`${directory} wasn't connected: ${result.error}`);
    else if (result.add_error) showError(`${directory} was connected to ${result.connected.repo} but not added: ${result.add_error}. Add it under Repositories.`);
    else {
      const notice = V.connectedNotice(directory, result);
      toast("success", notice.title, notice.text);
      selectRepo(result.connected.repo);
    }
    return;
  }
  if (result.error) {
    inlineError(byId("project-connect-error"), `The project wasn't connected: ${result.error}`);
    return;
  }
  inlineError(byId("project-connect-error"), "");
  project.connected = result.connected;
  drawProjectReport();
  showProject();
  if (result.add_error) inlineError(byId("project-added-error"), `${result.connected.repo} was connected but not added to Desk: ${result.add_error}. Add ${directory} under Repositories.`);
  else selectRepo(result.connected.repo);
  byId("project-done").focus();
});

// Enter in the repository field is Connect, not the modal's Done.
byId("project-remote").addEventListener("keydown", (event) => {
  if (event.key !== "Enter" || event.isComposing) return;
  event.preventDefault();
  event.stopPropagation();
  byId("project-connect").click();
});

// Put New project back to an empty Start, once a project was made.
function resetProject() {
  Object.assign(project, { step: "start", running: false, interview: null, report: null, failure: null, connected: null, left: null });
  for (const id of ["project-name", "project-about", "project-spec", "project-prefer", "project-note", "project-remote"]) {
    byId(id).value = "";
    delete byId(id).dataset.touched;
    setFieldError(byId(id), "");
  }
  byId("project-lines").replaceChildren();
  for (const id of ["project-error", "project-connect-error", "project-added-error"]) inlineError(byId(id), "");
}

byId("project-done").addEventListener("click", () => {
  resetProject();
  byId("project").close();
});

// Closing while the project is being made asks once: making it goes on either way. Closing
// while Mestari prepares a round or the plan loses nothing: the log keeps it, and the reply
// still comes.
async function leaveProject() {
  const go = await askDanger({
    title: "Close New project?",
    text: "The project is still being made, and closing doesn't stop it: it goes on in its folder. Its progress and any error are only shown here; connect it to GitHub later from Repositories' Add.",
    verb: "Close anyway",
  });
  if (go) byId("project").close();
}

const making = () => project.running && project.step === "create";

byId("project").addEventListener("cancel", (event) => {
  if (!making()) return;
  event.preventDefault();
  leaveProject();
});
byId("project").addEventListener("click", (event) => {
  const dialog = byId("project");
  if (event.target !== dialog) return;
  const box = dialog.getBoundingClientRect();
  const inside = event.clientX >= box.left && event.clientX <= box.right && event.clientY >= box.top && event.clientY <= box.bottom;
  if (inside) return;
  if (making()) leaveProject();
  else dialog.close();
});
// Closed once a project was made: it is done with, so the next New project starts empty (one
// not connected yet is connected from Repositories' Add).
byId("project").addEventListener("close", () => {
  if (!project.running && project.report) resetProject();
});

byId("project-cancel").addEventListener("click", () => {
  if (making()) leaveProject();
  else byId("project").close();
});

byId("new-project").addEventListener("click", () => openNewProject().catch(showError));
