"use strict";
// The Routines tab as drawn: a card per routine with its owner, when it repeats, how its period stands, Done, its past and its controls.
//
// routines.js holds the routines; this file draws them again on each
// `loca-routines` event, and only the cards that changed. What someone has
// under way on a card (a note being typed, a question to answer, the past
// opened) is kept here between draws; nothing is drawn while a pointer is
// down or an input method is composing. New routine and Edit open the form
// (routineform.js). The tab's dot is lit while a routine calls this reader,
// whichever tab is open. Times are the reader's own; a routine keeps the UTC
// offset it was made in, and where the two differ the card says both.

const ROUTINE_WEEKDAYS = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

// "UTC+3", "UTC-3:30", "UTC".
function routineOffsetName(minutes) {
  const abs = Math.abs(minutes);
  if (!abs) return "UTC";
  return `UTC${minutes < 0 ? "-" : "+"}${Math.floor(abs / 60)}${abs % 60 ? `:${String(abs % 60).padStart(2, "0")}` : ""}`;
}
// This reader's clock minus UTC, in minutes, at `ts`.
function readerOffset(ts = Date.now()) {
  return -new Date(ts).getTimezoneOffset();
}

const routinesView = (() => {
  const ui = new Map();      // routine id -> what is under way on its card
  let uiRoom = null;
  let composing = false, pressing = false, held = false;

  function under(id) {
    if (!ui.has(id)) ui.set(id, { note: "", noting: false, past: false, asking: false, said: "" });
    return ui.get(id);
  }

  // ---- words ---------------------------------------------------------------
  function clock(minutes) {
    return fmtTime(new Date(2026, 0, 1, Math.floor(minutes / 60), minutes % 60).getTime());
  }
  function ordinal(n) {
    const teen = n % 100 >= 11 && n % 100 <= 13;
    return `${n}${teen ? "th" : { 1: "st", 2: "nd", 3: "rd" }[n % 10] || "th"}`;
  }
  // "Every Monday at 10:00", in the reader's own time; what the routine's
  // own clock says stands beside it where that differs. A monthly routine
  // whose day is another day here keeps its own day in the sentence.
  function scheduleText(routine) {
    const own = Number(routine.utc_offset_min || 0);
    const reader = readerOffset(Number(routine.next_due_at || routine.period?.due_at) || Date.now());
    const weekly = routine.cadence === "weekly";
    const minute = Number(routine.due_minute);
    const onDay = weekly ? "" : `Every month on the ${ordinal(routine.day)}${routine.day > 28 ? ", or its last day," : ""}`;
    const here = minute + reader - own;
    const shift = Math.floor(here / 1440);
    const hereClock = clock(here - shift * 1440);
    if (reader === own) return `${weekly ? `Every ${ROUTINE_WEEKDAYS[routine.day - 1]}` : onDay} at ${clock(minute)}`;
    const ownWords = `${clock(minute)} ${routineOffsetName(own)}`;
    if (weekly) {
      const ownDay = ROUTINE_WEEKDAYS[routine.day - 1];
      return `Every ${ROUTINE_WEEKDAYS[(routine.day - 1 + shift + 7) % 7]} at ${hereClock} your time (${shift ? `${ownDay} ` : ""}${ownWords})`;
    }
    if (!shift) return `${onDay} at ${hereClock} your time (${ownWords})`;
    return `${onDay} at ${ownWords} (${hereClock} the day ${shift < 0 ? "before" : "after"}, your time)`;
  }
  // "today 10:00", "Monday 28 December 10:00".
  function moment(ts) {
    const day = dayInLine(ts);
    if (day === "today" || day === "yesterday") return `${day} ${fmtTime(ts)}`;
    const date = new Date(Number(ts));
    const year = date.getFullYear() === new Date().getFullYear() ? undefined : "numeric";
    return `${date.toLocaleDateString("en-GB", { weekday: "long", day: "numeric", month: "long", year })} ${fmtTime(ts)}`;
  }
  // The due moment to come, or the one still open: the server's own answer.
  function nextDue(routine) {
    const open = routine.period && routine.period.state !== "done" ? routine.period.due_at : 0;
    return Number(open || routine.next_due_at || 0);
  }
  function byWhom(id) {
    const who = routines.person(id);
    return who ? `@${who.name}` : "someone who left";
  }
  function chipText(routine) {
    const how = routines.stateOf(routine);
    if (how === "overdue") return "Overdue";
    if (how === "paused") return "Paused";
    if (how === "done") return `Done by ${byWhom(routine.period.done_by)}`;
    if (how === "upcoming") return "Upcoming";
    if (how === "resting") return "Loca closed";
    const day = dayInLine(Number(routine.period.due_at));
    if (day === "today" || day === "yesterday") return `Due ${day}`;
    return Number(routine.period.due_at) > Date.now() ? "Due tomorrow" : "Due now";
  }

  // ---- a card --------------------------------------------------------------
  function whoHtml(id) {
    const who = routines.person(id);
    if (!who) return `<span class="rtgone">someone who left</span>`;
    const full = personCardById(id)?.full_name;
    const inner = full ? `<bdi class="fullname">${esc(full)}</bdi> <span class="atname">@${esc(who.name)}</span>` : `@${esc(who.name)}`;
    return personRefHtml(id, who.name, inner);
  }
  function whenHtml(routine) {
    const how = routines.stateOf(routine);
    const { period, next_due_at: next } = routine;
    if (how === "paused") {
      return routine.paused_reason === "owner_left"
        ? `<p class="rtwhen warn">Paused because its owner left this loca. Resuming asks for a new owner.</p>`
        : `<p class="rtwhen">Nobody is reminded while it is paused.</p>`;
    }
    if (how === "done") {
      const note = period.note ? `: <span class="rtnotetext">${esc(period.note)}</span>` : "";
      const after = Number(next || 0) > Number(period.due_at) ? `<p class="rtwhen">Next due ${esc(moment(next))}</p>` : "";
      return `<p class="rtwhen">Done ${esc(moment(period.done_at))}${note}</p>${after}`;
    }
    const due = nextDue(routine);
    if (!due) return "";
    return `<p class="rtwhen">${due > Date.now() ? "Next due" : "Was due"} ${esc(moment(due))}</p>`;
  }
  function pastHtml(routine) {
    const rows = (routine.history || []).map(past => {
      const done = past.state === "done";
      const when = done && dayKey(past.done_at) === dayKey(past.due_at) ? fmtTime(past.done_at) : moment(past.done_at);
      return `<li><span class="rtpastday">${esc(moment(past.due_at))}</span>` +
        `<span class="rtpasthow ${done ? "done" : "missed"}">${done ? `Done by ${whoHtml(past.done_by)}, ${esc(when)}` : "Missed"}</span>` +
        `${past.note ? `<span class="rtnotetext">${esc(past.note)}</span>` : ""}</li>`;
    });
    return `<ol class="rtpast" id="rtPast${routine.id}" aria-label="Past periods of ${esc(routine.title)}">${rows.join("")}</ol>`;
  }
  function button(routine, act, label, { cls = "", say = `${label}: ${routine.title}`, more = "" } = {}) {
    const off = routines.sending(routine.id) ? " disabled" : "";
    return `<button type="button" class="btn${cls ? ` ${cls}` : ""}" data-rt-act="${act}" data-rt-id="${routine.id}" aria-label="${esc(say)}"${more}${off}>${label}</button>`;
  }
  function footHtml(routine) {
    const at = under(routine.id);
    const how = routines.stateOf(routine);
    if (at.asking) {
      return `<div class="rtfoot rtask"><span class="rtquestion">Delete this routine? Its past goes with it.</span>` +
        `${button(routine, "keep", "Cancel", { say: "Cancel" })}${button(routine, "delete", "Delete", { cls: "danger" })}</div>`;
    }
    const finish = routines.mayFinish(routine)
      ? button(routine, "done", "Done", { cls: how === "upcoming" ? "" : "primary" }) + (at.noting
        ? `<input class="rtnote" type="text" autocomplete="off" placeholder="A note, if you like" data-rt-note="${routine.id}" aria-label="Note for Done: ${esc(routine.title)}" />`
        : button(routine, "note", "Add a note", { cls: "quiet", say: `Add a note: ${routine.title}` })) : "";
    const span = routine.cadence === "weekly" ? "weeks" : "months";
    const past = (routine.history || []).length
      ? button(routine, "past", `${at.past ? "Hide" : "Show"} past ${span}`, { cls: "quiet", more: ` aria-expanded="${at.past}" aria-controls="rtPast${routine.id}"` }) : "";
    const manage = routines.mayManage()
      ? `<span class="rtmanage">${button(routine, "edit", "Edit")}${routine.paused ? button(routine, "resume", "Resume") : button(routine, "pause", "Pause")}` +
        `${button(routine, "ask", "Delete", { cls: "danger" })}</span>` : "";
    return finish || past || manage ? `<div class="rtfoot">${finish}${past}${manage}</div>` : "";
  }
  function cardHtml(routine) {
    const at = under(routine.id);
    const how = routines.stateOf(routine);
    const owner = routines.person(routine.owner);
    const others = routine.watchers || [];
    return `<div class="rtface">${faceHtml(owner?.name || "?", owner?.kind, routine.owner)}</div>` +
      `<div class="rtbody"><div class="rthead"><h3 class="rttitle" id="rtTitle${routine.id}" tabindex="-1" dir="auto">${esc(routine.title)}</h3>` +
      `<span class="rtstand"><span class="rtstate ${how}">${esc(chipText(routine))}</span>` +
      `${routines.mayUndo(routine) && !at.asking ? button(routine, "undo", "Undo", { cls: "quiet", say: `Undo Done: ${routine.title}` }) : ""}</span></div>` +
      `<p class="rtowner">${whoHtml(routine.owner)}${owner ? ` <span class="rtkind">${owner.kind === "agent" ? "Agent" : "Person"}</span>` : ""}</p>` +
      `<p class="rtschedule">${esc(scheduleText(routine))}</p>${whenHtml(routine)}` +
      (others.length ? `<p class="rtothers">Also reminded: ${others.map(whoHtml).join(", ")}</p>` : "") +
      footHtml(routine) + (at.said ? `<p class="rtsaid" role="alert">${esc(at.said)}</p>` : "") +
      (at.past && (routine.history || []).length ? pastHtml(routine) : "") + `</div>`;
  }

  // ---- the panel -------------------------------------------------------------
  function panel() {
    let el = $("routinesPanel");
    if (el) return el;
    el = document.createElement("div");
    el.className = "notes hidden";
    el.id = "routinesPanel";
    el.innerHTML = `<div class="rtintrorow"><p class="rtintro">A routine is a job that repeats every week or month. Its one owner is reminded when it is due.</p>
        <button type="button" id="routineNew" class="rtnew hidden">New routine</button></div>
      <p class="rtsaid hidden" id="routinesError" role="alert"></p>
      <p class="rtsaved" id="routinesSaved" role="status"></p>
      <p class="rtempty hidden" id="routinesEmpty"></p>
      <div id="routineList" role="list" aria-label="Routines"></div>
      <span class="rtspoken" id="routinesSpoken" role="status"></span>`;
    $("vaultPanel").after(el);
    el.addEventListener("click", pressed);
    el.addEventListener("input", event => {
      if (event.target.matches(".rtnote")) under(Number(event.target.dataset.rtNote)).note = event.target.value;
    });
    el.addEventListener("keydown", event => {
      if (!event.target.matches(".rtnote") || event.isComposing) return;
      if (event.key === "Enter") { event.preventDefault(); finish(Number(event.target.dataset.rtNote)); }
      if (event.key === "Escape") {
        event.stopPropagation();
        const id = Number(event.target.dataset.rtNote);
        Object.assign(under(id), { note: "", noting: false });
        draw();
        focusOn(id, "note");
      }
    });
    el.addEventListener("compositionstart", () => { composing = true; });
    el.addEventListener("compositionend", () => { composing = false; release(); });
    return el;
  }
  function control(id, act) { return $("routineList").querySelector(`[data-rt-act="${act}"][data-rt-id="${id}"]`); }
  function focusOn(id, act) { (control(id, act) || $(`rtTitle${id}`))?.focus({ preventScroll: true }); }

  function drawCards(list) {
    const box = $("routineList");
    const focus = heldFocus(box);
    const cards = new Map([...box.children].map(card => [Number(card.dataset.routine), card]));
    const wanted = list.map(routine => {
      let card = cards.get(routine.id);
      if (!card) {
        card = document.createElement("article");
        card.className = "rtcard";
        card.dataset.routine = String(routine.id);
        card.setAttribute("role", "listitem");
        card.setAttribute("aria-labelledby", `rtTitle${routine.id}`);
      }
      cards.delete(routine.id);
      card.classList.toggle("paused", !!routine.paused);
      const html = cardHtml(routine);
      if (card.drawnAs !== html) {
        card.drawnAs = html;
        card.innerHTML = html;
        const note = card.querySelector(".rtnote");
        if (note) note.value = under(routine.id).note;
      }
      return card;
    });
    for (const [id, card] of cards) { card.remove(); ui.delete(id); }
    wanted.forEach((card, n) => { if (box.children[n] !== card) box.insertBefore(card, box.children[n] || null); });
    if (focus && !box.contains(document.activeElement)) giveFocusBack(box, focus);
  }
  function draw() {
    const el = panel();
    if (uiRoom !== state.room) { ui.clear(); uiRoom = state.room; $("routinesSaved").textContent = ""; }
    if (el.classList.contains("hidden")) return;
    if (composing || pressing) { held = true; return; }
    const { status, error } = routines.status();
    const list = routines.list();
    $("routineNew").classList.toggle("hidden", !routines.mayManage());
    const failed = $("routinesError");
    failed.classList.toggle("hidden", !error);
    const sentence = error ? `Could not read the routines. ${error}` : "";
    if (failed.dataset.said !== sentence) {
      failed.dataset.said = sentence;
      failed.innerHTML = error ? `${esc(sentence)} <button type="button" class="btn" data-rt-act="reload">Try again</button>` : "";
    }
    const empty = $("routinesEmpty");
    empty.classList.toggle("hidden", !!list.length || status === "failed");
    empty.textContent = status === "ready" ? "No routines here yet." : "Loading…";
    drawCards(list);
  }
  function drawDot() {
    $("routinesDot").classList.toggle("on", routines.list().some(routines.calls));
  }
  // What was held back while a pointer was down or a word was composed.
  function release() {
    if (!held || composing || pressing) return;
    held = false;
    draw();
  }

  // ---- what a press does -------------------------------------------------------
  function spoken(text) { $("routinesSpoken").textContent = text; }
  // When a routine just saved is first due, as the server answered; `was` is
  // the routine before the change. Nothing is said where that did not move.
  function saved(routine, was) {
    const due = nextDue(routine);
    const before = was ? nextDue(was) : 0;
    const instead = before && !was.paused ? `, instead of ${moment(before)}` : "";
    $("routinesSaved").textContent = due && due !== before
      ? `“${routine.title}” ${due > Date.now() ? "is first due" : "was due"} ${moment(due)}${instead}.` : "";
  }
  // One change of a routine: `ask` sends it; a refusal stays on its card.
  // Resolves to "" when it was taken, undefined when nothing is known here.
  async function change(id, ask, after) {
    if (routines.sending(id)) return undefined;
    const room = state.room;
    const at = under(id);
    at.said = "";
    const why = await ask();
    if (state.room !== room) return undefined;
    if (why) at.said = why;
    else after?.(at);
    draw();
    return why;
  }
  async function finish(id) {
    const title = routines.get(id)?.title;
    const at = under(id);
    if ([...at.note.trim()].length > 200) {
      at.said = "A note is at most 200 characters.";
      draw();
      $("routineList").querySelector(`[data-rt-note="${id}"]`)?.focus();
      return;
    }
    const why = await change(id, () => routines.done(id, at.note.trim()), () => Object.assign(at, { note: "", noting: false }));
    if (why === "") { spoken(`Marked done: ${title}`); focusOn(id, "title"); } else if (why) focusOn(id, "done");
  }
  // Here and after a Done the focus goes to the title: on the card's Done, a key held down would press it again, and
  // after an overdue one that Done is the next period's.
  async function takeBack(id) {
    const title = routines.get(id)?.title;
    const why = await change(id, () => routines.undone(id));
    if (why === "") { spoken(`No longer marked done: ${title}`); focusOn(id, "title"); } else if (why) focusOn(id, "undo");
  }
  async function pressed(event) {
    if (event.target.closest("button")) $("routinesSaved").textContent = "";
    if (event.target.closest("#routineNew")) { routineForm.open(null); return; }
    const target = event.target.closest("[data-rt-act]");
    if (!target || target.disabled) return;
    const act = target.dataset.rtAct;
    if (act === "reload") { routines.load(); return; }
    const id = Number(target.dataset.rtId);
    const routine = routines.get(id);
    if (!routine) return;
    const at = under(id);
    if (act === "done") finish(id);
    else if (act === "undo") takeBack(id);
    else if (act === "note") { at.noting = true; draw(); $("routineList").querySelector(`[data-rt-note="${id}"]`)?.focus(); }
    else if (act === "past") { at.past = !at.past; draw(); }
    else if (act === "edit") routineForm.open(routine);
    else if (act === "ask") { at.asking = true; at.said = ""; draw(); focusOn(id, "keep"); }
    else if (act === "keep") { at.asking = false; draw(); focusOn(id, "ask"); }
    else if (act === "pause") { await change(id, () => routines.edit(id, { paused: true })); focusOn(id, "resume"); }
    else if (act === "resume") {
      // Nobody owns it while its owner is away for good: the form asks first.
      if (routine.paused_reason === "owner_left") { routineForm.open(routine, { resume: true }); return; }
      await change(id, () => routines.edit(id, { paused: false }));
      focusOn(id, "pause");
    } else if (act === "delete") {
      const why = await change(id, () => routines.remove(id));
      if (why === "") { spoken(`Deleted: ${routine.title}`); $("routineNew").focus({ preventScroll: true }); }
    }
  }

  // The tab itself: switchTab (focus.js) says which one is on screen.
  function shown(event) {
    const here = event.detail?.tab === "routines";
    panel().classList.toggle("hidden", !here);
    $("tabRoutines").classList.toggle("active", here);
    if (!here) $("routinesSaved").textContent = "";
    draw();
  }

  $("tabRoutines").onclick = () => switchTab("routines");
  document.addEventListener("loca-view", shown);
  for (const kind of ["loca-routines", "loca-members"]) document.addEventListener(kind, draw);
  for (const kind of ["loca-routines", "loca-operator"]) document.addEventListener(kind, drawDot);
  document.addEventListener("pointerdown", event => { pressing = !!event.target.closest?.("#routineList"); }, true);
  for (const kind of ["pointerup", "pointercancel"]) document.addEventListener(kind, () => { pressing = false; setTimeout(release); }, true);
  panel();

  return { draw, saved };
})();
