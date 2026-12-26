"use strict";
// The form that declares a routine or changes one: its title, owner, week or month, day, time and who else is reminded.
//
// It stands over the Routines tab, apart from the list, so nothing that
// changes there takes away what is being typed. A change sends only what the
// person changed; a refused save says the server's sentence and keeps every
// field. The day and time are in the routine's own UTC offset, which it keeps
// until someone here ticks "Use my time": a new routine takes this browser's.
// Which week or month a day falls in is the server's rule alone, so when the
// routine is first due is said once it is saved (routinesView.saved).

const routineForm = (() => {
  let from = null;      // the routine being changed; null: a new one
  let room = null;      // the loca the form was opened in
  let resuming = false; // the save also resumes it
  let opening = false;  // the list is being read for a form about to open
  let returnTo = "";    // the control that opened it, as focusKey names it

  function el() {
    let box = $("routineDialog");
    if (box) return box;
    box = document.createElement("div");
    box.className = "extoverlay hidden";
    box.id = "routineDialog";
    box.setAttribute("role", "dialog");
    box.setAttribute("aria-modal", "true");
    box.setAttribute("aria-labelledby", "routineDialogTitle");
    box.innerHTML = `<button class="extbackdrop" type="button" aria-label="Close" tabindex="-1"></button>
      <form class="extcard calldialog rtdialog" id="routineFields" novalidate>
        <div class="cdhead"><h2 id="routineDialogTitle"></h2><button type="button" class="cdclose" aria-label="Close" data-rt-dismiss>×</button></div>
        <div class="cdbody rtform">
          <p class="rtformnote hidden" id="routineWhy"></p>
          <label class="rtfield"><span>What repeats</span><input id="routineTitle" type="text" autocomplete="off" placeholder="Send the weekly report" /></label>
          <label class="rtfield"><span>Owner</span><select id="routineOwner"></select></label>
          <div class="rtrow">
            <label class="rtfield"><span>Every</span><select id="routineCadence"><option value="weekly">Week</option><option value="monthly">Month</option></select></label>
            <label class="rtfield"><span>On</span><select id="routineDay"></select></label>
            <label class="rtfield"><span>At</span><input id="routineTime" type="time" /></label>
          </div>
          <p class="rtformnote hidden" id="routineLastDay">In a shorter month it falls on the last day.</p>
          <div class="hidden" id="routineZone"><p class="rtformnote" id="routineZoneNote"></p>
            <label class="rtcheck"><input type="checkbox" id="routineMyTime" /> <span id="routineMyTimeText"></span></label></div>
          <fieldset class="rtfield"><legend>Also remind when it is overdue</legend><div id="routineWatchers"></div></fieldset>
        </div>
        <div class="cdfoot"><span class="rtsaid" id="routineError" role="alert"></span>
          <button type="button" class="btn" data-rt-dismiss>Cancel</button>
          <button type="submit" class="btn primary" id="routineSave"></button></div>
      </form>`;
    document.body.append(box);
    box.addEventListener("click", event => { if (event.target.closest("[data-rt-dismiss]")) close(); });
    box.addEventListener("keydown", event => {
      if (event.key === "Escape") { event.preventDefault(); close(); }
      if (event.key === "Tab") trapExtDialogFocus("routineDialog", event);
    });
    $("routineCadence").addEventListener("change", () => drawDays(1));
    $("routineDay").addEventListener("change", lastDay);
    $("routineOwner").addEventListener("change", () => drawWatchers(ticked()));
    $("routineFields").addEventListener("submit", event => { event.preventDefault(); save(); });
    return box;
  }

  // ---- filling it ------------------------------------------------------------
  function drawDays(chosen) {
    const weekly = $("routineCadence").value === "weekly";
    const days = weekly ? ROUTINE_WEEKDAYS.map((name, n) => [n + 1, name]) : Array.from({ length: 31 }, (_, n) => [n + 1, `Day ${n + 1}`]);
    $("routineDay").innerHTML = days.map(([day, name]) => `<option value="${day}"${day === chosen ? " selected" : ""}>${name}</option>`).join("");
    lastDay();
  }
  function lastDay() {
    $("routineLastDay").classList.toggle("hidden", $("routineCadence").value !== "monthly" || Number($("routineDay").value) <= 28);
  }
  function drawOwners(chosen) {
    const people = routines.candidates();
    const known = people.some(p => p.id === chosen);
    const group = (label, kind) => {
      const of = people.filter(p => p.kind === kind);
      return of.length ? `<optgroup label="${label}">${of.map(p => `<option value="${esc(p.id)}"${p.id === chosen ? " selected" : ""}>${esc(p.name)}</option>`).join("")}</optgroup>` : "";
    };
    // An owner without a seat stays named, and is not offered to anyone else.
    const away = chosen && !known ? `<option value="${esc(chosen)}" selected>${esc(routines.person(chosen)?.name || "Someone")} (left)</option>` : "";
    $("routineOwner").innerHTML = `<option value=""${chosen ? "" : " selected"}>Choose who does it</option>${away}${group("People", "person")}${group("Agents", "agent")}`;
  }
  function ticked() {
    return [...$("routineWatchers").querySelectorAll("input:checked")].map(box => box.value);
  }
  function drawWatchers(chosen) {
    const owner = $("routineOwner").value;
    const seated = routines.candidates();
    const left = chosen.filter(id => !seated.some(p => p.id === id))
      .map(id => ({ id, name: routines.person(id)?.name || "Someone", kind: "", left: true }));
    const rows = [...seated, ...left].filter(p => p.id !== owner)
      .map(p => `<label class="rtcheck"><input type="checkbox" value="${esc(p.id)}"${chosen.includes(p.id) ? " checked" : ""} />` +
        `<span>${esc(p.name)} <small>${p.left ? "left" : p.kind === "agent" ? "Agent" : "Person"}</small></span></label>`);
    $("routineWatchers").innerHTML = rows.join("") || `<p class="rtformnote">Nobody else has a seat here.</p>`;
  }
  function drawZone() {
    const mine = readerOffset();
    const differs = !!from && Number(from.utc_offset_min) !== mine;
    $("routineZone").classList.toggle("hidden", !differs);
    $("routineMyTime").checked = false;
    if (!differs) return;
    $("routineZoneNote").textContent = `The day and time are in ${routineOffsetName(Number(from.utc_offset_min))}, where it was made.`;
    $("routineMyTimeText").textContent = `Use my time (${routineOffsetName(mine)}) for them instead`;
  }

  // The list is read first, so the owner is chosen from who sits here now.
  // A read that fails leaves the people the page last knew.
  async function open(routine, { resume = false } = {}) {
    if (opening) return;
    const here = state.room;
    returnTo = focusKey(document.activeElement || document.body);
    opening = true;
    await routines.load();
    opening = false;
    if (state.room !== here || state.tab !== "routines" || !routines.mayManage()) return;
    el();
    from = routine ? routines.get(routine.id) || routine : null;
    room = here;
    resuming = resume;
    const minute = Number(from?.due_minute ?? 600);
    $("routineDialogTitle").textContent = from ? "Edit routine" : "New routine";
    $("routineSave").textContent = resume ? "Save and resume" : from ? "Save" : "Create routine";
    $("routineSave").disabled = false;
    $("routineWhy").textContent = "Its owner left this loca. Choose a new owner to resume it.";
    $("routineWhy").classList.toggle("hidden", !resume);
    $("routineTitle").value = from?.title || "";
    $("routineCadence").value = from?.cadence || "weekly";
    drawDays(Number(from?.day || 1));
    $("routineTime").value = `${String(Math.floor(minute / 60)).padStart(2, "0")}:${String(minute % 60).padStart(2, "0")}`;
    drawOwners(resume ? "" : from?.owner || "");
    drawWatchers(from?.watchers || []);
    drawZone();
    $("routineError").textContent = "";
    openExtDialog("routineDialog", resume ? "routineOwner" : "routineTitle");
  }
  function close() {
    if (!$("routineDialog") || $("routineDialog").classList.contains("hidden")) return;
    closeExtDialog("routineDialog");
    from = null;
    // The card may have been drawn again behind the form: its button is another element.
    if (document.activeElement === document.body) withFocusKey($("routinesPanel"), returnTo)[0]?.focus({ preventScroll: true });
  }

  // ---- saving ----------------------------------------------------------------
  // What the form says, or the sentence that keeps it from being sent.
  function said() {
    const title = $("routineTitle").value.trim();
    const time = /^(\d\d):(\d\d)/.exec($("routineTime").value);
    if (!title) return ["Write what repeats.", "routineTitle"];
    if ([...title].length > 200) return ["A title is at most 200 characters.", "routineTitle"];
    if (!$("routineOwner").value) return ["Choose who does it.", "routineOwner"];
    if (!time) return ["Choose a time.", "routineTime"];
    const mine = !from || $("routineMyTime").checked;
    return {
      title, owner: $("routineOwner").value, cadence: $("routineCadence").value, day: Number($("routineDay").value),
      due_minute: Number(time[1]) * 60 + Number(time[2]), utc_offset_min: mine ? readerOffset() : Number(from.utc_offset_min),
      watchers: ticked().filter(id => id !== $("routineOwner").value),
    };
  }
  // Only what differs from the routine as the form was opened on it; the
  // schedule's week or month and its day go together.
  function changes(asked) {
    const out = {};
    for (const key of ["title", "owner", "due_minute", "utc_offset_min"]) if (asked[key] !== from[key]) out[key] = asked[key];
    if (asked.cadence !== from.cadence || asked.day !== from.day) Object.assign(out, { cadence: asked.cadence, day: asked.day });
    if ([...asked.watchers].sort().join() !== [...(from.watchers || [])].sort().join()) out.watchers = asked.watchers;
    if (resuming) out.paused = false;
    return out;
  }
  async function save() {
    if ($("routineSave").disabled) return;
    const asked = said();
    $("routineError").textContent = "";
    if (Array.isArray(asked)) { $("routineError").textContent = asked[0]; $(asked[1]).focus(); return; }
    const sent = from ? changes(asked) : asked;
    if (from && !Object.keys(sent).length) { close(); return; }
    const was = from;
    $("routineSave").disabled = true;
    let now = null;
    const took = routine => { now = routine; };
    const why = await (from ? routines.edit(from.id, sent, took) : routines.create(sent, took));
    $("routineSave").disabled = false;
    // Closed meanwhile, or opened on another routine: this answer is not its.
    if (from !== was || $("routineDialog").classList.contains("hidden")) return;
    if (why) {
      $("routineError").textContent = why;
      // The button lost the focus while it was off; without one, Escape and Tab leave the form.
      if (document.activeElement === document.body) $("routineSave").focus();
      return;
    }
    close();
    if (now) routinesView.saved(now, was);
  }

  // The form is for the loca it was opened in, while Routines is on there.
  function leave() { if (state.room !== room || state.tab !== "routines") close(); }
  document.addEventListener("loca-view", leave);
  document.addEventListener("loca-building-cleared", close);
  document.addEventListener("loca-routines", () => {
    // An empty list is a deletion only where the list is known: switched off, it holds nothing.
    if (from && extensionOn("routines") && routines.status().status === "ready" && !routines.get(from.id) && $("routineDialog") && !$("routineDialog").classList.contains("hidden")) {
      $("routineError").textContent = "This routine was deleted. What you typed is kept here until you close this.";
    }
  });

  return { open, close };
})();
