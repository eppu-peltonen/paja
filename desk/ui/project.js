// New project (docs/design/desk.md, Modal): `paja init --recommend` and `paja init --new` from
// Repositories, in three steps shown as the progress indicator: describe it (name, folder, what
// is built), pick a stack from the core's recommendations, then create it, a local git project,
// with its progress lines. On the result it can be connected to the GitHub repository the person
// created (`paja init --connect`), which adds it under Repositories, and then take a first issue. It uses desk.js's helpers
// (`byId`, `el`, `invoke`, `listen`, fields, modals, toasts); what to show is view.js's.
"use strict";

// The project being made: the step shown, whether `new_project_create` runs, the core's
// recommendations, the last `new_project_check` reply, the create call's result, and the
// connected repository (`repo_connect`'s `connected`).
const project = { step: "describe", running: false, found: null, checked: { errors: {} }, report: null, failure: null, connected: null };

// The fields of the describe step, checked when left and on Recommend a stack.
const PROJECT_FIELDS = ["name", "folder", "building"];

function projectForm() {
  return {
    name: byId("project-name").value,
    folder: byId("project-folder").value,
    building: byId("project-building").value,
    prefer: byId("project-prefer").value,
    picked: document.querySelector("input[name=project-stack]:checked")?.value ?? "0",
    other: byId("project-other").value,
  };
}

// Ask the core what it would refuse in the form now; the helper text under the folder names
// where the project goes. The reply is kept for the warning and the steps' checks.
async function checkProject() {
  const form = projectForm();
  const stack = form.picked === "other" ? form.other : "";
  const checked = await invoke("new_project_check", { name: form.name, folder: form.folder, stack }).catch((err) => ({ error: String(err) }));
  project.checked = checked && !checked.error ? checked : { errors: {} };
  byId("project-folder-helper").textContent = V.projectTarget(project.checked);
  return project.checked;
}

// Show the step `state` is at: its part of the body, the progress indicator, and its buttons.
function showProject() {
  const shown = V.projectView(project);
  byId("project-describe").hidden = shown.step !== "describe";
  byId("project-stack").hidden = shown.step !== "stack";
  byId("project-create").hidden = shown.step !== "create";
  for (const [step, state] of Object.entries(V.projectSteps(shown.step))) {
    const node = byId(`project-step-${step}`);
    node.classList.toggle("current", state === "current");
    node.classList.toggle("complete", state === "complete");
    if (state === "current") node.setAttribute("aria-current", "step");
    else node.removeAttribute("aria-current");
  }
  byId("project-cancel").hidden = !shown.cancel;
  byId("project-cancel").textContent = project.running ? "Close" : "Cancel";
  byId("project-back").hidden = !shown.back;
  byId("project-recommend").hidden = !shown.recommend;
  byId("project-create-go").hidden = !shown.create;
  byId("project-done").hidden = !shown.done;
  byId("project-result").hidden = !project.report;
  byId("project-connect-part").hidden = !!project.connected;
  byId("project-issue").hidden = !project.connected;
}

// Open New project at the step it was left on, with the fields as they were (a running or
// finished creation as it stands), and the folder offered from the newest checkout.
async function openNewProject() {
  showProject();
  openModal(byId("project"), project.step === "describe" ? byId("project-name") : undefined);
  const checked = await checkProject();
  const folder = byId("project-folder");
  if (!folder.value.trim() && checked.suggested_folder) {
    folder.value = checked.suggested_folder;
    await checkProject();
  }
}

// Put New project back to an empty describe step, once a project was made or given up.
function resetProject() {
  Object.assign(project, { step: "describe", running: false, found: null, report: null, failure: null, connected: null });
  for (const id of ["project-name", "project-building", "project-prefer", "project-other", "project-remote", "project-issue-title", "project-issue-body", "project-issue-path"]) {
    byId(id).value = "";
    delete byId(id).dataset.touched;
    setFieldError(byId(id), "");
  }
  byId("project-lines").replaceChildren();
  inlineError(byId("project-error"), "");
  inlineError(byId("project-connect-error"), "");
  inlineError(byId("project-issue-error"), "");
}

