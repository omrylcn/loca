"use strict";
// One task's own view: a dialog with its number, title, stage, holder, source
// message and the actions this viewer may take. It also shows who declared and
// who assigned the task, and its timestamps.
// It has a stable address, `#board/<loca>/<n>`, and opens from a card or a
// row, a "task #N" in chat, a roster badge or the Focus line. The server
// decides every action (the existing task routes); the view only offers
// what it would accept.

let taskViewOpen = null; // { room, id } while the dialog shows

function taskAddress(room, id) {
  return `#board/${encodeURIComponent(room)}/${id}`;
}

// The page's address after `#`. The view only reads it and replaces the
// current history entry (never pushes one), so Back never lands on a page
// state nobody chose; see test_web_auth_contract.py.
function pageAddress() {
  return new URL(window.location.href).hash;
}

/// "task #N" in already escaped chat text, as a link to that task here.
function taskRefLinks(html) {
  if (!state.room || isDm(state.room) || !extensionOn("board")) return html;
  return html.replace(/\b([Tt]ask) #(\d{1,9})\b/g, (all, word, id) =>
    `<a href="${taskAddress(state.room, id)}" class="taskref" data-task-ref="${id}">${word} #${id}</a>`);
}

// A name, as HTML: it opens its card when the server named its principal.
function taskWho(name, as, id = null) {
  if (!name) return "—";
  const who = personRefHtml(id, name);
  return as === "lead" ? `Lead ${who}` : who;
}

// Whether this viewer may give the task to someone: an operator on any
// unfinished task, the Lead within its bounds (the server's lead_may_assign).
function mayReassign(task) {
  if (isLocaOperator()) return ["open", "taken", "review"].includes(task.status);
  return isLocaLead() && ["open", "taken"].includes(task.status)
    && (!task.assigned_to || ["lead", "participant"].includes(task.assigned_as));
}

// The review history the server keeps (`task.reviews`), oldest first, read
// only: who asked for review and with what note, who said go, who said no-go
// and why.
function taskHistoryHtml(task) {
  const reviews = task.reviews || [];
  if (!reviews.length) return "";
  const said = { asked: "asked for review", go: ": go", nogo: ": not done yet" };
  const items = reviews.map(review => {
    const at = Number(review.at || 0);
    const verb = said[review.kind] || review.kind;
    const what = verb.startsWith(":") ? `${esc(review.by)}${esc(verb)}` : `${esc(review.by)} ${esc(verb)}`;
    const text = review.text ? `<span class="taskhistorytext">${esc(review.text)}</span>` : "";
    return `<li><span>${what}</span> <time datetime="${new Date(at).toISOString()}">${esc(fmtFull(at))}</time>${text}</li>`;
  });
  return `<div class="sectionlabel">Review history</div><ol class="taskhistory">${items.join("")}</ol>`;
}

function renderTaskView(task) {
  const time = ms => ms ? `<time datetime="${new Date(ms).toISOString()}">${esc(fmtFull(ms))}</time>` : "—";
  const rows = [
    ["Stage", `<span class="tchip ${esc(task.status)}">${esc(TLABEL[task.status] || task.status)}</span>`],
    ["Holder", task.assigned_to ? personRefHtml(task.assigned_principal, task.assigned_to) : "nobody"],
    ["Declared by", taskWho(task.created_by, task.created_as, task.created_principal)],
    ["Assigned by", task.assigned_to ? taskWho(task.assigned_by, task.assigned_as) : "—"],
    ["Declared", time(task.created_at)],
    ["Last change", time(task.progress_at)],
  ];
  if (task.closed_at) rows.push(["Closed", time(task.closed_at)]);
  if (task.from_message) rows.push(["Source", `<a href="#" data-goto="${Number(task.from_message)}">the message it grew from</a>`]);
  if (task.status === "review" && task.review_note) rows.push(["Note for review", noteWithLinks(task.review_note)]);
  const delivered = deliveredNote(task);
  if (delivered) rows.push(["Delivered", noteWithLinks(delivered)]);
  if (task.status === "taken" && task.review_reason) rows.push(["Not done yet", esc(task.review_reason)]);
  const reassign = mayReassign(task)
    ? `<form class="taskreassign" id="taskReassign"><label>Give it to <input id="taskReassignName" autocomplete="off" placeholder="name"></label>` +
      `<button type="submit" class="btn">Give</button></form>`
    : "";
  $("taskViewTitle").textContent = `#${task.id} ${task.title}`;
  $("taskViewBody").innerHTML =
    `<dl class="taskfacts">${rows.map(([k, v]) => `<dt>${k}</dt><dd>${v}</dd>`).join("")}</dl>` +
    `<div class="tacts taskviewacts">${boardActions(task)}</div>${reassign}${taskHistoryHtml(task)}`;
}

async function fetchTaskFor(room, id) {
  const known = room === state.room ? state.tasks[id] : null;
  // Numbers are per loca, and the list on screen may still be the last one's.
  if (known && known.room === room) return known;
  const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(room)}/tasks/${id}`, { headers: adminHeaders({}) });
  if (r.status === 404) throw new Error(`There is no task #${id} in this loca.`);
  if (!r.ok) throw new Error(await r.text() || `Could not open task #${id}.`);
  return r.json();
}