// The core refuses a name or folder as the person types; an empty field is said when they leave it.
let projectTyping = null;
for (const key of ["name", "folder"]) {
  const control = byId(`project-${key}`);
  control.addEventListener("input", () => {
    clearTimeout(projectTyping);
    projectTyping = setTimeout(async () => {
      const checked = await checkProject();
      for (const k of ["name", "folder"]) {
        const value = byId(`project-${k}`).value.trim();
        if (value || byId(`project-${k}`).getAttribute("aria-invalid")) setFieldError(byId(`project-${k}`), value ? checked.errors?.[k] ?? "" : "");
      }
    }, 250);
  });
}
for (const key of PROJECT_FIELDS) {
  checkOnLeave(byId(`project-${key}`), () => V.projectErrors(projectForm(), project.checked, "describe")[key] ?? "");
}

// Recommend a stack: the core's recommendations for what is built, as tiles to pick from.
byId("project-recommend").addEventListener("click", async () => {
  const checked = await checkProject();
  const form = projectForm();
  const errors = V.projectErrors(form, checked, "describe");
  if (!checkFields(PROJECT_FIELDS.map((key) => [byId(`project-${key}`), errors[key] ?? ""]))) return;
  inlineError(byId("project-error"), "");
  const found = await V.busy(byId("project-recommend"), "Recommending…", () =>
    invoke("new_project_recommend", { building: form.building, prefer: form.prefer }).catch((err) => ({ error: String(err) })));
  if (found === undefined) return;
  if (found.error) {
    inlineError(byId("project-error"), `No stack was recommended: ${found.error}`);
    return;
  }
  project.found = found;
  drawStackTiles();
  project.step = "stack";
  showProject();
  document.querySelector("input[name=project-stack]")?.focus();
});

// The recommendations as selectable tiles, best first and the first picked, then Another
// stack; the agent's questions above them.
function drawStackTiles() {
  const questions = project.found?.questions || [];
  byId("project-questions").replaceChildren(...(questions.length
    ? [el("div", { className: "notification notification-info" }, [
      el("span", { className: "notification-title" }, "It would help to know"),
      el("span", { className: "notification-text" }, `${questions.join(" ")} Go back to add it to the description and recommend again.`),
    ])]
    : []));
  const tiles = V.stackTiles(project.found).map((tile, i) => {
    const radio = el("input", { type: "radio", name: "project-stack", value: tile.key });
    radio.checked = i === 0;
    radio.addEventListener("change", () => pickStack());
    const title = tile.key === "other" ? "Another stack" : tile.stack;
    const lines = [el("span", { className: "tile-title" }, [title, ...(tile.skeleton ? [" ", el("span", { className: "label-tag" }, tile.skeleton)] : [])])];
    if (tile.why) lines.push(el("span", { className: "tile-note" }, tile.key === "other" ? tile.why : `Why: ${tile.why}`));
    if (tile.tradeoffs) lines.push(el("span", { className: "tile-note" }, `Trade-offs: ${tile.tradeoffs}`));
    return el("label", { className: "tile-select" }, [radio, el("span", { className: "tile-body" }, lines)]);
  });
  const group = byId("project-options");
  group.replaceChildren(group.querySelector("legend"), ...tiles);
  pickStack();
}

// A tile was picked (or Another stack typed in): mark it, and warn when its skeleton is generated.
async function pickStack() {
  for (const tile of document.querySelectorAll(".tile-select")) tile.classList.toggle("selected", tile.querySelector("input").checked);
  const form = projectForm();
  const checked = form.picked === "other" ? await checkProject() : project.checked;
  const warning = V.generatedWarning(V.chosenStack(project.found, form.picked, form.other, checked));
  byId("project-generated").replaceChildren(...(warning
    ? [el("div", { className: "notification notification-warning", role: "status" }, [
      el("span", { className: "notification-title" }, "Generated skeleton"),
      el("span", { className: "notification-text" }, warning),
    ])]
    : []));
}

let projectStackTyping = null;
byId("project-other").addEventListener("input", () => {
  const other = document.querySelector("input[name=project-stack][value=other]");
  if (other && byId("project-other").value.trim()) other.checked = true;
  clearTimeout(projectStackTyping);
  projectStackTyping = setTimeout(pickStack, 250);
});

byId("project-back").addEventListener("click", () => {
  project.failure = null;
  inlineError(byId("project-error"), "");
  project.step = project.step === "create" ? "stack" : "describe";
  showProject();
  (project.step === "stack" ? document.querySelector("input[name=project-stack]:checked") : byId("project-building"))?.focus();
});

// Create project: `paja init --new` with the picked stack, its progress lines listed as they
// come, then the result (or the failure, in the core's words). One shot: the button is busy from
// the click, through the check and the creation, so a second click (or Enter) makes nothing.
byId("project-create-go").addEventListener("click", () =>
  V.busy(byId("project-create-go"), "Creating…", createProject));

async function createProject() {
  if (project.running) return;
  const checked = await checkProject();
  const form = projectForm();
  const errors = V.projectErrors(form, checked, "stack");
  if (PROJECT_FIELDS.some((key) => errors[key])) {
    project.step = "describe";
    showProject();
    checkFields(PROJECT_FIELDS.map((key) => [byId(`project-${key}`), errors[key] ?? ""]));
    return;
  }
  if (!checkFields([[byId("project-other"), errors.stack ?? ""]])) return;
  const chosen = V.chosenStack(project.found, form.picked, form.other, checked);
  inlineError(byId("project-error"), "");
  byId("project-lines").replaceChildren();
  Object.assign(project, { step: "create", running: true, report: null, failure: null, connected: null });
  showProject();
  byId("project-cancel").focus();
  const stop = await listen("paja://init-progress", (event) =>
    byId("project-lines").append(el("li", {}, String(event.payload))));
  let result;
  try {
    result = await invoke("new_project_create", { name: form.name, stack: chosen.stack, folder: form.folder })
      .catch((err) => ({ error: String(err) }));
  } finally {
    stop();
    project.running = false;
  }
  createdProject(form.name, result);
}

// What New project shows once `new_project_create` answered: the local project, ready to connect.
function createdProject(name, result) {
  const open = byId("project").open;
  if (result.error) {
    project.failure = result;
    inlineError(byId("project-error"), `${name} wasn't created: ${result.error}`);
    if (!open) showError(`New project ${name} wasn't created: ${result.error}`);
  } else {
    project.report = result.project;
    drawProjectReport();
    if (!open) toast("success", "Project created", `${name} is ready in ${result.project.directory}; connect it to GitHub from Repositories' Add`);
  }
  showProject();
  if (open) (project.report ? byId("project-remote") : byId("project-back")).focus();
}

function drawProjectReport() {
  const rows = V.projectResult(project.report, project.connected).flatMap(([label, text, url]) => {
    let value = text;
    if (url) {
      value = el("a", { href: url }, url);
      value.addEventListener("click", (event) => {
        event.preventDefault();
        openUrl(url);
      });
    }
    return [el("dt", {}, label), el("dd", {}, value)];
  });
  byId("project-report").replaceChildren(...rows);
}

// Pick `repo` in the header's switcher, as if the person had.
function selectRepo(repo) {
  ui.repo = repo;
  ui.all = false;
  refresh().catch(showError);
}

// Connect: the project to the GitHub repository the person created, then added under
// Repositories and picked; the first issue's part shows once it is.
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
  if (result.add_error) inlineError(byId("project-issue-error"), `${result.connected.repo} was connected but not added to Desk: ${result.add_error}. Add ${directory} under Repositories.`);
  else selectRepo(result.connected.repo);
  byId("project-issue-title").focus();
});

// Enter in the repository field is Connect, not the modal's Done.
byId("project-remote").addEventListener("keydown", (event) => {
  if (event.key !== "Enter" || event.isComposing) return;
  event.preventDefault();
  event.stopPropagation();
  byId("project-connect").click();
});