/// Open task `id` of the loca on screen, and give the page its address.
/// `wanted` says whether it is still the one to open once its answer is here.
async function openTaskView(id, room = state.room, wanted = () => true) {
  if (!room) return;
  try {
    const task = await fetchTaskFor(room, id);
    if (!wanted()) return;
    taskViewOpen = { room, id };
    $("taskViewCopied").textContent = "";
    renderTaskView(task);
    if (pageAddress() !== taskAddress(room, id)) history.replaceState(null, "", taskAddress(room, id));
    $("taskView").classList.remove("hidden");
    setTimeout(() => $("taskViewClose").focus(), 0);
  } catch (error) {
    if (wanted()) addSys(error.message || "Could not open the task.");
  }
}

function closeTaskView() {
  taskViewOpen = null;
  $("taskView").classList.add("hidden");
  if (pageAddress().startsWith("#board/")) history.replaceState(null, "", location.pathname + location.search);
}

/// A task frame: redraw an open view of that task.
function refreshTaskView(task) {
  if (taskViewOpen && taskViewOpen.room === task.room && taskViewOpen.id === task.id) renderTaskView(task);
}

// `#board/<loca>/<n>` (or `#board/<n>` for the loca on screen): once signed
// in, however long that takes, enter the loca if needed, show its Loca Board,
// open the task. The latest address is the one that opens: a newer one, or
// leaving for another, ends the opening of the one before it.
let taskAddressTurn = 0;
async function openTaskFromAddress() {
  const turn = ++taskAddressTurn;
  const address = pageAddress();
  const wanted = () => turn === taskAddressTurn && pageAddress() === address;
  const match = address.match(/^#board\/(?:([^/]+)\/)?(\d{1,9})$/);
  if (!match) return;
  while (wanted() && state.authStatus !== "authenticated") {
    await new Promise(resolve => setTimeout(resolve, 100));
  }
  if (!wanted()) return;
  const room = match[1] ? decodeURIComponent(match[1]) : state.room;
  const id = Number(match[2]);
  if (!room || (taskViewOpen && taskViewOpen.room === room && taskViewOpen.id === id)) return;
  if (room !== state.room) joinRoom(room);
  const here = () => wanted() && state.room === room;
  for (let i = 0; i < 100 && here() && !(isLocaContextReady("settings") && extensionCatalogList()); i++) {
    await new Promise(resolve => setTimeout(resolve, 100));
  }
  if (!here()) return;
  if (extensionOn("board")) switchTab("board");
  openTaskView(id, room, here);
}

$("taskViewClose").addEventListener("click", closeTaskView);
$("taskViewBackdrop").addEventListener("click", closeTaskView);
// Escape closes the top overlay only: a person card opened from a name in
// the task view closes first (profile.js).
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && taskViewOpen && $("personCard").classList.contains("hidden")) closeTaskView();
});
$("taskViewCopy").addEventListener("click", async () => {
  if (!taskViewOpen) return;
  const link = `${location.origin}${location.pathname}${taskAddress(taskViewOpen.room, taskViewOpen.id)}`;
  const ok = await copyText(link, $("taskViewTitle"));
  $("taskViewCopied").textContent = ok ? "Link copied." : `Copy failed; the link is ${link}`;
});
$("taskViewBody").addEventListener("click", (e) => {
  const g = e.target.closest("[data-goto]");
  if (g) { e.preventDefault(); closeTaskView(); switchTab("chat"); gotoMsg(g.dataset.goto); return; }
  const b = e.target.closest("[data-tact]");
  if (b) taskAct(b.dataset.tact, Number(b.dataset.tid), b);
});
$("taskViewBody").addEventListener("submit", async (e) => {
  if (e.target.id !== "taskReassign" || !taskViewOpen) return;
  e.preventDefault();
  const name = $("taskReassignName").value.trim();
  if (!name) return;
  const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(taskViewOpen.room)}/tasks/${taskViewOpen.id}`, {
    method: "PATCH", headers: adminHeaders({ "content-type": "application/json" }),
    body: JSON.stringify({ assigned_to: name, by: state.name }),
  });
  if (!r.ok) addSys("Could not give the task: " + await r.text());
});
// "task #N" in chat, a roster badge, Focus's line, or a card or row's title.
document.addEventListener("click", (e) => {
  const ref = e.target.closest("[data-task-ref]");
  if (ref) { e.preventDefault(); openTaskView(Number(ref.dataset.taskRef)); return; }
  if (e.target.closest("button, a, input, select, label, form, [data-person-ref][role=button]")) return;
  const card = e.target.closest("#taskList .task[data-tid]");
  if (card) openTaskView(Number(card.dataset.tid));
});
// Entering a loca draws with scripts after this one, so the address is first
// read when they are all here; it is the latest one then. One turn later: a
// remembered seat starts landing at the same moment (doConnect), and entering
// the task's loca must come after that to replace it.
document.addEventListener("DOMContentLoaded", () => {
  window.addEventListener("hashchange", openTaskFromAddress);
  setTimeout(openTaskFromAddress, 0);
});