byId("project-done").addEventListener("click", () => {
  resetProject();
  byId("project").close();
});

// Load from file: a `.md` spec's text in the body, its first heading the title when none is typed.
byId("project-issue-load").addEventListener("click", async () => {
  const input = byId("project-issue-path");
  const path = input.value.trim();
  if (!checkFields([[input, path ? "" : "Give the full path of a .md file."]])) return;
  const read = await V.busy(byId("project-issue-load"), "Loading…", () =>
    invoke("new_project_spec", { path }).catch((err) => ({ error: String(err) })));
  if (read === undefined) return;
  if (read.error) {
    inlineError(byId("project-issue-error"), `The spec wasn't read: ${read.error}`);
    return;
  }
  inlineError(byId("project-issue-error"), "");
  const issue = V.specIssue(read.text, byId("project-issue-title").value);
  byId("project-issue-title").value = issue.title;
  byId("project-issue-body").value = issue.body;
  setFieldError(byId("project-issue-title"), "");
});

// File issue: the first issue, with the new repository's work label, as New work files one.
byId("project-issue-file").addEventListener("click", async () => {
  const repo = project.connected?.repo;
  if (!repo) return;
  const issue = V.specIssue(byId("project-issue-body").value, byId("project-issue-title").value);
  const errors = V.newWorkErrors({ repo, title: issue.title, body: issue.body }, "review");
  if (!checkFields([[byId("project-issue-title"), errors.title ?? ""]])) return;
  const filed = await V.busy(byId("project-issue-file"), "Filing…", () =>
    invoke("work_file", { repo, title: issue.title, body: issue.body }).catch((err) => ({ error: String(err) })));
  if (filed === undefined) return;
  if (filed.error) {
    inlineError(byId("project-issue-error"), `The issue wasn't filed: ${filed.error}`);
    return;
  }
  inlineError(byId("project-issue-error"), "");
  for (const id of ["project-issue-title", "project-issue-body", "project-issue-path"]) byId(id).value = "";
  const filedAs = V.filedNotice(issue.title, filed.url);
  toast("success", "Issue filed", filedAs.text, filedAs.url);
});

// Closing while the project is being created asks once: the creation goes on either way.
async function leaveProject() {
  const go = await askDanger({
    title: "Close New project?",
    text: "The project is still being created, and closing doesn't stop it: it goes on in its folder. Its progress and any error are only shown here; connect it to GitHub later from Repositories' Add.",
    verb: "Close anyway",
  });
  if (go) byId("project").close();
}

byId("project").addEventListener("cancel", (event) => {
  if (!project.running) return;
  event.preventDefault();
  leaveProject();
});
byId("project").addEventListener("click", (event) => {
  const dialog = byId("project");
  if (event.target !== dialog) return;
  const box = dialog.getBoundingClientRect();
  const inside = event.clientX >= box.left && event.clientX <= box.right && event.clientY >= box.top && event.clientY <= box.bottom;
  if (inside) return;
  if (project.running) leaveProject();
  else dialog.close();
});
// Closed once the creation ended: a project made is done with, so the next New project starts
// empty (one not connected yet is connected from Repositories' Add); one that failed goes back to
// its stack.
byId("project").addEventListener("close", () => {
  if (project.running) return;
  if (project.report) resetProject();
  else if (project.failure) Object.assign(project, { step: "stack", failure: null });
});

// Enter in the first issue's fields presses nothing of the modal's (Done would close it): in the
// spec file's field it is Load from file.
for (const id of ["project-issue-title", "project-issue-path"]) {
  byId(id).addEventListener("keydown", (event) => {
    if (event.key !== "Enter" || event.isComposing) return;
    event.preventDefault();
    event.stopPropagation();
    if (id === "project-issue-path") byId("project-issue-load").click();
  });
}

byId("project-cancel").addEventListener("click", () => {
  if (project.running) leaveProject();
  else byId("project").close();
});

byId("new-project").addEventListener("click", () => openNewProject().catch(showError));
